//! What the daemon may ask a person's runner (`stithyd runner connect`) to
//! do, and the checks the runner applies before doing it. The runner acts
//! as its person, so every request is treated as untrusted input.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use stithy_core::{
    CommandJob, GitOp, Key, Launch, ProgramRun, RunnerError, SandboxPaths, SessionId, ShellLaunch,
    check_attachment_name, workflow::MAX_COMMAND_MINUTES,
};

/// One request from the server, in a call over the runner's connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Identity,
    SandboxStatus,
    Version,
    Labels,
    Exists {
        terminal: String,
    },
    Kill {
        terminal: String,
    },
    SendText {
        terminal: String,
        text: String,
        submit: bool,
    },
    SendKey {
        terminal: String,
        key: Key,
    },
    Capture {
        terminal: String,
        /// Its scrollback too, not just the screen.
        #[serde(default)]
        history: bool,
    },
    AttachArgv {
        terminal: String,
    },
    /// Whether Shift+wheel scrolls the terminal a line (its own scrollback),
    /// or what runs in it takes the wheel: how touch scrolling is sent.
    ScrollsByLine {
        terminal: String,
    },
    /// Streams a terminal over the connection (see [`Frame`]).
    Attach {
        terminal: String,
        cols: u16,
        rows: u16,
    },
    Launch {
        launch: Box<Launch>,
    },
    /// Streams a conversation's messages with its holder: what comes
    /// from the holder goes out as the call's stream, what comes in for it
    /// goes to the holder, as lines.
    Converse {
        session: SessionId,
    },
    /// The account's login shell, for a task's terminal.
    OpenShell {
        shell: Box<ShellLaunch>,
    },
    /// Where the account keeps what Stithy gives its agents.
    Setup,
    /// The account's variables that say where things are.
    Env,
    /// A program on the account's PATH.
    FindProgram {
        name: String,
    },
    /// One of the account's harness programs, e.g. `claude --version`.
    RunProgram {
        run: Box<ProgramRun>,
    },
    /// A file in a harness's folder: a conversation, its sub-agents' notes,
    /// the harness's settings.
    ReadFile {
        path: PathBuf,
        max_bytes: u64,
    },
    ListDir {
        path: PathBuf,
    },
    /// A part of a file sent along with a prompt, base64.
    PutAttachment {
        session: SessionId,
        name: String,
        offset: u64,
        data: String,
    },
    RemoveAttachments {
        session: SessionId,
    },
    /// A push or pull as the account, with its git credentials.
    Git {
        git: GitOp,
    },
    /// A command the account's user wrote into a workflow or an automation,
    /// in the background: the answer comes when it ends. Cancelling the
    /// call stops it.
    RunJob {
        job: Box<CommandJob>,
    },
    /// A short command the account's user wrote (the one that opens a pull
    /// request).
    RunCommand {
        cwd: PathBuf,
        command: String,
    },
}

/// The answer to a request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok(serde_json::Value),
    Invalid(String),
    Conflict(String),
    Failed(String),
}

impl Reply {
    pub fn from_error(e: RunnerError) -> Self {
        match e {
            RunnerError::Invalid(m) => Self::Invalid(m),
            RunnerError::Conflict(m) => Self::Conflict(m),
            RunnerError::Failed(e) => Self::Failed(format!("{e:#}")),
        }
    }

    pub fn into_result(self) -> Result<serde_json::Value, RunnerError> {
        match self {
            Self::Ok(value) => Ok(value),
            Self::Invalid(m) => Err(RunnerError::Invalid(m)),
            Self::Conflict(m) => Err(RunnerError::Conflict(m)),
            Self::Failed(m) => Err(RunnerError::Failed(anyhow::anyhow!(m))),
        }
    }
}

/// Input to an attached terminal, after the `Attach` request: a kind byte, a
/// big-endian u32 length and the payload.
pub enum Frame {
    /// Bytes typed into the terminal.
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
}

pub const MAX_FRAME: usize = 1024 * 1024;

impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        let (kind, payload) = match self {
            Self::Input(data) => (0u8, data.clone()),
            Self::Resize { cols, rows } => (1u8, [cols.to_be_bytes(), rows.to_be_bytes()].concat()),
        };
        let mut out = Vec::with_capacity(5 + payload.len());
        out.push(kind);
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&payload);
        out
    }

    /// Reads one frame; `None` at end of input.
    pub fn read(reader: &mut impl std::io::Read) -> std::io::Result<Option<Self>> {
        let mut head = [0u8; 5];
        match reader.read_exact(&mut head) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        }
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if len > MAX_FRAME {
            return Err(std::io::Error::other("frame too large"));
        }
        let mut payload = vec![0u8; len];
        reader.read_exact(&mut payload)?;
        match (head[0], payload.as_slice()) {
            (0, _) => Ok(Some(Self::Input(payload))),
            (1, [c0, c1, r0, r1]) => Ok(Some(Self::Resize {
                cols: u16::from_be_bytes([*c0, *c1]),
                rows: u16::from_be_bytes([*r0, *r1]),
            })),
            _ => Err(std::io::Error::other("unknown frame")),
        }
    }
}

/// Prompts, system prompts and typed text.
const MAX_TEXT: usize = 1024 * 1024;
/// The bytes of one attachment part, before base64.
pub const MAX_ATTACHMENT_PART: usize = 2 * 1024 * 1024;

type Check = Result<(), String>;

/// A session's terminal: `stithy-` and 32 hex digits. A runner never
/// touches other terminals of the account.
pub fn check_terminal(name: &str) -> Check {
    let ok = name
        .strip_prefix("stithy-")
        .is_some_and(|id| id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    if ok {
        Ok(())
    } else {
        Err(format!("invalid terminal name {name:?}"))
    }
}

fn check_text(what: &str, text: &str) -> Check {
    if text.len() > MAX_TEXT {
        return Err(format!("the {what} is too long"));
    }
    Ok(())
}

/// An absolute path without `..`, so prefix checks mean what they say.
fn check_path(what: &str, path: &Path) -> Check {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("invalid {what} {}", path.display()));
    }
    Ok(())
}

/// The daemon's API on this machine: `http://<loopback>:<port>/api`.
fn check_api_base(base: &str) -> Check {
    let invalid = || Err(format!("invalid API address {base:?}"));
    let Some(rest) = base.strip_prefix("http://") else {
        return invalid();
    };
    let Some(authority) = rest.strip_suffix("/api") else {
        return invalid();
    };
    let Some((host, port)) = authority.rsplit_once(':') else {
        return invalid();
    };
    if !["127.0.0.1", "[::1]", "localhost"].contains(&host) || port.parse::<u16>().is_err() {
        return invalid();
    }
    Ok(())
}

fn check_token(token: &str) -> Check {
    let ok = (20..=128).contains(&token.len()) && token.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    if ok {
        Ok(())
    } else {
        Err("invalid session token".into())
    }
}

/// A command as its author wrote it: `sh -c` runs it, so only its size and
/// a NUL (which no command line can hold) are checked.
fn check_command(command: &str) -> Check {
    if command.trim().is_empty() || command.len() > MAX_COMMAND || command.contains('\0') {
        return Err("invalid command".into());
    }
    Ok(())
}

/// What a command gets from the daemon: `STITHY_*` variables only, never
/// ones that change how programs run (`PATH`, `LD_PRELOAD`, ...), nor the
/// ones the runner sets itself.
fn check_variables(env: &[(String, String)], max: usize) -> Check {
    if env.len() > max {
        return Err("too many variables".into());
    }
    let mut total = 0;
    for (name, value) in env {
        let plain = name.starts_with("STITHY_")
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && !["STITHY_SANDBOX_ARGS", "STITHY_OUTPUT"].contains(&name.as_str());
        if !plain {
            return Err(format!("invalid variable {name:?}"));
        }
        check_text("variable", value)?;
        total += value.len();
    }
    if total > MAX_TEXT {
        return Err("the variables are too long".into());
    }
    Ok(())
}

