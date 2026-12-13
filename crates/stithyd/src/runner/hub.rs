//! The people's runners the daemon knows: paired ones from the
//! store, connected ones over their WebSocket. It hands sessions the runner
//! they run on, and answers what runners ask: agents' hooks and tool calls,
//! and their worktrees' files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::Serialize;
use stithy_core::{Runner, RunnerId, User, UserId, now_unix};
use stithy_store::{Store, StoredRunner};
use tokio::sync::mpsc;
use ts_rs::TS;

use super::Accounts;
use super::checkout::sync_ref;
use super::connected::{ConnectedRunner, Slot};
use super::protocol::Reply;
use super::wire::{
    About, Body, Challenge, Handler, Hello, Msg, Peer, ProxyRequest, ProxyResponse, Taken, VERSION, Welcome,
};

/// A runner as people see it.
#[derive(Debug, Clone, Serialize, TS)]
pub struct RunnerInfo {
    pub id: RunnerId,
    pub user_id: UserId,
    pub name: String,
    pub is_default: bool,
    pub online: bool,
    /// Since when it is connected (unix seconds), while it is.
    pub online_since: Option<i64>,
    #[ts(type = "number | null")]
    pub last_seen_at: Option<i64>,
    /// What it says about its machine, while connected.
    pub host: Option<String>,
    pub os_user: Option<String>,
    pub version: Option<String>,
    #[ts(type = "number")]
    pub created_at: i64,
}

struct Entry {
    stored: StoredRunner,
    runner: Arc<ConnectedRunner>,
    /// A runner in this process instead of a connection (the tests').
    in_process: Option<Arc<dyn Runner>>,
    slot: Arc<Slot>,
    about: Option<About>,
    since: Option<i64>,
    /// Which connection is the current one, so an old one ending doesn't
    /// take a newer one down.
    generation: u64,
}

/// How many runner connections may be proving who they are at once.
const GREETING_AT_ONCE: usize = 16;

pub struct Hub {
    store: Store,
    entries: Mutex<HashMap<RunnerId, Entry>>,
    /// The daemon's API on loopback, where runners' proxied calls go.
    api_base: String,
    http: reqwest::Client,
    blob_dir: PathBuf,
    generations: std::sync::atomic::AtomicU64,
    /// Connections still proving who they are: each may send a large message
    /// before it has, so only a few at a time.
    greeting: tokio::sync::Semaphore,
    /// Told when a runner comes or goes (the event bus, for pages).
    changed: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Hub {
    pub async fn load(store: Store, api_base: String, data_dir: &Path) -> anyhow::Result<Arc<Self>> {
        let hub = Arc::new(Self {
            store: store.clone(),
            entries: Mutex::new(HashMap::new()),
            api_base,
            http: reqwest::Client::new(),
            blob_dir: data_dir.join("cache/runner-sync"),
            generations: std::sync::atomic::AtomicU64::new(1),
            greeting: tokio::sync::Semaphore::new(GREETING_AT_ONCE),
            changed: Mutex::new(None),
        });
        for stored in store.runners().list().await? {
            hub.add(stored);
        }
        Ok(hub)
    }

    /// Called when runners come, go or change.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.changed.lock().unwrap() = Some(Box::new(f));
    }

    fn changed(&self) {
        if let Some(f) = self.changed.lock().unwrap().as_ref() {
            f();
        }
    }

    /// Knows a newly paired runner.
    pub fn add(&self, stored: StoredRunner) {
        let slot = Arc::new(Slot::default());
        let runner = ConnectedRunner::new(stored.id, stored.name.clone(), slot.clone(), self.blob_dir.clone());
        self.entries.lock().unwrap().insert(
            stored.id,
            Entry {
                stored,
                runner,
                in_process: None,
                slot,
                about: None,
                since: None,
                generation: 0,
            },
        );
        self.changed();
    }

    /// Pairs `user` with a runner in this process: their agents run as this
    /// process's account, with no connection. For the tests.
    #[cfg(test)]
    pub async fn pair_in_process(&self, user: UserId, runner: Arc<dyn Runner>) -> anyhow::Result<RunnerId> {
        let key = format!("in-process-{}", uuid::Uuid::new_v4().simple());
        let stored = self
            .store
            .runners()
            .create(user, "This machine", &key, now_unix())
            .await?;
        let id = stored.id;
        self.add(stored);
        if let Some(entry) = self.entries.lock().unwrap().get_mut(&id) {
            entry.in_process = Some(runner);
        }
        Ok(id)
    }

