//! Runs agents as the current process's account: the daemon's (the default),
//! or its person's when this is a connected runner (`stithyd runner connect`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use stithy_core::runner::ASSET_MISSING;
use stithy_core::{
    AccountEnv, AccountIo, CommandJob, CommandOutput, GitOp, HarnessId, Identity, JobOutput, Launch, LaunchAsset,
    MAX_ATTACHMENT_BYTES, MAX_READ_BYTES, ProgramOutput, ProgramRun, Runner, RunnerError, RunnerResult, RunnerSetup,
    SandboxSpec, SandboxStatus, SessionId, ShellLaunch, TerminalHost, check_attachment_name, sandbox_args,
};

use crate::services::plugins::sha256_hex;

/// Extra limits for a person's runner, which acts for them on the
/// server's request.
#[derive(Debug, Clone, Default)]
pub struct Confinement {
    /// Directories added to PATH for the agents (e.g. `~/.local/bin`).
    pub extra_path: Vec<PathBuf>,
    /// The harness programs the daemon may start and run, by name; each
    /// only as found here (on PATH and `extra_path`).
    pub programs: Vec<String>,
    /// The harnesses' places the daemon may read conversations, sub-agents'
    /// notes and settings in, and which files there: `~/.claude`,
    /// `$CLAUDE_CONFIG_DIR` (a variable only where the account sets it).
    pub files: Vec<stithy_core::fence::FilePlace>,
}

pub struct LocalRunner {
    host: Arc<dyn TerminalHost>,
    /// The stithyd binary, for the hook and MCP commands.
    exe: String,
    /// Where harness assets are written, one folder per harness.
    asset_dir: PathBuf,
    confinement: Option<Confinement>,
    /// The shell of terminals on tasks, over the account's login shell.
    shell: Option<String>,
    /// Variables of its own for a harness program, by its name or path.
    program_env: BTreeMap<String, BTreeMap<String, String>>,
}

/// The agent's command line: behind Stithy's chat bridge what follows it.
fn agent_argv<'a>(argv: &'a [String], exe: &str) -> Vec<&'a String> {
    match (argv.first(), argv.get(1).map(String::as_str)) {
        (Some(first), Some("acp-bridge")) if first == exe => argv.iter().skip_while(|a| *a != "--").skip(1).collect(),
        _ => argv.iter().collect(),
    }
}

impl LocalRunner {
    pub fn new(host: Arc<dyn TerminalHost>, exe: String, asset_dir: PathBuf) -> Self {
        Self {
            host,
            exe,
            asset_dir,
            confinement: None,
            shell: None,
            program_env: BTreeMap::new(),
        }
    }

    /// `argv` under the project's environment when `cwd` has an `.envrc`
    /// direnv may load: loaded once, outside the sandbox ([`super::direnv`]).
    async fn with_project_env(&self, argv: Vec<String>, cwd: &Path) -> Vec<String> {
        match super::direnv::exec_prefix(self.find("direnv"), cwd).await {
            Some(mut prefix) => {
                prefix.extend(argv);
                prefix
            }
            None => argv,
        }
    }

    /// `program` as the account finds it: on PATH, then in the extra folders.
    fn find(&self, program: &str) -> Option<PathBuf> {
        let path = std::env::var("PATH").unwrap_or_default();
        let extra = self.confinement.as_ref().map_or(&[][..], |c| &c.extra_path[..]);
        crate::runner::paths::find_program(program, &path, extra)
    }

    /// Under confinement, `program` must be one of the harness programs as
    /// found here, or (for the demo agents) stithyd itself.
    fn check_program(&self, program: &str, then: Option<&str>) -> RunnerResult<()> {
        let Some(confinement) = &self.confinement else {
            return Ok(());
        };
        let demo = program == self.exe && matches!(then, Some("demo-agent" | "acp-demo-agent"));
        let found = confinement
            .programs
            .iter()
            .any(|name| program == name || self.find(name).is_some_and(|p| p == Path::new(program)));
        if demo || found {
            Ok(())
        } else {
            Err(RunnerError::Invalid(format!(
                "{program} is not a harness program of this account"
            )))
        }
    }

    /// Under confinement, files are read only in the harnesses' places, and
    /// there only the files each admits: conversations, sub-agents' notes
    /// and settings.
    fn check_readable(&self, path: &Path, dir: bool) -> RunnerResult<Option<PathBuf>> {
        let Ok(real) = path.canonicalize() else { return Ok(None) };
        if self.confinement.is_none() {
            return Ok(Some(real));
        }
        let name = real
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let env = crate::runner::paths::process_env();
        let admitted = self.confinement.as_ref().is_some_and(|c| {
            c.files.iter().any(|place| {
                stithy_core::fence::expand(place.place(), &env)
                    .and_then(|dir| dir.canonicalize().ok())
                    .is_some_and(|d| real.starts_with(d) && (dir || place.admits(&name)))
            })
        });
        if admitted {
            Ok(Some(real))
        } else {
            Err(RunnerError::Invalid(format!(
                "{} is not a harness's file",
                path.display()
            )))
        }
    }

