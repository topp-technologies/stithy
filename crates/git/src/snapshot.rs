//! Snapshots of a worktree as git objects: its files as they are, committed
//! and uncommitted, without touching the user's index, files or branch. A ref
//! keeps each snapshot from garbage collection.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{GitError, Result, git};

/// A worktree's files at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// A commit of the files, on top of HEAD then.
    pub commit: String,
    pub tree: String,
}

/// A temporary index, removed when dropped.
pub(crate) struct TempIndex(pub(crate) PathBuf);

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) async fn git_with_index(dir: &Path, index: &Path, args: &[&str]) -> Result<String> {
    let output = crate::command(dir)
        .env("GIT_INDEX_FILE", index)
        // Snapshots are Stithy's, whoever the repository's user is.
        .env("GIT_AUTHOR_NAME", "Stithy")
        .env("GIT_AUTHOR_EMAIL", "stithy@localhost")
        .env("GIT_COMMITTER_NAME", "Stithy")
        .env("GIT_COMMITTER_EMAIL", "stithy@localhost")
        .args(args)
        .output()
        .await?;
    if !output.status.success() {
        return Err(GitError::Failed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The tree of `worktree`'s files as they are now (ignored ones left out),
/// written through a copy of its index; the copy is returned to go on with.
pub(crate) async fn write_tree(worktree: &Path) -> Result<(String, TempIndex)> {
    // A copy of the worktree's index, so staged state and stat caches carry over.
    let index = git(worktree, &["rev-parse", "--git-path", "index"]).await?;
    let index = worktree.join(index.trim());
    let temp = TempIndex(std::env::temp_dir().join(format!(
        "stithy-snapshot-{}-{}.index",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )));
    if let Ok(meta) = tokio::fs::metadata(&index).await {
        tokio::fs::copy(&index, &temp.0).await?;
        // With its original time: git trusts entries older than the index file
        // without reading them, and a newer copy would hide changes made in the
        // same moment as the index was written ("racy git").
        if let Ok(modified) = meta.modified() {
            let file = std::fs::OpenOptions::new().write(true).open(&temp.0)?;
            file.set_modified(modified)?;
        }
    }
    git_with_index(worktree, &temp.0, &["add", "-A", "--", "."]).await?;
    let tree = git_with_index(worktree, &temp.0, &["write-tree"]).await?;
    Ok((tree, temp))
}

/// The tree of `worktree`'s files as they are now, committed or not, to
/// compare a snapshot with. Nothing keeps it: it's for the moment.
pub async fn tree_now(worktree: &Path) -> Result<String> {
    Ok(write_tree(worktree).await?.0)
}

/// Snapshots `worktree`'s files (what `.gitignore` ignores left out) and keeps
/// the snapshot under `ref_name`. Returns None when its files are the same as
/// `previous_tree`'s: no new snapshot is made then.
pub async fn snapshot(worktree: &Path, ref_name: &str, previous_tree: Option<&str>) -> Result<Option<Snapshot>> {
    let (tree, temp) = write_tree(worktree).await?;
    if previous_tree == Some(tree.as_str()) {
        return Ok(None);
    }
    let head = match git(worktree, &["rev-parse", "--verify", "-q", "HEAD"]).await {
        Ok(out) => Some(out.trim().to_owned()),
        Err(GitError::Failed { .. }) => None,
        Err(e) => return Err(e),
    };
    let mut args = vec!["commit-tree", tree.as_str(), "-m", "Stithy snapshot"];
    if let Some(head) = &head {
        args.extend(["-p", head.as_str()]);
    }
    let commit = git_with_index(worktree, &temp.0, &args).await?;
    git(worktree, &["update-ref", ref_name, &commit]).await?;
    Ok(Some(Snapshot { commit, tree }))
}

/// Deletes every ref under `prefix` (e.g. `refs/stithy/snapshots/<task>/`).
pub async fn delete_refs(repo: &Path, prefix: &str) -> Result<()> {
    let refs = git(repo, &["for-each-ref", "--format=%(refname)", prefix]).await?;
    for name in refs.lines().filter(|l| !l.is_empty()) {
        git(repo, &["update-ref", "-d", name]).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(dir: &Path, args: &[&str]) -> String {
        git(dir, args).await.unwrap()
    }

    async fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        run(p, &["init", "-q", "-b", "main"]).await;
        run(p, &["config", "user.email", "t@example.com"]).await;
        run(p, &["config", "user.name", "T"]).await;
        std::fs::write(p.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(p.join("a.txt"), "one\n").unwrap();
        run(p, &["add", "."]).await;
        run(p, &["commit", "-q", "-m", "first"]).await;
        dir
    }

    #[tokio::test]
    async fn keeps_uncommitted_and_new_files_but_not_ignored_ones_and_leaves_the_index_alone() {
        let dir = repo().await;
        let p = dir.path();
        std::fs::write(p.join("a.txt"), "two\n").unwrap();
        std::fs::write(p.join("new.txt"), "new\n").unwrap();
        std::fs::create_dir(p.join("target")).unwrap();
        std::fs::write(p.join("target/out"), "built\n").unwrap();
        let status = run(p, &["status", "--porcelain"]).await;

        let snap = snapshot(p, "refs/stithy/snapshots/t/1", None).await.unwrap().unwrap();
        assert_eq!(run(p, &["show", &format!("{}:a.txt", snap.commit)]).await, "two\n");
        assert_eq!(run(p, &["show", &format!("{}:new.txt", snap.commit)]).await, "new\n");
        assert!(
            git(p, &["cat-file", "-e", &format!("{}:target/out", snap.commit)])
                .await
                .is_err()
        );
        // Its parent is HEAD; the ref keeps it.
        assert_eq!(
            run(p, &["rev-parse", &format!("{}^", snap.commit)]).await,
            run(p, &["rev-parse", "HEAD"]).await
        );
        assert_eq!(
            run(p, &["rev-parse", "refs/stithy/snapshots/t/1"]).await.trim(),
            snap.commit
        );
        // The user's index and files are as they were.
        assert_eq!(run(p, &["status", "--porcelain"]).await, status);

        // Nothing changed: no new snapshot.
        let again = snapshot(p, "refs/stithy/snapshots/t/2", Some(&snap.tree))
            .await
            .unwrap();
        assert_eq!(again, None);
        assert!(
            git(p, &["rev-parse", "--verify", "-q", "refs/stithy/snapshots/t/2"])
                .await
                .is_err()
        );

        delete_refs(p, "refs/stithy/snapshots/t/").await.unwrap();
        assert_eq!(run(p, &["for-each-ref", "refs/stithy/"]).await, "");
    }
}