/// A plain file or program name: one path component, nothing to mistake for a flag.
fn check_file_name(what: &str, name: &str) -> Check {
    let ok = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with(['.', '-'])
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if ok {
        Ok(())
    } else {
        Err(format!("invalid {what} {name:?}"))
    }
}

/// A command line's arguments: any text (each is one element, never split
/// by a shell), within limits.
fn check_argv(argv: &[String]) -> Check {
    if argv.len() > 512 {
        return Err("too many arguments".into());
    }
    let mut total = 0;
    for arg in argv {
        if arg.contains('\0') {
            return Err("invalid argument".into());
        }
        check_text("argument", arg)?;
        total += arg.len();
    }
    if total > MAX_TEXT * 2 {
        return Err("the command line is too long".into());
    }
    Ok(())
}

/// A harness's own variables: Stithy's (`STITHY_*`, not those the runner
/// sets itself) and folders (`*_DIR`, as `PI_CODING_AGENT_DIR`), never ones
/// that change how programs run (`PATH`, `LD_PRELOAD`, ...).
fn check_harness_env(env: &[(String, String)]) -> Check {
    if env.len() > 32 {
        return Err("too many variables".into());
    }
    for (name, value) in env {
        let stithy = name.starts_with("STITHY_")
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && ![
                "STITHY_SANDBOX_ARGS",
                "STITHY_SESSION_ID",
                "STITHY_HOOK_URL",
                "STITHY_AGENT_URL",
                "STITHY_HOOK_TOKEN",
                "STITHY_ATTACHMENTS_DIR",
            ]
            .contains(&name.as_str());
        let folder = stithy_core::shared_env_var(name) && name.ends_with("_DIR") && !name.starts_with("XDG_");
        if !(stithy || folder) || value.contains('\0') {
            return Err(format!("invalid variable {name:?}"));
        }
        check_text("variable", value)?;
    }
    Ok(())
}

/// What a harness opens in the sandbox: absolute paths, never `/` itself.
fn check_harness_paths(paths: &SandboxPaths) -> Check {
    for path in paths.read.iter().chain(&paths.write).chain(&paths.make) {
        check_path("harness folder", path)?;
        if path.parent().is_none() {
            return Err("invalid harness folder /".into());
        }
    }
    if paths.make.iter().any(|p| !paths.write.contains(p)) {
        return Err("a harness folder to make must be one it writes".into());
    }
    for name in &paths.kept_tmp {
        check_file_name("kept folder", name)?;
    }
    Ok(())
}

/// The longest command the helper runs.
const MAX_COMMAND: usize = 64 * 1024;

/// Settings the helper takes from the system config, not from the daemon.
#[derive(Debug, Clone)]
pub struct Rules {
    /// Agents may only work below these (all of the account's directories when empty).
    pub project_roots: Vec<PathBuf>,
    /// Whether the account runs its user's own commands (`commands` in its `runner.toml`).
    pub commands: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            project_roots: Vec::new(),
            commands: true,
        }
    }
}

impl Rules {
    fn check_cwd(&self, cwd: &Path) -> Check {
        check_path("working directory", cwd)?;
        let real = cwd
            .canonicalize()
            .map_err(|e| format!("can't use {} as working directory: {e}", cwd.display()))?;
        if !real.is_dir() {
            return Err(format!("{} is not a directory", cwd.display()));
        }
        if !self.project_roots.is_empty()
            && !self
                .project_roots
                .iter()
                .filter_map(|r| r.canonicalize().ok())
                .any(|root| real.starts_with(root))
        {
            return Err(format!("{} is outside the allowed project roots", cwd.display()));
        }
        Ok(())
    }

