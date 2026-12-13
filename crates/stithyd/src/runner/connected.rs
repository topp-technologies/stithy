//! A person's runner as the daemon sees it: every request goes over
//! its connection. Before anything runs in a worktree there, the runner's
//! checkout is brought up to the daemon's, and the daemon's paths become
//! the runner's.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::Digest;
use stithy_core::{
    AccountEnv, AccountIo, CommandJob, CommandOutput, GitOp, Identity, JobOutput, Key, Launch, ProgramOutput,
    ProgramRun, Runner, RunnerError, RunnerId, RunnerResult, RunnerSetup, SandboxPolicy, SandboxStatus, SessionId,
    ShellLaunch, TerminalAttachment, TerminalHost,
};
use tokio::sync::mpsc;

use super::checkout::sync_ref;
use super::protocol::{MAX_ATTACHMENT_PART, Request};
use super::wire::{Body, Checkout, LineBuffer, Msg, Peer, Placed, Prepared, StreamEvent, encode, send_line};

/// How long one call may take (model listing runs the harness, a push
/// waits for the remote, a first checkout carries the history).
const CALL_TIMEOUT: Duration = Duration::from_secs(300);

/// The connection of the moment, shared with the hub that sets it.
#[derive(Default)]
pub struct Slot {
    peer: Mutex<Option<Arc<Peer>>>,
}

impl Slot {
    pub fn set(&self, peer: Option<Arc<Peer>>) {
        *self.peer.lock().unwrap() = peer;
    }

    pub fn get(&self) -> Option<Arc<Peer>> {
        self.peer.lock().unwrap().clone().filter(|p| !p.is_closed())
    }
}

