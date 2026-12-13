//! Git through the `git` CLI. Shelling out keeps the binary free of libgit2 and
//! behaves exactly like the user's own git (config, hooks, credentials).

pub mod merge;
pub mod remote;
pub mod review;
pub mod snapshot;
pub mod sync;

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Serialize;
use tokio::process::Command;
use ts_rs::TS;

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("{0} is not inside a git repository")]
    NotARepository(PathBuf),
    #[error("git {args}: {stderr}")]
    Failed { args: String, stderr: String },
    #[error("running git: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = GitError> = std::result::Result<T, E>;

/// A `git` command in `dir`, as Stithy runs them.
pub fn command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        // Reads must not rewrite the index: the file watcher would see it as a change.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    cmd
}

async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = command(dir).args(args).output().await?;
    if !output.status.success() {
        return Err(GitError::Failed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Where a repository lives and how it is laid out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Repo {
    /// The directory the user thinks of as "the project": the main working tree
    /// of a normal repository, or the folder holding a bare repository and its
    /// worktrees (`project/.bare`, `project/ws-01`, ...).
    pub root: PathBuf,
    /// The shared git directory (`.git` or the bare repository).
    pub git_dir: PathBuf,
    /// No main working tree: every checkout is a linked worktree.
    pub bare: bool,
}

impl Repo {
    /// Directory to run repository-wide git commands in.
    pub fn command_dir(&self) -> &Path {
        if self.bare { &self.git_dir } else { &self.root }
    }

    /// Where new linked worktrees go: next to the others in a bare layout,
    /// under `.stithy/worktrees/` inside a normal repository.
    pub fn worktree_path(&self, name: &str) -> PathBuf {
        if self.bare {
            self.root.join(name)
        } else {
            self.root.join(".stithy/worktrees").join(name)
        }
    }
}

/// Finds the repository that `path` belongs to. `path` may be a working tree,
/// a linked worktree, a bare repository, or a folder containing a `.bare`
/// repository (with or without a `.git` file pointing at it).
pub async fn discover(path: &Path) -> Result<Repo> {
    let common = match git(path, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).await {
        Ok(out) => PathBuf::from(out.trim()),
        Err(_) if path.join(".bare").is_dir() => path.join(".bare"),
        Err(_) => return Err(GitError::NotARepository(path.to_owned())),
    };
    let common = common.canonicalize().unwrap_or(common);
    let bare = git(&common, &["rev-parse", "--is-bare-repository"])
        .await
        .is_ok_and(|out| out.trim() == "true");
    let parent = common.parent().unwrap_or(&common).to_owned();
    let root = if bare {
        // `project/.bare` or `project/repo.git`: the project is the folder around it.
        parent
    } else if common.file_name().is_some_and(|n| n == ".git") {
        parent
    } else {
        // Separate git dir (`--separate-git-dir`): ask for the main working tree.
        let top = git(path, &["rev-parse", "--show-toplevel"])
            .await
            .map_err(|_| GitError::NotARepository(path.to_owned()))?;
        PathBuf::from(top.trim())
    };
    Ok(Repo {
        root,
        git_dir: common,
        bare,
    })
}

/// Whether git knows who commits in `dir`: a name and an email from its
/// configuration (or ones it can work out). Without them a commit fails with
/// "Author identity unknown".
pub async fn has_identity(dir: &Path) -> bool {
    git(dir, &["var", "GIT_AUTHOR_IDENT"]).await.is_ok() && git(dir, &["var", "GIT_COMMITTER_IDENT"]).await.is_ok()
}

/// The main working tree of the repository containing `path` (normal repositories only).
pub async fn main_worktree(path: &Path) -> Result<PathBuf> {
    let repo = discover(path).await?;
    if repo.bare {
        return Err(GitError::NotARepository(path.to_owned()));
    }
    Ok(repo.root)
}

/// Fetches one branch of `remote` into its remote-tracking ref
/// (`refs/remotes/<remote>/<branch>`). Names that look like options are refused.
pub async fn fetch_branch(repo: &Path, remote: &str, branch: &str) -> Result<()> {
    if remote.starts_with('-') || branch.starts_with('-') || remote.is_empty() || branch.is_empty() {
        return Err(GitError::Failed {
            args: "fetch".into(),
            stderr: "not a remote and branch name".into(),
        });
    }
    let spec = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
    git(repo, &["fetch", "--quiet", "--no-tags", remote, &spec]).await?;
    Ok(())
}

/// The commit `rev` names, if it names one.
pub async fn resolve(dir: &Path, rev: &str) -> Result<Option<String>> {
    if rev.starts_with('-') {
        return Ok(None);
    }
    let commit = format!("{rev}^{{commit}}");
    Ok(git(dir, &["rev-parse", "--verify", "--quiet", &commit])
        .await
        .ok()
        .map(|out| out.trim().to_owned())
        .filter(|c| !c.is_empty()))
}

/// A file's text at `rev`: None when the file isn't there (or `rev` isn't).
pub async fn show_file(dir: &Path, rev: &str, path: &str) -> Result<Option<String>> {
    if rev.starts_with('-') || path.starts_with('-') {
        return Ok(None);
    }
    let spec = format!("{rev}:{path}");
    match git(dir, &["show", &spec]).await {
        Ok(text) => Ok(Some(text)),
        Err(GitError::Failed { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `git log --oneline` of `range`, at most `max` commits, newest first.
pub async fn log_oneline(dir: &Path, range: &str, max: usize) -> Result<String> {
    let max = format!("-{max}");
    Ok(git(dir, &["log", "--oneline", "--no-decorate", &max, range, "--"])
        .await?
        .trim()
        .to_owned())
}

/// The branch `origin/HEAD` points to, else the current branch, else "main".
pub async fn default_branch(repo: &Path) -> Result<String> {
    if let Ok(out) = git(
        repo,
        &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
        && let Some(branch) = out.trim().strip_prefix("origin/")
    {
        return Ok(branch.to_owned());
    }
    if let Ok(out) = git(repo, &["symbolic-ref", "--quiet", "--short", "HEAD"]).await {
        return Ok(out.trim().to_owned());
    }
    Ok("main".to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub is_main: bool,
    pub locked: bool,
    pub prunable: bool,
}

pub async fn worktree_list(repo: &Path) -> Result<Vec<WorktreeEntry>> {
    Ok(parse_worktree_porcelain(
        &git(repo, &["worktree", "list", "--porcelain"]).await?,
    ))
}

fn parse_worktree_porcelain(out: &str) -> Vec<WorktreeEntry> {
    let mut entries = Vec::new();
    for (index, block) in out.split("\n\n").filter(|b| !b.trim().is_empty()).enumerate() {
        let mut entry = WorktreeEntry {
            path: PathBuf::new(),
            head: None,
            branch: None,
            // git lists the main working tree first; a bare repository has none.
            is_main: index == 0,
            locked: false,
            prunable: false,
        };
        let mut bare = false;
        for line in block.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "worktree" => entry.path = PathBuf::from(value),
                "HEAD" => entry.head = Some(value.to_owned()),
                "branch" => entry.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).to_owned()),
                "locked" => entry.locked = true,
                "prunable" => entry.prunable = true,
                "bare" => bare = true,
                _ => {}
            }
        }
        if !bare {
            entries.push(entry);
        }
    }
    entries
}

/// Creates a worktree at `path` on a new branch `branch` starting at `base`.
/// If `branch` already exists it is checked out instead.
pub async fn worktree_add(repo: &Path, path: &Path, branch: &str, base: &str) -> Result<()> {
    let path_str = path.to_string_lossy();
    if branch_exists(repo, branch).await? {
        git(repo, &["worktree", "add", &path_str, branch]).await?;
    } else {
        git(repo, &["worktree", "add", "-b", branch, &path_str, base]).await?;
    }
    Ok(())
}

/// Checks out `branch` in an existing worktree, creating it from `base` if needed.
/// Git refuses when local changes would be overwritten.
pub async fn switch_branch(worktree: &Path, branch: &str, base: &str) -> Result<()> {
    if branch_exists(worktree, branch).await? {
        git(worktree, &["switch", branch]).await?;
    } else {
        git(worktree, &["switch", "-c", branch, base]).await?;
    }
    Ok(())
}

pub async fn worktree_remove(repo: &Path, path: &Path, force: bool) -> Result<()> {
    let path_str = path.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&path_str);
    git(repo, &args).await?;
    Ok(())
}

pub async fn branch_exists(repo: &Path, branch: &str) -> Result<bool> {
    let refname = format!("refs/heads/{branch}");
    match git(repo, &["show-ref", "--verify", "--quiet", &refname]).await {
        Ok(_) => Ok(true),
        Err(GitError::Failed { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The URL of remote `name`, if it exists.
pub async fn remote_url(repo: &Path, name: &str) -> Result<Option<String>> {
    let key = format!("remote.{name}.url");
    match git(repo, &["config", "--get", &key]).await {
        Ok(url) => Ok(Some(url.trim().to_owned()).filter(|u| !u.is_empty())),
        Err(GitError::Failed { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// An existing branch that keeps `branch` from being created: git stores
/// branches as files, so `feature` and `feature/x` cannot both exist.
pub async fn clashing_branch(repo: &Path, branch: &str) -> Result<Option<String>> {
    let refs = git(repo, &["for-each-ref", "--format=%(refname)", "refs/heads/"]).await?;
    Ok(refs
        .lines()
        .filter_map(|r| r.strip_prefix("refs/heads/"))
        .find(|b| {
            let nested = |outer: &str, inner: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'));
            nested(b, branch) || nested(branch, b)
        })
        .map(str::to_owned))
}

/// Whether `name` is acceptable as a branch name.
pub async fn is_valid_branch_name(repo: &Path, name: &str) -> bool {
    !name.starts_with('-') && git(repo, &["check-ref-format", "--branch", name]).await.is_ok()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "GitStatus")]
pub struct Status {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Tracked files with staged or unstaged changes.
    pub changed: u32,
    pub untracked: u32,
    pub conflicted: u32,
}

pub async fn status(worktree: &Path) -> Result<Status> {
    Ok(parse_status_v2(
        &git(worktree, &["status", "--porcelain=v2", "--branch"]).await?,
    ))
}

fn parse_status_v2(out: &str) -> Status {
    let mut status = Status::default();
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            status.branch = (rest != "(detached)").then(|| rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            status.upstream = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for part in rest.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    status.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    status.behind = n.parse().unwrap_or(0);
                }
            }
        } else if line.starts_with("1 ") || line.starts_with("2 ") {
            status.changed += 1;
        } else if line.starts_with("u ") {
            status.conflicted += 1;
        } else if line.starts_with("? ") {
            status.untracked += 1;
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn init_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "T"],
            &["commit", "-q", "--allow-empty", "-m", "init"],
        ] {
            git(p, args).await.unwrap();
        }
        dir
    }

    #[tokio::test]
    async fn clashing_branches() {
        let dir = init_repo().await;
        let p = dir.path();
        git(p, &["branch", "feature"]).await.unwrap();
        git(p, &["branch", "fix/a"]).await.unwrap();
        assert_eq!(
            clashing_branch(p, "feature/x").await.unwrap().as_deref(),
            Some("feature")
        );
        assert_eq!(clashing_branch(p, "fix").await.unwrap().as_deref(), Some("fix/a"));
        assert_eq!(clashing_branch(p, "feature").await.unwrap(), None);
        assert_eq!(clashing_branch(p, "features/x").await.unwrap(), None);
        assert_eq!(clashing_branch(p, "fix/b").await.unwrap(), None);
    }

    #[tokio::test]
    async fn switch_creates_then_reuses() {
        let dir = init_repo().await;
        let p = dir.path();
        switch_branch(p, "task-1", "main").await.unwrap();
        assert_eq!(status(p).await.unwrap().branch.as_deref(), Some("task-1"));
        switch_branch(p, "main", "main").await.unwrap();
        switch_branch(p, "task-1", "main").await.unwrap();
        assert_eq!(status(p).await.unwrap().branch.as_deref(), Some("task-1"));
    }

    #[tokio::test]
    async fn worktree_lifecycle_and_status() {
        let repo = init_repo().await;
        let root = repo.path().canonicalize().unwrap();
        assert_eq!(main_worktree(&root).await.unwrap(), root);
        let found = discover(&root).await.unwrap();
        assert!(!found.bare);
        assert_eq!(found.git_dir, root.join(".git"));
        assert_eq!(found.worktree_path("x"), root.join(".stithy/worktrees/x"));
        assert_eq!(default_branch(&root).await.unwrap(), "main");

        let wt = root.join(".stithy/worktrees/feat");
        worktree_add(&root, &wt, "feat-x", "main").await.unwrap();
        assert!(branch_exists(&root, "feat-x").await.unwrap());
        assert_eq!(main_worktree(&wt).await.unwrap(), root);

        let list = worktree_list(&root).await.unwrap();
        assert_eq!(list.len(), 2);
        assert!(list[0].is_main && list[0].path == root);
        assert_eq!(list[1].branch.as_deref(), Some("feat-x"));

        std::fs::write(wt.join("new.txt"), "x").unwrap();
        let st = status(&wt).await.unwrap();
        assert_eq!(st.branch.as_deref(), Some("feat-x"));
        assert_eq!(st.untracked, 1);

        worktree_remove(&root, &wt, true).await.unwrap();
        assert_eq!(worktree_list(&root).await.unwrap().len(), 1);
        // Re-adding reuses the existing branch.
        worktree_add(&root, &wt, "feat-x", "main").await.unwrap();
    }

    /// `project/.bare` + `project/ws-01`, `project/ws-02`.
    #[tokio::test]
    async fn bare_layout() {
        let src = init_repo().await;
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().canonicalize().unwrap();
        let bare_dir = project.join(".bare");
        git(
            &project,
            &["clone", "-q", "--bare", &src.path().to_string_lossy(), ".bare"],
        )
        .await
        .unwrap();

        // Without the `.git` pointer file, the `.bare` folder is still found.
        let repo = discover(&project).await.unwrap();
        assert_eq!(
            repo,
            Repo {
                root: project.clone(),
                git_dir: bare_dir.clone(),
                bare: true
            }
        );

        std::fs::write(project.join(".git"), "gitdir: ./.bare\n").unwrap();
        worktree_add(repo.command_dir(), &project.join("ws-01"), "main", "main")
            .await
            .unwrap();
        worktree_add(repo.command_dir(), &repo.worktree_path("ws-02"), "feat", "main")
            .await
            .unwrap();

        for start in [
            project.clone(),
            bare_dir.clone(),
            project.join("ws-01"),
            project.join("ws-02"),
        ] {
            assert_eq!(
                discover(&start).await.unwrap(),
                repo,
                "discovered from {}",
                start.display()
            );
        }
        assert!(matches!(
            main_worktree(&project).await,
            Err(GitError::NotARepository(_))
        ));
        assert_eq!(default_branch(repo.command_dir()).await.unwrap(), "main");

        let list = worktree_list(repo.command_dir()).await.unwrap();
        let names: Vec<_> = list
            .iter()
            .map(|w| (w.path.clone(), w.branch.clone(), w.is_main))
            .collect();
        assert_eq!(
            names,
            [
                (project.join("ws-01"), Some("main".to_owned()), false),
                (project.join("ws-02"), Some("feat".to_owned()), false),
            ]
        );
        worktree_remove(repo.command_dir(), &project.join("ws-02"), false)
            .await
            .unwrap();
        assert_eq!(worktree_list(repo.command_dir()).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn rejects_non_repo_and_bad_branch_names() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            main_worktree(dir.path()).await,
            Err(GitError::NotARepository(_))
        ));
        let repo = init_repo().await;
        assert!(is_valid_branch_name(repo.path(), "feature/ok-1").await);
        assert!(!is_valid_branch_name(repo.path(), "bad..name").await);
        assert!(!is_valid_branch_name(repo.path(), "-x").await);
    }

    #[test]
    fn parses_status() {
        let st = parse_status_v2(
            "# branch.oid abc\n# branch.head feat\n# branch.upstream origin/feat\n# branch.ab +2 -1\n\
             1 .M N... 100644 100644 100644 a b src/x.rs\n? new.txt\nu UU N... 1 2 3 4 a b c f\n",
        );
        assert_eq!(st.branch.as_deref(), Some("feat"));
        assert_eq!(
            (st.ahead, st.behind, st.changed, st.untracked, st.conflicted),
            (2, 1, 1, 1, 1)
        );
    }
}
