//! What a harness plugin may reach in its agents' accounts: the folders and
//! files it was allowed (`~/.claude`, `$CLAUDE_CONFIG_DIR`) and the programs
//! (`claude`). A [`FencedIo`] holds every account call of the harness, and
//! every file the daemon reads for it, to that.

use std::path::{Component, Path, PathBuf};

use crate::paths::{home, path_var};
use crate::plugin::Permissions;
use crate::runner::{AccountEnv, AccountIo, ProgramOutput, ProgramRun, RunnerError, RunnerResult};
use crate::sandbox::SandboxPaths;

/// What a harness was allowed in the accounts its agents run as.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fence {
    /// Places as granted: `~/x`, `$VAR`, `$VAR/x` or `/x`.
    pub files: Vec<String>,
    /// Program names, found on the account's PATH.
    pub programs: Vec<String>,
}

impl Fence {
    /// What a grant allows.
    pub fn of(granted: &Permissions) -> Self {
        Self {
            files: granted.files.clone(),
            programs: granted.programs.clone(),
        }
    }

    /// The granted places in an account: a variable that isn't set (or not
    /// to an absolute path) gives none.
    pub fn roots(&self, env: &AccountEnv) -> Vec<PathBuf> {
        self.files.iter().filter_map(|f| expand(f, env)).collect()
    }

    pub fn allows_program(&self, name: &str) -> bool {
        self.programs.iter().any(|p| p == name)
    }

    /// Whether `path` is in a granted place: absolute, without `.` or `..`.
    pub fn allows_path(&self, env: &AccountEnv, path: &Path) -> bool {
        plain(path) && self.roots(env).iter().any(|root| path.starts_with(root))
    }

    /// Only the paths in granted places.
    pub fn sandbox_paths(&self, env: &AccountEnv, paths: SandboxPaths) -> SandboxPaths {
        let keep =
            |list: Vec<PathBuf>| -> Vec<PathBuf> { list.into_iter().filter(|p| self.allows_path(env, p)).collect() };
        SandboxPaths {
            read: keep(paths.read),
            write: keep(paths.write),
            make: keep(paths.make),
            kept_tmp: paths
                .kept_tmp
                .into_iter()
                .filter(|name| !name.is_empty() && !name.contains(['/', '\\']) && name != ".." && name != ".")
                .collect(),
        }
    }
}

/// Absolute, and no part is `.` or `..`.
fn plain(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
}

/// `~/x`, `$VAR`, `$VAR/x` or `/x` in an account.
pub fn expand(place: &str, env: &AccountEnv) -> Option<PathBuf> {
    let path = if let Some(rest) = place.strip_prefix("~/") {
        home(env)?.join(rest)
    } else if let Some(var) = place.strip_prefix('$') {
        let (name, rest) = var.split_once('/').unwrap_or((var, ""));
        let base = path_var(env, name)?;
        if rest.is_empty() { base } else { base.join(rest) }
    } else {
        PathBuf::from(place)
    };
    // Never the whole home or the whole disk, whatever a variable says.
    let whole = path.parent().is_none() || home(env).is_some_and(|h| h == path);
    (plain(&path) && !whole).then_some(path)
}

/// A place of harnesses' files a person's runner lets Stithy read in an
/// account, and which files in it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum FilePlace {
    /// Every file in it: `~/.claude`.
    Any(String),
    /// Only the files whose names match one of `files`, where `*` stands
    /// for anything: `{ place = "~/.claude", files = ["*.jsonl", "settings.json"] }`.
    Matching { place: String, files: Vec<String> },
}

impl FilePlace {
    pub fn place(&self) -> &str {
        match self {
            Self::Any(place) | Self::Matching { place, .. } => place,
        }
    }

    /// A file of this name in it may be read.
    pub fn admits(&self, name: &str) -> bool {
        match self {
            Self::Any(_) => true,
            Self::Matching { files, .. } => files.iter().any(|f| name_matches(f, name)),
        }
    }
}

