//! `stithyd runner connect <url>`: a person's runner. It runs as
//! its person, on any machine of theirs, connects to the server and takes
//! that person's agents: it starts them in tmux here, in checkouts of its
//! own, and answers the server's requests after checking each
//! (`protocol::Rules`). Its config (`runner.toml`) limits what the server may do.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use stithy_core::{AccountIo, Identity, Runner, RunnerError, RunnerId, RunnerResult, SessionId};
use tokio::sync::mpsc;

use super::checkout::{Checkouts, sync_ref};
use super::config::RunnerConfig;
use super::protocol::{Reply, Request, Rules, check_terminal};
use super::wire::{
    About, Body, Challenge, Handler, Hello, LineBuffer, Msg, Peer, ProxyRequest, ProxyResponse, StreamEvent, Taken,
    VERSION, Welcome, encode, send_line,
};
use crate::runner::local::{Confinement, LocalRunner, current_identity};

/// How often worktrees with sessions are looked at, to send changes up.
const LOOK_EVERY: Duration = Duration::from_secs(20);

/// The pairing, kept in the runner's data folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Paired {
    pub url: String,
    pub runner: RunnerId,
    /// The Ed25519 key's secret half, base64.
    pub key: String,
}

#[derive(Serialize)]
struct PairRequest<'a> {
    code: &'a str,
    name: &'a str,
    public_key: String,
}

#[derive(Deserialize)]
struct PairAnswer {
    runner: RunnerId,
}

/// The server's address without a trailing slash.
fn base_url(url: &str) -> anyhow::Result<String> {
    let url = url.trim().trim_end_matches('/');
    anyhow::ensure!(
        url.starts_with("https://") || url.starts_with("http://"),
        "{url} is not an http:// or https:// address"
    );
    Ok(url.to_owned())
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Pairs with the server with a code from Settings → Account → Runners.
async fn pair(url: &str, code: &str, name: &str) -> anyhow::Result<Paired> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    let answer = reqwest::Client::new()
        .post(format!("{url}/api/runners/pair"))
        .json(&PairRequest {
            code: code.trim(),
            name,
            public_key: B64.encode(key.verifying_key().as_bytes()),
        })
        .send()
        .await
        .with_context(|| format!("reaching {url}"))?;
    if !answer.status().is_success() {
        let status = answer.status();
        let text = answer.text().await.unwrap_or_default();
        let why = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
            .unwrap_or(text);
        anyhow::bail!("pairing was refused ({status}): {why}");
    }
    let answer: PairAnswer = answer.json().await.context("the server's answer")?;
    Ok(Paired {
        url: url.to_owned(),
        runner: answer.runner,
        key: B64.encode(seed),
    })
}

/// What the runner works with.
pub struct Serving {
    identity: Identity,
    rules: Rules,
    runner: LocalRunner,
    checkouts: Checkouts,
    config: RunnerConfig,
    data: PathBuf,
    /// The loopback address agents' hooks and tools reach: `http://127.0.0.1:<port>/api`.
    api_base: Mutex<String>,
}

fn json(value: impl Serialize) -> RunnerResult<serde_json::Value> {
    serde_json::to_value(value).map_err(|e| RunnerError::Failed(e.into()))
}

fn reply(result: RunnerResult<serde_json::Value>) -> Reply {
    match result {
        Ok(value) => Reply::Ok(value),
        Err(e) => Reply::from_error(e),
    }
}

