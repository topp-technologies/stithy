//! Where agent processes run, and as which OS user.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{
    ChatImage, ChatItem, HarnessId, ImageData, SandboxPaths, SandboxPolicy, SandboxStatus, SessionId, TerminalHost,
};

#[derive(Debug, thiserror::Error)]
pub enum RunnerError {
    /// The request was refused (bad input, missing file, no permission).
    #[error("{0}")]
    Invalid(String),
    /// The request conflicts with the current state (e.g. a stale etag).
    #[error("{0}")]
    Conflict(String),
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

pub type RunnerResult<T> = Result<T, RunnerError>;

/// A session's process as the daemon built it from the harness's adapter:
/// its command line and environment, the harness's files for the sandbox and
/// the files of Stithy's it needs. A runner for another account checks what
/// it is handed (a person's runner: only its own harness programs, see its rules).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Launch {
    pub terminal: String,
    pub harness: HarnessId,
    pub cwd: PathBuf,
    pub session_id: SessionId,
    /// The daemon's API as the agent reaches it, e.g. `http://127.0.0.1:7420/api`.
    pub api_base: String,
    /// Authenticates the session's hooks and tool calls.
    pub token: String,
    /// Shown to SSH users listing terminals.
    pub label: String,
    /// The harness's command line.
    pub argv: Vec<String>,
    /// The harness's own variables, besides Stithy's ([`Self::stithy_env`]).
    pub env: Vec<(String, String)>,
    /// What the harness needs in a sandbox.
    #[serde(default)]
    pub harness_paths: SandboxPaths,
    /// Files of Stithy's the harness loads (pi's extension), written into
    /// [`RunnerSetup::asset_dir`] before it starts.
    #[serde(default)]
    pub assets: Vec<LaunchAsset>,
    /// The sandbox to run it in (see [`crate::sandbox`]).
    #[serde(default)]
    pub sandbox: SandboxPolicy,
    /// An ACP agent: the runner starts it under Stithy's holder
    /// (`stithyd acp-hold`), which the daemon then talks to through
    /// [`Runner::converse`].
    #[serde(default)]
    pub conversation: bool,
}

/// A connection to a conversation's holder: JSON-RPC messages, one per
/// line without the newline. Dropping `outgoing` disconnects; `incoming`
/// ends when the holder (and with it the agent) is gone or the connection
/// broke.
pub struct ConversationPipe {
    pub incoming: tokio::sync::mpsc::UnboundedReceiver<String>,
    pub outgoing: tokio::sync::mpsc::UnboundedSender<String>,
}

/// A file of Stithy's a harness loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchAsset {
    /// A plain file name.
    pub name: String,
    /// The text, or with `binary` the bytes in base64. Empty when the
    /// runner has the file already (by [`Self::sha256`]): a runner on
    /// another machine gets a harness's files once, not with every launch.
    pub content: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    /// The SHA-256 of the file's bytes, in hex.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
}

/// What a runner says when a launch names a harness file by its hash that
/// it doesn't have: the daemon sends the launch again with the file.
pub const ASSET_MISSING: &str = "a harness file isn't here";

impl Launch {
    /// The variables that connect the agent's hooks and tools to the daemon.
    pub fn stithy_env(&self) -> Vec<(String, String)> {
        let base = self.api_base.trim_end_matches('/');
        vec![
            ("STITHY_SESSION_ID".into(), self.session_id.to_string()),
            ("STITHY_HOOK_URL".into(), format!("{base}/hooks/{}", self.session_id)),
            ("STITHY_AGENT_URL".into(), format!("{base}/agent/{}", self.session_id)),
            ("STITHY_HOOK_TOKEN".into(), self.token.clone()),
        ]
    }
}

/// Where a runner's account keeps what Stithy gives its agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerSetup {
    /// `stithyd` as the account runs it: the agents' hooks and tools call it.
    pub exe: String,
    /// The account's attachments, one directory per session.
    pub attachments_root: Option<PathBuf>,
    /// Harness assets, one directory per harness.
    pub asset_dir: PathBuf,
}

impl RunnerSetup {
    /// Where a session's attachments are.
    pub fn attachments_dir(&self, session: SessionId) -> Option<PathBuf> {
        self.attachments_root
            .as_ref()
            .map(|root| root.join(session.0.simple().to_string()))
    }

    /// Where a harness's assets are.
    pub fn harness_assets(&self, harness: &HarnessId) -> PathBuf {
        self.asset_dir.join(harness.as_str())
    }
}

/// A program a harness runs in the account, e.g. `claude --version`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRun {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub timeout_secs: u64,
    /// Written to its standard input, which then stays open until a line of
    /// its output contains `until` (the program is stopped then) or it ends:
    /// a conversation of a few lines, e.g. asking an ACP agent what it offers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// How a [`ProgramRun`] went. A program that ran out of time has no code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramOutput {
    pub code: Option<i32>,
    pub stdout: String,
}

impl ProgramOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// The variables of an account a harness's adapter sees.
pub type AccountEnv = std::collections::BTreeMap<String, String>;