/// Hex of a SHA-256, shortened: how the two sides name a worktree or a repository.
pub fn key_of(text: &str) -> String {
    let digest = sha2::Sha256::digest(text.as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

pub struct ConnectedRunner {
    pub id: RunnerId,
    /// "C's laptop", for messages.
    name: Mutex<String>,
    slot: Arc<Slot>,
    host: Arc<dyn TerminalHost>,
    /// The daemon's paths and the runner's for them, longest first.
    paths: Mutex<Vec<(PathBuf, PathBuf)>>,
    /// One sync at a time per worktree.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Launches waiting for the machine to come back.
    waiting: Mutex<Vec<Launch>>,
    /// Terminals stopped while it was offline: stopped there once it is back.
    stopping: Mutex<Vec<String>>,
    /// What it last said of its sandbox, for while it is offline.
    sandbox: Mutex<Option<SandboxStatus>>,
    env: tokio::sync::OnceCell<AccountEnv>,
    setup: tokio::sync::OnceCell<RunnerSetup>,
    blob_dir: PathBuf,
    /// The harness files it has (by their hash): sent by hash alone.
    has: Mutex<std::collections::HashSet<String>>,
    /// Stands for no runner, or a removed one: never online, it refuses
    /// everything with this.
    absent: Option<String>,
}

impl ConnectedRunner {
    pub fn new(id: RunnerId, name: String, slot: Arc<Slot>, blob_dir: PathBuf) -> Arc<Self> {
        Self::make(id, name, slot, blob_dir, None)
    }

    /// One that refuses everything, saying `why`: for a person without a
    /// runner, or a runner that was removed.
    pub fn absent(id: RunnerId, name: String, blob_dir: PathBuf, why: String) -> Arc<Self> {
        Self::make(id, name, Arc::new(Slot::default()), blob_dir, Some(why))
    }

    fn make(id: RunnerId, name: String, slot: Arc<Slot>, blob_dir: PathBuf, absent: Option<String>) -> Arc<Self> {
        Arc::new_cyclic(|me: &std::sync::Weak<Self>| Self {
            id,
            name: Mutex::new(name),
            host: Arc::new(ConnectedHost { runner: me.clone() }),
            slot,
            paths: Mutex::new(Vec::new()),
            locks: Mutex::new(HashMap::new()),
            waiting: Mutex::new(Vec::new()),
            stopping: Mutex::new(Vec::new()),
            sandbox: Mutex::new(None),
            env: tokio::sync::OnceCell::new(),
            setup: tokio::sync::OnceCell::new(),
            blob_dir,
            has: Mutex::new(std::collections::HashSet::new()),
            absent,
        })
    }

    pub fn name(&self) -> String {
        self.name.lock().unwrap().clone()
    }

    pub fn rename(&self, name: &str) {
        name.clone_into(&mut self.name.lock().unwrap());
    }

    pub fn online(&self) -> bool {
        self.slot.get().is_some()
    }

    fn offline(&self) -> RunnerError {
        if let Some(why) = &self.absent {
            return RunnerError::Invalid(why.clone());
        }
        RunnerError::Invalid(format!(
            "{} is offline: its runner (stithyd runner connect) isn't connected",
            self.name()
        ))
    }

    fn peer(&self) -> RunnerResult<Arc<Peer>> {
        self.slot.get().ok_or_else(|| self.offline())
    }

    async fn body(&self, body: Body) -> RunnerResult<serde_json::Value> {
        let peer = self.peer()?;
        let answer = tokio::time::timeout(CALL_TIMEOUT, peer.call(body))
            .await
            .map_err(|_| RunnerError::Failed(anyhow::anyhow!("{} did not answer in time", self.name())))?;
        match answer {
            // The connection went while it waited.
            Err(_) if peer.is_closed() => Err(self.offline()),
            answer => answer,
        }
    }

    async fn call(&self, request: Request) -> RunnerResult<serde_json::Value> {
        self.body(Body::Run { request }).await
    }

    async fn call_as<T: serde::de::DeserializeOwned>(&self, request: Request) -> RunnerResult<T> {
        let value = self.call(request).await?;
        serde_json::from_value(value)
            .map_err(|e| RunnerError::Failed(anyhow::Error::new(e).context("the runner's answer")))
    }

    /// The runner's path for one of the daemon's, as far as it is known.
    pub fn translate(&self, path: &Path) -> PathBuf {
        for (daemon, runner) in self.paths.lock().unwrap().iter() {
            if let Ok(rest) = path.strip_prefix(daemon) {
                return if rest.as_os_str().is_empty() {
                    runner.clone()
                } else {
                    runner.join(rest)
                };
            }
        }
        path.to_owned()
    }

    /// Whether the runner has a checkout of this worktree of the daemon's.
    pub fn knows(&self, daemon_path: &Path) -> bool {
        self.paths.lock().unwrap().iter().any(|(d, _)| d == daemon_path)
    }

    fn learn(&self, daemon: PathBuf, runner: PathBuf) {
        let mut paths = self.paths.lock().unwrap();
        paths.retain(|(d, _)| *d != daemon);
        paths.push((daemon, runner));
        paths.sort_by_key(|(d, _)| std::cmp::Reverse(d.as_os_str().len()));
    }

    fn lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(key.to_owned()).or_default().clone()
    }

    /// The lock of a worktree of the daemon's, for its files coming up.
    pub fn lock_of(&self, daemon_path: &Path) -> Arc<tokio::sync::Mutex<()>> {
        self.lock(&key_of(&daemon_path.to_string_lossy()))
    }

    /// Brings the runner's checkout of the worktree `cwd` is in up to the
    /// daemon's, and returns `cwd` as the runner has it.
    pub async fn ensure(&self, cwd: &Path) -> RunnerResult<PathBuf> {
        let failed = |e: stithy_git::GitError| RunnerError::Failed(e.into());
        let top = stithy_git::command(cwd)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
            .ok_or_else(|| {
                RunnerError::Invalid(format!(
                    "{} is not in a project's worktree: a runner works only in those",
                    cwd.display()
                ))
            })?;
        let repo = stithy_git::discover(&top).await.map_err(failed)?;
        let key = key_of(&top.to_string_lossy());
        let lock = self.lock(&key);
        let _held = lock.lock().await;
        let branch = stithy_git::command(&top)
            .args(["symbolic-ref", "--short", "-q", "HEAD"])
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|b| !b.is_empty());
        let checkout = Checkout {
            key: key.clone(),
            repo: key_of(&repo.git_dir.to_string_lossy()),
            remote: stithy_git::remote_url(repo.command_dir(), "origin")
                .await
                .ok()
                .flatten(),
            name: top
                .file_name()
                .map_or_else(|| "worktree".into(), |n| n.to_string_lossy().into_owned()),
            branch,
            daemon_path: top.clone(),
        };
        let peer = self.peer()?;
        let prepared: Prepared = serde_json::from_value(
            self.body(Body::Prepare {
                checkout: checkout.clone(),
            })
            .await?,
        )
        .map_err(|e| RunnerError::Failed(e.into()))?;
        let known = self.paths.lock().unwrap().iter().any(|(d, _)| *d == top);
        if prepared.exists && known {
            let tree = stithy_git::snapshot::tree_now(&top).await.map_err(failed)?;
            if prepared.base.as_deref() == Some(tree.as_str()) {
                return Ok(self.translate(cwd));
            }
        }
        let reference = sync_ref(&key);
        let snap = stithy_git::sync::state(&top, &reference).await.map_err(failed)?;
        std::fs::create_dir_all(&self.blob_dir).map_err(|e| RunnerError::Failed(e.into()))?;
        let file = self
            .blob_dir
            .join(format!("down-{key}-{}.bundle", uuid::Uuid::new_v4().simple()));
        let made = stithy_git::sync::bundle(repo.command_dir(), &reference, &prepared.have, &file)
            .await
            .map_err(failed)?;
        let blob = if made { Some(peer.send_blob(&file).await) } else { None };
        let _ = std::fs::remove_file(&file);
        let placed: Placed = serde_json::from_value(
            self.body(Body::Down {
                checkout,
                commit: snap.commit,
                bundle: blob.transpose()?,
            })
            .await?,
        )
        .map_err(|e| RunnerError::Failed(e.into()))?;
        if !placed.conflicts.is_empty() {
            tracing::warn!(worktree = %top.display(), files = ?placed.conflicts, "both sides changed these files");
        }
        self.learn(repo.root.clone(), placed.root);
        self.learn(repo.git_dir.clone(), placed.git_dir);
        // Last: the project's main checkout is its root too, and this is it.
        self.learn(top, placed.worktree);
        Ok(self.translate(cwd))
    }

    /// Asks the runner for the worktree's files now (after a command there).
    async fn collect(&self, cwd: &Path) {
        let top = {
            let paths = self.paths.lock().unwrap();
            paths.iter().find(|(d, _)| cwd.starts_with(d)).map(|(d, _)| d.clone())
        };
        if let Some(daemon_path) = top
            && let Err(e) = self.body(Body::Collect { daemon_path }).await
        {
            tracing::warn!(error = %e, "getting the worktree's files from the runner failed");
        }
    }

    fn translate_sandbox(&self, policy: &mut SandboxPolicy) {
        if !policy.enabled {
            return;
        }
        policy.project_root = self.translate(&policy.project_root);
        policy.git_dir = self.translate(&policy.git_dir);
        // The daemon's places mean nothing on the runner's machine.
        policy.hide.clear();
    }

    /// The runner's version of a launch: its paths.
    async fn place(&self, launch: &Launch) -> RunnerResult<Launch> {
        let mut launch = launch.clone();
        launch.cwd = self.ensure(&launch.cwd).await?;
        self.translate_sandbox(&mut launch.sandbox);
        Ok(launch)
    }

    /// Starts a launch there: the harness files it has go by their hash
    /// alone (a chat's translator is over half a megabyte); one it no longer
    /// has goes again in full.
    async fn send_launch(&self, launch: &Launch) -> RunnerResult<()> {
        let placed = self.place(launch).await?;
        let mut light = placed.clone();
        {
            let has = self.has.lock().unwrap();
            for asset in light.assets.iter_mut().filter(|a| has.contains(&a.sha256)) {
                asset.content.clear();
            }
        }
        let sent = match self
            .call(Request::Launch {
                launch: Box::new(light),
            })
            .await
        {
            Err(RunnerError::Invalid(m)) if m.starts_with(stithy_core::runner::ASSET_MISSING) => {
                self.has.lock().unwrap().clear();
                self.call(Request::Launch {
                    launch: Box::new(placed.clone()),
                })
                .await
            }
            other => other,
        };
        sent?;
        let mut has = self.has.lock().unwrap();
        has.extend(placed.assets.iter().map(|a| a.sha256.clone()).filter(|h| !h.is_empty()));
        Ok(())
    }

    /// The runner is back: the launches that waited for it.
    pub async fn connected(&self) {
        // First what was stopped meanwhile.
        let stopping: Vec<String> = std::mem::take(&mut *self.stopping.lock().unwrap());
        for terminal in stopping {
            if let Err(e) = self
                .call(Request::Kill {
                    terminal: terminal.clone(),
                })
                .await
            {
                tracing::warn!(%terminal, error = %e, "stopping an agent that was stopped while its machine was offline failed");
            }
        }
        let waiting: Vec<Launch> = std::mem::take(&mut *self.waiting.lock().unwrap());
        for launch in waiting {
            if let Err(e) = self.send_launch(&launch).await {
                tracing::warn!(session = %launch.session_id, error = %e, "starting an agent that waited for its machine failed");
            }
        }
    }

    /// Terminals to stop once the machine is back.
    pub fn stopping(&self) -> Vec<String> {
        self.stopping.lock().unwrap().clone()
    }

    /// Whether a session's launch waits for the machine.
    pub fn is_waiting(&self, session: SessionId) -> bool {
        self.waiting.lock().unwrap().iter().any(|l| l.session_id == session)
    }
}