impl Serving {
    pub fn new(identity: Identity, config: RunnerConfig, exe: String) -> anyhow::Result<Self> {
        anyhow::ensure!(identity.uid != 0, "the Stithy runner never runs as root");
        let data = config.data_dir(&identity.home);
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&data)
                .with_context(|| format!("making {}", data.display()))?;
        }
        // The runner's own tmux server.
        let host = crate::terminal::host(&data.join("state"));
        let extra_path: Vec<PathBuf> = vec![
            identity.home.join(".local/bin"),
            identity.home.join("bin"),
            identity.home.join(".nix-profile/bin"),
            PathBuf::from(format!("/etc/profiles/per-user/{}/bin", identity.user)),
        ];
        let runner = LocalRunner::new(host, exe, data.join("state"))
            .with_shell(config.shell.clone())
            .with_program_env(config.env.clone())
            .confined(Confinement {
                extra_path,
                programs: config.harness_programs.clone(),
                files: config.harness_files.clone(),
            });
        let checkouts = Checkouts::new(data.clone(), config.folders.clone(), config.repos.clone());
        Ok(Self {
            rules: Rules {
                project_roots: checkouts.roots(),
                commands: config.commands,
            },
            identity,
            runner,
            checkouts,
            config,
            data,
            api_base: Mutex::new(String::new()),
        })
    }

    pub fn checkouts(&self) -> &Checkouts {
        &self.checkouts
    }

    async fn dispatch(&self, request: Request) -> RunnerResult<serde_json::Value> {
        let runner = &self.runner;
        let host = runner.host();
        match request {
            Request::Identity => json(&self.identity),
            Request::SandboxStatus => json(runner.sandbox_status().await),
            Request::Version => json(host.version().await?),
            Request::Labels => {
                let labels: Vec<_> = host
                    .labels()
                    .await?
                    .into_iter()
                    .filter(|(name, _)| check_terminal(name).is_ok())
                    .collect();
                json(labels)
            }
            Request::Exists { terminal } => json(host.exists(&terminal).await?),
            Request::Kill { terminal } => json(host.kill(&terminal).await?),
            Request::SendText { terminal, text, submit } => json(host.send_text(&terminal, &text, submit).await?),
            Request::SendKey { terminal, key } => json(host.send_key(&terminal, key).await?),
            Request::Capture {
                terminal,
                history: false,
            } => json(host.capture(&terminal).await?),
            Request::Capture {
                terminal,
                history: true,
            } => json(host.capture_history(&terminal).await?),
            Request::AttachArgv { terminal } => json(host.attach_argv(&terminal).await?),
            Request::ScrollsByLine { terminal } => json(host.scrolls_by_line(&terminal).await),
            Request::Launch { mut launch } => {
                if self.config.sandbox && !launch.sandbox.enabled {
                    return Err(RunnerError::Invalid(
                        "this runner starts agents only in the sandbox (sandbox = true in its runner.toml): turn \
                         the sandbox on in the project's settings"
                            .into(),
                    ));
                }
                // The agent's hooks and tools reach the server through this runner;
                // what can't get through waits in its spool.
                launch.api_base = self.api_base.lock().unwrap().clone();
                let spool = self.data.join("hook-spool");
                launch
                    .env
                    .push((crate::hook::SPOOL_ENV.into(), spool.to_string_lossy().into_owned()));
                launch.harness_paths.write.push(spool.clone());
                launch.harness_paths.make.push(spool);
                self.checkouts.note_session(launch.session_id, &launch.cwd);
                host.prepare()?;
                json(runner.launch(&launch).await?)
            }
            Request::OpenShell { shell } => {
                host.prepare()?;
                json(runner.open_shell(&shell).await?)
            }
            Request::Setup => json(runner.setup().await?),
            Request::Env => json(runner.env().await),
            Request::FindProgram { name } => json(runner.find_program(&name).await),
            Request::RunProgram { run } => json(runner.run_program(&run).await?),
            Request::ReadFile { path, max_bytes } => json(runner.read_file(&path, max_bytes).await?),
            Request::ListDir { path } => json(runner.list_dir(&path).await?),
            Request::PutAttachment {
                session,
                name,
                offset,
                data,
            } => {
                let data = B64
                    .decode(data)
                    .map_err(|_| RunnerError::Invalid("the attachment part is not base64".into()))?;
                json(runner.put_attachment(session, &name, offset, &data).await?)
            }
            Request::RemoveAttachments { session } => json(runner.remove_attachments(session).await?),
            Request::Git { git } => json(runner.git(&git).await?),
            // Cancelling the call drops this: the command stops with it.
            Request::RunJob { job } => json(runner.run_job(&job).await?),
            Request::RunCommand { cwd, command } => json(runner.run_command(&cwd, &command).await?),
            Request::Attach { .. } | Request::Converse { .. } => Err(RunnerError::Invalid("it is a stream".into())),
        }
    }

    /// Attaches to a terminal: its output goes out as the stream `stream`,
    /// what comes in for the stream is typed into it.
    async fn attach(&self, peer: &Arc<Peer>, stream: u64, terminal: String, cols: u16, rows: u16) -> RunnerResult<()> {
        let host = self.runner.host().clone();
        let mut attachment = tokio::task::spawn_blocking(move || host.attach(&terminal, cols, rows))
            .await
            .map_err(|e| RunnerError::Failed(e.into()))??;
        let mut reader = attachment.take_reader()?;
        let mut writer = attachment.take_writer()?;
        let mut input = peer.open_stream(stream);
        let out = peer.clone();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = [0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if out
                            .send(Msg::Output {
                                stream,
                                data: encode(&buf[..n]),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            // The terminal let go (it ended, or another client took it over).
            let _ = out.send(Msg::Ended { stream });
        });
        tokio::spawn(async move {
            use std::io::Write;
            while let Some(event) = input.recv().await {
                match event {
                    StreamEvent::Data(data) => {
                        if writer.write_all(&data).and_then(|()| writer.flush()).is_err() {
                            break;
                        }
                    }
                    StreamEvent::Resize { cols, rows } => {
                        let _ = attachment.resize(cols.clamp(10, 500), rows.clamp(5, 300));
                    }
                    StreamEvent::End => break,
                }
            }
            attachment.close();
        });
        Ok(())
    }

    /// Relays a conversation with its holder: lines from the holder go out
    /// as the stream `stream`, what comes in for it goes to the holder.
    async fn converse(&self, peer: &Arc<Peer>, stream: u64, session: SessionId) -> RunnerResult<()> {
        let mut pipe = self.runner.converse(session).await?;
        let mut input = peer.open_stream(stream);
        let out = peer.clone();
        tokio::spawn(async move {
            while let Some(line) = pipe.incoming.recv().await {
                if send_line(&out, stream, line, |stream, data| Msg::Output { stream, data }).is_err() {
                    break;
                }
            }
            let _ = out.send(Msg::Ended { stream });
        });
        tokio::spawn(async move {
            let mut lines = LineBuffer::default();
            while let Some(StreamEvent::Data(data)) = input.recv().await {
                for line in lines.push(&data) {
                    if pipe.outgoing.send(line).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(())
    }

    /// Sends a worktree's files up when they changed since the two sides
    /// last agreed.
    pub async fn send_up(&self, peer: &Peer, key: &str) -> RunnerResult<()> {
        let lock = self.checkouts.lock(key);
        let _held = lock.lock().await;
        let Some(kept) = self.checkouts.kept(key).filter(|k| k.path.exists()) else {
            return Ok(());
        };
        let tree = stithy_git::snapshot::tree_now(&kept.path)
            .await
            .map_err(|e| RunnerError::Failed(e.into()))?;
        let head = stithy_git::resolve(&kept.path, "HEAD").await.ok().flatten();
        let last_head = match &kept.last {
            Some(last) => stithy_git::resolve(&kept.path, &format!("{last}^1"))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        if kept.base.as_deref() == Some(tree.as_str()) && head == last_head {
            return Ok(());
        }
        let reference = sync_ref(key);
        let snap = stithy_git::sync::state(&kept.path, &reference)
            .await
            .map_err(|e| RunnerError::Failed(e.into()))?;
        let file = self.data.join(format!("up-{key}.bundle"));
        let have: Vec<String> = kept.last.iter().cloned().collect();
        let made = stithy_git::sync::bundle(&kept.repo, &reference, &have, &file)
            .await
            .map_err(|e| RunnerError::Failed(e.into()))?;
        let blob = if made { Some(peer.send_blob(&file).await) } else { None };
        let _ = std::fs::remove_file(&file);
        let blob = blob.transpose()?;
        let taken: Taken = peer
            .call_as(Body::Up {
                daemon_path: kept.daemon_path.clone(),
                commit: snap.commit.clone(),
                base: kept.base.clone(),
                bundle: blob,
            })
            .await?;
        if !taken.conflicts.is_empty() {
            tracing::warn!(worktree = %kept.path.display(), files = ?taken.conflicts, "both sides changed these files");
        }
        self.checkouts.agreed(key, &snap.tree, &snap.commit);
        Ok(())
    }
}

/// The runner's side of the connection.
struct Side(Arc<Serving>);

#[async_trait::async_trait]
impl Handler for Side {
    async fn call(&self, peer: &Arc<Peer>, id: u64, body: Body) -> Reply {
        let serving = &self.0;
        match body {
            Body::Run {
                request: Request::Attach { terminal, cols, rows },
            } => {
                let request = Request::Attach {
                    terminal: terminal.clone(),
                    cols,
                    rows,
                };
                if let Err(e) = serving.rules.check(&request) {
                    return Reply::Invalid(e);
                }
                reply(
                    serving
                        .attach(peer, id, terminal, cols, rows)
                        .await
                        .map(|()| serde_json::Value::Null),
                )
            }
            Body::Run {
                request: Request::Converse { session },
            } => reply(
                serving
                    .converse(peer, id, session)
                    .await
                    .map(|()| serde_json::Value::Null),
            ),
            Body::Run {
                request: Request::Kill { terminal },
            } => {
                // What the agent did since its last hook comes up before it stops.
                if let Some(session) = terminal
                    .strip_prefix("stithy-")
                    .and_then(|id| uuid::Uuid::parse_str(id).ok())
                    && let Some(key) = serving.checkouts.session_worktree(&session.to_string())
                    && let Err(e) = serving.send_up(peer, &key).await
                {
                    tracing::warn!(error = %e, "sending the agent's files up failed");
                }
                let request = Request::Kill { terminal };
                match serving.rules.check(&request) {
                    Ok(()) => reply(serving.dispatch(request).await),
                    Err(e) => Reply::Invalid(e),
                }
            }
            Body::Run { request } => match serving.rules.check(&request) {
                Ok(()) => reply(serving.dispatch(request).await),
                Err(e) => Reply::Invalid(e),
            },
            Body::Prepare { checkout } => reply(serving.checkouts.prepare(&checkout).await.and_then(json)),
            Body::Down {
                checkout,
                commit,
                bundle,
            } => {
                let lock = serving.checkouts.lock(&checkout.key);
                let _held = lock.lock().await;
                let file = match bundle.map(|b| peer.take_blob(b)).transpose() {
                    Ok(file) => file,
                    Err(e) => return Reply::from_error(e),
                };
                let placed = serving.checkouts.down(&checkout, &commit, file.as_deref()).await;
                if let Some(file) = file {
                    let _ = std::fs::remove_file(file);
                }
                reply(placed.and_then(json))
            }
            Body::Collect { daemon_path } => {
                let key = serving.checkouts.busy_key_for(&daemon_path);
                match key {
                    Some(key) => reply(serving.send_up(peer, &key).await.map(|()| serde_json::Value::Null)),
                    None => Reply::Ok(serde_json::Value::Null),
                }
            }
            Body::Proxy { .. } | Body::Up { .. } => Reply::Invalid("that is the server's to answer".into()),
        }
    }
}

/// The connection of the moment, for the proxy.
pub(crate) type Current = Arc<Mutex<Option<Arc<Peer>>>>;

/// Forwards agents' hooks and tool calls to the server, sending their
/// worktree's files up first, so the server sees what the agent did.
async fn proxy(
    axum::extract::State((serving, current)): axum::extract::State<(Arc<Serving>, Current)>,
    method: axum::http::Method,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    let path = uri.path().strip_prefix("/api").unwrap_or("");
    if !(path.starts_with("/hooks/") || path.starts_with("/agent/")) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(peer) = current.lock().unwrap().clone() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "the runner isn't connected to Stithy").into_response();
    };
    if let Some(session) = path.split('/').nth(2)
        && let Some(key) = serving.checkouts.session_worktree(session)
        && let Err(e) = serving.send_up(&peer, &key).await
    {
        tracing::warn!(error = %e, "sending the agent's files up failed");
    }
    let header = |name: axum::http::HeaderName| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let answer: RunnerResult<ProxyResponse> = peer
        .call_as(Body::Proxy {
            request: ProxyRequest {
                method: method.to_string(),
                path: path.to_owned(),
                query: uri.query().map(str::to_owned),
                authorization: header(axum::http::header::AUTHORIZATION),
                token: header(axum::http::HeaderName::from_static(
                    crate::http::routes::hooks::HOOK_TOKEN_HEADER,
                )),
                content_type: header(axum::http::header::CONTENT_TYPE),
                body: B64.encode(&body),
            },
        })
        .await;
    match answer {
        Ok(answer) => {
            let body = B64.decode(answer.body).unwrap_or_default();
            let mut response = (
                StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY),
                body,
            )
                .into_response();
            if let Some(kind) = answer.content_type.and_then(|c| c.parse().ok()) {
                response.headers_mut().insert(axum::http::header::CONTENT_TYPE, kind);
            }
            response
        }
        Err(e) => (StatusCode::BAD_GATEWAY, format!("{e}")).into_response(),
    }
}

/// The address the WebSocket is at.
fn socket_url(base: &str) -> String {
    let rest = base.strip_prefix("https://").map_or_else(
        || format!("ws://{}", base.strip_prefix("http://").unwrap_or(base)),
        |r| format!("wss://{r}"),
    );
    format!("{rest}/api/runners/connect")
}

/// One connection, from the handshake until it ends. Ok(false): refused
/// for good (revoked, an old version).
pub(crate) async fn session(
    serving: &Arc<Serving>,
    paired: &Paired,
    key: &ed25519_dalek::SigningKey,
    about: &About,
    current: &Current,
) -> anyhow::Result<bool> {
    use ed25519_dalek::Signer;
    use tokio_tungstenite::tungstenite::Message;

    let (mut ws, _) = tokio_tungstenite::connect_async(socket_url(&paired.url))
        .await
        .with_context(|| format!("connecting to {}", paired.url))?;
    let text = |m: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>| -> anyhow::Result<String> {
        match m {
            Some(Ok(Message::Text(t))) => Ok(t.to_string()),
            Some(Ok(other)) => anyhow::bail!("unexpected message {other:?}"),
            Some(Err(e)) => Err(e.into()),
            None => anyhow::bail!("the server closed the connection"),
        }
    };
    let challenge: Challenge = serde_json::from_str(&text(ws.next().await)?)?;
    if challenge.version != VERSION {
        tracing::error!(
            server = challenge.version,
            runner = VERSION,
            "the server speaks another runner protocol: update the runner (or the server) so both are the same version"
        );
        return Ok(false);
    }
    let nonce = B64.decode(&challenge.challenge)?;
    let hello = Hello {
        version: VERSION,
        runner: paired.runner,
        signature: B64.encode(key.sign(&nonce).to_bytes()),
        about: about.clone(),
    };
    ws.send(Message::Text(serde_json::to_string(&hello)?.into())).await?;
    match serde_json::from_str::<Welcome>(&text(ws.next().await)?)? {
        Welcome::Ok => {}
        Welcome::Refused { reason } => {
            tracing::error!("the server refused this runner: {reason}");
            return Ok(false);
        }
    }
    tracing::info!(server = %paired.url, "connected");
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Msg>();
    let (in_tx, in_rx) = mpsc::unbounded_channel::<Msg>();
    let peer = Peer::new(out_tx, serving.data.join("incoming"));
    *current.lock().unwrap() = Some(peer.clone());
    // What agents said while it couldn't pass it on.
    {
        let (serving, peer) = (serving.clone(), peer.clone());
        tokio::spawn(async move { send_spooled(&serving, &peer).await });
    }
    let (mut sink, mut stream) = ws.split();
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(30));
        loop {
            tokio::select! {
                msg = out_rx.recv() => {
                    let Some(msg) = msg else { break };
                    let Ok(text) = serde_json::to_string(&msg) else { continue };
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                _ = ping.tick() => {
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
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
                    Err(e) => tracing::warn!(error = %e, "an unreadable message from the server"),
                },
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    let looker = {
        let (serving, peer) = (serving.clone(), peer.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOK_EVERY).await;
                for key in serving.checkouts.busy() {
                    if let Err(e) = serving.send_up(&peer, &key).await {
                        tracing::debug!(error = %e, "sending files up failed");
                    }
                }
            }
        })
    };
    let side: Arc<dyn Handler> = Arc::new(Side(serving.clone()));
    let run = peer.run(in_rx, side);
    tokio::select! {
        () = run => {}
        _ = reader => {}
    }
    peer.shut();
    looker.abort();
    writer.abort();
    *current.lock().unwrap() = None;
    tracing::warn!("disconnected");
    Ok(true)
}

/// Sends the hooks agents kept while the runner was away or offline, in
/// their order, and forgets them.
async fn send_spooled(serving: &Arc<Serving>, peer: &Arc<Peer>) {
    let dir = serving.data.join("hook-spool");
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(session) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".jsonl"))
            .map(str::to_owned)
        else {
            continue;
        };
        // Hooks that come meanwhile start a new file.
        let sending = path.with_extension("sending");
        if std::fs::rename(&path, &sending).is_err() {
            continue;
        }
        let text = std::fs::read_to_string(&sending).unwrap_or_default();
        let mut sent = 0;
        for line in text.lines() {
            let Ok(kept) = serde_json::from_str::<crate::hook::Spooled>(line) else {
                continue;
            };
            let answer = peer
                .call_as::<ProxyResponse>(Body::Proxy {
                    request: ProxyRequest {
                        method: "POST".into(),
                        path: format!("/hooks/{session}"),
                        query: None,
                        authorization: None,
                        token: Some(kept.token),
                        content_type: Some("application/json".into()),
                        body: B64.encode(kept.body.as_bytes()),
                    },
                })
                .await;
            if let Err(e) = answer {
                tracing::warn!(%session, error = %e, "sending a kept hook failed");
            }
            sent += 1;
        }
        tracing::info!(%session, hooks = sent, "sent the hooks kept while away");
        let _ = std::fs::remove_file(&sending);
    }
}

