//! Agents in a bubblewrap sandbox: they see the system read-only, can change
//! only their worktree (and their harness's own config), and can't read the
//! home directory, other projects or Stithy's data. The network stays open.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// What the daemon decides about a session's sandbox; the runner turns it
/// into paths in the account the agent runs as ([`SandboxSpec`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxPolicy {
    pub enabled: bool,
    /// The agent may not change its worktree (a read-only library agent).
    pub read_only_worktree: bool,
    /// The repository the worktree belongs to: its root, seen read-only.
    pub project_root: PathBuf,
    /// The repository's git directory, writable for commits.
    pub git_dir: PathBuf,
    /// Places to hide besides the home directories: Stithy's data, other projects.
    pub hide: Vec<PathBuf>,
    /// Paths relative to the home directory the agent may read.
    pub home_read: Vec<String>,
    /// Paths relative to the home directory the agent may change.
    pub home_write: Vec<String>,
}

impl SandboxPolicy {
    /// Checks paths a runner for another account takes from the daemon.
    pub fn check(&self) -> Result<(), String> {
        for path in [&self.project_root, &self.git_dir].into_iter().chain(&self.hide) {
            if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err(format!("invalid sandbox path {}", path.display()));
            }
        }
        for rel in self.home_read.iter().chain(&self.home_write) {
            check_home_path(rel)?;
        }
        Ok(())
    }
}

/// A path inside the home directory: relative, without `..`.
pub fn check_home_path(rel: &str) -> Result<(), String> {
    let path = Path::new(rel);
    if rel.is_empty() || path.is_absolute() || path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!(
            "{rel:?} must be a path inside the home directory, like .config/gh"
        ));
    }
    Ok(())
}

/// Whether a runner can sandbox agents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SandboxStatus {
    pub available: bool,
    /// bubblewrap's version.
    pub version: Option<String>,
    /// Why not, when it isn't available.
    pub problem: Option<String>,
}

/// Why an agent runs without a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Unsandboxed {
    /// The server's config turns it off.
    Server,
    /// The project's settings turn it off.
    Project,
    /// Its library agent is never sandboxed.
    Agent,
    /// bubblewrap isn't working and the sandbox isn't required.
    Unavailable,
}

impl Unsandboxed {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Project => "project",
            Self::Agent => "agent",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Server, Self::Project, Self::Agent, Self::Unavailable]
            .into_iter()
            .find(|u| u.as_str() == s)
    }
}

/// A project's sandbox settings, over the server's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ProjectSandbox {
    pub enabled: bool,
    /// More paths in the home directory agents may read, e.g. `.ssh` for pushing.
    #[serde(default)]
    pub home_read: Vec<String>,
    /// More paths in the home directory agents may change, e.g. `.cache`.
    #[serde(default)]
    pub home_write: Vec<String>,
}

impl Default for ProjectSandbox {
    fn default() -> Self {
        Self {
            enabled: true,
            home_read: Vec::new(),
            home_write: Vec::new(),
        }
    }
}

/// Files a harness needs inside the sandbox, besides the worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SandboxPaths {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    /// Folders of `write` made when missing (the harness writes into them,
    /// and the sandbox can only open what exists).
    pub make: Vec<PathBuf>,
    /// Folders in the sandbox's `/tmp` (which starts empty) kept from one
    /// session to the next, e.g. `jiti`: compile caches that make starting
    /// slow when they start empty.
    pub kept_tmp: Vec<String>,
}

/// Everything about one sandbox, as absolute paths in the agent's account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxSpec {
    pub home: PathBuf,
    /// Where the agent starts: its worktree.
    pub worktree: PathBuf,
    pub read_only_worktree: bool,
    pub project_root: PathBuf,
    pub git_dir: PathBuf,
    /// Hidden (empty) unless opened again below.
    pub hide: Vec<PathBuf>,
    /// Opened read-only: programs, Stithy's files for the session, allowed home paths.
    pub read: Vec<PathBuf>,
    /// Opened read-write: the harness's config, allowed home paths.
    pub write: Vec<PathBuf>,
    /// Folders of the account seen read-write elsewhere in the sandbox, as
    /// (the account's folder, where the agent sees it): `/tmp`'s kept folders.
    pub mounts: Vec<(PathBuf, PathBuf)>,
}

/// Folders hidden in every sandbox: where people keep their files.
pub const HIDDEN_ALWAYS: &[&str] = &["/home", "/root", "/run/user", "/tmp", "/var/tmp"];

/// bubblewrap's arguments, before `--` and the command. Later mounts cover
/// earlier ones, so it hides first and opens what's needed after.
pub fn sandbox_args(spec: &SandboxSpec) -> Vec<String> {
    args_hiding(spec, |path| path.is_dir(), |path| path.exists())
}