#[async_trait::async_trait]
impl AccountIo for ConnectedRunner {
    async fn env(&self) -> AccountEnv {
        let read = || async { self.call_as::<AccountEnv>(Request::Env).await };
        self.env.get_or_try_init(read).await.cloned().unwrap_or_default()
    }

    async fn find_program(&self, name: &str) -> Option<PathBuf> {
        self.call_as(Request::FindProgram { name: name.to_owned() })
            .await
            .ok()
            .flatten()
    }

    async fn run_program(&self, run: &ProgramRun) -> RunnerResult<ProgramOutput> {
        self.call_as(Request::RunProgram {
            run: Box::new(run.clone()),
        })
        .await
    }

    async fn read_file(&self, path: &Path, max_bytes: u64) -> RunnerResult<Option<String>> {
        self.call_as(Request::ReadFile {
            path: self.translate(path),
            max_bytes,
        })
        .await
    }

    async fn list_dir(&self, path: &Path) -> RunnerResult<Vec<String>> {
        self.call_as(Request::ListDir {
            path: self.translate(path),
        })
        .await
    }
}

#[async_trait::async_trait]
impl Runner for ConnectedRunner {
    fn host(&self) -> &Arc<dyn TerminalHost> {
        &self.host
    }

    fn local_path(&self, path: &Path) -> PathBuf {
        self.translate(path)
    }