/// The exit status when the server refused the runner for good.
pub const REFUSED_EXIT: i32 = 3;

/// Pairs (with `code`, or the code in `code_file` while it isn't paired
/// yet) or uses the saved pairing, then keeps connected.
pub async fn connect(
    url: Option<&str>,
    code: Option<&str>,
    code_file: Option<&Path>,
    name: Option<&str>,
    config: Option<&Path>,
) -> anyhow::Result<()> {
    let identity = current_identity().map_err(|e| anyhow::anyhow!("{e}"))?;
    let config_path = config.map_or_else(|| RunnerConfig::default_path(&identity.home), Path::to_path_buf);
    let config = RunnerConfig::load(&config_path, &identity.home)?;
    let data = config.data_dir(&identity.home);
    let saved = data.join("runner.json");
    // A service's code: once paired, the file may be gone or used up.
    let from_file = match (code, code_file) {
        (None, Some(file)) if !saved.exists() => Some(
            std::fs::read_to_string(file)
                .with_context(|| format!("reading the pairing code from {}", file.display()))?
                .trim()
                .to_owned(),
        ),
        _ => None,
    };
    let code = code.or(from_file.as_deref());
    let url = match (url, code) {
        (Some(url), _) => base_url(url)?,
        (None, None) => match std::fs::read(&saved) {
            Ok(bytes) => {
                serde_json::from_slice::<Paired>(&bytes)
                    .context("the saved pairing")?
                    .url
            }
            Err(_) => anyhow::bail!(
                "this runner isn't paired yet: pass the server's address and --code (from Settings → Account → Runners)"
            ),
        },
        (None, Some(_)) => anyhow::bail!("pass the server's address to pair with"),
    };
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|h| h.trim().to_owned())
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this machine".into());
    let exe = std::env::current_exe()
        .context("locating stithyd")?
        .to_string_lossy()
        .into_owned();
    let serving = Arc::new(Serving::new(identity.clone(), config, exe)?);
    let paired = match code {
        Some(code) => {
            let name = name.map_or_else(|| host.clone(), str::to_owned);
            let paired = pair(&url, code, &name).await?;
            write_private(&saved, &serde_json::to_vec_pretty(&paired)?)?;
            println!("Paired with {url} as “{name}”.");
            paired
        }
        None => {
            let paired: Paired = serde_json::from_slice(&std::fs::read(&saved).with_context(|| {
                format!(
                    "this runner isn't paired yet: run it once with --code (from Settings → Account → Runners on {url})"
                )
            })?)
            .context("the saved pairing")?;
            anyhow::ensure!(
                paired.url == url,
                "this runner is paired with {}; pass --code to pair it with {url} instead",
                paired.url
            );
            paired
        }
    };
    let seed: [u8; 32] = B64
        .decode(&paired.key)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("the saved key is damaged: pair again"))?;
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    let about = About {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        host,
        user: identity.user.clone(),
    };
    let current: Current = Arc::new(Mutex::new(None));
    // Agents reach the server through here.
    // The same port as before: agents started then still reach it.
    let port_file = data.join("proxy-port");
    let before: Option<u16> = std::fs::read_to_string(&port_file)
        .ok()
        .and_then(|p| p.trim().parse().ok());
    let listener = match before {
        Some(port) => match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => listener,
            Err(e) => {
                tracing::warn!(port, error = %e, "the agents' port is taken: agents started before can't reach Stithy");
                tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?
            }
        },
        None => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?,
    };
    std::fs::create_dir_all(&data)?;
    std::fs::write(&port_file, listener.local_addr()?.port().to_string())?;
    *serving.api_base.lock().unwrap() = format!("http://127.0.0.1:{}/api", listener.local_addr()?.port());
    let app = axum::Router::new()
        .fallback(proxy)
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state((serving.clone(), current.clone()));
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!(error = %e, "the agents' proxy stopped");
        }
    });
    let mut wait = Duration::from_secs(1);
    loop {
        match session(&serving, &paired, &key, &about, &current).await {
            Ok(false) => {
                // Revoked, or the pairing is gone: retrying won't help (a user
                // service doesn't restart on this exit status).
                eprintln!("The server refused this runner: it was removed. Pair it again with --code.");
                std::process::exit(REFUSED_EXIT);
            }
            Ok(true) => wait = Duration::from_secs(1),
            Err(e) => tracing::warn!(error = format!("{e:#}"), "connecting failed"),
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(60));
    }
}