/// [`sandbox_args`], given which folders exist (only those can be hidden) and
/// which paths the account can see. bubblewrap's `-try` skips a missing path
/// but gives up on one it may not look at, like a folder in another account's
/// home on the daemon's PATH, so those are left out.
fn args_hiding(spec: &SandboxSpec, is_dir: impl Fn(&Path) -> bool, visible: impl Fn(&Path) -> bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "--die-with-parent",
        "--unshare-all",
        "--share-net",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
    ]
    .map(str::to_owned)
    .to_vec();
    let mut push = |flag: &str, path: &Path| {
        let p = path.to_string_lossy().into_owned();
        args.push(flag.to_owned());
        args.push(p.clone());
        if flag != "--tmpfs" {
            args.push(p);
        }
    };
    let hidden: Vec<PathBuf> = HIDDEN_ALWAYS
        .iter()
        .map(PathBuf::from)
        .chain(std::iter::once(spec.home.clone()))
        .chain(spec.hide.iter().cloned())
        .collect();
    for path in &hidden {
        if is_dir(path) {
            push("--tmpfs", path);
        }
    }
    // Everything else is visible (read-only) anyway.
    for path in spec.read.iter().filter(|p| hidden.iter().any(|h| p.starts_with(h))) {
        if visible(path) {
            push("--ro-bind-try", path);
        }
    }
    for path in spec.write.iter().filter(|p| visible(p)) {
        push("--bind-try", path);
    }
    push("--ro-bind-try", &spec.project_root);
    push("--bind-try", &spec.git_dir);
    // Git runs hooks and reads config outside the sandbox too: those stay read-only.
    push("--ro-bind-try", &spec.git_dir.join("hooks"));
    push("--ro-bind-try", &spec.git_dir.join("config"));
    push(
        if spec.read_only_worktree { "--ro-bind" } else { "--bind" },
        &spec.worktree,
    );
    // Into the hidden /tmp; bubblewrap makes the mount points.
    for (from, to) in spec.mounts.iter().filter(|(from, _)| is_dir(from)) {
        args.extend(["--bind".to_owned(), from.to_string_lossy().into_owned()]);
        args.push(to.to_string_lossy().into_owned());
    }
    args.push("--chdir".to_owned());
    args.push(spec.worktree.to_string_lossy().into_owned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> SandboxSpec {
        SandboxSpec {
            home: "/home/ada".into(),
            worktree: "/home/ada/src/app/.stithy/worktrees/task-1".into(),
            read_only_worktree: false,
            project_root: "/home/ada/src/app".into(),
            git_dir: "/home/ada/src/app/.git".into(),
            hide: vec!["/var/lib/stithy".into()],
            read: vec![
                "/home/ada/.local/bin".into(),
                "/home/ada/.gitconfig".into(),
                "/usr/bin".into(),
            ],
            write: vec!["/home/ada/.claude".into(), "/home/ada/.claude.json".into()],
            mounts: vec![("/home/ada/.cache/stithy/sandbox-tmp/jiti".into(), "/tmp/jiti".into())],
        }
    }

    fn position(args: &[String], flag: &str, path: &str) -> usize {
        args.windows(2)
            .position(|w| w[0] == flag && w[1] == path)
            .unwrap_or_else(|| panic!("no {flag} {path} in {args:?}"))
    }

    #[test]
    fn hides_first_then_opens() {
        // As on a machine with these folders (a build sandbox may have no /home).
        let args = args_hiding(&spec(), |_| true, |_| true);
        let joined = args.join(" ");
        assert!(joined.starts_with("--die-with-parent --unshare-all --share-net --cap-drop ALL --ro-bind / /"));
        let hide_home = position(&args, "--tmpfs", "/home");
        let claude = position(&args, "--bind-try", "/home/ada/.claude");
        let project = position(&args, "--ro-bind-try", "/home/ada/src/app");
        let git = position(&args, "--bind-try", "/home/ada/src/app/.git");
        let hooks = position(&args, "--ro-bind-try", "/home/ada/src/app/.git/hooks");
        let worktree = position(&args, "--bind", "/home/ada/src/app/.stithy/worktrees/task-1");
        let hide_tmp = position(&args, "--tmpfs", "/tmp");
        let cache = position(&args, "--bind", "/home/ada/.cache/stithy/sandbox-tmp/jiti");
        assert_eq!(args[cache + 2], "/tmp/jiti");
        assert!(hide_home < claude && claude < project && project < git && git < hooks && hooks < worktree);
        assert!(hide_tmp < cache);
        assert!(joined.ends_with("--chdir /home/ada/src/app/.stithy/worktrees/task-1"));
        // Folders that aren't hidden are visible already: no need to open them.
        assert!(!joined.contains("/usr/bin"));

        let mut ro = spec();
        ro.read_only_worktree = true;
        let args = args_hiding(&ro, |_| true, |_| true);
        position(&args, "--ro-bind", "/home/ada/src/app/.stithy/worktrees/task-1");
    }

    #[test]
    fn policy_paths_are_checked() {
        let ok = SandboxPolicy {
            enabled: true,
            project_root: "/srv/app".into(),
            git_dir: "/srv/app/.git".into(),
            home_read: vec![".ssh".into(), ".config/gh".into()],
            ..Default::default()
        };
        assert!(ok.check().is_ok());
        for bad in ["/etc", "../x", ".ssh/../../etc", ""] {
            let mut policy = ok.clone();
            policy.home_write = vec![bad.into()];
            assert!(policy.check().is_err(), "{bad}");
        }
        let mut policy = ok;
        policy.hide = vec!["relative".into()];
        assert!(policy.check().is_err());
    }
}