    /// Writes a harness's assets into its folder, unless they are there
    /// already; one sent by its hash alone must be (else [`ASSET_MISSING`]).
    /// A component among them (`.wasm`) is compiled once, into the cache its
    /// bridge reads ([`stithy_plugin_host::bridge::warm`]).
    async fn write_assets(&self, harness: &HarnessId, assets: &[LaunchAsset]) -> RunnerResult<()> {
        let dir = self.asset_dir.join(harness.as_str());
        let assets = assets.to_vec();
        blocking(move || -> RunnerResult<()> {
            use base64::Engine as _;
            let failed = |e: String| RunnerError::Failed(anyhow::anyhow!("writing the harness's files: {e}"));
            for asset in assets {
                let path = dir.join(&asset.name);
                let here = std::fs::read(&path).ok();
                let bytes = if asset.content.is_empty() && !asset.sha256.is_empty() {
                    match here.as_deref().filter(|b| sha256_hex(b) == asset.sha256) {
                        Some(bytes) => bytes.to_vec(),
                        None => return Err(RunnerError::Invalid(format!("{ASSET_MISSING}: {}", asset.name))),
                    }
                } else if asset.binary {
                    base64::engine::general_purpose::STANDARD
                        .decode(&asset.content)
                        .map_err(|e| failed(format!("{} isn't base64: {e}", asset.name)))?
                } else {
                    asset.content.into_bytes()
                };
                if !asset.sha256.is_empty() && sha256_hex(&bytes) != asset.sha256 {
                    return Err(RunnerError::Invalid(format!("{} isn't the file it says", asset.name)));
                }
                if here.as_deref() != Some(&bytes[..]) {
                    std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string()))?;
                    std::fs::write(&path, &bytes).map_err(|e| failed(e.to_string()))?;
                }
                if asset.name.ends_with(".wasm")
                    && let Err(e) = stithy_plugin_host::bridge::warm(&bytes, &dir.join(crate::acp_bridge::COMPILED))
                {
                    tracing::warn!(file = %path.display(), error = %e, "compiling the harness's translator ahead failed");
                }
            }
            Ok(())
        })
        .await?
    }

    /// `program`'s own variables when it starts: its name or path names them.
    pub fn with_program_env(mut self, env: BTreeMap<String, BTreeMap<String, String>>) -> Self {
        self.program_env = env;
        self
    }

    /// The variables this runner sets for `program` (a path, as found here).
    fn program_env(&self, program: &str) -> Vec<(String, String)> {
        let base = Path::new(program).file_name().and_then(|n| n.to_str());
        self.program_env
            .iter()
            .filter(|(name, _)| {
                name.as_str() == program
                    || Some(name.as_str()) == base
                    || self.find(name).is_some_and(|p| p == Path::new(program))
            })
            .flat_map(|(_, vars)| vars.iter().map(|(k, v)| (k.clone(), v.clone())))
            .collect()
    }

    /// Terminals on tasks run `shell` instead of the account's login shell.
    pub fn with_shell(mut self, shell: Option<String>) -> Self {
        self.shell = shell.filter(|s| !s.trim().is_empty());
        self
    }

    /// The session's sandbox in this account: its home, the programs on PATH,
    /// the harness's files and the policy's paths.
    fn sandbox_spec(&self, launch: &Launch, session_files: impl Iterator<Item = PathBuf>) -> SandboxSpec {
        let policy = &launch.sandbox;
        let argv = &launch.argv;
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/nonexistent"));
        let harness = launch.harness_paths.clone();
        let mut read: Vec<PathBuf> = Vec::new();
        // Programs: PATH (with the runner's extra folders), stithyd for hooks
        // and MCP, and the harness wherever it is installed.
        let path = std::env::var_os("PATH").unwrap_or_default();
        read.extend(std::env::split_paths(&path));
        if let Some(confinement) = &self.confinement {
            read.extend(confinement.extra_path.iter().cloned());
        }
        for program in [
            Some(self.exe.as_str()),
            agent_argv(argv, &self.exe).first().map(|a| a.as_str()),
        ]
        .into_iter()
        .flatten()
        {
            let found = if program.contains('/') {
                Some(PathBuf::from(program))
            } else {
                self.find(program)
            };
            if let Some(found) = found {
                read.extend(found.parent().map(Path::to_path_buf));
                if let Ok(real) = std::fs::canonicalize(&found) {
                    read.extend(real.parent().map(Path::to_path_buf));
                }
            }
        }
        read.extend(harness.read);
        if !launch.assets.is_empty() {
            read.push(self.asset_dir.join(launch.harness.as_str()));
        }
        read.extend(session_files);
        read.extend(policy.home_read.iter().map(|p| home.join(p)));
        let mut write = harness.write;
        write.extend(policy.home_write.iter().map(|p| home.join(p)));
        read.retain(|p| p.is_absolute());
        read.dedup();
        let mounts = stithy_core::paths::sandbox_tmp_root(&crate::runner::paths::process_env())
            .map(|root| {
                harness
                    .kept_tmp
                    .iter()
                    .map(|name| (root.join(name), Path::new("/tmp").join(name)))
                    .collect()
            })
            .unwrap_or_default();
        SandboxSpec {
            home,
            worktree: launch.cwd.clone(),
            read_only_worktree: policy.read_only_worktree,
            project_root: policy.project_root.clone(),
            git_dir: policy.git_dir.clone(),
            hide: policy.hide.clone(),
            read,
            write,
            mounts,
        }
    }

    pub fn confined(mut self, confinement: Confinement) -> Self {
        self.confinement = Some(confinement);
        self
    }
}

/// The account's login shell: its passwd entry's, else `$SHELL`, else `sh`.
fn login_shell() -> String {
    nix::unistd::User::from_uid(nix::unistd::getuid())
        .ok()
        .flatten()
        .map(|u| u.shell)
        .filter(|s| s.is_absolute() && s.exists())
        .map(|s| s.to_string_lossy().into_owned())
        .or_else(|| std::env::var("SHELL").ok().filter(|s| s.starts_with('/')))
        .unwrap_or_else(|| "/bin/sh".to_owned())
}

/// Writes bubblewrap's arguments for the session, NUL-separated (`--args`).
async fn write_sandbox_args(session: SessionId, args: &[String]) -> RunnerResult<PathBuf> {
    write_sandbox_args_in(&session.0.simple().to_string(), args).await
}

/// Writes bubblewrap's arguments into the session folder `key`.
async fn write_sandbox_args_in(key: &str, args: &[String]) -> RunnerResult<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let dir = stithy_core::paths::kits_root(&crate::runner::paths::process_env())
        .map(|root| root.join(key))
        .ok_or_else(|| RunnerError::Invalid("the account has no home directory".into()))?;
    let file = dir.join("sandbox.args");
    let mut content = Vec::new();
    for arg in args {
        content.extend_from_slice(arg.as_bytes());
        content.push(0);
    }
    let target = file.clone();
    blocking(move || -> std::io::Result<()> {
        use std::io::Write;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&target)?;
        out.write_all(&content)
    })
    .await?
    .map_err(|e| RunnerError::Failed(anyhow::anyhow!("writing the sandbox's arguments: {e}")))?;
    Ok(file)
}

/// Whether bubblewrap is installed and can make a sandbox here (user namespaces may be off).
fn probe_sandbox() -> SandboxStatus {
    if !cfg!(target_os = "linux") {
        return SandboxStatus {
            available: false,
            version: None,
            problem: Some("the sandbox (bubblewrap) needs Linux: here agents run without it".into()),
        };
    }
    let Some(bwrap) = crate::runner::paths::find_program("bwrap", &std::env::var("PATH").unwrap_or_default(), &[])
    else {
        return SandboxStatus {
            available: false,
            version: None,
            problem: Some("bubblewrap (bwrap) is not installed".into()),
        };
    };
    let version = std::process::Command::new(&bwrap)
        .arg("--version")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    let run = std::process::Command::new(&bwrap)
        .args([
            "--ro-bind",
            "/",
            "/",
            "--unshare-all",
            "--share-net",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--",
            "true",
        ])
        .output();
    match run {
        Ok(out) if out.status.success() => SandboxStatus {
            available: true,
            version,
            problem: None,
        },
        Ok(out) => SandboxStatus {
            available: false,
            version,
            problem: Some(format!(
                "bubblewrap can't make a sandbox here: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
        },
        Err(e) => SandboxStatus {
            available: false,
            version,
            problem: Some(format!("running bubblewrap failed: {e}")),
        },
    }
}

/// The session's attachments directory in this account.
/// The folder of a conversation's holder, which holds its socket.
/// Short: a socket's path has to fit in 108 bytes. In the account's runtime
/// folder, else in a folder of its own in /tmp.
pub fn conversation_dir(session: SessionId) -> PathBuf {
    let root = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(|| std::env::temp_dir().join(format!("stithy-{}", nix::unistd::getuid())));
    root.join("stithy-acp").join(session.0.simple().to_string())
}

/// The socket of a conversation's holder.
pub fn conversation_socket(session: SessionId) -> PathBuf {
    conversation_dir(session).join("s.sock")
}

/// Makes the holder's folder, readable by the account only; refuses one
/// someone else made.
fn make_conversation_dir(session: SessionId) -> RunnerResult<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    let dir = conversation_dir(session);
    let me = nix::unistd::getuid().as_raw();
    let mut ancestors: Vec<&Path> = dir.ancestors().take(3).collect();
    ancestors.reverse();
    // The runtime folder (or /tmp's folder of the account's), then Stithy's, then the session's.
    // Made first, checked when it is there already: another session (or daemon) may make the
    // same folder between a look and the making.
    for d in ancestors {
        match std::fs::DirBuilder::new().mode(0o700).create(d) {
            Ok(()) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(RunnerError::Failed(anyhow::anyhow!("making {}: {e}", d.display()))),
        }
        let meta = std::fs::symlink_metadata(d)
            .map_err(|e| RunnerError::Failed(anyhow::anyhow!("reading {}: {e}", d.display())))?;
        if meta.uid() != me || !meta.is_dir() {
            return Err(RunnerError::Invalid(format!("{} isn't the account's own", d.display())));
        }
        if meta.mode() & 0o077 != 0 {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| RunnerError::Failed(anyhow::anyhow!("making {} private: {e}", d.display())))?;
        }
    }
    Ok(dir)
}