    async fn identity(&self) -> RunnerResult<Identity> {
        self.call_as(Request::Identity).await
    }

    async fn setup(&self) -> RunnerResult<RunnerSetup> {
        self.setup
            .get_or_try_init(|| self.call_as(Request::Setup))
            .await
            .cloned()
    }

    async fn sandbox_status(&self) -> SandboxStatus {
        if !self.online() {
            // What it said last; a launch waiting for it is checked there
            // again when it is back.
            return self.sandbox.lock().unwrap().clone().unwrap_or(SandboxStatus {
                available: true,
                version: None,
                problem: None,
            });
        }
        match self.call_as::<SandboxStatus>(Request::SandboxStatus).await {
            Ok(status) => {
                *self.sandbox.lock().unwrap() = Some(status.clone());
                status
            }
            Err(e) => SandboxStatus {
                available: false,
                version: None,
                problem: Some(format!("asking {} failed: {e}", self.name())),
            },
        }
    }

    async fn launch(&self, launch: &Launch) -> RunnerResult<()> {
        if self.absent.is_some() {
            return Err(self.offline());
        }
        if !self.online() {
            // It starts when the machine is back; the session waits till then.
            self.waiting.lock().unwrap().push(launch.clone());
            return Ok(());
        }
        self.send_launch(launch).await
    }