/// Whether a variable of an account is shown to adapters: those that say
/// where things are (`HOME`, `PATH`, `XDG_*`, `*_DIR`, `*_HOME`), never
/// tokens or keys.
pub fn shared_env_var(name: &str) -> bool {
    let plain = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    plain
        && (matches!(name, "HOME" | "PATH" | "USER" | "LANG")
            || name.starts_with("XDG_")
            || name.ends_with("_DIR")
            || name.ends_with("_HOME"))
}

/// The largest file [`AccountIo::read_file`] reads.
pub const MAX_READ_BYTES: u64 = 256 * 1024 * 1024;

/// What a harness's adapter may do in the account its agents run as: read
/// its files and run its program. The daemon's adapters reach the account
/// only through this, so a runner for another account answers it as that
/// account and checks each call (a person's connected runner).
#[async_trait::async_trait]
pub trait AccountIo: Send + Sync {
    /// The account's variables that say where things are ([`shared_env_var`]).
    async fn env(&self) -> AccountEnv;
    /// A program on the account's PATH.
    async fn find_program(&self, name: &str) -> Option<PathBuf>;
    async fn run_program(&self, run: &ProgramRun) -> RunnerResult<ProgramOutput>;
    /// A text file; `None` when it is missing or longer than `max_bytes`.
    async fn read_file(&self, path: &Path, max_bytes: u64) -> RunnerResult<Option<String>>;
    /// The names in a directory, sorted; empty when it is missing.
    async fn list_dir(&self, path: &Path) -> RunnerResult<Vec<String>>;
}

/// Which conversation to read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptQuery {
    pub harness: HarnessId,
    /// The transcript file the session's hooks reported.
    pub reported: Option<PathBuf>,
    /// The session's working directory (to find the transcript without a report).
    pub cwd: PathBuf,
    /// The harness's conversation id.
    pub conversation: Option<String>,
    /// A sub-agent's conversation instead of the main one.
    pub agent_id: Option<String>,
    /// Only the model is wanted.
    pub model_only: bool,
    /// Only this image is wanted.
    #[serde(default)]
    pub image: Option<ChatImage>,
    /// Only the usage is wanted (of the main conversation and its sub-agents).
    #[serde(default)]
    pub usage_only: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Transcript {
    /// Whether the transcript file was found.
    pub available: bool,
    pub items: Vec<ChatItem>,
    /// The model the conversation last used (main conversation only).
    pub model: Option<String>,
    /// The image the query asked for.
    #[serde(default)]
    pub image: Option<ImageData>,
    /// The tokens used per model, when the query asked for them.
    #[serde(default)]
    pub usage: Vec<crate::ModelUsage>,
}

/// The largest file sent along with a prompt.
pub const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;

/// A file name in a session's attachments directory: one plain path
/// component, not hidden.
pub fn check_attachment_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.chars().count() <= 120
        && !name.starts_with('.')
        && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control());
    if ok {
        Ok(())
    } else {
        Err(format!("invalid file name {name:?}"))
    }
}

/// A git operation on a worktree, run as the account with its own git
/// credentials. Described, not spelled out: the runner builds the command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GitOp {
    /// `git push --set-upstream <remote> HEAD:refs/heads/<branch>`.
    Push {
        cwd: PathBuf,
        remote: String,
        branch: String,
    },
    /// `git fetch <remote> refs/heads/<branch>`, then a fast-forward of the
    /// worktree to it.
    Pull {
        cwd: PathBuf,
        remote: String,
        branch: String,
    },
}

impl GitOp {
    pub fn cwd(&self) -> &std::path::Path {
        match self {
            Self::Push { cwd, .. } | Self::Pull { cwd, .. } => cwd,
        }
    }

    /// The remote and branch are plain names, never options.
    pub fn check(&self) -> Result<(), String> {
        let (Self::Push { remote, branch, .. } | Self::Pull { remote, branch, .. }) = self;
        let remote_ok = !remote.is_empty()
            && remote.len() <= 100
            && !remote.starts_with(['-', '.'])
            && remote
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        if !remote_ok {
            return Err(format!("invalid remote name {remote:?}"));
        }
        let branch_ok = !branch.is_empty()
            && branch.len() <= 200
            && !branch.starts_with(['-', '/', '.'])
            && !branch.ends_with(['/', '.'])
            && !branch.contains("..")
            && !branch.contains("//")
            && !branch.ends_with(".lock")
            && branch
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'));
        if !branch_ok {
            return Err(format!("invalid branch name {branch:?}"));
        }
        Ok(())
    }

    /// git's arguments, after `git`; each a step of its own.
    pub fn steps(&self) -> Vec<Vec<String>> {
        let s = |v: &[&str]| v.iter().map(|&a| a.to_owned()).collect::<Vec<_>>();
        match self {
            Self::Push { remote, branch, .. } => vec![s(&[
                "push",
                "--set-upstream",
                "--",
                remote,
                &format!("HEAD:refs/heads/{branch}"),
            ])],
            Self::Pull { remote, branch, .. } => vec![
                s(&["fetch", "--", remote, &format!("refs/heads/{branch}")]),
                s(&["merge", "--ff-only", "FETCH_HEAD"]),
            ],
        }
    }
}

