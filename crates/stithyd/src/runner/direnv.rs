//! A project's environment from direnv: its `.envrc` (also what `devenv
//! init` writes, `use devenv`). An agent, a workflow's command or a terminal
//! in a worktree with one starts under `direnv exec`, outside its sandbox:
//! the environment is loaded once, when it starts, and every command the
//! agent runs has it.
//!
//! direnv runs only what was allowed (`direnv allow`), and allowing is per
//! path. A task's new worktree is allowed when its `.envrc` is the same as
//! the project's, which is allowed there; one that differs (or a project
//! whose `.envrc` isn't allowed) starts without it, and the log says why.

use std::path::{Path, PathBuf};

use tokio::process::Command;

/// What `direnv status --json` says of the `.envrc` it finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Allowed {
    Yes,
    No,
    Denied,
}

/// The direnv program, and (in tests) the folder it keeps what is allowed in.
struct Direnv {
    program: PathBuf,
    data_home: Option<PathBuf>,
}

impl Direnv {
    /// direnv in `dir`, without the daemon's own direnv state (it may have
    /// been started in a shell where one was loaded).
    fn command(&self, dir: &Path) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.current_dir(dir).kill_on_drop(true);
        for key in stithy_core::terminal::daemon_only_env() {
            cmd.env_remove(key);
        }
        if let Some(data) = &self.data_home {
            cmd.env("XDG_DATA_HOME", data);
        }
        cmd
    }

    async fn allowed(&self, dir: &Path) -> Option<Allowed> {
        let out = self.command(dir).args(["status", "--json"]).output().await.ok()?;
        let status: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
        let found = status.pointer("/state/foundRC")?;
        // Only the `.envrc` of this folder: one further up is another project's.
        if Path::new(found.get("path")?.as_str()?) != dir.join(".envrc") {
            return None;
        }
        match found.get("allowed")?.as_u64()? {
            0 => Some(Allowed::Yes),
            2 => Some(Allowed::Denied),
            _ => Some(Allowed::No),
        }
    }

    /// Whether the project's own `.envrc` is allowed and reads the same.
    async fn same_as_allowed(&self, envrc: &Path, project_root: &Path) -> bool {
        let (Ok(ours), Ok(theirs)) = (
            tokio::fs::read(envrc).await,
            tokio::fs::read(project_root.join(".envrc")).await,
        ) else {
            return false;
        };
        ours == theirs && self.allowed(project_root).await == Some(Allowed::Yes)
    }

    async fn exec_prefix(&self, cwd: &Path, project_root: &Path) -> Option<Vec<String>> {
        let envrc = cwd.join(".envrc");
        let mut state = self.allowed(cwd).await;
        if state == Some(Allowed::No) && cwd != project_root && self.same_as_allowed(&envrc, project_root).await {
            match self.command(cwd).arg("allow").arg(cwd).output().await {
                Ok(out) if out.status.success() => state = self.allowed(cwd).await,
                Ok(out) => {
                    tracing::warn!(dir = %cwd.display(), error = %String::from_utf8_lossy(&out.stderr).trim(), "direnv allow failed")
                }
                Err(e) => tracing::warn!(dir = %cwd.display(), error = %e, "direnv allow failed"),
            }
        }
        if state != Some(Allowed::Yes) {
            tracing::info!(dir = %cwd.display(), "the .envrc there isn't allowed (direnv allow): starting without it");
            return None;
        }
        Some(vec![
            self.program.to_string_lossy().into_owned(),
            "exec".to_owned(),
            cwd.to_string_lossy().into_owned(),
        ])
    }
}

/// The words to put before a command line that starts in `cwd`, for it to
/// get the environment of the `.envrc` there; `None` without one, without
/// direnv, or when it isn't allowed.
pub async fn exec_prefix(direnv: Option<PathBuf>, cwd: &Path) -> Option<Vec<String>> {
    if !tokio::fs::try_exists(cwd.join(".envrc")).await.unwrap_or(false) {
        return None;
    }
    let Some(program) = direnv else {
        tracing::info!(dir = %cwd.display(), "the folder has an .envrc, but direnv isn't installed: starting without it");
        return None;
    };
    let project_root = main_worktree(cwd).await.unwrap_or_else(|| cwd.to_owned());
    Direnv {
        program,
        data_home: None,
    }
    .exec_prefix(cwd, &project_root)
    .await
}

/// The repository's main checkout, of which `cwd` may be a worktree.
async fn main_worktree(cwd: &Path) -> Option<PathBuf> {
    let out = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(cwd)
        .output()
        .await
        .ok()
        .filter(|o| o.status.success())?;
    let common = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    common.parent().map(Path::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_worktree_with_the_projects_allowed_envrc_is_allowed_and_loaded() {
        let path = std::env::var("PATH").unwrap_or_default();
        let Some(program) = crate::runner::paths::find_program("direnv", &path, &[]) else {
            eprintln!("direnv isn't installed: skipped");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let direnv = Direnv {
            program,
            data_home: Some(tmp.path().join("data")),
        };
        let root = tmp.path().join("app");
        let tree = root.join(".stithy/worktrees/task-1");
        let other = root.join(".stithy/worktrees/task-2");
        for (dir, envrc) in [(&root, "hello"), (&tree, "hello"), (&other, "changed")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(".envrc"), format!("export GREETING={envrc}\n")).unwrap();
        }
        let allow = |dir: &Path| {
            let ok = std::process::Command::new(&direnv.program)
                .args(["allow", "."])
                .current_dir(dir)
                .env("XDG_DATA_HOME", direnv.data_home.as_ref().unwrap())
                .status()
                .unwrap();
            assert!(ok.success());
        };

        // Not allowed in the project: not in a worktree either.
        assert_eq!(direnv.exec_prefix(&tree, &root).await, None);

        // Allowed in the project: the same .envrc in a worktree is allowed and loaded, a changed one isn't.
        allow(&root);
        let prefix = direnv.exec_prefix(&tree, &root).await.expect("allowed");
        assert_eq!(prefix[1..], ["exec".to_owned(), tree.to_string_lossy().into_owned()]);
        let out = std::process::Command::new(&prefix[0])
            .args(&prefix[1..])
            .args(["sh", "-c", "echo $GREETING"])
            .env("XDG_DATA_HOME", direnv.data_home.as_ref().unwrap())
            .env_remove("DIRENV_DIFF")
            .env_remove("DIRENV_DIR")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
        assert_eq!(direnv.exec_prefix(&other, &root).await, None);
        assert_eq!(direnv.exec_prefix(&root, &root).await.map(|p| p.len()), Some(3));
    }
}
