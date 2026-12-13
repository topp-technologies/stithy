//! The connection between the daemon and a person's runner: JSON
//! messages over one WebSocket, multiplexed. Either side calls the other;
//! the replies, attached terminals and git bundles (in parts) share it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use stithy_core::{RunnerError, RunnerResult};
use tokio::sync::{mpsc, oneshot};

use super::protocol::{Reply, Request};

/// The protocol's version: the daemon and the runner refuse one they don't speak.
pub const VERSION: u32 = 2;

/// How large a part of a file is, before base64.
const BLOB_PART: usize = 512 * 1024;

/// The first message: the daemon asks the runner to sign `challenge`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Challenge {
    pub version: u32,
    /// base64 of 32 random bytes.
    pub challenge: String,
}

/// The runner's answer: who it is, signed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub version: u32,
    pub runner: stithy_core::RunnerId,
    /// The challenge signed with the runner's key, base64.
    pub signature: String,
    pub about: About,
}

/// What a runner says about its machine.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct About {
    /// The stithyd it runs.
    pub version: String,
    pub host: String,
    pub user: String,
}

/// The daemon's verdict on a [`Hello`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Welcome {
    Ok,
    Refused { reason: String },
}

/// Where a worktree of the daemon's is, for the runner to keep its own.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Checkout {
    /// The worktree, as the two sides call it.
    pub key: String,
    /// The project's repository, as the two sides call it.
    pub repo: String,
    /// The repository's remote, to find a checkout of the person's by.
    pub remote: Option<String>,
    /// A name for the folder: the daemon's worktree's.
    pub name: String,
    /// The branch the daemon's worktree is on.
    pub branch: Option<String>,
    /// The daemon's worktree, for the runner to name when it sends files up.
    pub daemon_path: PathBuf,
}

/// What the runner has of a worktree.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Prepared {
    /// It has a worktree for it already.
    pub exists: bool,
    /// Commits it has, to leave out of a bundle.
    pub have: Vec<String>,
    /// The tree the two sides last agreed on.
    pub base: Option<String>,
}

/// Where the runner keeps a worktree.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Placed {
    pub worktree: PathBuf,
    /// The repository it belongs to: its folder and its git directory.
    pub root: PathBuf,
    pub git_dir: PathBuf,
    /// Files both sides changed differently, with conflict markers.
    pub conflicts: Vec<String>,
}

/// An agent's hook or tool call, as it reached the runner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyRequest {
    pub method: String,
    /// Below `/api`, e.g. `/hooks/<session>`.
    pub path: String,
    pub query: Option<String>,
    pub authorization: Option<String>,
    /// The session's token (`x-stithy-hook-token`), as hooks and agent
    /// tools send it.
    #[serde(default)]
    pub token: Option<String>,
    pub content_type: Option<String>,
    /// base64
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyResponse {
    pub status: u16,
    pub content_type: Option<String>,
    /// base64
    pub body: String,
}

/// What a worktree's files sent up did on the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Taken {
    pub tree: String,
    pub conflicts: Vec<String>,
}

/// A call, from either side.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Body {
    /// daemon → runner: one of the runner requests (`protocol.rs`).
    Run { request: Request },
    /// daemon → runner: what it has of a worktree ([`Prepared`]).
    Prepare { checkout: Checkout },
    /// daemon → runner: the daemon's files of a worktree, a snapshot commit
    /// in the bundle (none when the runner has it) ([`Placed`]).
    Down {
        checkout: Checkout,
        commit: String,
        bundle: Option<u64>,
    },
    /// daemon → runner: send a worktree's files up now, if they changed.
    Collect { daemon_path: PathBuf },
    /// runner → daemon: an agent's hook or tool call ([`ProxyResponse`]).
    Proxy { request: ProxyRequest },
    /// runner → daemon: a worktree's files ([`Taken`]).
    Up {
        daemon_path: PathBuf,
        commit: String,
        base: Option<String>,
        bundle: Option<u64>,
    },
}