/// `name` is `pattern`, where each `*` stands for anything (also nothing).
pub fn name_matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// Whether `place` is one a harness may ask for: `~/x`, `$VAR`, `$VAR/x` or
/// `/x`, without `.`, `..` or wildcards, and not a whole home or disk.
pub fn check_place(place: &str) -> Result<(), String> {
    let bad = || {
        Err(format!(
            "“{place}” isn't a place a harness can ask for (e.g. ~/.claude, $CLAUDE_CONFIG_DIR or /opt/tool)"
        ))
    };
    if place.contains(['*', '?', '\\']) || place.contains("//") || place.ends_with('/') {
        return bad();
    }
    let rest = if let Some(rest) = place.strip_prefix("~/") {
        rest
    } else if let Some(var) = place.strip_prefix('$') {
        let (name, rest) = var.split_once('/').unwrap_or((var, ""));
        let name_ok = !name.is_empty()
            && name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !name_ok || name == "HOME" && rest.is_empty() {
            return bad();
        }
        rest
    } else if let Some(rest) = place.strip_prefix('/') {
        if rest.is_empty() {
            return bad();
        }
        rest
    } else {
        return bad();
    };
    if rest.split('/').any(|part| part == "." || part == "..") || (place.starts_with("~/") && rest.is_empty()) {
        return bad();
    }
    Ok(())
}

/// Whether `name` is a program name a harness can ask for: no path.
pub fn check_program(name: &str) -> Result<(), String> {
    if name.is_empty() || name.contains(['/', '\\', ' ']) || name.starts_with('.') {
        Err(format!("“{name}” isn't a program name (e.g. claude)"))
    } else {
        Ok(())
    }
}

/// An account as a fenced harness sees it.
pub struct FencedIo<'a> {
    io: &'a dyn AccountIo,
    fence: &'a Fence,
}

impl<'a> FencedIo<'a> {
    pub fn new(io: &'a dyn AccountIo, fence: &'a Fence) -> Self {
        Self { io, fence }
    }

    async fn check_path(&self, path: &Path) -> RunnerResult<()> {
        if self.fence.allows_path(&self.io.env().await, path) {
            Ok(())
        } else {
            Err(RunnerError::Invalid(format!(
                "{} isn't in a place the harness was allowed (its page in the marketplace)",
                path.display()
            )))
        }
    }
}