    /// A launch as the daemon built it from the harness's adapter. Which
    /// program it starts is checked where it is found (only the account's
    /// own harness programs, see `Confinement`); here, its shape.
    fn check_launch(&self, launch: &Launch) -> Check {
        check_terminal(&launch.terminal)?;
        if launch.terminal != format!("stithy-{}", launch.session_id.0.simple()) {
            return Err("the terminal does not belong to the session".into());
        }
        check_api_base(&launch.api_base)?;
        check_token(&launch.token)?;
        self.check_cwd(&launch.cwd)?;
        check_argv(&launch.argv)?;
        check_harness_env(&launch.env)?;
        check_harness_paths(&launch.harness_paths)?;
        if launch.assets.len() > 8 {
            return Err("too many harness files".into());
        }
        for asset in &launch.assets {
            check_file_name("harness file", &asset.name)?;
            check_text("harness file", &asset.content)?;
            if !asset.sha256.is_empty()
                && (asset.sha256.len() != 64 || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err("invalid harness file hash".into());
            }
        }
        if launch.label.chars().count() > 300 || launch.label.chars().any(|c| c.is_control() && c != '\t') {
            return Err("invalid label".into());
        }
        if launch.sandbox.enabled {
            launch.sandbox.check()?;
            self.check_cwd(&launch.sandbox.project_root)?;
        }
        Ok(())
    }

    /// A shell is the account's own: only where it starts, its label and
    /// the task's variables come from the daemon.
    fn check_shell(&self, shell: &ShellLaunch) -> Check {
        check_terminal(&shell.terminal)?;
        self.check_cwd(&shell.cwd)?;
        if shell.label.chars().count() > 300 || shell.label.chars().any(|c| c.is_control() && c != '\t') {
            return Err("invalid label".into());
        }
        if shell.env.len() > 16 {
            return Err("too many variables".into());
        }
        for (name, value) in &shell.env {
            let plain = name.starts_with("STITHY_")
                && name
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && name != "STITHY_SANDBOX_ARGS";
            if !plain {
                return Err(format!("invalid variable {name:?}"));
            }
            check_text("variable", value)?;
        }
        if shell.sandbox.enabled {
            shell.sandbox.check()?;
            self.check_cwd(&shell.sandbox.project_root)?;
        }
        Ok(())
    }

    fn check_commands_allowed(&self) -> Check {
        if self.commands {
            Ok(())
        } else {
            Err("this runner doesn't run workflows' and automations' own commands \
                 (commands = false in its runner.toml)"
                .into())
        }
    }

    fn check_job(&self, job: &CommandJob) -> Check {
        self.check_commands_allowed()?;
        check_command(&job.command)?;
        self.check_cwd(&job.cwd)?;
        check_variables(&job.env, 64)?;
        check_text("input", &job.stdin)?;
        if job.timeout_secs == 0 || job.timeout_secs > u64::from(MAX_COMMAND_MINUTES) * 60 {
            return Err("invalid timeout".into());
        }
        if job.sandbox.enabled {
            job.sandbox.check()?;
            self.check_cwd(&job.sandbox.project_root)?;
        }
        Ok(())
    }