    /// Forgets a revoked runner; its connection ends.
    pub fn remove(&self, id: RunnerId) {
        if let Some(entry) = self.entries.lock().unwrap().remove(&id)
            && let Some(peer) = entry.slot.get()
        {
            peer.shut();
        }
        self.changed();
    }

    /// Takes the store's word on a person's runners again (default, names).
    pub async fn refresh(&self, user: UserId) -> anyhow::Result<()> {
        let stored = self.store.runners().list_for(user).await?;
        let mut entries = self.entries.lock().unwrap();
        for s in stored {
            if let Some(entry) = entries.get_mut(&s.id) {
                entry.runner.rename(&s.name);
                entry.stored = s;
            }
        }
        drop(entries);
        self.changed();
        Ok(())
    }

    pub fn get(&self, id: RunnerId) -> Option<Arc<ConnectedRunner>> {
        self.entries.lock().unwrap().get(&id).map(|e| e.runner.clone())
    }

    fn info(entry: &Entry) -> RunnerInfo {
        let online = entry.slot.get().is_some() || entry.in_process.is_some();
        RunnerInfo {
            id: entry.stored.id,
            user_id: entry.stored.user_id,
            name: entry.stored.name.clone(),
            is_default: entry.stored.is_default,
            online,
            online_since: entry.since.filter(|_| online),
            last_seen_at: entry.stored.last_seen_at,
            host: entry.about.as_ref().map(|a| a.host.clone()),
            os_user: entry.about.as_ref().map(|a| a.user.clone()),
            version: entry.about.as_ref().map(|a| a.version.clone()),
            created_at: entry.stored.created_at,
        }
    }

    /// Every runner, or a person's.
    pub fn list(&self, user: Option<UserId>) -> Vec<RunnerInfo> {
        let mut out: Vec<RunnerInfo> = self
            .entries
            .lock()
            .unwrap()
            .values()
            .filter(|e| user.is_none_or(|u| e.stored.user_id == u))
            .map(Self::info)
            .collect();
        out.sort_by_key(|r| r.created_at);
        out
    }

    pub fn info_of(&self, id: RunnerId) -> Option<RunnerInfo> {
        self.entries.lock().unwrap().get(&id).map(Self::info)
    }

    fn parse(account: &str) -> Option<RunnerId> {
        account.parse().ok()
    }

    /// Answers a runner's WebSocket: the challenge, then its requests until
    /// it goes.
    pub async fn accept(self: Arc<Self>, mut socket: axum::extract::ws::WebSocket) {
        use axum::extract::ws::Message;
        use ed25519_dalek::Verifier;

        // Busy: closed without a verdict, so the runner tries again (a
        // refusal would stop it).
        let Ok(greeting) = self.greeting.try_acquire() else {
            let _ = socket.send(Message::Close(None)).await;
            return;
        };
        let mut nonce = [0u8; 32];
        if getrandom::fill(&mut nonce).is_err() {
            return;
        }
        let challenge = Challenge {
            version: VERSION,
            challenge: B64.encode(nonce),
        };
        let Ok(text) = serde_json::to_string(&challenge) else {
            return;
        };
        if socket.send(Message::Text(text.into())).await.is_err() {
            return;
        }
        let hello = match tokio::time::timeout(std::time::Duration::from_secs(20), socket.recv()).await {
            Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str::<Hello>(&text).ok(),
            _ => None,
        };
        let refuse = |reason: String| Welcome::Refused { reason };
        let verdict = match &hello {
            None => refuse("no greeting".into()),
            Some(hello) if hello.version != VERSION => refuse(format!(
                "this server speaks runner protocol {VERSION}, the runner {}: update the runner to the server's Stithy",
                hello.version
            )),
            Some(hello) => {
                let key = self
                    .entries
                    .lock()
                    .unwrap()
                    .get(&hello.runner)
                    .map(|e| e.stored.public_key.clone());
                let good = key.is_some_and(|key| {
                    let key: Option<[u8; 32]> = B64.decode(key).ok().and_then(|k| k.try_into().ok());
                    let sig: Option<[u8; 64]> = B64.decode(&hello.signature).ok().and_then(|s| s.try_into().ok());
                    match (key.and_then(|k| ed25519_dalek::VerifyingKey::from_bytes(&k).ok()), sig) {
                        (Some(key), Some(sig)) => {
                            key.verify(&nonce, &ed25519_dalek::Signature::from_bytes(&sig)).is_ok()
                        }
                        _ => false,
                    }
                });
                if good {
                    Welcome::Ok
                } else {
                    refuse(
                        "this runner isn't paired with this server (or was revoked): pair it again with a new code"
                            .into(),
                    )
                }
            }
        };
        let ok = matches!(verdict, Welcome::Ok);
        if let Ok(text) = serde_json::to_string(&verdict) {
            let _ = socket.send(Message::Text(text.into())).await;
        }
        drop(greeting);
        let (Some(hello), true) = (hello, ok) else {
            let _ = socket.send(Message::Close(None)).await;
            return;
        };
        self.serve(hello, socket).await;
    }

