//! Talking to a remote on Stithy's own (plugin collections): cloning, fetching,
//! pushing and tagging with a key of Stithy's, merging what teammates pushed.
//! Nothing here asks a person: every command runs with prompts off.

use std::path::Path;

use tokio::process::Command;

use crate::{GitError, Result, command, git};

/// How git reaches a remote: with an SSH key of Stithy's (a deploy key), or
/// with the account's own setup when `ssh_key` is None.
#[derive(Debug, Clone, Copy, Default)]
pub struct Access<'a> {
    pub ssh_key: Option<&'a Path>,
}

impl<'a> Access<'a> {
    pub fn key(path: &'a Path) -> Self {
        Self { ssh_key: Some(path) }
    }

    fn apply(&self, cmd: &mut Command) {
        let mut ssh = String::from("ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new");
        if let Some(key) = self.ssh_key {
            // The key alone: not the agent's, not the account's other keys.
            ssh.push_str(&format!(
                " -o IdentitiesOnly=yes -o IdentityAgent=none -i '{}'",
                key.display().to_string().replace('\'', "'\\''")
            ));
        }
        cmd.env("GIT_SSH_COMMAND", ssh);
    }
}

async fn remote_git(dir: &Path, access: Access<'_>, args: &[&str]) -> Result<String> {
    let mut cmd = command(dir);
    access.apply(&mut cmd);
    let output = cmd.args(args).output().await?;
    if !output.status.success() {
        return Err(GitError::Failed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn refuse_option(values: &[&str]) -> Result<()> {
    if values.iter().any(|v| v.is_empty() || v.starts_with('-')) {
        return Err(GitError::Failed {
            args: values.join(" "),
            stderr: "not a name git takes".into(),
        });
    }
    Ok(())
}

/// A new repository at `dir` (made if missing) whose first branch is `branch`.
pub async fn init(dir: &Path, branch: &str) -> Result<()> {
    refuse_option(&[branch])?;
    std::fs::create_dir_all(dir)?;
    git(dir, &["init", "--quiet", "-b", branch]).await?;
    Ok(())
}

/// Clones `url` into `into` (which must not exist yet). An empty remote gives
/// an empty repository.
pub async fn clone(url: &str, into: &Path, access: Access<'_>) -> Result<()> {
    refuse_option(&[url])?;
    let parent = into.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(parent)?;
    let into = into.to_string_lossy();
    remote_git(parent, access, &["clone", "--quiet", "--", url, &into]).await?;
    Ok(())
}

/// Sets `origin` to `url`, adding it when the repository has none.
pub async fn set_origin(repo: &Path, url: &str) -> Result<()> {
    refuse_option(&[url])?;
    if crate::remote_url(repo, "origin").await?.is_some() {
        git(repo, &["remote", "set-url", "origin", url]).await?;
    } else {
        git(repo, &["remote", "add", "origin", url]).await?;
    }
    Ok(())
}

/// The branches `origin` has (an empty list for an empty repository): also
/// tells whether Stithy can reach it at all.
pub async fn remote_branches(repo: &Path, access: Access<'_>) -> Result<Vec<String>> {
    let out = remote_git(repo, access, &["ls-remote", "--heads", "origin"]).await?;
    Ok(out
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter_map(|(_, r)| r.strip_prefix("refs/heads/"))
        .map(str::to_owned)
        .collect())
}

/// Fetches every branch and tag of `origin`, dropping remote-tracking
/// branches that are gone there.
pub async fn fetch(repo: &Path, access: Access<'_>) -> Result<()> {
    remote_git(repo, access, &["fetch", "--quiet", "--prune", "--tags", "origin"]).await?;
    Ok(())
}

/// Pushes `refspecs` (`main`, `dev/a/x`, `refs/tags/x/v1`, `+stithy-catalog`) to `origin`.
pub async fn push(repo: &Path, refspecs: &[&str], access: Access<'_>) -> Result<()> {
    refuse_option(refspecs)?;
    let mut args = vec!["push", "--quiet", "--porcelain", "origin"];
    args.extend(refspecs);
    remote_git(repo, access, &args).await?;
    Ok(())
}

/// Whether `origin` takes pushes from this access: a dry run of pushing
/// `branch`, which a read-only key fails.
pub async fn can_push(repo: &Path, branch: &str, access: Access<'_>) -> bool {
    refuse_option(&[branch]).is_ok()
        && remote_git(
            repo,
            access,
            &[
                "push",
                "--quiet",
                "--dry-run",
                "origin",
                &format!("HEAD:refs/heads/{branch}"),
            ],
        )
        .await
        .is_ok()
}

/// An annotated tag `name` on `rev`, by `who` (name, email).
pub async fn tag(repo: &Path, name: &str, rev: &str, message: &str, who: (&str, &str)) -> Result<()> {
    refuse_option(&[name, rev])?;
    let (user, email) = (format!("user.name={}", who.0), format!("user.email={}", who.1));
    git(
        repo,
        &["-c", &user, "-c", &email, "tag", "-a", "-m", message, name, rev],
    )
    .await?;
    Ok(())
}

/// Whether tag `name` exists.
pub async fn has_tag(repo: &Path, name: &str) -> Result<bool> {
    let refname = format!("refs/tags/{name}");
    match git(repo, &["show-ref", "--verify", "--quiet", &refname]).await {
        Ok(_) => Ok(true),
        Err(GitError::Failed { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// What merging brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merged {
    /// Nothing new.
    UpToDate,
    /// The new HEAD.
    Done(String),
    /// The merge would conflict in these files; nothing was changed (it was
    /// undone), so an agent can do it with care.
    Conflict(Vec<String>),
}

/// Merges `rev` into the worktree's branch, as `who`. A conflict is undone.
pub async fn merge(worktree: &Path, rev: &str, message: &str, who: (&str, &str)) -> Result<Merged> {
    refuse_option(&[rev])?;
    if crate::merge::is_ancestor(worktree, rev, "HEAD").await? {
        return Ok(Merged::UpToDate);
    }
    let (user, email) = (format!("user.name={}", who.0), format!("user.email={}", who.1));
    let done = git(
        worktree,
        &[
            "-c",
            &user,
            "-c",
            &email,
            "merge",
            "--no-verify",
            "--no-edit",
            "-m",
            message,
            rev,
        ],
    )
    .await;
    match done {
        Ok(_) => Ok(Merged::Done(crate::merge::head(worktree).await?)),
        Err(GitError::Failed { .. }) => {
            let files = git(worktree, &["diff", "--name-only", "--diff-filter=U"])
                .await
                .unwrap_or_default();
            let _ = git(worktree, &["merge", "--abort"]).await;
            Ok(Merged::Conflict(files.lines().map(str::to_owned).collect()))
        }
        Err(e) => Err(e),
    }
}

/// Moves the worktree's branch forward to `rev`; fails when it would not be a
/// fast-forward.
pub async fn fast_forward(worktree: &Path, rev: &str) -> Result<()> {
    refuse_option(&[rev])?;
    git(worktree, &["merge", "--quiet", "--ff-only", rev]).await?;
    Ok(())
}

/// A worktree at `path` on `branch`: an existing branch is checked out, a
/// missing one starts with no history (`--orphan`).
pub async fn worktree_orphan(repo: &Path, path: &Path, branch: &str) -> Result<()> {
    refuse_option(&[branch])?;
    let path_str = path.to_string_lossy();
    if crate::branch_exists(repo, branch).await? {
        git(repo, &["worktree", "add", "--quiet", &path_str, branch]).await?;
    } else if crate::resolve(repo, &format!("origin/{branch}")).await?.is_some() {
        git(
            repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                &path_str,
                &format!("origin/{branch}"),
            ],
        )
        .await?;
    } else {
        git(
            repo,
            &["worktree", "add", "--quiet", "--orphan", "-b", branch, &path_str],
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::commit_all;

    const WHO: (&str, &str) = ("Ada", "ada@example.com");

    async fn bare() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "--quiet", "--bare", "-b", "main"])
            .await
            .unwrap();
        dir
    }

    fn url(dir: &tempfile::TempDir) -> String {
        dir.path().to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn starts_empty_pushes_and_a_second_clone_sees_it() {
        let remote = bare().await;
        let work = tempfile::tempdir().unwrap();
        let a = work.path().join("a");
        clone(&url(&remote), &a, Access::default()).await.unwrap();
        assert!(
            remote_branches(&a, Access::default()).await.unwrap().is_empty(),
            "empty remote"
        );

        std::fs::write(a.join("AGENTS.md"), "guide").unwrap();
        commit_all(&a, "Start").await.unwrap();
        push(&a, &["main"], Access::default()).await.unwrap();
        assert!(can_push(&a, "main", Access::default()).await);
        tag(&a, "x/v1.0.0", "HEAD", "x 1.0.0", WHO).await.unwrap();
        push(&a, &["refs/tags/x/v1.0.0"], Access::default()).await.unwrap();

        let b = work.path().join("b");
        clone(&url(&remote), &b, Access::default()).await.unwrap();
        assert_eq!(std::fs::read_to_string(b.join("AGENTS.md")).unwrap(), "guide");
        assert!(has_tag(&b, "x/v1.0.0").await.unwrap());
        assert_eq!(remote_branches(&b, Access::default()).await.unwrap(), ["main"]);
    }

    #[tokio::test]
    async fn a_local_repository_gets_a_remote_later() {
        let remote = bare().await;
        let work = tempfile::tempdir().unwrap();
        let a = work.path().join("a");
        init(&a, "main").await.unwrap();
        std::fs::write(a.join("f"), "1").unwrap();
        commit_all(&a, "One").await.unwrap();
        set_origin(&a, &url(&remote)).await.unwrap();
        push(&a, &["main"], Access::default()).await.unwrap();
        fetch(&a, Access::default()).await.unwrap();
        assert!(crate::resolve(&a, "origin/main").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn merges_teammates_work_and_undoes_a_conflict() {
        let remote = bare().await;
        let work = tempfile::tempdir().unwrap();
        let (a, b) = (work.path().join("a"), work.path().join("b"));
        init(&a, "main").await.unwrap();
        std::fs::write(a.join("f"), "base\n").unwrap();
        commit_all(&a, "Base").await.unwrap();
        set_origin(&a, &url(&remote)).await.unwrap();
        push(&a, &["main"], Access::default()).await.unwrap();
        clone(&url(&remote), &b, Access::default()).await.unwrap();

        // A teammate adds a file; merging it is clean.
        std::fs::write(b.join("g"), "theirs\n").unwrap();
        commit_all(&b, "Theirs").await.unwrap();
        push(&b, &["main"], Access::default()).await.unwrap();
        crate::switch_branch(&a, "dev/ada/x", "main").await.unwrap();
        std::fs::write(a.join("h"), "mine\n").unwrap();
        commit_all(&a, "Mine").await.unwrap();
        fetch(&a, Access::default()).await.unwrap();
        assert!(matches!(
            merge(&a, "origin/main", "Merge", WHO).await.unwrap(),
            Merged::Done(_)
        ));
        assert!(a.join("g").exists() && a.join("h").exists());
        assert_eq!(merge(&a, "origin/main", "Merge", WHO).await.unwrap(), Merged::UpToDate);

        // Both change the same line: the merge is undone and names the file.
        std::fs::write(b.join("f"), "theirs\n").unwrap();
        commit_all(&b, "Theirs f").await.unwrap();
        push(&b, &["main"], Access::default()).await.unwrap();
        std::fs::write(a.join("f"), "mine\n").unwrap();
        commit_all(&a, "Mine f").await.unwrap();
        fetch(&a, Access::default()).await.unwrap();
        assert_eq!(
            merge(&a, "origin/main", "Merge", WHO).await.unwrap(),
            Merged::Conflict(vec!["f".into()])
        );
        assert_eq!(std::fs::read_to_string(a.join("f")).unwrap(), "mine\n");
        assert_eq!(crate::status(&a).await.unwrap().conflicted, 0);

        // main moves forward to a branch that has it.
        crate::switch_branch(&b, "main", "main").await.unwrap();
        fetch(&b, Access::default()).await.unwrap();
        crate::switch_branch(&b, "next", "main").await.unwrap();
        std::fs::write(b.join("n"), "n\n").unwrap();
        commit_all(&b, "Next").await.unwrap();
        crate::switch_branch(&b, "main", "main").await.unwrap();
        fast_forward(&b, "next").await.unwrap();
        assert!(b.join("n").exists());
    }

    #[tokio::test]
    async fn an_orphan_branch_has_no_history_of_main() {
        let work = tempfile::tempdir().unwrap();
        let a = work.path().join("a");
        init(&a, "main").await.unwrap();
        std::fs::write(a.join("f"), "1").unwrap();
        commit_all(&a, "One").await.unwrap();
        let cat = work.path().join("catalog");
        worktree_orphan(&a, &cat, "stithy-catalog").await.unwrap();
        assert!(!cat.join("f").exists());
        std::fs::write(cat.join("index.json"), "{}").unwrap();
        commit_all(&cat, "Catalog").await.unwrap();
        assert!(!crate::merge::is_ancestor(&a, "main", "stithy-catalog").await.unwrap());
        // Again: the branch exists now and is checked out.
        crate::worktree_remove(&a, &cat, true).await.unwrap();
        worktree_orphan(&a, &cat, "stithy-catalog").await.unwrap();
        assert!(cat.join("index.json").exists());
    }

    #[tokio::test]
    async fn options_are_not_names() {
        let work = tempfile::tempdir().unwrap();
        assert!(
            clone("--upload-pack=x", &work.path().join("x"), Access::default())
                .await
                .is_err()
        );
        assert!(push(work.path(), &["--mirror"], Access::default()).await.is_err());
    }
}