    /// Checks a request before the helper acts on it.
    pub fn check(&self, request: &Request) -> Check {
        match request {
            Request::Identity | Request::Version | Request::Labels | Request::SandboxStatus => Ok(()),
            Request::Setup | Request::Env => Ok(()),
            Request::FindProgram { name } => check_file_name("program", name),
            Request::RunProgram { run } => {
                check_path("program", &run.program)?;
                check_argv(&run.args)?;
                check_harness_env(&run.env)?;
                if run.timeout_secs == 0 || run.timeout_secs > 120 {
                    return Err("invalid timeout".into());
                }
                Ok(())
            }
            Request::ReadFile { path, .. } => check_path("file", path),
            Request::ListDir { path } => check_path("folder", path),
            Request::Exists { terminal }
            | Request::Kill { terminal }
            | Request::SendKey { terminal, .. }
            | Request::Capture { terminal, .. }
            | Request::AttachArgv { terminal }
            | Request::ScrollsByLine { terminal } => check_terminal(terminal),
            Request::SendText { terminal, text, .. } => {
                check_terminal(terminal)?;
                check_text("text", text)
            }
            Request::Attach { terminal, cols, rows } => {
                check_terminal(terminal)?;
                if !(10..=500).contains(cols) || !(5..=300).contains(rows) {
                    return Err("invalid terminal size".into());
                }
                Ok(())
            }
            Request::Launch { launch } => self.check_launch(launch),
            Request::OpenShell { shell } => self.check_shell(shell),
            Request::PutAttachment { name, data, .. } => {
                check_attachment_name(name)?;
                if data.len() > MAX_ATTACHMENT_PART.div_ceil(3) * 4 {
                    return Err("the attachment part is too large".into());
                }
                Ok(())
            }
            Request::RemoveAttachments { .. } | Request::Converse { .. } => Ok(()),
            Request::Git { git } => {
                git.check()?;
                self.check_cwd(git.cwd())
            }
            Request::RunJob { job } => self.check_job(job),
            Request::RunCommand { cwd, command } => {
                self.check_commands_allowed()?;
                check_command(command)?;
                self.check_cwd(cwd)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::SessionId;

    use super::*;

    fn launch(dir: &Path) -> Launch {
        let session_id = SessionId::new();
        Launch {
            terminal: format!("stithy-{}", session_id.0.simple()),
            harness: stithy_core::HarnessId::PI,
            cwd: dir.to_owned(),
            session_id,
            api_base: "http://127.0.0.1:7420/api".into(),
            token: "a".repeat(43),
            label: "demo#1\tpi\tFix it".into(),
            argv: vec![
                "/home/ada/.local/bin/pi".into(),
                "-e".into(),
                "/home/ada/.local/state/stithy/pi/stithy-extension.ts".into(),
                "--".into(),
                "--dangerously-skip-permissions; rm -rf ~".into(),
            ],
            env: vec![
                ("STITHY_PI_MODE".into(), "plan".into()),
                ("PI_CODING_AGENT_DIR".into(), "/home/ada/.pi/agent".into()),
            ],
            harness_paths: SandboxPaths {
                write: vec!["/home/ada/.pi/agent".into()],
                kept_tmp: vec!["jiti".into()],
                ..SandboxPaths::default()
            },
            assets: vec![stithy_core::LaunchAsset {
                name: "stithy-extension.ts".into(),
                content: "export default () => {}".into(),
                binary: false,
                sha256: String::new(),
            }],
            sandbox: Default::default(),
            conversation: false,
        }
    }

    fn check(rules: &Rules, launch: Launch) -> Check {
        rules.check(&Request::Launch {
            launch: Box::new(launch),
        })
    }

    #[test]
    fn terminal_names() {
        assert!(check_terminal(&format!("stithy-{}", "0a".repeat(16))).is_ok());
        for bad in [
            "stithy-",
            "stithy-x",
            "main",
            "stithy-0A0A0A0A0A0A0A0A0A0A0A0A0A0A0A0A",
            "stithy-00000000000000000000000000000000;x",
            "=stithy-00000000000000000000000000000000",
        ] {
            assert!(check_terminal(bad).is_err(), "{bad}");
        }
        let rules = Rules::default();
        assert!(
            rules
                .check(&Request::Kill {
                    terminal: "personal".into()
                })
                .is_err()
        );
        assert!(
            rules
                .check(&Request::Attach {
                    terminal: format!("stithy-{}", "1".repeat(32)),
                    cols: 0,
                    rows: 40
                })
                .is_err()
        );
    }

    #[test]
    fn launches_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        let repo = projects.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let rules = Rules {
            project_roots: vec![projects.clone()],
            ..Rules::default()
        };
        // Arguments are only ever one argv element each; their content is free.
        assert_eq!(check(&rules, launch(&repo)), Ok(()));

        type Change<'a> = Box<dyn Fn(&mut Launch) + 'a>;
        let cases: Vec<(&str, Change)> = vec![
            ("outside the roots", Box::new(|l| l.cwd = dir.path().to_owned())),
            ("dot-dot", Box::new(|l| l.cwd = repo.join("../../"))),
            ("relative", Box::new(|l| l.cwd = "repo".into())),
            ("missing", Box::new(|l| l.cwd = projects.join("nope"))),
            (
                "remote API",
                Box::new(|l| l.api_base = "http://evil.example:80/api".into()),
            ),
            (
                "https API",
                Box::new(|l| l.api_base = "https://127.0.0.1:7420/api".into()),
            ),
            ("API path", Box::new(|l| l.api_base = "http://127.0.0.1:7420/x".into())),
            ("short token", Box::new(|l| l.token = "abc".into())),
            ("token chars", Box::new(|l| l.token = format!("{};id", "a".repeat(30)))),
            ("label", Box::new(|l| l.label = "a\nb".into())),
            (
                "other terminal",
                Box::new(|l| l.terminal = format!("stithy-{}", "f".repeat(32))),
            ),
            ("NUL argument", Box::new(|l| l.argv.push("a\0b".into()))),
            ("too many arguments", Box::new(|l| l.argv = vec!["x".into(); 600])),
            ("PATH", Box::new(|l| l.env.push(("PATH".into(), "/tmp".into())))),
            (
                "LD_PRELOAD",
                Box::new(|l| l.env.push(("LD_PRELOAD".into(), "/tmp/x.so".into()))),
            ),
            (
                "another session's token",
                Box::new(|l| l.env.push(("STITHY_HOOK_TOKEN".into(), "x".into()))),
            ),
            (
                "sandbox arguments",
                Box::new(|l| l.env.push(("STITHY_SANDBOX_ARGS".into(), "/tmp/x".into()))),
            ),
            (
                "XDG folder",
                Box::new(|l| l.env.push(("XDG_RUNTIME_DIR".into(), "/tmp".into()))),
            ),
            (
                "relative harness folder",
                Box::new(|l| l.harness_paths.write.push(".ssh".into())),
            ),
            (
                "harness folder dot-dot",
                Box::new(|l| l.harness_paths.read.push("/home/ada/.pi/../.ssh".into())),
            ),
            ("the root", Box::new(|l| l.harness_paths.write.push("/".into()))),
            (
                "made but not written",
                Box::new(|l| l.harness_paths.make.push("/home/ada/x".into())),
            ),
            (
                "kept folder path",
                Box::new(|l| l.harness_paths.kept_tmp.push("../x".into())),
            ),
            ("asset path", Box::new(|l| l.assets[0].name = "../../.bashrc".into())),
            ("hidden asset", Box::new(|l| l.assets[0].name = ".bashrc".into())),
        ];
        for (what, change) in cases {
            let mut l = launch(&repo);
            change(&mut l);
            assert!(check(&rules, l).is_err(), "{what} was accepted");
        }

        // Without configured roots any existing directory of the account works.
        assert_eq!(check(&Rules::default(), launch(dir.path())), Ok(()));
    }

    #[test]
    fn commands_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        let repo = projects.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let rules = Rules {
            project_roots: vec![projects.clone()],
            ..Rules::default()
        };
        let job = |f: &dyn Fn(&mut CommandJob)| {
            let mut job = CommandJob {
                cwd: repo.clone(),
                command: "make test | tee \"$STITHY_OUTPUT\"".into(),
                env: vec![("STITHY_TASK_TITLE".into(), "$(rm -rf ~)".into())],
                stdin: "input".into(),
                timeout_secs: 600,
                sandbox: Default::default(),
            };
            f(&mut job);
            rules.check(&Request::RunJob { job: Box::new(job) })
        };
        // The command is shell code as its author wrote it; values are only data.
        assert_eq!(job(&|_| {}), Ok(()));
        assert!(job(&|j| j.command = "  ".into()).is_err());
        assert!(job(&|j| j.command = "a\0b".into()).is_err());
        assert!(job(&|j| j.command = "x".repeat(MAX_COMMAND + 1)).is_err());
        assert!(job(&|j| j.cwd = dir.path().to_owned()).unwrap_err().contains("outside"));
        assert!(job(&|j| j.timeout_secs = 0).is_err());
        assert!(job(&|j| j.timeout_secs = 24 * 3600).is_err());
        for name in [
            "PATH",
            "LD_PRELOAD",
            "STITHY_OUTPUT",
            "STITHY_SANDBOX_ARGS",
            "STITHY_lower",
            "GIT_DIR",
        ] {
            assert!(
                job(&|j| j.env.push((name.into(), "x".into()))).is_err(),
                "{name} must be refused"
            );
        }
        assert!(job(&|j| j.env = (0..65).map(|i| (format!("STITHY_V{i}"), String::new())).collect()).is_err());

        let short = |cwd: &Path, command: &str| {
            rules.check(&Request::RunCommand {
                cwd: cwd.to_owned(),
                command: command.into(),
            })
        };
        assert_eq!(short(&repo, "gh pr create --fill"), Ok(()));
        assert!(short(dir.path(), "gh pr create --fill").is_err());

        // An admin can turn commands off for all accounts.
        let off = Rules {
            commands: false,
            ..rules.clone()
        };
        let refused = off.check(&Request::RunCommand {
            cwd: repo.clone(),
            command: "true".into(),
        });
        assert!(refused.unwrap_err().contains("commands = false"));
    }

    #[test]
    fn requests_parse_strictly() {
        let id = "0".repeat(32);
        let req: Request = serde_json::from_str(&format!(
            r#"{{"op":"send_text","terminal":"stithy-{id}","text":"hi","submit":true}}"#
        ))
        .unwrap();
        assert!(Rules::default().check(&req).is_ok());
        // There is no way to name a program or an argv.
        assert!(serde_json::from_str::<Request>(r#"{"op":"exec","argv":["sh"]}"#).is_err());
        let read = |path: &str| Request::ReadFile {
            path: path.into(),
            max_bytes: 1024,
        };
        assert!(
            Rules::default()
                .check(&read("/home/ada/.claude/projects/p/s.jsonl"))
                .is_ok()
        );
        assert!(
            Rules::default()
                .check(&read("/home/ada/.claude/../.ssh/id_ed25519"))
                .is_err()
        );
        assert!(Rules::default().check(&read("s.jsonl")).is_err());
        let find = |name: &str| Request::FindProgram { name: name.into() };
        assert!(Rules::default().check(&find("claude")).is_ok());
        for bad in ["/bin/sh", "../sh", "-c", ""] {
            assert!(Rules::default().check(&find(bad)).is_err(), "{bad}");
        }
        let run = |f: &dyn Fn(&mut ProgramRun)| {
            let mut run = ProgramRun {
                program: "/home/ada/.local/bin/omp".into(),
                args: vec!["models".into(), "--json".into()],
                env: vec![("PI_CODING_AGENT_DIR".into(), "/home/ada/.omp/agent".into())],
                timeout_secs: 30,
                ..Default::default()
            };
            f(&mut run);
            Rules::default().check(&Request::RunProgram { run: Box::new(run) })
        };
        assert_eq!(run(&|_| {}), Ok(()));
        assert!(run(&|r| r.program = "omp".into()).is_err());
        assert!(run(&|r| r.timeout_secs = 3600).is_err());
        assert!(run(&|r| r.env.push(("LD_PRELOAD".into(), "x".into()))).is_err());
        let put = |name: &str, data: String| Request::PutAttachment {
            session: SessionId::new(),
            name: name.into(),
            offset: 0,
            data,
        };
        assert!(Rules::default().check(&put("shot.png", "AAAA".into())).is_ok());
        assert!(Rules::default().check(&put("../shot.png", "AAAA".into())).is_err());
        assert!(
            Rules::default()
                .check(&put("big", "A".repeat(MAX_ATTACHMENT_PART / 3 * 4 + 8)))
                .is_err()
        );
    }

    #[test]
    fn frames_round_trip() {
        let mut bytes = Frame::Input(b"ls\r".to_vec()).encode();
        bytes.extend(Frame::Resize { cols: 120, rows: 40 }.encode());
        let mut reader = bytes.as_slice();
        assert!(matches!(Frame::read(&mut reader).unwrap(), Some(Frame::Input(d)) if d == b"ls\r"));
        assert!(matches!(
            Frame::read(&mut reader).unwrap(),
            Some(Frame::Resize { cols: 120, rows: 40 })
        ));
        assert!(Frame::read(&mut reader).unwrap().is_none());
        let mut huge = vec![0u8];
        huge.extend((MAX_FRAME as u32 + 1).to_be_bytes());
        assert!(Frame::read(&mut huge.as_slice()).is_err());
    }
}