    async fn serve(self: Arc<Self>, hello: Hello, socket: axum::extract::ws::WebSocket) {
        use axum::extract::ws::Message;
        use futures::{SinkExt, StreamExt};

        let id = hello.runner;
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Msg>();
        let (in_tx, in_rx) = mpsc::unbounded_channel::<Msg>();
        let peer = Peer::new(out_tx, self.blob_dir.clone());
        let generation = self.generations.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let runner = {
            let mut entries = self.entries.lock().unwrap();
            let Some(entry) = entries.get_mut(&id) else { return };
            // A runner connects once: an older connection of it goes.
            if let Some(old) = entry.slot.get() {
                old.shut();
            }
            entry.slot.set(Some(peer.clone()));
            entry.about = Some(hello.about.clone());
            entry.since = Some(now_unix());
            entry.generation = generation;
            entry.runner.clone()
        };
        let _ = self.store.runners().seen(id, now_unix()).await;
        tracing::info!(runner = %id, host = %hello.about.host, user = %hello.about.user, "a runner connected");
        self.changed();
        let (mut sink, mut stream) = socket.split();
        let writer = tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                let Ok(text) = serde_json::to_string(&msg) else {
                    continue;
                };
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let reader = tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                match message {
                    Message::Text(text) => match serde_json::from_str::<Msg>(&text) {
                        Ok(msg) => {
                            if in_tx.send(msg).is_err() {
                                break;
                            }
                        }
                        Err(e) => tracing::warn!(error = %e, "an unreadable message from a runner"),
                    },
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        });
        // What waited for the machine starts now.
        {
            let runner = runner.clone();
            tokio::spawn(async move { runner.connected().await });
        }
        let side: Arc<dyn Handler> = Arc::new(DaemonSide { hub: self.clone(), id });
        let reading = reader.abort_handle();
        tokio::select! {
            () = peer.run(in_rx, side) => {}
            _ = reader => {}
        }
        peer.shut();
        // Both halves go, so the socket closes (a removed runner is told so).
        reading.abort();
        writer.abort();
        {
            let mut entries = self.entries.lock().unwrap();
            if let Some(entry) = entries.get_mut(&id)
                && entry.generation == generation
            {
                entry.slot.set(None);
            }
        }
        let _ = self.store.runners().seen(id, now_unix()).await;
        tracing::info!(runner = %id, "a runner went");
        self.changed();
    }

    /// Forwards an agent's hook or tool call to the daemon's own API: only
    /// for sessions that run on this runner.
    async fn proxy(&self, id: RunnerId, request: ProxyRequest) -> anyhow::Result<ProxyResponse> {
        let path = request.path.as_str();
        let mut parts = path.trim_start_matches('/').split('/');
        let (Some(kind), Some(session)) = (parts.next(), parts.next()) else {
            anyhow::bail!("not an agent's call");
        };
        anyhow::ensure!(
            matches!(kind, "hooks" | "agent") && !path.contains(".."),
            "not an agent's call"
        );
        let session: stithy_core::SessionId = session.parse().map_err(|_| anyhow::anyhow!("not a session"))?;
        let ours = self
            .store
            .sessions()
            .get(session)
            .await?
            .is_some_and(|s| s.run_as.as_deref() == Some(id.to_string().as_str()));
        anyhow::ensure!(ours, "that session doesn't run on this runner");
        let method: reqwest::Method = request.method.parse()?;
        let mut url = format!("{}{}", self.api_base.trim_end_matches('/'), path);
        if let Some(query) = &request.query {
            url.push('?');
            url.push_str(query);
        }
        let mut call = self.http.request(method, url).body(B64.decode(&request.body)?);
        if let Some(auth) = &request.authorization {
            call = call.header(reqwest::header::AUTHORIZATION, auth);
        }
        if let Some(token) = &request.token {
            call = call.header(crate::http::routes::hooks::HOOK_TOKEN_HEADER, token);
        }
        if let Some(kind) = &request.content_type {
            call = call.header(reqwest::header::CONTENT_TYPE, kind);
        }
        let answer = call.send().await?;
        let status = answer.status().as_u16();
        let content_type = answer
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = answer.bytes().await?;
        Ok(ProxyResponse {
            status,
            content_type,
            body: B64.encode(&body),
        })
    }

    /// Takes a worktree's files from a runner: only into a worktree one of
    /// its sessions works in.
    async fn take_up(
        &self,
        peer: &Peer,
        id: RunnerId,
        daemon_path: &Path,
        commit: &str,
        base: Option<&str>,
        bundle: Option<u64>,
    ) -> anyhow::Result<Taken> {
        let file = bundle.map(|b| peer.take_blob(b)).transpose()?;
        let result = async {
            let account = id.to_string();
            // One it was given (this connection), or one of its sessions works in.
            let mut allowed = self.get(id).is_some_and(|r| r.knows(daemon_path));
            for session in self.store.sessions().list_by_run_as(&account).await? {
                if allowed {
                    break;
                }
                if let Some(wt) = self.store.worktrees().get(session.worktree_id).await?
                    && wt.path == daemon_path
                {
                    allowed = true;
                    break;
                }
            }
            anyhow::ensure!(allowed, "no session of this runner works in {}", daemon_path.display());
            anyhow::ensure!(
                commit.len() >= 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
                "not a commit"
            );
            let key = super::connected::key_of(&daemon_path.to_string_lossy());
            let reference = sync_ref(&key);
            let repo = stithy_git::discover(daemon_path).await?;
            if let Some(file) = &file {
                stithy_git::sync::unbundle(repo.command_dir(), file, &reference).await?;
            }
            let applied = stithy_git::sync::apply(daemon_path, commit, base).await?;
            if !applied.conflicts.is_empty() {
                tracing::warn!(worktree = %daemon_path.display(), files = ?applied.conflicts, "both sides changed these files");
            }
            Ok(Taken {
                tree: applied.tree,
                conflicts: applied.conflicts,
            })
        }
        .await;
        if let Some(file) = file {
            let _ = std::fs::remove_file(file);
        }
        result
    }
}