    async fn open_shell(&self, shell: &ShellLaunch) -> RunnerResult<()> {
        let mut shell = shell.clone();
        shell.cwd = self.ensure(&shell.cwd).await?;
        self.translate_sandbox(&mut shell.sandbox);
        self.call(Request::OpenShell { shell: Box::new(shell) }).await?;
        Ok(())
    }

    async fn git(&self, op: &GitOp) -> RunnerResult<CommandOutput> {
        let daemon_cwd = op.cwd().to_owned();
        let cwd = self.ensure(&daemon_cwd).await?;
        let op = match op.clone() {
            GitOp::Push { remote, branch, .. } => GitOp::Push { cwd, remote, branch },
            GitOp::Pull { remote, branch, .. } => GitOp::Pull { cwd, remote, branch },
        };
        let pull = matches!(op, GitOp::Pull { .. });
        let out = self.call_as(Request::Git { git: op }).await;
        if pull {
            self.collect(&daemon_cwd).await;
        }
        out
    }

    async fn run_command(&self, cwd: &Path, command: &str) -> RunnerResult<CommandOutput> {
        let there = self.ensure(cwd).await?;
        let out = self
            .call_as(Request::RunCommand {
                cwd: there,
                command: command.to_owned(),
            })
            .await;
        self.collect(cwd).await;
        out
    }

    async fn run_job(&self, job: &CommandJob) -> RunnerResult<JobOutput> {
        let mut placed = job.clone();
        placed.cwd = self.ensure(&job.cwd).await?;
        self.translate_sandbox(&mut placed.sandbox);
        let peer = self.peer()?;
        // Its own time, and a little for the connection.
        let timeout = Duration::from_secs(job.timeout_secs) + Duration::from_secs(60);
        let value = tokio::time::timeout(
            timeout,
            peer.call(Body::Run {
                request: Request::RunJob { job: Box::new(placed) },
            }),
        )
        .await
        .map_err(|_| RunnerError::Failed(anyhow::anyhow!("{} did not answer in time", self.name())))??;
        self.collect(&job.cwd).await;
        serde_json::from_value(value)
            .map_err(|e| RunnerError::Failed(anyhow::Error::new(e).context("the runner's answer")))
    }

    async fn put_attachment(&self, session: SessionId, name: &str, offset: u64, data: &[u8]) -> RunnerResult<PathBuf> {
        use base64::Engine;
        let mut path = None;
        let mut sent = 0;
        for part in data.chunks(MAX_ATTACHMENT_PART) {
            path = Some(
                self.call_as(Request::PutAttachment {
                    session,
                    name: name.to_owned(),
                    offset: offset + sent,
                    data: base64::engine::general_purpose::STANDARD.encode(part),
                })
                .await?,
            );
            sent += part.len() as u64;
        }
        match path {
            Some(path) => Ok(path),
            None => {
                self.call_as(Request::PutAttachment {
                    session,
                    name: name.to_owned(),
                    offset,
                    data: String::new(),
                })
                .await
            }
        }
    }

    async fn bring_back(&self, cwd: &Path) {
        self.collect(cwd).await;
    }