#[async_trait::async_trait]
impl AccountIo for FencedIo<'_> {
    async fn env(&self) -> AccountEnv {
        self.io.env().await
    }

    async fn find_program(&self, name: &str) -> Option<PathBuf> {
        if self.fence.allows_program(name) {
            self.io.find_program(name).await
        } else {
            None
        }
    }

    /// Only a granted program, as the account finds it.
    async fn run_program(&self, run: &ProgramRun) -> RunnerResult<ProgramOutput> {
        let name = run.program.file_name().map(|n| n.to_string_lossy().into_owned());
        let allowed = match name {
            Some(name) if self.fence.allows_program(&name) => {
                run.program == Path::new(&name) || self.io.find_program(&name).await.is_some_and(|p| p == run.program)
            }
            _ => false,
        };
        if !allowed {
            return Err(RunnerError::Invalid(format!(
                "{} isn't a program the harness was allowed (its page in the marketplace)",
                run.program.display()
            )));
        }
        self.io.run_program(run).await
    }

    async fn read_file(&self, path: &Path, max_bytes: u64) -> RunnerResult<Option<String>> {
        self.check_path(path).await?;
        self.io.read_file(path, max_bytes).await
    }

    async fn list_dir(&self, path: &Path) -> RunnerResult<Vec<String>> {
        self.check_path(path).await?;
        self.io.list_dir(path).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_match_patterns() {
        assert!(name_matches("*.jsonl", "chat.jsonl"));
        assert!(name_matches("*.meta.json", "agent-1.meta.json"));
        assert!(!name_matches("*.meta.json", "x.json"));
        assert!(name_matches("settings.json", "settings.json"));
        assert!(!name_matches("settings.json", "my-settings.json"));
        assert!(name_matches("a*b*c", "abc"));
        assert!(name_matches("a*b*c", "a-b-c"));
        assert!(!name_matches("a*b*c", "a-c-b"));
        assert!(name_matches("*", ".credentials.json"));
        let place = FilePlace::Matching {
            place: "~/.claude".into(),
            files: vec!["*.jsonl".into()],
        };
        assert!(place.admits("x.jsonl") && !place.admits(".credentials.json"));
        assert!(FilePlace::Any("~/.claude".into()).admits(".credentials.json"));
    }

    fn env() -> AccountEnv {
        AccountEnv::from([
            ("HOME".into(), "/home/me".into()),
            ("CLAUDE_CONFIG_DIR".into(), "/srv/claude".into()),
            ("EMPTY".into(), String::new()),
            ("ROOT".into(), "/".into()),
        ])
    }

    fn fence(files: &[&str]) -> Fence {
        Fence {
            files: files.iter().map(|s| (*s).to_owned()).collect(),
            programs: vec!["claude".into()],
        }
    }

    #[test]
    fn places_expand_in_the_account_and_never_to_everything() {
        let env = env();
        assert_eq!(expand("~/.claude", &env), Some("/home/me/.claude".into()));
        assert_eq!(expand("$CLAUDE_CONFIG_DIR", &env), Some("/srv/claude".into()));
        assert_eq!(expand("$CLAUDE_CONFIG_DIR/x", &env), Some("/srv/claude/x".into()));
        assert_eq!(expand("$UNSET", &env), None);
        assert_eq!(expand("$EMPTY", &env), None);
        assert_eq!(expand("$ROOT", &env), None);
        assert_eq!(expand("$HOME", &env), None);
        assert_eq!(expand("/opt/tool", &env), Some("/opt/tool".into()));
    }

    #[test]
    fn a_path_must_be_inside_a_granted_place() {
        let env = env();
        let f = fence(&["~/.claude", "$CLAUDE_CONFIG_DIR", "~/.claude.json"]);
        assert!(f.allows_path(&env, Path::new("/home/me/.claude/projects/a.jsonl")));
        assert!(f.allows_path(&env, Path::new("/home/me/.claude.json")));
        assert!(f.allows_path(&env, Path::new("/srv/claude/settings.json")));
        assert!(!f.allows_path(&env, Path::new("/home/me/.claude/../.ssh/id_ed25519")));
        assert!(!f.allows_path(&env, Path::new("/home/me/.claudex")));
        assert!(!f.allows_path(&env, Path::new("/home/me/.ssh")));
        assert!(!f.allows_path(&env, Path::new(".claude/x")));
    }

    #[test]
    fn asked_places_and_programs_are_checked() {
        for ok in [
            "~/.claude",
            "$CLAUDE_CONFIG_DIR",
            "$XDG_DATA_HOME/stithy/demo",
            "/opt/tool",
            "$HOME/.x",
        ] {
            assert!(check_place(ok).is_ok(), "{ok}");
        }
        for bad in [
            "~", "~/", "$HOME", "/", "relative", "~/a/../b", "~/*", "$lower", "~/a/", "$",
        ] {
            assert!(check_place(bad).is_err(), "{bad}");
        }
        assert!(check_program("claude").is_ok());
        assert!(check_program("/usr/bin/claude").is_err());
        assert!(check_program("").is_err());
    }

    #[test]
    fn sandbox_paths_keep_only_granted_places() {
        let env = env();
        let f = fence(&["~/.claude"]);
        let paths = f.sandbox_paths(
            &env,
            SandboxPaths {
                read: vec!["/etc".into()],
                write: vec!["/home/me/.claude".into(), "/home/me".into()],
                make: vec!["/home/me/.claude/x".into()],
                kept_tmp: vec!["jiti".into(), "../x".into()],
            },
        );
        assert!(paths.read.is_empty());
        assert_eq!(paths.write, [PathBuf::from("/home/me/.claude")]);
        assert_eq!(paths.make, [PathBuf::from("/home/me/.claude/x")]);
        assert_eq!(paths.kept_tmp, ["jiti"]);
    }
}