/// Connects to a conversation's holder: lines in and out over its socket.
pub async fn converse_at(socket: &Path) -> RunnerResult<stithy_core::ConversationPipe> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

    let stream = tokio::net::UnixStream::connect(socket)
        .await
        .map_err(|e| RunnerError::Invalid(format!("the agent isn't running ({e})")))?;
    let (read, mut write) = stream.into_split();
    let (in_tx, incoming) = tokio::sync::mpsc::unbounded_channel();
    let (outgoing, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        let mut lines = tokio::io::BufReader::new(read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if in_tx.send(line).is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        while let Some(line) = out_rx.recv().await {
            let sent = async {
                write.write_all(line.as_bytes()).await?;
                write.write_all(b"\n").await?;
                write.flush().await
            }
            .await;
            if sent.is_err() {
                break;
            }
        }
        let _ = write.shutdown().await;
    });
    Ok(stithy_core::ConversationPipe { incoming, outgoing })
}

fn attachments_dir(session: SessionId) -> RunnerResult<PathBuf> {
    stithy_core::paths::attachments_root(&crate::runner::paths::process_env())
        .map(|root| root.join(session.0.simple().to_string()))
        .ok_or_else(|| RunnerError::Invalid("the account has no home directory".into()))
}

/// Writes part of an attachment: creates the file at offset 0 (readable by
/// the account only), appends to it otherwise.
fn write_attachment(dir: &Path, name: &str, offset: u64, data: &[u8]) -> RunnerResult<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    check_attachment_name(name).map_err(RunnerError::Invalid)?;
    if offset + data.len() as u64 > MAX_ATTACHMENT_BYTES {
        return Err(RunnerError::Invalid(format!("{name} is too large")));
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| RunnerError::Failed(anyhow::anyhow!("creating {}: {e}", dir.display())))?;
    let path = dir.join(name);
    let mut options = std::fs::OpenOptions::new();
    options
        .write(true)
        .mode(0o600)
        .custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits());
    if offset == 0 {
        options.create(true).truncate(true);
    } else {
        options.append(true);
    }
    let mut file = options
        .open(&path)
        .map_err(|e| RunnerError::Failed(anyhow::anyhow!("opening {}: {e}", path.display())))?;
    let len = file.metadata().map_err(|e| RunnerError::Failed(e.into()))?.len();
    if len != offset {
        return Err(RunnerError::Conflict(format!("{name} has {len} bytes, not {offset}")));
    }
    file.write_all(data)
        .map_err(|e| RunnerError::Failed(anyhow::anyhow!("writing {}: {e}", path.display())))?;
    Ok(path)
}

/// The account this process runs as, from the password database.
pub fn current_identity() -> RunnerResult<Identity> {
    let uid = nix::unistd::geteuid();
    let user = nix::unistd::User::from_uid(uid)
        .map_err(|e| RunnerError::Failed(anyhow::anyhow!("looking up uid {uid}: {e}")))?
        .ok_or_else(|| RunnerError::Invalid(format!("uid {uid} has no account")))?;
    Ok(Identity {
        user: user.name,
        uid: uid.as_raw(),
        home: user.dir,
    })
}

/// `safe.directory` for the agent's git: its worktree and the repository it
/// belongs to are owned by several accounts in a shared project.
/// Passed as `GIT_CONFIG_*`, so only the agent's own processes trust them.
pub fn git_safe_directories(cwd: &Path) -> Vec<(String, String)> {
    let mut dirs = vec![cwd.to_path_buf()];
    // A linked worktree's `.git` file points at `<common dir>/worktrees/<name>`.
    if let Ok(text) = std::fs::read_to_string(cwd.join(".git"))
        && let Some(gitdir) = text.trim().strip_prefix("gitdir:")
    {
        let gitdir = cwd.join(gitdir.trim());
        if let Some(common) = gitdir.parent().and_then(Path::parent) {
            dirs.push(common.to_path_buf());
            if common.file_name().is_some_and(|n| n == ".git")
                && let Some(main) = common.parent()
            {
                dirs.push(main.to_path_buf());
            }
        }
    }
    let mut env = vec![("GIT_CONFIG_COUNT".to_owned(), dirs.len().to_string())];
    for (i, dir) in dirs.iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{i}"), "safe.directory".into()));
        env.push((format!("GIT_CONFIG_VALUE_{i}"), dir.to_string_lossy().into_owned()));
    }
    env
}

/// How long a git operation or a workflow's command may take.
const COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);
/// What is kept of a command's output.
const MAX_COMMAND_OUTPUT: usize = 64 * 1024;

impl LocalRunner {
    /// The environment of commands run for the account: like its agents'.
    fn command_env(&self, cwd: &Path) -> Vec<(String, String)> {
        let mut env = Vec::new();
        if let Some(confinement) = &self.confinement {
            env.extend(git_safe_directories(cwd));
            if !confinement.extra_path.is_empty() {
                let current = std::env::var_os("PATH").unwrap_or_default();
                let dirs = std::env::split_paths(&current).chain(confinement.extra_path.iter().cloned());
                if let Ok(path) = std::env::join_paths(dirs) {
                    env.push(("PATH".into(), path.to_string_lossy().into_owned()));
                }
            }
        }
        env
    }
}

/// Runs a program without a terminal or input, up to [`COMMAND_TIMEOUT`].
async fn run_process(
    cwd: &Path,
    program: &str,
    args: &[String],
    env: &[(String, String)],
) -> RunnerResult<CommandOutput> {
    let mut cmd = tokio::process::Command::new(program);
    // Git runs the repository's hooks: not with the daemon's settings.
    for key in stithy_core::terminal::daemon_only_env() {
        cmd.env_remove(key);
    }
    cmd.args(args)
        .current_dir(cwd)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| RunnerError::Failed(anyhow::anyhow!("running {program}: {e}")))?;
    let output = tokio::time::timeout(COMMAND_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| {
            RunnerError::Failed(anyhow::anyhow!(
                "{program} took longer than {}s",
                COMMAND_TIMEOUT.as_secs()
            ))
        })?
        .map_err(|e| RunnerError::Failed(anyhow::anyhow!("running {program}: {e}")))?;
    let mut text = String::from_utf8_lossy(&output.stdout).trim_end().to_owned();
    let err = String::from_utf8_lossy(&output.stderr);
    if !err.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(err.trim_end());
    }
    if text.len() > MAX_COMMAND_OUTPUT {
        let mut cut = MAX_COMMAND_OUTPUT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push('…');
    }
    Ok(CommandOutput {
        success: output.status.success(),
        code: output.status.code(),
        output: text,
    })
}

impl LocalRunner {
    /// A command's sandbox: the project's, with the programs on PATH, and
    /// `out_dir` for what it passes on.
    fn job_sandbox_spec(&self, job: &CommandJob, out_dir: &Path) -> SandboxSpec {
        self.plain_sandbox_spec(&job.sandbox, &job.cwd, Some(out_dir))
    }

    /// The project's sandbox around `cwd` without a harness: the programs on
    /// PATH, and `out_dir` writable when given.
    fn plain_sandbox_spec(
        &self,
        policy: &stithy_core::SandboxPolicy,
        cwd: &Path,
        out_dir: Option<&Path>,
    ) -> SandboxSpec {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/nonexistent"));
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut read: Vec<PathBuf> = std::env::split_paths(&path).collect();
        if let Some(confinement) = &self.confinement {
            read.extend(confinement.extra_path.iter().cloned());
        }
        // stithyd itself, as for agents (`stithyd mcp-call` checks knowledge).
        let exe = PathBuf::from(&self.exe);
        read.extend(exe.parent().map(Path::to_path_buf));
        if let Ok(real) = std::fs::canonicalize(&exe) {
            read.extend(real.parent().map(Path::to_path_buf));
        }
        read.extend(policy.home_read.iter().map(|p| home.join(p)));
        read.retain(|p| p.is_absolute());
        read.dedup();
        let mut write: Vec<PathBuf> = policy.home_write.iter().map(|p| home.join(p)).collect();
        write.extend(out_dir.map(Path::to_owned));
        SandboxSpec {
            home,
            worktree: cwd.to_owned(),
            read_only_worktree: false,
            project_root: policy.project_root.clone(),
            git_dir: policy.git_dir.clone(),
            hide: policy.hide.clone(),
            read,
            write,
            mounts: Vec::new(),
        }
    }
}