/// One message on the connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    Call {
        id: u64,
        body: Box<Body>,
    },
    Reply {
        id: u64,
        reply: Reply,
    },
    /// The caller let go of a call: what it runs stops.
    Cancel {
        id: u64,
    },
    /// A part of a file that a following call names, base64.
    Blob {
        blob: u64,
        data: String,
    },
    /// An attached terminal's output (the attach call's id), base64.
    Output {
        stream: u64,
        data: String,
    },
    /// The terminal let go.
    Ended {
        stream: u64,
    },
    /// Typed into an attached terminal, base64.
    Input {
        stream: u64,
        data: String,
    },
    Resize {
        stream: u64,
        cols: u16,
        rows: u16,
    },
    /// The daemon let go of an attached terminal.
    Detach {
        stream: u64,
    },
}

/// What arrives for a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    End,
}

/// Answers the other side's calls.
#[async_trait::async_trait]
pub trait Handler: Send + Sync + 'static {
    /// `id` is the call's: an attach uses it as its stream.
    async fn call(&self, peer: &Arc<Peer>, id: u64, body: Body) -> Reply;
}

/// One side of a connection.
pub struct Peer {
    out: mpsc::UnboundedSender<Msg>,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    running: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
    streams: Mutex<HashMap<u64, mpsc::UnboundedSender<StreamEvent>>>,
    blobs: Mutex<HashMap<u64, (PathBuf, std::fs::File)>>,
    blob_dir: PathBuf,
    closed: AtomicBool,
    /// Ends [`Peer::run`] when the connection is shut from this side.
    closing: tokio::sync::Notify,
}

/// Sends a cancel for a call its caller let go of before it was answered.
struct Pending<'a> {
    peer: &'a Peer,
    id: u64,
    answered: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.peer.pending.lock().unwrap().remove(&self.id);
        if !self.answered {
            let _ = self.peer.out.send(Msg::Cancel { id: self.id });
        }
    }
}

pub fn offline() -> RunnerError {
    RunnerError::Failed(anyhow::anyhow!("the runner's machine is offline"))
}

