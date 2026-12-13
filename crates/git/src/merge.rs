//! Committing an agent's work, and what a branch has that another lacks.

use std::path::Path;

use crate::{GitError, Result, git};

/// `-c user.name=… -c user.email=…` when the repository has no identity to commit with.
async fn identity(dir: &Path) -> Vec<&'static str> {
    match git(dir, &["config", "--get", "user.email"]).await {
        Ok(email) if !email.trim().is_empty() => Vec::new(),
        _ => vec!["-c", "user.name=Stithy", "-c", "user.email=stithy@localhost"],
    }
}

/// Whether `rev` names a commit.
pub async fn rev_exists(dir: &Path, rev: &str) -> bool {
    let commit = format!("{rev}^{{commit}}");
    git(dir, &["rev-parse", "--verify", "-q", &commit]).await.is_ok()
}

pub async fn head(worktree: &Path) -> Result<String> {
    Ok(git(worktree, &["rev-parse", "HEAD"]).await?.trim().to_owned())
}

/// Commits everything in the worktree, new files included. The new commit, or
/// none when there was nothing to commit.
pub async fn commit_all(worktree: &Path, message: &str) -> Result<Option<String>> {
    git(worktree, &["add", "-A"]).await?;
    if git(worktree, &["diff", "--cached", "--quiet"]).await.is_ok() {
        return Ok(None);
    }
    let mut args = identity(worktree).await;
    args.extend(["commit", "-q", "--no-verify", "-m", message]);
    git(worktree, &args).await?;
    Ok(Some(head(worktree).await?))
}

/// Commits everything in the worktree as `who` (name, email), whatever the
/// repository's own identity: what Stithy commits for a person.
pub async fn commit_all_by(worktree: &Path, message: &str, who: (&str, &str)) -> Result<Option<String>> {
    git(worktree, &["add", "-A"]).await?;
    if git(worktree, &["diff", "--cached", "--quiet"]).await.is_ok() {
        return Ok(None);
    }
    let (user, email) = (format!("user.name={}", who.0), format!("user.email={}", who.1));
    git(
        worktree,
        &["-c", &user, "-c", &email, "commit", "-q", "--no-verify", "-m", message],
    )
    .await?;
    Ok(Some(head(worktree).await?))
}

/// Commits of `branch` that `base` doesn't have.
pub async fn commits_ahead(dir: &Path, base: &str, branch: &str) -> Result<u64> {
    let range = format!("{base}..{branch}");
    let out = git(dir, &["rev-list", "--count", &range]).await?;
    Ok(out.trim().parse().unwrap_or(0))
}

/// Whether `commit` is part of `of`'s history.
pub async fn is_ancestor(dir: &Path, commit: &str, of: &str) -> Result<bool> {
    match git(dir, &["merge-base", "--is-ancestor", commit, of]).await {
        Ok(_) => Ok(true),
        Err(GitError::Failed { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

pub async fn delete_branch(repo: &Path, branch: &str) -> Result<()> {
    git(repo, &["branch", "-D", branch]).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn repo_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        git(p, &["init", "-q", "-b", "main"]).await.unwrap();
        for (name, text) in files {
            std::fs::write(p.join(name), text).unwrap();
        }
        commit_all(p, "init").await.unwrap();
        dir
    }

    #[tokio::test]
    async fn commits_and_tells_what_a_branch_has() {
        let dir = repo_with(&[("calc.py", "def add(a, b):\n    return a + b\n")]).await;
        let p = dir.path();
        // Nothing to commit.
        assert_eq!(commit_all(p, "nothing").await.unwrap(), None);

        let other = p.join(format!("../other-{}", p.file_name().unwrap().to_string_lossy()));
        crate::worktree_add(p, &other, "other", "main").await.unwrap();
        std::fs::write(other.join("sub.py"), "def sub(a, b):\n    return a - b\n").unwrap();
        let commit = commit_all(&other, "Sub").await.unwrap().unwrap();
        assert_eq!(commits_ahead(p, "main", "other").await.unwrap(), 1);
        assert!(is_ancestor(p, &commit, "other").await.unwrap());
        assert!(!is_ancestor(p, &commit, "main").await.unwrap());

        crate::worktree_remove(p, &other, true).await.unwrap();
        delete_branch(p, "other").await.unwrap();
        assert!(!crate::branch_exists(p, "other").await.unwrap());
    }
}