    async fn converse(&self, session: SessionId) -> RunnerResult<stithy_core::ConversationPipe> {
        let peer = self.peer()?;
        let mut stream = 0;
        let mut events = None;
        let answer = tokio::time::timeout(
            Duration::from_secs(30),
            peer.call_with(
                Body::Run {
                    request: Request::Converse { session },
                },
                |id| {
                    stream = id;
                    events = Some(peer.open_stream(id));
                },
            ),
        )
        .await;
        match answer {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                peer.close_stream(stream);
                return Err(e);
            }
            Err(_) => {
                peer.close_stream(stream);
                return Err(RunnerError::Failed(anyhow::anyhow!(
                    "{} did not answer in time",
                    self.name()
                )));
            }
        }
        let mut events = events.ok_or_else(|| RunnerError::Failed(anyhow::anyhow!("conversing failed")))?;
        let (in_tx, incoming) = mpsc::unbounded_channel();
        let (outgoing, mut out_rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut lines = LineBuffer::default();
            while let Some(StreamEvent::Data(data)) = events.recv().await {
                for line in lines.push(&data) {
                    if in_tx.send(line).is_err() {
                        return;
                    }
                }
            }
        });
        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                if send_line(&peer, stream, line, |stream, data| Msg::Input { stream, data }).is_err() {
                    break;
                }
            }
            let _ = peer.send(Msg::Detach { stream });
            peer.close_stream(stream);
        });
        Ok(stithy_core::ConversationPipe { incoming, outgoing })
    }

    async fn remove_attachments(&self, session: SessionId) -> RunnerResult<()> {
        self.call_as(Request::RemoveAttachments { session }).await
    }
}

/// The terminals on the runner's machine.
struct ConnectedHost {
    runner: std::sync::Weak<ConnectedRunner>,
}

impl ConnectedHost {
    fn runner(&self) -> anyhow::Result<Arc<ConnectedRunner>> {
        self.runner
            .upgrade()
            .ok_or_else(|| anyhow::anyhow!("the runner is gone"))
    }
}

#[async_trait::async_trait]
impl TerminalHost for ConnectedHost {
    fn kind(&self) -> &'static str {
        "tmux"
    }

    async fn version(&self) -> anyhow::Result<String> {
        Ok(self.runner()?.call_as(Request::Version).await?)
    }

    async fn create(&self, _: &str, _: &Path, _: &[String], _: &[(String, String)]) -> anyhow::Result<()> {
        anyhow::bail!("a runner's terminals are started through Runner::launch")
    }

    async fn exists(&self, name: &str) -> anyhow::Result<bool> {
        let runner = self.runner()?;
        if let Some(session) = name.strip_prefix("stithy-").and_then(|id| id.parse().ok())
            && runner.is_waiting(SessionId(session))
        {
            return Ok(true);
        }
        Ok(runner
            .call_as(Request::Exists {
                terminal: name.to_owned(),
            })
            .await?)
    }

    async fn list(&self) -> anyhow::Result<Vec<String>> {
        let runner = self.runner()?;
        let mut names: Vec<String> = self.labels().await?.into_iter().map(|(name, _)| name).collect();
        // Waiting to start counts as there.
        names.extend(runner.waiting.lock().unwrap().iter().map(|l| l.terminal.clone()));
        Ok(names)
    }

    async fn labels(&self) -> anyhow::Result<Vec<(String, String)>> {
        Ok(self.runner()?.call_as(Request::Labels).await?)
    }

    async fn kill(&self, name: &str) -> anyhow::Result<()> {
        let runner = self.runner()?;
        let was_waiting = {
            let mut waiting = runner.waiting.lock().unwrap();
            let before = waiting.len();
            waiting.retain(|l| l.terminal != name);
            waiting.len() != before
        };
        if was_waiting {
            // It never started.
            return Ok(());
        }
        if !runner.online() {
            // Stopped there when the machine is back; stopped here now.
            let mut stopping = runner.stopping.lock().unwrap();
            if !stopping.iter().any(|t| t == name) {
                stopping.push(name.to_owned());
            }
            return Ok(());
        }
        runner
            .call(Request::Kill {
                terminal: name.to_owned(),
            })
            .await?;
        Ok(())
    }

    async fn send_text(&self, name: &str, text: &str, submit: bool) -> anyhow::Result<()> {
        self.runner()?
            .call(Request::SendText {
                terminal: name.to_owned(),
                text: text.to_owned(),
                submit,
            })
            .await?;
        Ok(())
    }

    async fn send_key(&self, name: &str, key: Key) -> anyhow::Result<()> {
        self.runner()?
            .call(Request::SendKey {
                terminal: name.to_owned(),
                key,
            })
            .await?;
        Ok(())
    }

    async fn capture(&self, name: &str) -> anyhow::Result<String> {
        Ok(self
            .runner()?
            .call_as(Request::Capture {
                terminal: name.to_owned(),
                history: false,
            })
            .await?)
    }

    async fn capture_history(&self, name: &str) -> anyhow::Result<String> {
        Ok(self
            .runner()?
            .call_as(Request::Capture {
                terminal: name.to_owned(),
                history: true,
            })
            .await?)
    }

    fn attach(&self, name: &str, cols: u16, rows: u16) -> anyhow::Result<Box<dyn TerminalAttachment>> {
        let runner = self.runner()?;
        let peer = runner.peer()?;
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let mut stream_id = 0;
        let mut events: Option<mpsc::UnboundedReceiver<StreamEvent>> = None;
        // Callers attach outside the runtime's workers (block_in_place).
        let answer = tokio::runtime::Handle::current().block_on(async {
            tokio::time::timeout(
                Duration::from_secs(30),
                peer.call_with(
                    Body::Run {
                        request: Request::Attach {
                            terminal: name.to_owned(),
                            cols,
                            rows,
                        },
                    },
                    |id| {
                        stream_id = id;
                        events = Some(peer.open_stream(id));
                    },
                ),
            )
            .await
        });
        let stream = stream_id;
        match answer {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                peer.close_stream(stream);
                return Err(e.into());
            }
            Err(_) => {
                peer.close_stream(stream);
                anyhow::bail!("{} did not answer in time", runner.name());
            }
        }
        let mut events = events.ok_or_else(|| anyhow::anyhow!("attaching failed"))?;
        std::thread::spawn(move || {
            while let Some(StreamEvent::Data(data)) = events.blocking_recv() {
                if tx.send(data).is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(Attached {
            peer,
            stream,
            output: Some(rx),
            closed: false,
        }))
    }

    async fn scrolls_by_line(&self, name: &str) -> bool {
        let Ok(runner) = self.runner() else {
            return false;
        };
        runner
            .call_as(Request::ScrollsByLine {
                terminal: name.to_owned(),
            })
            .await
            .unwrap_or(false)
    }

    async fn attach_argv(&self, name: &str) -> anyhow::Result<Vec<String>> {
        Ok(self
            .runner()?
            .call_as(Request::AttachArgv {
                terminal: name.to_owned(),
            })
            .await?)
    }
}