impl Peer {
    /// A peer whose messages go to `out`; files from the other side go into `blob_dir`.
    pub fn new(out: mpsc::UnboundedSender<Msg>, blob_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            out,
            next: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            running: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            blobs: Mutex::new(HashMap::new()),
            blob_dir,
            closed: AtomicBool::new(false),
            closing: tokio::sync::Notify::new(),
        })
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed) || self.out.is_closed()
    }

    pub fn send(&self, msg: Msg) -> RunnerResult<()> {
        if self.is_closed() {
            return Err(offline());
        }
        self.out.send(msg).map_err(|_| offline())
    }

    fn id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Calls the other side and waits for its answer. Dropping the future
    /// cancels the call there.
    pub async fn call(&self, body: Body) -> RunnerResult<serde_json::Value> {
        self.call_with(body, |_| ()).await
    }

    /// As [`Self::call`], telling `started` the call's id first (an attach's stream).
    pub async fn call_with(&self, body: Body, started: impl FnOnce(u64)) -> RunnerResult<serde_json::Value> {
        let id = self.id();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let mut guard = Pending {
            peer: self,
            id,
            answered: false,
        };
        started(id);
        if let Err(e) = self.send(Msg::Call {
            id,
            body: Box::new(body),
        }) {
            guard.answered = true;
            return Err(e);
        }
        let reply = rx.await;
        guard.answered = true;
        reply.map_err(|_| offline())?.into_result()
    }

    pub async fn call_as<T: serde::de::DeserializeOwned>(&self, body: Body) -> RunnerResult<T> {
        let value = self.call(body).await?;
        serde_json::from_value(value).map_err(|e| RunnerError::Failed(anyhow::Error::new(e).context("the answer")))
    }

    /// Sends a file in parts; a call naming the returned id follows.
    pub async fn send_blob(&self, path: &Path) -> RunnerResult<u64> {
        use tokio::io::AsyncReadExt;
        let blob = self.id();
        let mut file = tokio::fs::File::open(path)
            .await
            .map_err(|e| RunnerError::Failed(anyhow::Error::new(e).context("reading the bundle")))?;
        let mut buf = vec![0u8; BLOB_PART];
        loop {
            let n = file.read(&mut buf).await.map_err(|e| RunnerError::Failed(e.into()))?;
            if n == 0 {
                break;
            }
            self.send(Msg::Blob {
                blob,
                data: B64.encode(&buf[..n]),
            })?;
        }
        Ok(blob)
    }

    /// The file the other side sent as `blob`; the caller removes it.
    pub fn take_blob(&self, blob: u64) -> RunnerResult<PathBuf> {
        match self.blobs.lock().unwrap().remove(&blob) {
            Some((path, _)) => Ok(path),
            None => Err(RunnerError::Invalid("the bundle didn't arrive".into())),
        }
    }

    /// Where a stream's events go, until it ends.
    pub fn open_stream(&self, stream: u64) -> mpsc::UnboundedReceiver<StreamEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.streams.lock().unwrap().insert(stream, tx);
        rx
    }

    pub fn close_stream(&self, stream: u64) {
        if let Some(tx) = self.streams.lock().unwrap().remove(&stream) {
            let _ = tx.send(StreamEvent::End);
        }
    }

    fn stream_event(&self, stream: u64, event: StreamEvent) {
        let end = event == StreamEvent::End;
        let mut streams = self.streams.lock().unwrap();
        if let Some(tx) = streams.get(&stream)
            && (tx.send(event).is_err() || end)
        {
            streams.remove(&stream);
        }
    }

    fn blob_part(&self, blob: u64, data: &str) -> anyhow::Result<()> {
        use std::io::Write;
        let bytes = B64.decode(data)?;
        let mut blobs = self.blobs.lock().unwrap();
        let (_, file) = match blobs.entry(blob) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                std::fs::create_dir_all(&self.blob_dir)?;
                let path = self
                    .blob_dir
                    .join(format!("in-{}-{blob}.bundle", uuid::Uuid::new_v4().simple()));
                let file = std::fs::File::create(&path)?;
                e.insert((path, file))
            }
        };
        file.write_all(&bytes)?;
        Ok(())
    }

    /// Handles what arrives until the connection ends; then every call still
    /// waiting fails, and what runs for the other side stops.
    pub async fn run(self: &Arc<Self>, mut incoming: mpsc::UnboundedReceiver<Msg>, handler: Arc<dyn Handler>) {
        loop {
            let msg = tokio::select! {
                msg = incoming.recv() => msg,
                () = self.closing.notified() => None,
            };
            let Some(msg) = msg else { break };
            match msg {
                Msg::Call { id, body } => {
                    let peer = self.clone();
                    let handler = handler.clone();
                    // Held while spawning: the task removes itself only after.
                    let mut running = self.running.lock().unwrap();
                    let task = tokio::spawn(async move {
                        let reply = handler.call(&peer, id, *body).await;
                        peer.running.lock().unwrap().remove(&id);
                        let _ = peer.send(Msg::Reply { id, reply });
                    });
                    running.insert(id, task.abort_handle());
                }
                Msg::Reply { id, reply } => {
                    if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
                        let _ = tx.send(reply);
                    }
                }
                Msg::Cancel { id } => {
                    if let Some(task) = self.running.lock().unwrap().remove(&id) {
                        task.abort();
                    }
                }
                Msg::Blob { blob, data } => {
                    if let Err(e) = self.blob_part(blob, &data) {
                        tracing::warn!(error = %e, "a part of a bundle couldn't be kept");
                    }
                }
                Msg::Output { stream, data } | Msg::Input { stream, data } => {
                    if let Ok(bytes) = B64.decode(data) {
                        self.stream_event(stream, StreamEvent::Data(bytes));
                    }
                }
                Msg::Resize { stream, cols, rows } => self.stream_event(stream, StreamEvent::Resize { cols, rows }),
                Msg::Ended { stream } | Msg::Detach { stream } => self.stream_event(stream, StreamEvent::End),
            }
        }
        self.shut();
    }

    /// The connection is gone: calls fail, streams end, what ran stops.
    pub fn shut(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.closing.notify_one();
        self.pending.lock().unwrap().clear();
        for (_, task) in self.running.lock().unwrap().drain() {
            task.abort();
        }
        for (_, tx) in self.streams.lock().unwrap().drain() {
            let _ = tx.send(StreamEvent::End);
        }
        for (_, (path, _)) in self.blobs.lock().unwrap().drain() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Bytes for a stream message.
pub fn encode(data: &[u8]) -> String {
    B64.encode(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two peers wired to each other.
    pub fn pair(a: Arc<dyn Handler>, b: Arc<dyn Handler>, dir: &Path) -> (Arc<Peer>, Arc<Peer>) {
        let (a_out, b_in) = mpsc::unbounded_channel();
        let (b_out, a_in) = mpsc::unbounded_channel();
        let pa = Peer::new(a_out, dir.join("a"));
        let pb = Peer::new(b_out, dir.join("b"));
        let (ra, rb) = (pa.clone(), pb.clone());
        tokio::spawn(async move { ra.run(a_in, a).await });
        tokio::spawn(async move { rb.run(b_in, b).await });
        (pa, pb)
    }

    struct Echo;

    #[async_trait::async_trait]
    impl Handler for Echo {
        async fn call(&self, peer: &Arc<Peer>, _id: u64, body: Body) -> Reply {
            match body {
                Body::Collect { daemon_path } if daemon_path == Path::new("/slow") => {
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                    Reply::Ok(serde_json::Value::Null)
                }
                Body::Collect { daemon_path } => Reply::Ok(serde_json::json!(daemon_path)),
                Body::Up { bundle: Some(blob), .. } => {
                    let path = peer.take_blob(blob).unwrap();
                    let text = std::fs::read_to_string(&path).unwrap();
                    let _ = std::fs::remove_file(path);
                    Reply::Ok(serde_json::json!(text.len()))
                }
                _ => Reply::Invalid("no".into()),
            }
        }
    }

    #[tokio::test]
    async fn calls_files_and_cancels_go_both_ways() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = pair(Arc::new(Echo), Arc::new(Echo), dir.path());
        let got = a
            .call(Body::Collect {
                daemon_path: "/x".into(),
            })
            .await
            .unwrap();
        assert_eq!(got, serde_json::json!("/x"));
        assert!(matches!(
            b.call(Body::Prepare {
                checkout: Checkout {
                    key: "k".into(),
                    repo: "r".into(),
                    remote: None,
                    name: "n".into(),
                    branch: None,
                    daemon_path: "/d".into(),
                }
            })
            .await,
            Err(RunnerError::Invalid(_))
        ));

        // A file larger than one part arrives whole.
        let file = dir.path().join("big");
        std::fs::write(&file, "x".repeat(BLOB_PART * 2 + 7)).unwrap();
        let blob = b.send_blob(&file).await.unwrap();
        let len: usize = b
            .call_as(Body::Up {
                daemon_path: "/d".into(),
                commit: "c".into(),
                base: None,
                bundle: Some(blob),
            })
            .await
            .unwrap();
        assert_eq!(len, BLOB_PART * 2 + 7);

        // A call let go of stops over there.
        let slow = a.call(Body::Collect {
            daemon_path: "/slow".into(),
        });
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), slow)
                .await
                .is_err()
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(b.running.lock().unwrap().is_empty());

        // Gone: calls fail at once.
        b.shut();
        a.shut();
        assert!(
            a.call(Body::Collect {
                daemon_path: "/x".into()
            })
            .await
            .is_err()
        );
    }
}

/// Sends one line (a conversation's message) over a stream, in frames
/// small enough for the other side, ending with a newline.
pub fn send_line(peer: &Peer, stream: u64, mut line: String, frame: impl Fn(u64, String) -> Msg) -> anyhow::Result<()> {
    line.push('\n');
    for part in line.as_bytes().chunks(super::protocol::MAX_FRAME / 2) {
        peer.send(frame(stream, encode(part)))?;
    }
    Ok(())
}

/// Puts a stream's frames back together into lines.
#[derive(Default)]
pub struct LineBuffer {
    partial: Vec<u8>,
}

impl LineBuffer {
    /// The lines the data completes.
    pub fn push(&mut self, data: &[u8]) -> Vec<String> {
        self.partial.extend_from_slice(data);
        let mut lines = Vec::new();
        while let Some(at) = self.partial.iter().position(|&b| b == b'\n') {
            let rest = self.partial.split_off(at + 1);
            let mut line = std::mem::replace(&mut self.partial, rest);
            line.pop();
            lines.push(String::from_utf8_lossy(&line).into_owned());
        }
        lines
    }
}