/// Kills a command's process group (its shell and what that started) when
/// dropped, unless it ended by itself.
struct ProcessGroup(Option<i32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pgid) = self.0.take() {
            let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pgid), nix::sys::signal::Signal::SIGKILL);
        }
    }
}

/// What is kept of a log: its end, where failures are.
fn log_tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end();
    if text.len() <= MAX_COMMAND_OUTPUT {
        return text.to_owned();
    }
    let mut cut = text.len() - MAX_COMMAND_OUTPUT;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    // From a whole line on.
    let rest = &text[cut..];
    let rest = rest.split_once('\n').map_or(rest, |(_, r)| r);
    format!("…\n{rest}")
}

/// What is kept of a result: its start.
fn head(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end();
    if text.len() <= MAX_COMMAND_OUTPUT {
        return text.to_owned();
    }
    let mut cut = MAX_COMMAND_OUTPUT;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

/// Runs a workflow's command: `stdin` in, stdout and stderr into one log as
/// they come, stdout also on its own; killed with everything it started when
/// it takes longer than `timeout` or the future is dropped (stopped).
async fn run_job_process(
    cwd: &Path,
    program: &str,
    args: &[String],
    env: &[(String, String)],
    stdin: &str,
    timeout: std::time::Duration,
) -> RunnerResult<(Option<i32>, bool, String, String)> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut cmd = tokio::process::Command::new(program);
    // The daemon's own settings (its data folder, database, ...) aren't the command's.
    for key in stithy_core::terminal::daemon_only_env() {
        cmd.env_remove(key);
    }
    cmd.args(args)
        .current_dir(cwd)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| RunnerError::Failed(anyhow::anyhow!("running {program}: {e}")))?;
    let mut group = ProcessGroup(child.id().and_then(|id| i32::try_from(id).ok()));
    let input = child.stdin.take();
    let out = child.stdout.take();
    let err = child.stderr.take();
    let log = std::sync::Mutex::new(Vec::<u8>::new());
    let stdout = std::sync::Mutex::new(Vec::<u8>::new());
    // Kept while it runs: twice what is kept in the end, so a long log stays bounded.
    let keep = |buf: &mut Vec<u8>, line: &[u8], tail: bool| {
        buf.extend_from_slice(line);
        if buf.len() > 2 * MAX_COMMAND_OUTPUT {
            if tail {
                buf.drain(..buf.len() - MAX_COMMAND_OUTPUT);
            } else {
                buf.truncate(MAX_COMMAND_OUTPUT + 4);
            }
        }
    };
    let feed = async {
        if let Some(mut input) = input {
            // A command that doesn't read its input is fine.
            let _ = input.write_all(stdin.as_bytes()).await;
        }
    };
    let read = |pipe: Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>, is_stdout: bool| {
        let (log, stdout) = (&log, &stdout);
        async move {
            let Some(pipe) = pipe else { return };
            let mut reader = BufReader::new(pipe);
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {
                        keep(&mut log.lock().expect("lock"), &line, true);
                        if is_stdout {
                            keep(&mut stdout.lock().expect("lock"), &line, false);
                        }
                    }
                }
            }
        }
    };
    let run = async {
        let (_, _, _, status) = tokio::join!(
            feed,
            read(
                out.map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
                true
            ),
            read(
                err.map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
                false
            ),
            child.wait()
        );
        status
    };
    let (code, timed_out) = match tokio::time::timeout(timeout, run).await {
        Ok(status) => {
            let status = status.map_err(|e| RunnerError::Failed(anyhow::anyhow!("running {program}: {e}")))?;
            // It ended by itself: what it left running in the background stays.
            group.0 = None;
            (status.code(), false)
        }
        Err(_) => {
            drop(group);
            (None, true)
        }
    };
    let log = log_tail(&log.into_inner().expect("lock"));
    let stdout = head(&stdout.into_inner().expect("lock"));
    Ok((code, timed_out, log, stdout))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> RunnerResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| RunnerError::Failed(e.into()))
}

/// What a program run for a harness prints at most.
const MAX_PROGRAM_OUTPUT: usize = 4 * 1024 * 1024;
/// Runs `run` with `input` on its standard input, kept open until a line
/// of its output contains `run.until` (then it is stopped), it ends, or its
/// time is up; what it printed until then.
async fn converse_with_program(run: &ProgramRun, input: &str) -> RunnerResult<ProgramOutput> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let mut child = tokio::process::Command::new(&run.program)
        .args(&run.args)
        .envs(run.env.iter().cloned())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| RunnerError::Invalid(format!("can't run {}: {e}", run.program.display())))?;
    let mut stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let timeout = std::time::Duration::from_secs(run.timeout_secs.clamp(1, 120));
    let talk = async {
        let _ = stdin.write_all(input.as_bytes()).await;
        let _ = stdin.flush().await;
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let mut out = String::new();
        while let Ok(Some(line)) = lines.next_line().await {
            if out.len() + line.len() < MAX_PROGRAM_OUTPUT {
                out.push_str(&line);
                out.push('\n');
            }
            if run.until.as_deref().is_some_and(|u| line.contains(u)) {
                return (out, true);
            }
        }
        (out, false)
    };
    let (stdout, stopped) = tokio::time::timeout(timeout, talk).await.unwrap_or_default();
    let code = if stopped {
        let _ = child.kill().await;
        None
    } else {
        drop(stdin);
        child.wait().await.ok().and_then(|s| s.code())
    };
    Ok(ProgramOutput { code, stdout })
}

#[async_trait::async_trait]
impl AccountIo for LocalRunner {
    async fn env(&self) -> AccountEnv {
        crate::runner::paths::process_env()
    }

    async fn find_program(&self, name: &str) -> Option<PathBuf> {
        self.find(name)
    }

    async fn run_program(&self, run: &ProgramRun) -> RunnerResult<ProgramOutput> {
        let program = run.program.to_string_lossy();
        self.check_program(&program, run.args.first().map(String::as_str))?;
        let mut run = run.clone();
        run.env.extend(self.program_env(&program));
        let run = &run;
        if let Some(input) = &run.input {
            return converse_with_program(run, input).await;
        }
        let mut command = tokio::process::Command::new(&run.program);
        command
            .args(&run.args)
            .envs(run.env.iter().cloned())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let timeout = std::time::Duration::from_secs(run.timeout_secs.clamp(1, 120));
        match tokio::time::timeout(timeout, command.output()).await {
            Ok(Ok(out)) => {
                let mut stdout = out.stdout;
                stdout.truncate(MAX_PROGRAM_OUTPUT);
                Ok(ProgramOutput {
                    code: out.status.code(),
                    stdout: String::from_utf8_lossy(&stdout).into_owned(),
                })
            }
            Ok(Err(e)) => Err(RunnerError::Invalid(format!(
                "can't run {}: {e}",
                run.program.display()
            ))),
            Err(_) => Ok(ProgramOutput::default()),
        }
    }

    async fn read_file(&self, path: &Path, max_bytes: u64) -> RunnerResult<Option<String>> {
        let Some(path) = self.check_readable(path, false)? else {
            return Ok(None);
        };
        let max = max_bytes.min(MAX_READ_BYTES);
        blocking(move || {
            let too_big = std::fs::metadata(&path).map_or(true, |m| !m.is_file() || m.len() > max);
            if too_big {
                return None;
            }
            std::fs::read(&path)
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        })
        .await
    }