/// A terminal on the runner's machine, attached over the connection.
struct Attached {
    peer: Arc<Peer>,
    stream: u64,
    output: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
    closed: bool,
}

struct OutputReader {
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    pending: Vec<u8>,
}

impl Read for OutputReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pending.is_empty() {
            match self.rx.recv() {
                Ok(data) => self.pending = data,
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.pending.len());
        buf[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}

struct InputWriter {
    peer: Arc<Peer>,
    stream: u64,
}

impl Write for InputWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let len = buf.len().min(super::protocol::MAX_FRAME);
        self.peer
            .send(Msg::Input {
                stream: self.stream,
                data: encode(&buf[..len]),
            })
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        Ok(len)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl TerminalAttachment for Attached {
    fn take_reader(&mut self) -> anyhow::Result<Box<dyn Read + Send>> {
        let rx = self
            .output
            .take()
            .ok_or_else(|| anyhow::anyhow!("reader already taken"))?;
        Ok(Box::new(OutputReader {
            rx,
            pending: Vec::new(),
        }))
    }

    fn take_writer(&mut self) -> anyhow::Result<Box<dyn Write + Send>> {
        Ok(Box::new(InputWriter {
            peer: self.peer.clone(),
            stream: self.stream,
        }))
    }

    fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        Ok(self.peer.send(Msg::Resize {
            stream: self.stream,
            cols,
            rows,
        })?)
    }

    fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.peer.send(Msg::Detach { stream: self.stream });
            self.peer.close_stream(self.stream);
        }
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        self.close();
    }
}
