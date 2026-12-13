//! Syncing a worktree between two checkouts of one project: the daemon's and
//! a connected runner's. A side's files travel as a snapshot commit
//! (the branch's head, with the files as they are on top) in a git bundle.
//! The other side takes them when its own files are as the two last agreed,
//! and merges them with its own changes when not.

use std::path::Path;
use std::process::Stdio;

use tokio::io::AsyncWriteExt;

use crate::snapshot::{git_with_index, write_tree};
use crate::{GitError, Result, git};

/// What applying the other side's files did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The tree of the worktree's files now: what the two sides agree on next.
    pub tree: String,
    /// Files that both sides changed differently, with conflict markers in them.
    pub conflicts: Vec<String>,
    /// Whether anything in the worktree changed.
    pub changed: bool,
}

fn is_commit_id(s: &str) -> bool {
    (40..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn resolve(dir: &Path, rev: &str) -> Option<String> {
    git(dir, &["rev-parse", "--verify", "-q", rev])
        .await
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// The worktree's files now, kept under `ref_name` as a snapshot commit on
/// top of its head.
pub async fn state(worktree: &Path, ref_name: &str) -> Result<crate::snapshot::Snapshot> {
    crate::snapshot::snapshot(worktree, ref_name, None)
        .await?
        .ok_or_else(|| GitError::Failed {
            args: "snapshot".into(),
            stderr: "no snapshot was made".into(),
        })
}

/// The commits of `ref_name` the other side has: those of `have` this side
/// knows, as `^<id>` for git.
async fn known(repo: &Path, have: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in have.iter().filter(|h| is_commit_id(h)) {
        if resolve(repo, &format!("{id}^{{commit}}")).await.is_some() {
            out.push(format!("^{id}"));
        }
    }
    out
}

/// Writes `ref_name` and what it needs into a bundle at `out`, leaving out
/// what the other side has (`have`: commits it holds). False, and no
/// bundle, when it has everything already.
pub async fn bundle(repo: &Path, ref_name: &str, have: &[String], out: &Path) -> Result<bool> {
    let not = known(repo, have).await;
    let mut list = vec!["rev-list", "-n", "1", ref_name];
    list.extend(not.iter().map(String::as_str));
    if git(repo, &list).await?.trim().is_empty() {
        return Ok(false);
    }
    let out = out.to_string_lossy();
    let mut args = vec!["bundle", "create", "-q", out.as_ref(), ref_name];
    args.extend(not.iter().map(String::as_str));
    git(repo, &args).await?;
    Ok(true)
}

/// Takes the bundle's `ref_name` into the repository, under the same name.
pub async fn unbundle(repo: &Path, bundle: &Path, ref_name: &str) -> Result<()> {
    let bundle = bundle.to_string_lossy();
    let spec = format!("+{ref_name}:{ref_name}");
    git(
        repo,
        &[
            "fetch",
            "-q",
            "--no-tags",
            "--no-write-fetch-head",
            bundle.as_ref(),
            &spec,
        ],
    )
    .await?;
    Ok(())
}

/// Commits a tree on its own (for merging), parented on `parent` if given.
async fn commit_tree(dir: &Path, index: &Path, tree: &str, parent: Option<&str>) -> Result<String> {
    let mut args = vec!["commit-tree", tree, "-m", "Stithy sync"];
    if let Some(parent) = parent {
        args.extend(["-p", parent]);
    }
    git_with_index(dir, index, &args).await
}

/// Merges `theirs` into `ours` (commits) from `base` (a tree, if this side
/// still has it): the merged tree and the files in conflict.
async fn merge_trees(
    dir: &Path,
    index: &Path,
    base: Option<&str>,
    ours: &str,
    theirs: &str,
) -> Result<(String, Vec<String>)> {
    let base = match base {
        Some(tree) if resolve(dir, &format!("{tree}^{{tree}}")).await.is_some() => {
            Some(commit_tree(dir, index, tree, None).await?)
        }
        _ => None,
    };
    let mut cmd = crate::command(dir);
    cmd.args(["merge-tree", "--write-tree", "--name-only", "--no-messages"]);
    if let Some(base) = &base {
        cmd.arg(format!("--merge-base={base}"));
    }
    cmd.args([ours, theirs]);
    let output = cmd.output().await?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let tree = lines.next().unwrap_or_default().trim().to_owned();
    // 0: merged; 1: merged with conflicts, which follow the tree.
    match output.status.code() {
        Some(0 | 1) if is_commit_id(&tree) => {
            let conflicts = lines
                .take_while(|l| !l.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            Ok((tree, conflicts))
        }
        _ => Err(GitError::Failed {
            args: "merge-tree".into(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        }),
    }
}

/// Runs git with `input` on stdin.
async fn git_input(dir: &Path, index: &Path, args: &[&str], input: &[u8]) -> Result<()> {
    let mut child = crate::command(dir)
        .env("GIT_INDEX_FILE", index)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input).await?;
    }
    let output = child.wait_with_output().await?;
    if !output.status.success() {
        return Err(GitError::Failed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(())
}

/// Makes the worktree's files those of `to` (a tree), changing only the
/// files that differ from `from` (the tree they are now).
async fn write_files(worktree: &Path, index: &Path, from: &str, to: &str) -> Result<()> {
    let changes = git(
        worktree,
        &["diff-tree", "-r", "-z", "--no-renames", "--name-status", from, to],
    )
    .await?;
    let mut fields = changes.split('\0').filter(|f| !f.is_empty());
    let mut write: Vec<u8> = Vec::new();
    let mut remove = Vec::new();
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        if status.starts_with('D') {
            remove.push(path.to_owned());
        } else {
            write.extend_from_slice(path.as_bytes());
            write.push(0);
        }
    }
    for path in remove {
        match tokio::fs::remove_file(worktree.join(&path)).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !write.is_empty() {
        git_with_index(worktree, index, &["read-tree", to]).await?;
        git_input(worktree, index, &["checkout-index", "-f", "-z", "--stdin"], &write).await?;
    }
    Ok(())
}

/// Brings the other side's files (`incoming`, a snapshot commit this side
/// has) into `worktree`. `base` is the tree the two sides last agreed on:
/// when the worktree is still at it (or there is none yet), the incoming
/// files replace its own; otherwise both sides' changes are merged, and
/// conflicting files get conflict markers. The branch moves to the newer
/// of the two heads.
pub async fn apply(worktree: &Path, incoming: &str, base: Option<&str>) -> Result<Applied> {
    let incoming_tree = resolve(worktree, &format!("{incoming}^{{tree}}"))
        .await
        .ok_or_else(|| GitError::Failed {
            args: "sync".into(),
            stderr: format!("{incoming} is not here"),
        })?;
    let incoming_head = resolve(worktree, &format!("{incoming}^1")).await;
    let head = resolve(worktree, "HEAD").await;
    let (tree, index) = write_tree(worktree).await?;
    if tree == incoming_tree && head == incoming_head {
        return Ok(Applied {
            tree,
            conflicts: Vec::new(),
            changed: false,
        });
    }
    let take = base.is_none_or(|b| b == tree);
    let new_head = match (&head, &incoming_head) {
        (_, None) => head.clone(),
        (None, Some(theirs)) => Some(theirs.clone()),
        (Some(ours), Some(theirs)) if ours == theirs => head.clone(),
        (Some(ours), Some(theirs)) => {
            if crate::merge::is_ancestor(worktree, ours, theirs).await? {
                Some(theirs.clone())
            } else if crate::merge::is_ancestor(worktree, theirs, ours).await? || !take {
                // Diverged with changes here too: the incoming work comes as files.
                Some(ours.clone())
            } else {
                Some(theirs.clone())
            }
        }
    };
    let (new_tree, conflicts) = if take {
        (incoming_tree, Vec::new())
    } else if base == Some(incoming_tree.as_str()) {
        // Nothing changed over there since: ours stays.
        (tree.clone(), Vec::new())
    } else {
        let ours = commit_tree(worktree, &index.0, &tree, head.as_deref()).await?;
        merge_trees(worktree, &index.0, base, &ours, incoming).await?
    };
    if new_tree != tree {
        write_files(worktree, &index.0, &tree, &new_tree).await?;
    }
    if new_head != head
        && let Some(new_head) = &new_head
    {
        git(worktree, &["update-ref", "HEAD", new_head]).await?;
        // Staged as the new head: what differs from it shows as changed.
        git(worktree, &["read-tree", new_head]).await?;
    }
    if new_tree != tree || new_head != head {
        // Files written just now: their stat information, for the next look.
        let _ = git(worktree, &["update-index", "-q", "--refresh"]).await;
    }
    Ok(Applied {
        changed: new_tree != tree || new_head != head,
        tree: new_tree,
        conflicts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(dir: &Path, args: &[&str]) -> String {
        git(dir, args).await.unwrap().trim().to_owned()
    }

    async fn setup(dir: &Path) {
        run(dir, &["config", "user.email", "t@example.com"]).await;
        run(dir, &["config", "user.name", "T"]).await;
    }

    /// Sends `from`'s files to `to`, which last agreed with it on `base`;
    /// what was sent is what they agree on next.
    async fn send(from: &Path, to: &Path, base: Option<&str>, file: &Path) -> (Applied, String) {
        let r = "refs/stithy/sync/w";
        let snap = state(from, r).await.unwrap();
        let have = vec![run(to, &["rev-parse", "HEAD"]).await];
        if bundle(from, r, &have, file).await.unwrap() {
            unbundle(to, file, r).await.unwrap();
        } else {
            run(to, &["update-ref", r, &snap.commit]).await;
        }
        (apply(to, &snap.commit, base).await.unwrap(), snap.tree)
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[tokio::test]
    async fn work_goes_over_and_back_and_both_sides_merge() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        run(&a, &["init", "-q", "-b", "main"]).await;
        setup(&a).await;
        std::fs::write(a.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(a.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        run(&a, &["add", "."]).await;
        run(&a, &["commit", "-q", "-m", "first"]).await;
        run(dir.path(), &["clone", "-q", a.to_str().unwrap(), b.to_str().unwrap()]).await;
        setup(&b).await;
        let file = dir.path().join("x.bundle");

        // A's uncommitted work goes to B, which has none of its own.
        std::fs::write(a.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        std::fs::write(a.join("new.txt"), "new\n").unwrap();
        std::fs::create_dir_all(a.join("target")).unwrap();
        std::fs::write(a.join("target/out"), "ignored").unwrap();
        let (got, agreed) = send(&a, &b, None, &file).await;
        assert!(got.changed && got.conflicts.is_empty());
        assert_eq!(read(&b.join("new.txt")), "new\n");
        assert!(!b.join("target/out").exists(), "ignored files stay where they are");
        assert!(
            run(&b, &["status", "--porcelain"]).await.contains("a.txt"),
            "uncommitted there too"
        );

        // B commits and deletes a file; A is as they agreed: it takes it all.
        std::fs::remove_file(b.join("new.txt")).unwrap();
        run(&b, &["commit", "-q", "-am", "four"]).await;
        let (got, agreed) = send(&b, &a, Some(&agreed), &file).await;
        assert!(got.changed);
        assert!(!a.join("new.txt").exists());
        assert_eq!(run(&a, &["log", "-1", "--format=%s"]).await, "four");
        assert_eq!(run(&a, &["status", "--porcelain"]).await, "");

        // Both change: other lines merge.
        std::fs::write(a.join("a.txt"), "ONE\ntwo\nthree\nfour\n").unwrap();
        std::fs::write(b.join("a.txt"), "one\ntwo\nthree\nFOUR\n").unwrap();
        let (got, agreed) = send(&b, &a, Some(&agreed), &file).await;
        assert!(got.conflicts.is_empty(), "{got:?}");
        assert_eq!(read(&a.join("a.txt")), "ONE\ntwo\nthree\nFOUR\n");
        // B is at what it sent: it takes A's merge.
        let (got, agreed) = send(&a, &b, Some(&agreed), &file).await;
        assert!(got.changed);
        assert_eq!(read(&b.join("a.txt")), "ONE\ntwo\nthree\nFOUR\n");

        // The same line on both sides conflicts.
        std::fs::write(a.join("a.txt"), "1\ntwo\nthree\nFOUR\n").unwrap();
        std::fs::write(b.join("a.txt"), "uno\ntwo\nthree\nFOUR\n").unwrap();
        let (got, agreed) = send(&a, &b, Some(&agreed), &file).await;
        assert_eq!(got.conflicts, vec!["a.txt".to_owned()]);
        assert!(read(&b.join("a.txt")).contains("<<<<<<<"));

        // Nothing changed since: nothing to do.
        let (got, _) = send(&a, &b, Some(&agreed), &file).await;
        assert!(!got.changed);
    }
}