    async fn list_dir(&self, path: &Path) -> RunnerResult<Vec<String>> {
        let Some(path) = self.check_readable(path, true)? else {
            return Ok(Vec::new());
        };
        blocking(move || {
            let mut names: Vec<String> = std::fs::read_dir(&path)
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        })
        .await
    }
}

#[async_trait::async_trait]
impl Runner for LocalRunner {
    fn host(&self) -> &Arc<dyn TerminalHost> {
        &self.host
    }

    async fn identity(&self) -> RunnerResult<Identity> {
        current_identity()
    }

    async fn setup(&self) -> RunnerResult<RunnerSetup> {
        Ok(RunnerSetup {
            exe: self.exe.clone(),
            attachments_root: stithy_core::paths::attachments_root(&crate::runner::paths::process_env()),
            asset_dir: self.asset_dir.clone(),
        })
    }

    async fn launch(&self, launch: &Launch) -> RunnerResult<()> {
        let agent = agent_argv(&launch.argv, &self.exe);
        let program = agent
            .first()
            .ok_or_else(|| RunnerError::Invalid("the command line is empty".into()))?;
        self.check_program(program, agent.get(1).map(|a| a.as_str()))?;
        let own_env = self.program_env(program);
        self.write_assets(&launch.harness, &launch.assets).await?;
        let made = launch.harness_paths.make.clone();
        blocking(move || {
            for dir in made {
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    tracing::warn!(dir = %dir.display(), "can't make a harness folder: {e}");
                }
            }
        })
        .await?;
        let attachments = attachments_dir(launch.session_id).ok();
        let mut env_extra: Vec<(String, String)> = Vec::new();
        // An ACP agent runs under its holder, which the daemon talks to.
        let (agent, holder_dir) = if launch.conversation {
            let session = launch.session_id;
            let dir = blocking(move || make_conversation_dir(session)).await??;
            let argv = crate::acp_hold::command_line(&self.exe, &conversation_socket(session), &launch.argv);
            (argv, Some(dir))
        } else {
            (launch.argv.clone(), None)
        };
        let argv = if launch.sandbox.enabled {
            let status = self.sandbox_status().await;
            if !status.available {
                return Err(RunnerError::Invalid(format!(
                    "the agent can't be sandboxed: {}. Install bubblewrap, or turn the sandbox off in the project's settings.",
                    status.problem.unwrap_or_else(|| "bubblewrap is not available".into())
                )));
            }
            // Files sent with later prompts land here: it must exist to be opened in the sandbox.
            if let Some(dir) = attachments.clone() {
                use std::os::unix::fs::DirBuilderExt;
                blocking(move || std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir))
                    .await?
                    .map_err(|e| RunnerError::Failed(anyhow::anyhow!("creating the attachments folder: {e}")))?;
            }
            let mut sandbox = self.sandbox_spec(launch, attachments.clone().into_iter());
            sandbox.write.extend(holder_dir);
            // Kept folders that can't be made start empty, as without them.
            let kept: Vec<PathBuf> = sandbox.mounts.iter().map(|(from, _)| from.clone()).collect();
            blocking(move || {
                use std::os::unix::fs::DirBuilderExt;
                for dir in kept {
                    if let Err(e) = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir) {
                        tracing::warn!(dir = %dir.display(), "can't keep a sandbox folder: {e}");
                    }
                }
            })
            .await?;
            let bwrap = self
                .find("bwrap")
                .map_or("bwrap".into(), |p| p.to_string_lossy().into_owned());
            // bubblewrap reads its arguments from a file: with them the command
            // line would outgrow what terminal multiplexers accept.
            let file = write_sandbox_args(launch.session_id, &sandbox_args(&sandbox)).await?;
            let script = r#"exec "$0" --args 3 -- "$@" 3<"$STITHY_SANDBOX_ARGS""#.to_owned();
            let mut argv = vec!["sh".to_owned(), "-c".to_owned(), script, bwrap];
            argv.extend(agent);
            env_extra.push(("STITHY_SANDBOX_ARGS".to_owned(), file.to_string_lossy().into_owned()));
            argv
        } else {
            agent
        };
        let mut env = launch.stithy_env();
        env.extend(env_extra);
        if let Some(dir) = &attachments {
            env.push(("STITHY_ATTACHMENTS_DIR".into(), dir.to_string_lossy().into_owned()));
        }
        env.extend(launch.env.iter().cloned());
        env.extend(own_env);
        if let Some(confinement) = &self.confinement {
            env.extend(git_safe_directories(&launch.cwd));
            if !confinement.extra_path.is_empty() {
                let current = std::env::var_os("PATH").unwrap_or_default();
                let dirs = std::env::split_paths(&current).chain(confinement.extra_path.iter().cloned());
                if let Ok(path) = std::env::join_paths(dirs) {
                    env.push(("PATH".into(), path.to_string_lossy().into_owned()));
                }
            }
        }
        let argv = self.with_project_env(argv, &launch.cwd).await;
        // When the agent ends, its terminal shows why for Stithy to read (reconcile).
        let argv = stithy_core::exit_wrapper(argv);
        self.host
            .create(&launch.terminal, &launch.cwd, &argv, &env)
            .await
            .map_err(|e| RunnerError::Failed(e.context("starting terminal")))?;
        if let Err(e) = self.host.set_label(&launch.terminal, &launch.label).await {
            tracing::warn!(terminal = %launch.terminal, error = %e, "labeling terminal failed");
        }
        Ok(())
    }

    async fn open_shell(&self, shell: &ShellLaunch) -> RunnerResult<()> {
        let program = self.shell.clone().unwrap_or_else(login_shell);
        let login = vec![program.clone(), "-l".to_owned()];
        let mut env = self.command_env(&shell.cwd);
        env.extend(shell.env.iter().cloned());
        // Not the daemon's own (it may have been started from another shell).
        env.push(("SHELL".to_owned(), program));
        let argv = if shell.sandbox.enabled {
            let status = self.sandbox_status().await;
            if !status.available {
                return Err(RunnerError::Invalid(format!(
                    "the terminal can't be sandboxed: {}. Install bubblewrap, or open it outside the sandbox.",
                    status.problem.unwrap_or_else(|| "bubblewrap is not available".into())
                )));
            }
            let bwrap = self
                .find("bwrap")
                .map_or("bwrap".into(), |p| p.to_string_lossy().into_owned());
            let spec = self.plain_sandbox_spec(&shell.sandbox, &shell.cwd, None);
            let key = shell.terminal.trim_start_matches("stithy-");
            let file = write_sandbox_args_in(&format!("shell-{key}"), &sandbox_args(&spec)).await?;
            // The arguments are read once, at the start: the file goes then.
            let script = r#"exec 3<"$STITHY_SANDBOX_ARGS"; rm -rf "$(dirname "$STITHY_SANDBOX_ARGS")"; exec "$0" --args 3 -- "$@""#;
            env.push(("STITHY_SANDBOX_ARGS".to_owned(), file.to_string_lossy().into_owned()));
            let mut argv = vec!["sh".to_owned(), "-c".to_owned(), script.to_owned(), bwrap];
            argv.extend(login);
            argv
        } else {
            login
        };
        let argv = self.with_project_env(argv, &shell.cwd).await;
        // When the shell exits, its terminal stays a while for Stithy to keep what it showed.
        let argv = stithy_core::shell_exit_wrapper(argv);
        self.host
            .create(&shell.terminal, &shell.cwd, &argv, &env)
            .await
            .map_err(|e| RunnerError::Failed(e.context("starting terminal")))?;
        if let Err(e) = self.host.set_label(&shell.terminal, &shell.label).await {
            tracing::warn!(terminal = %shell.terminal, error = %e, "labeling terminal failed");
        }
        Ok(())
    }

    async fn put_attachment(&self, session: SessionId, name: &str, offset: u64, data: &[u8]) -> RunnerResult<PathBuf> {
        let dir = attachments_dir(session)?;
        let (name, data) = (name.to_owned(), data.to_vec());
        blocking(move || write_attachment(&dir, &name, offset, &data)).await?
    }

    async fn sandbox_status(&self) -> SandboxStatus {
        static PROBE: tokio::sync::OnceCell<SandboxStatus> = tokio::sync::OnceCell::const_new();
        PROBE
            .get_or_init(|| async { blocking(probe_sandbox).await.unwrap_or_default() })
            .await
            .clone()
    }

    async fn git(&self, op: &GitOp) -> RunnerResult<CommandOutput> {
        op.check().map_err(RunnerError::Invalid)?;
        let mut env = self.command_env(op.cwd());
        // Never wait for a password nobody will type.
        env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
        if std::env::var_os("GIT_SSH_COMMAND").is_none() {
            env.push(("GIT_SSH_COMMAND".into(), "ssh -o BatchMode=yes".into()));
        }
        let mut out = CommandOutput {
            success: true,
            code: Some(0),
            output: String::new(),
        };
        for args in op.steps() {
            let step = run_process(op.cwd(), "git", &args, &env).await?;
            if !out.output.is_empty() && !step.output.is_empty() {
                out.output.push('\n');
            }
            out.output.push_str(&step.output);
            out.code = step.code;
            if !step.success {
                out.success = false;
                break;
            }
        }
        Ok(out)
    }

    async fn run_command(&self, cwd: &Path, command: &str) -> RunnerResult<CommandOutput> {
        let env = self.command_env(cwd);
        run_process(cwd, "sh", &["-c".to_owned(), command.to_owned()], &env).await
    }

    async fn converse(&self, session: SessionId) -> RunnerResult<stithy_core::ConversationPipe> {
        converse_at(&conversation_socket(session)).await
    }

    async fn run_job(&self, job: &CommandJob) -> RunnerResult<JobOutput> {
        use std::os::unix::fs::DirBuilderExt;

        // What it passes on goes in a folder of its own, outside the worktree
        // (the sandbox lets it through its empty /tmp).
        let dir = std::env::temp_dir().join(format!("stithy-command-{}", uuid::Uuid::now_v7().simple()));
        let made = dir.clone();
        blocking(move || std::fs::DirBuilder::new().recursive(true).mode(0o700).create(made))
            .await?
            .map_err(|e| RunnerError::Failed(anyhow::anyhow!("creating the command's folder: {e}")))?;
        // Removed however the run ends, also when it is stopped.
        struct Remove(PathBuf);
        impl Drop for Remove {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _remove = Remove(dir.clone());
        let result_file = dir.join("output");
        let mut env = self.command_env(&job.cwd);
        env.extend(job.env.iter().cloned());
        env.push(("STITHY_OUTPUT".into(), result_file.to_string_lossy().into_owned()));
        let shell = vec!["-c".to_owned(), job.command.clone()];
        let (program, args) = if job.sandbox.enabled {
            let status = self.sandbox_status().await;
            if !status.available {
                return Err(RunnerError::Invalid(format!(
                    "the command can't be sandboxed: {}. Install bubblewrap, or turn the sandbox off in the project's \
                     settings.",
                    status.problem.unwrap_or_else(|| "bubblewrap is not available".into())
                )));
            }
            let bwrap = self
                .find("bwrap")
                .map_or("bwrap".into(), |p| p.to_string_lossy().into_owned());
            let mut args = sandbox_args(&self.job_sandbox_spec(job, &dir));
            args.extend(["--".to_owned(), "sh".to_owned()]);
            args.extend(shell);
            (bwrap, args)
        } else {
            ("sh".to_owned(), shell)
        };
        let (program, args) = match self.with_project_env(vec![program], &job.cwd).await {
            mut words if words.len() > 1 => {
                let program = words.remove(0);
                words.extend(args);
                (program, words)
            }
            mut words => (words.remove(0), args),
        };
        let ran = run_job_process(
            &job.cwd,
            &program,
            &args,
            &env,
            &job.stdin,
            std::time::Duration::from_secs(job.timeout_secs),
        )
        .await;
        let result = match tokio::fs::read(&result_file).await {
            Ok(bytes) => Some(head(&bytes)),
            Err(_) => None,
        };
        let (code, timed_out, log, stdout) = ran?;
        Ok(JobOutput {
            code,
            timed_out,
            log,
            stdout,
            result,
        })
    }

    async fn remove_attachments(&self, session: SessionId) -> RunnerResult<()> {
        let dir = attachments_dir(session)?;
        blocking(move || match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(RunnerError::Failed(anyhow::anyhow!("removing {}: {e}", dir.display())))
            }
            _ => Ok(()),
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sessions that start at once share Stithy's folder of conversations: whichever makes it,
    /// the others use it (a browser test's two daemons failed with "File exists").
    #[test]
    fn conversations_made_at_once_share_their_folder() {
        let sessions: Vec<SessionId> = (0..16).map(|_| SessionId::new()).collect();
        let start = Arc::new(std::sync::Barrier::new(sessions.len()));
        let made: Vec<_> = sessions
            .iter()
            .map(|&session| {
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    make_conversation_dir(session)
                })
            })
            .collect();
        for (session, made) in sessions.iter().zip(made) {
            let dir = made.join().unwrap().unwrap();
            assert!(dir.is_dir());
            assert_eq!(dir, conversation_dir(*session));
            std::fs::remove_dir(dir).unwrap();
        }
    }

    fn job_runner() -> LocalRunner {
        let dir = tempfile::tempdir().unwrap();
        let host = Arc::new(stithy_term_tmux::TmuxHost::new("stithy-test-unused", dir.path()));
        LocalRunner::new(host, "/bin/stithyd".into(), std::env::temp_dir().join("stithy-assets"))
    }

    #[tokio::test]
    async fn harness_files_come_once_and_a_translator_is_compiled_ahead() {
        use base64::Engine as _;
        let dir = tempfile::tempdir().unwrap();
        let host = Arc::new(stithy_term_tmux::TmuxHost::new("stithy-test-unused", dir.path()));
        let runner = LocalRunner::new(host, "/bin/stithyd".into(), dir.path().join("assets"));
        let harness = HarnessId::CLAUDE;
        let wasm = stithy_plugin_dist::fixture("fixture_harness").expect("plugins/fixtures/harness is built");
        let full = LaunchAsset {
            name: "chat-bridge.wasm".into(),
            content: base64::engine::general_purpose::STANDARD.encode(wasm),
            binary: true,
            sha256: sha256_hex(wasm),
        };
        let by_hash = LaunchAsset {
            content: String::new(),
            ..full.clone()
        };
        // Named by its hash before it was ever sent: the daemon is told to send it.
        let missing = runner
            .write_assets(&harness, std::slice::from_ref(&by_hash))
            .await
            .unwrap_err();
        assert!(missing.to_string().contains(ASSET_MISSING), "{missing}");
        runner
            .write_assets(&harness, std::slice::from_ref(&full))
            .await
            .unwrap();
        let folder = dir.path().join("assets/claude");
        assert_eq!(std::fs::read(folder.join("chat-bridge.wasm")).unwrap(), wasm);
        assert!(
            std::fs::read_dir(folder.join(crate::acp_bridge::COMPILED))
                .unwrap()
                .next()
                .is_some(),
            "compiled ahead"
        );
        // Then its hash is enough.
        runner.write_assets(&harness, &[by_hash]).await.unwrap();
        // A file that isn't what its hash says is refused.
        let wrong = LaunchAsset {
            sha256: sha256_hex(b"something else"),
            ..full
        };
        assert!(runner.write_assets(&harness, &[wrong]).await.is_err());
    }

    #[tokio::test]
    async fn a_shell_starts_in_its_folder_and_lingers_when_it_exits() {
        let dir = tempfile::tempdir().unwrap();
        let socket = format!("stithy-test-sh{}", std::process::id());
        let tmux = stithy_term_tmux::TmuxHost::new(&socket, dir.path()).with_socket_dir(dir.path());
        tmux.prepare().unwrap();
        let host: Arc<dyn TerminalHost> = Arc::new(tmux);
        // A plain shell, not the developer's own: its startup files may leave
        // a folder outside their project at once (devenv's hook does).
        let runner = LocalRunner::new(
            host.clone(),
            "/bin/stithyd".into(),
            std::env::temp_dir().join("stithy-assets"),
        )
        .with_shell(Some("/bin/sh".into()));
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let name = "stithy-0123456789abcdef0123456789abcdef";
        runner
            .open_shell(&ShellLaunch {
                terminal: name.into(),
                cwd: work.clone(),
                label: "demo#task1-sh1\tshell\tFix it".into(),
                env: vec![("STITHY_TASK_NUMBER".into(), "41".into())],
                sandbox: Default::default(),
            })
            .await
            .unwrap();
        let wait = |needle: &'static str| {
            let host = host.clone();
            async move {
                for _ in 0..100 {
                    let screen = host.capture(name).await.unwrap_or_default();
                    if screen.contains(needle) {
                        return screen;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                panic!(
                    "{needle:?} never appeared: {}",
                    host.capture(name).await.unwrap_or_default()
                );
            }
        };
        host.send_text(name, "echo task-$((STITHY_TASK_NUMBER + 1)) in $(pwd)", true)
            .await
            .unwrap();
        wait("task-42 in").await;
        host.send_text(name, "exit 3", true).await.unwrap();
        let screen = wait("exited with code").await;
        assert!(stithy_core::shell_exited(&screen), "{screen}");
        // It stays, with what it showed.
        assert!(host.exists(name).await.unwrap());
        let history = host.capture_history(name).await.unwrap();
        host.kill(name).await.unwrap();
        assert!(history.contains(&format!("task-42 in {}", work.display())), "{history}");
        assert!(
            history.contains(&format!("{}3", stithy_core::SHELL_EXIT_LINE)),
            "{history}"
        );
    }

    fn job(cwd: &Path, command: &str) -> CommandJob {
        CommandJob {
            cwd: cwd.to_owned(),
            command: command.into(),
            env: vec![("STITHY_INPUT".into(), "from the chain".into())],
            stdin: "line one\nline two\n".into(),
            timeout_secs: 30,
            sandbox: Default::default(),
        }
    }

    #[tokio::test]
    async fn jobs_get_their_input_and_pass_a_result_on() {
        let dir = tempfile::tempdir().unwrap();
        let runner = job_runner();
        // stdout is the result unless $STITHY_OUTPUT is written; stderr only goes to the log.
        let out = runner
            .run_job(&job(dir.path(), r#"cat; echo "$STITHY_INPUT"; echo oops >&2; pwd"#))
            .await
            .unwrap();
        assert!(out.success() && out.result.is_none(), "{out:?}");
        let cwd = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!(
            out.stdout,
            format!("line one\nline two\nfrom the chain\n{}", cwd.display())
        );
        assert!(out.log.contains("oops") && out.log.contains("line two"), "{}", out.log);

        let out = runner
            .run_job(&job(
                dir.path(),
                r#"echo noise; printf 'the result' > "$STITHY_OUTPUT"; exit 4"#,
            ))
            .await
            .unwrap();
        assert_eq!(
            (out.success(), out.code, out.result.as_deref()),
            (false, Some(4), Some("the result"))
        );
        // Its folder is gone afterwards.
        let left = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("stithy-command-"))
            .filter(|e| std::fs::read_dir(e.path()).is_ok_and(|mut d| d.next().is_some()))
            .count();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn a_job_that_takes_too_long_is_killed_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let mut j = job(dir.path(), "echo started; sleep 20 & sleep 20");
        j.timeout_secs = 1;
        let begun = std::time::Instant::now();
        let out = job_runner().run_job(&j).await.unwrap();
        assert!(out.timed_out && !out.success(), "{out:?}");
        assert_eq!(out.log, "started");
        assert!(begun.elapsed() < std::time::Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_program_gets_the_variables_the_runner_sets_for_it() {
        let runner = job_runner().with_program_env(BTreeMap::from([(
            "sh".to_owned(),
            BTreeMap::from([("AGENT_KEY".to_owned(), "from-the-runner".to_owned())]),
        )]));
        let sh = runner.find_program("sh").await.expect("sh on PATH");
        let run = ProgramRun {
            program: sh,
            args: vec!["-c".into(), "echo key=$AGENT_KEY".into()],
            env: Vec::new(),
            timeout_secs: 5,
            ..Default::default()
        };
        assert_eq!(
            runner.run_program(&run).await.unwrap().stdout.trim(),
            "key=from-the-runner"
        );
        // By its name, its path or its file name; another program has none.
        assert_eq!(runner.program_env("/bin/sh").len(), 1);
        assert!(runner.program_env("/bin/bash").is_empty());
    }

    #[tokio::test]
    async fn confined_runners_start_only_harness_programs_and_read_only_harness_files() {
        let harness = tempfile::tempdir().unwrap();
        let chat = harness.path().join("chat.jsonl");
        std::fs::write(&chat, "{}\n").unwrap();
        let runner = job_runner().confined(Confinement {
            extra_path: Vec::new(),
            programs: vec!["sh".into()],
            files: vec![stithy_core::fence::FilePlace::Matching {
                place: harness.path().display().to_string(),
                files: vec!["*.jsonl".into(), "settings.json".into()],
            }],
        });
        let sh = runner.find_program("sh").await.expect("sh on PATH");
        let run = |program: PathBuf| ProgramRun {
            program,
            args: vec!["-c".into(), "echo hi".into()],
            env: Vec::new(),
            timeout_secs: 5,
            ..Default::default()
        };
        let out = runner.run_program(&run(sh)).await.unwrap();
        assert_eq!(out.stdout.trim(), "hi");
        let other = runner.find_program("env").await.expect("env on PATH");
        assert!(runner.run_program(&run(other)).await.is_err());
        assert!(runner.run_program(&run("/tmp/sh".into())).await.is_err());
        // The demo agent is stithyd itself, only as the demo agent.
        assert!(runner.check_program("/bin/stithyd", Some("demo-agent")).is_ok());
        assert!(runner.check_program("/bin/stithyd", Some("acp-demo-agent")).is_ok());
        assert!(runner.check_program("/bin/stithyd", Some("hook")).is_err());

        // Only in the places it was given, and only a harness's kinds of file.
        assert!(runner.read_file(&chat, 1024).await.unwrap().is_some());
        std::fs::write(harness.path().join(".credentials.json"), "{}").unwrap();
        assert!(
            runner
                .read_file(&harness.path().join(".credentials.json"), 1024)
                .await
                .is_err()
        );
        assert!(runner.read_file(Path::new("/etc/passwd"), 1024).await.is_err());
        assert!(runner.list_dir(Path::new("/etc")).await.is_err());
        // Missing files are just missing.
        assert_eq!(
            runner.read_file(Path::new("/nonexistent/x.jsonl"), 1024).await.unwrap(),
            None
        );
        // Unconfined, the daemon reads its own files.
        assert!(
            job_runner()
                .read_file(Path::new("/etc/passwd"), 1 << 20)
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn confined_runners_run_jobs_too() {
        // In a person's runner it is confined; its rules checked the job already.
        let dir = tempfile::tempdir().unwrap();
        let runner = job_runner().confined(Confinement::default());
        let out = runner.run_job(&job(dir.path(), "true")).await.unwrap();
        assert!(out.success(), "{out:?}");
    }

    #[tokio::test]
    async fn sandboxed_jobs_change_only_their_worktree() {
        if !probe_sandbox().available {
            eprintln!("bubblewrap can't sandbox here; skipping");
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("app");
        let other = root.path().join("other");
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let mut j = job(
            &project,
            r#"echo made > made.txt; echo x > ../other/planted; printf '%s' "$(cat)" > "$STITHY_OUTPUT""#,
        );
        j.sandbox = stithy_core::SandboxPolicy {
            enabled: true,
            read_only_worktree: false,
            project_root: project.clone(),
            git_dir: project.join(".git"),
            hide: vec![other.clone()],
            home_read: Vec::new(),
            home_write: Vec::new(),
        };
        let out = job_runner().run_job(&j).await.unwrap();
        assert_eq!(out.result.as_deref(), Some("line one\nline two"), "{out:?}");
        assert!(project.join("made.txt").exists());
        assert!(!other.join("planted").exists());
    }

    #[test]
    fn safe_directories_cover_worktree_and_repository() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("repo");
        let wt = dir.path().join("repo-wt");
        std::fs::create_dir_all(main.join(".git/worktrees/wt")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(
            wt.join(".git"),
            format!("gitdir: {}\n", main.join(".git/worktrees/wt").display()),
        )
        .unwrap();
        let env = git_safe_directories(&wt);
        let values: Vec<_> = env
            .iter()
            .filter(|(k, _)| k.starts_with("GIT_CONFIG_VALUE_"))
            .map(|(_, v)| PathBuf::from(v))
            .collect();
        assert_eq!(values, vec![wt.clone(), main.join(".git"), main.clone()]);
        assert_eq!(env[0], ("GIT_CONFIG_COUNT".into(), "3".into()));
        assert!(env.contains(&("GIT_CONFIG_KEY_2".into(), "safe.directory".into())));

        // A main checkout only trusts itself.
        assert_eq!(git_safe_directories(&main)[0].1, "1");
    }

    #[test]
    fn attachments_in_parts() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("abc");
        let path = write_attachment(&dir, "shot.png", 0, b"12").unwrap();
        assert_eq!(path, dir.join("shot.png"));
        write_attachment(&dir, "shot.png", 2, b"34").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"1234");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        // A part that doesn't continue the file, and starting over.
        assert!(matches!(
            write_attachment(&dir, "shot.png", 9, b"x"),
            Err(RunnerError::Conflict(_))
        ));
        write_attachment(&dir, "shot.png", 0, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        for bad in ["", "../x", "a/b", ".hidden", "a\nb"] {
            assert!(write_attachment(&dir, bad, 0, b"x").is_err(), "{bad:?}");
        }
        let big = vec![0u8; 16];
        assert!(write_attachment(&dir, "big", MAX_ATTACHMENT_BYTES - 8, &big).is_err());
        // Never through a symlink.
        std::os::unix::fs::symlink(root.path().join("elsewhere"), dir.join("link")).unwrap();
        assert!(write_attachment(&dir, "link", 0, b"x").is_err());
        assert!(!root.path().join("elsewhere").exists());
    }

    /// Runs `script` in a sandbox built from `spec`; its exit code and output.
    fn in_sandbox(spec: &SandboxSpec, script: &str) -> (bool, String) {
        let out = std::process::Command::new("bwrap")
            .args(sandbox_args(spec))
            .args(["--", "sh", "-c", script])
            .env("HOME", &spec.home)
            .output()
            .unwrap();
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    #[test]
    fn sandbox_keeps_agents_to_their_worktree() {
        if !probe_sandbox().available {
            eprintln!("bubblewrap can't sandbox here; skipping");
            return;
        }
        // Everything under one folder outside /tmp (the sandbox hides /tmp), like a home.
        let root = tempfile::Builder::new()
            .prefix("stithy-sandbox-")
            .tempdir_in({
                let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
                std::fs::create_dir_all(&dir).unwrap();
                dir
            })
            .unwrap();
        let r = root.path();
        let home = r.join("home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), "SECRET KEY").unwrap();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".gitconfig"),
            "[user]\n\tname = Ada\n\temail = ada@example.com\n",
        )
        .unwrap();
        let project = r.join("projects/app");
        let worktree = project.join(".stithy/worktrees/task-1");
        let data = r.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("secret.key"), "DAEMON KEY").unwrap();
        let git = |dir: &Path, args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(dir)
                    .args(args)
                    .env("HOME", &home)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        std::fs::create_dir_all(&project).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        std::fs::write(project.join("README"), "app\n").unwrap();
        git(&project, &["add", "-A"]);
        git(&project, &["commit", "-qm", "init"]);
        git(
            &project,
            &["worktree", "add", "-q", "-b", "task-1", worktree.to_str().unwrap()],
        );

        let spec = SandboxSpec {
            home: home.clone(),
            worktree: worktree.clone(),
            read_only_worktree: false,
            project_root: project.clone(),
            git_dir: project.join(".git"),
            hide: vec![data.clone(), r.join("projects")],
            // A folder in another account's home, as on the daemon's PATH:
            // left out, not the end of the sandbox (/root is root's, 0700).
            read: vec![home.join(".gitconfig"), "/root/bin".into()],
            write: vec![home.join(".claude")],
            mounts: vec![(home.join(".cache/stithy/sandbox-tmp/jiti"), "/tmp/jiti".into())],
        };
        std::fs::create_dir_all(home.join(".cache/stithy/sandbox-tmp/jiti")).unwrap();
        let p = |path: &Path| path.display().to_string();

        // /tmp starts empty, but its kept folders stay from one sandbox to the next.
        assert!(in_sandbox(&spec, "echo compiled > /tmp/jiti/ext.mjs && echo x > /tmp/scratch").0);
        let (ok, out) = in_sandbox(&spec, "cat /tmp/jiti/ext.mjs; ls /tmp");
        assert!(ok && out.contains("compiled") && !out.contains("scratch"), "{out}");

        // The worktree: write and commit.
        let (ok, out) = in_sandbox(
            &spec,
            "echo change > notes.txt && git add notes.txt && git commit -qm notes && git log --oneline | head -1",
        );
        assert!(ok && out.contains("notes"), "{out}");
        // The harness's config is writable.
        assert!(in_sandbox(&spec, &format!("touch {}/.claude/x", p(&home))).0);
        // Nothing else is: the main checkout and the system refuse writes.
        for target in [p(&project.join("README")), "/etc/planted".into()] {
            let (ok, out) = in_sandbox(&spec, &format!("echo x >> {target}"));
            assert!(!ok, "wrote {target}: {out}");
        }
        assert_eq!(std::fs::read_to_string(project.join("README")).unwrap(), "app\n");
        // The home folder is a scratch space in memory: writes there never reach the disk.
        in_sandbox(&spec, &format!("echo x > {}/planted", p(&home)));
        assert!(!home.join("planted").exists());
        // Secrets can't be read: keys in the home folder, Stithy's data.
        for secret in [home.join(".ssh/id_ed25519"), data.join("secret.key")] {
            let (_, out) = in_sandbox(&spec, &format!("cat {} 2>&1", p(&secret)));
            assert!(!out.contains("KEY"), "read {}: {out}", secret.display());
        }
        // Git can't be turned against whoever runs it outside: config and hooks stay read-only.
        let gitdir = project.join(".git");
        assert!(!in_sandbox(&spec, &format!("echo '[core] hooksPath=/x' >> {}/config", p(&gitdir))).0);
        assert!(!in_sandbox(&spec, &format!("echo 'evil' > {}/hooks/post-checkout", p(&gitdir))).0);

        // A read-only agent can't change its worktree either.
        let read_only = SandboxSpec {
            read_only_worktree: true,
            ..spec
        };
        assert!(!in_sandbox(&read_only, "touch more.txt").0);
        assert!(in_sandbox(&read_only, "cat notes.txt").0);
    }
}