/// How a command went: its exit code and what it printed (stdout, then stderr).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOutput {
    pub success: bool,
    pub code: Option<i32>,
    pub output: String,
}

/// A workflow's own command to run in the background ("Run a command").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandJob {
    pub cwd: PathBuf,
    /// Run with `sh -c`, as written: never a template.
    pub command: String,
    /// What it gets: the task, the chain's input, ... (`STITHY_*`).
    pub env: Vec<(String, String)>,
    /// The chain's input, on stdin.
    pub stdin: String,
    pub timeout_secs: u64,
    /// The project's sandbox, when its agents are sandboxed.
    #[serde(default)]
    pub sandbox: SandboxPolicy,
}

/// How a [`CommandJob`] went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobOutput {
    pub code: Option<i32>,
    pub timed_out: bool,
    /// stdout and stderr as they came, cut at the end when long.
    pub log: String,
    pub stdout: String,
    /// What it wrote to `$STITHY_OUTPUT`, if it did.
    pub result: Option<String>,
}

impl JobOutput {
    pub fn success(&self) -> bool {
        !self.timed_out && self.code == Some(0)
    }
}

/// A shell someone opens on a task: the account's login shell in `cwd`.
/// Described, not spelled out: the runner picks the shell itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellLaunch {
    /// `stithy-<the terminal's id>`.
    pub terminal: String,
    pub cwd: PathBuf,
    /// Shown to SSH users listing terminals.
    pub label: String,
    /// The task, for the shell: `STITHY_TASK_NUMBER`, ...
    pub env: Vec<(String, String)>,
    /// The project's sandbox, when it was asked for.
    #[serde(default)]
    pub sandbox: SandboxPolicy,
}

/// The account a runner acts as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub user: String,
    pub uid: u32,
    pub home: PathBuf,
}

/// Runs agents and everything that has to act as the agent's OS account:
/// its terminals, and (as [`AccountIo`]) its harnesses' files and programs.
#[async_trait::async_trait]
pub trait Runner: AccountIo {
    /// The account's terminals. Terminals are started with [`Self::launch`].
    fn host(&self) -> &Arc<dyn TerminalHost>;
    /// One of the daemon's paths (a worktree's) as this runner has it: the
    /// same, unless it keeps checkouts of its own (a connected runner).
    fn local_path(&self, path: &Path) -> PathBuf {
        path.to_owned()
    }
    async fn identity(&self) -> RunnerResult<Identity>;
    /// Where the account keeps what Stithy gives its agents.
    async fn setup(&self) -> RunnerResult<RunnerSetup>;
    /// Starts the session's harness in a new terminal.
    async fn launch(&self, launch: &Launch) -> RunnerResult<()>;
    /// Starts the account's login shell in a new terminal. When it exits,
    /// the terminal stays a while (see [`crate::exit_wrapper`]).
    async fn open_shell(&self, shell: &ShellLaunch) -> RunnerResult<()>;
    /// Writes part of a file sent along with a prompt into the session's
    /// attachments directory: `offset` 0 starts the file, later parts follow
    /// on. Returns the file's path.
    async fn put_attachment(&self, session: SessionId, name: &str, offset: u64, data: &[u8]) -> RunnerResult<PathBuf>;
    /// Removes the session's attachments directory.
    async fn remove_attachments(&self, session: SessionId) -> RunnerResult<()>;
    /// Whether agents of this account can be sandboxed.
    async fn sandbox_status(&self) -> SandboxStatus;
    /// Runs a git operation (push, pull) as the account.
    async fn git(&self, op: &GitOp) -> RunnerResult<CommandOutput>;
    /// Runs a workflow's own command (`sh -c`) in `cwd`. The daemon hands a
    /// runner only commands written by a user mapped to its account, as they
    /// wrote them, never filled in from a task.
    async fn run_command(&self, _cwd: &std::path::Path, _command: &str) -> RunnerResult<CommandOutput> {
        Err(RunnerError::Invalid("this runner doesn't run commands".into()))
    }
    /// Runs a workflow's "Run a command" step, which may take long; as
    /// [`Self::run_command`], only its author's account.
    async fn run_job(&self, _job: &CommandJob) -> RunnerResult<JobOutput> {
        Err(RunnerError::Invalid("this runner doesn't run commands".into()))
    }
    /// Brings what an agent changed in a worktree to the daemon's copy of
    /// it, for a runner that keeps checkouts of its own (a connected one);
    /// nothing for one that works in the daemon's.
    async fn bring_back(&self, _cwd: &Path) {}
    /// Connects to the holder of a session started with
    /// [`Launch::conversation`]. Fails when it isn't running.
    async fn converse(&self, _session: SessionId) -> RunnerResult<ConversationPipe> {
        Err(RunnerError::Invalid("this runner holds no conversations".into()))
    }
}