/// The daemon's side of a runner's connection.
struct DaemonSide {
    hub: Arc<Hub>,
    id: RunnerId,
}

#[async_trait::async_trait]
impl Handler for DaemonSide {
    async fn call(&self, peer: &Arc<Peer>, _id: u64, body: Body) -> Reply {
        let result = match body {
            Body::Proxy { request } => self.hub.proxy(self.id, request).await.map(|r| serde_json::json!(r)),
            Body::Up {
                daemon_path,
                commit,
                base,
                bundle,
            } => {
                let runner = self.hub.get(self.id);
                let lock = runner.as_ref().map(|r| r.lock_of(&daemon_path));
                let _held = match &lock {
                    Some(lock) => Some(lock.lock().await),
                    None => None,
                };
                self.hub
                    .take_up(peer, self.id, &daemon_path, &commit, base.as_deref(), bundle)
                    .await
                    .map(|t| serde_json::json!(t))
            }
            _ => return Reply::Invalid("that is the runner's to answer".into()),
        };
        match result {
            Ok(value) => Reply::Ok(value),
            Err(e) => Reply::Invalid(format!("{e:#}")),
        }
    }
}

impl Accounts for Hub {
    fn runner(&self, account: &str) -> Arc<dyn Runner> {
        let Some(id) = Self::parse(account) else {
            return ConnectedRunner::absent(
                RunnerId::default(),
                "no runner".into(),
                self.blob_dir.clone(),
                "agents run on a runner, and there is none: connect a machine under Settings → Account → \
                 Runners"
                    .into(),
            );
        };
        let in_process = self.entries.lock().unwrap().get(&id).and_then(|e| e.in_process.clone());
        if let Some(runner) = in_process {
            return runner;
        }
        match self.get(id) {
            Some(runner) => runner,
            // Revoked: never online again.
            None => ConnectedRunner::absent(
                id,
                "a removed runner".into(),
                self.blob_dir.clone(),
                "it ran on a runner that was removed".into(),
            ),
        }
    }

    fn default_of(&self, user: &User) -> Option<String> {
        self.entries
            .lock()
            .unwrap()
            .values()
            .filter(|e| e.stored.user_id == user.id)
            .max_by_key(|e| (e.stored.is_default, std::cmp::Reverse(e.stored.created_at)))
            .map(|e| e.stored.id.to_string())
    }

    fn owner(&self, account: &str) -> Option<UserId> {
        let id = Self::parse(account)?;
        self.entries.lock().unwrap().get(&id).map(|e| e.stored.user_id)
    }

    fn describe(&self, account: &str) -> Option<(String, bool)> {
        let id = Self::parse(account)?;
        self.entries
            .lock()
            .unwrap()
            .get(&id)
            .map(|e| (e.stored.name.clone(), e.slot.get().is_some() || e.in_process.is_some()))
    }
}
