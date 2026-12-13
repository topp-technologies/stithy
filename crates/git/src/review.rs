//! What changed in a worktree: changed files, per-file diffs and the branch's
//! commits, for review.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;
use ts_rs::TS;

use crate::{GitError, Result, git};

/// git's well-known id of the empty tree, the base of an unborn branch.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Files larger than this aren't read to count lines or show as new files.
const MAX_TEXT_FILE: u64 = 1024 * 1024;
/// Diffs longer than this are cut off.
const MAX_DIFF: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    /// New and not yet added to git.
    Untracked,
    TypeChanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FileChange {
    pub path: String,
    /// The previous path of a renamed file.
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub additions: u32,
    pub deletions: u32,
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct Commit {
    pub id: String,
    pub short_id: String,
    pub summary: String,
    /// The message after the summary line, trimmed; empty if there is none.
    pub body: String,
    pub author: String,
    pub time: i64,
    /// On a remote-tracking branch already: rewriting it needs a force push.
    pub pushed: bool,
}

/// The commit changes are compared against: the merge base of `base` and
/// HEAD, or HEAD itself when `base` is None. Falls back to HEAD when `base`
/// doesn't exist, and to the empty tree on an unborn branch.
pub async fn base_commit(worktree: &Path, base: Option<&str>) -> Result<String> {
    let head = match git(worktree, &["rev-parse", "--verify", "-q", "HEAD"]).await {
        Ok(out) => out.trim().to_owned(),
        Err(GitError::Failed { .. }) => return Ok(EMPTY_TREE.to_owned()),
        Err(e) => return Err(e),
    };
    let Some(base) = base else { return Ok(head) };
    match git(worktree, &["merge-base", base, "HEAD"]).await {
        Ok(out) => Ok(out.trim().to_owned()),
        Err(GitError::Failed { .. }) => Ok(head),
        Err(e) => Err(e),
    }
}

/// Files that differ between `base` (a commit) and the working tree,
/// including staged, unstaged and untracked changes, sorted by path.
pub async fn changes(worktree: &Path, base: &str) -> Result<Vec<FileChange>> {
    let names = git(worktree, &["diff", "--name-status", "-z", "-M", base]).await?;
    let stats = git(worktree, &["diff", "--numstat", "-z", "-M", base]).await?;
    let mut counts = parse_numstat(&stats);
    let mut out: Vec<FileChange> = parse_name_status(&names)
        .into_iter()
        .map(|(kind, path, old_path)| {
            let (additions, deletions, binary) = counts.remove(&path).unwrap_or((0, 0, false));
            FileChange {
                path,
                old_path,
                kind,
                additions,
                deletions,
                binary,
            }
        })
        .collect();

    let untracked = git(worktree, &["ls-files", "--others", "--exclude-standard", "-z"]).await?;
    for path in untracked.split('\0').filter(|p| !p.is_empty()) {
        let (lines, binary) = count_lines(&worktree.join(path)).await;
        out.push(FileChange {
            path: path.to_owned(),
            old_path: None,
            kind: ChangeKind::Untracked,
            additions: lines,
            deletions: 0,
            binary,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The unified diff of one file against `base`, and whether it was cut off.
/// `old_path` is the previous name of a renamed file.
pub async fn file_diff(worktree: &Path, base: &str, path: &str, old_path: Option<&str>) -> Result<(String, bool)> {
    let tracked = git(worktree, &["ls-files", "--error-unmatch", "--", path])
        .await
        .is_ok()
        || git(worktree, &["cat-file", "-e", &format!("{base}:{path}")])
            .await
            .is_ok()
        || old_path.is_some();
    let out = if tracked {
        let mut args = vec!["diff", "-M", base, "--"];
        args.extend(old_path);
        args.push(path);
        git(worktree, &args).await?
    } else {
        // An untracked file: everything is new. `--no-index` exits 1 on differences.
        git_allow(worktree, &["diff", "--no-index", "--", "/dev/null", path], &[0, 1]).await?
    };
    Ok(truncate(out))
}

/// Commits on HEAD since `base`, newest first.
pub async fn commits(worktree: &Path, base: &str) -> Result<Vec<Commit>> {
    if base == EMPTY_TREE {
        return Ok(Vec::new());
    }
    let range = format!("{base}..HEAD");
    let out = git(
        worktree,
        &[
            "log",
            "--format=%H%x1f%h%x1f%s%x1f%an%x1f%at%x1f%b%x1e",
            "-n",
            "200",
            &range,
        ],
    )
    .await?;
    // What no remote-tracking branch has yet.
    let unpushed = git(worktree, &["rev-list", "-n", "200", &range, "--not", "--remotes"]).await?;
    let unpushed: std::collections::HashSet<&str> = unpushed.lines().collect();
    Ok(out
        .split('\x1e')
        .filter_map(|rec| {
            let mut f = rec.trim_start_matches('\n').split('\x1f');
            let id = f.next().filter(|s| !s.is_empty())?.to_owned();
            Some(Commit {
                short_id: f.next()?.to_owned(),
                summary: f.next()?.to_owned(),
                author: f.next()?.to_owned(),
                time: f.next()?.trim().parse().ok()?,
                body: f.next().unwrap_or_default().trim().to_owned(),
                pushed: !unpushed.contains(id.as_str()),
                id,
            })
        })
        .collect())
}

/// A commit the branch's reflog says was made on it: when, and whether it
/// amended the one before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub id: String,
    /// When the branch got it (for an amend, the amend's time).
    pub time: i64,
    pub amend: bool,
}

/// The commits made on `branch`, oldest first, as its reflog keeps them
/// (none without one, e.g. in a bare repository by default). Resets and
/// rebases are left out: only what was committed there.
pub async fn made_on(worktree: &Path, branch: &str) -> Result<Vec<Made>> {
    let reference = format!("refs/heads/{branch}");
    let out = git(
        worktree,
        &[
            "log",
            "-g",
            "--date=unix",
            "--format=%H%x1f%gd%x1f%gs",
            "-n",
            "500",
            &reference,
            "--",
        ],
    )
    .await?;
    let mut made: Vec<Made> = out
        .lines()
        .filter_map(|line| {
            let mut f = line.split('\x1f');
            let id = f.next().filter(|s| !s.is_empty())?.to_owned();
            // "refs/heads/x@{1763000000}"
            let time = f.next()?.rsplit_once('{')?.1.trim_end_matches('}').parse().ok()?;
            let what = f.next()?;
            let action = what.split_once(':').map_or(what, |(a, _)| a);
            (action.starts_with("commit") || action.starts_with("cherry-pick")).then(|| Made {
                id,
                time,
                amend: action == "commit (amend)",
            })
        })
        .collect();
    made.reverse();
    Ok(made)
}

/// One commit, if the repository still has it.
pub async fn commit_info(worktree: &Path, id: &str) -> Result<Option<Commit>> {
    let spec = format!("{id}^{{commit}}");
    if git(worktree, &["rev-parse", "--verify", "-q", "--end-of-options", &spec])
        .await
        .is_err()
    {
        return Ok(None);
    }
    let out = git(
        worktree,
        &[
            "log",
            "-1",
            "--format=%H%x1f%h%x1f%s%x1f%an%x1f%at%x1f%b",
            "--end-of-options",
            id,
        ],
    )
    .await?;
    let mut f = out.split('\x1f');
    let (Some(id), Some(short_id), Some(summary), Some(author), Some(time)) =
        (f.next(), f.next(), f.next(), f.next(), f.next())
    else {
        return Ok(None);
    };
    Ok(Some(Commit {
        id: id.trim().to_owned(),
        short_id: short_id.to_owned(),
        summary: summary.to_owned(),
        author: author.to_owned(),
        time: time.trim().parse().unwrap_or_default(),
        body: f.next().unwrap_or_default().trim().to_owned(),
        // Pushed when a remote branch has it, as the list of the branch's commits says.
        pushed: is_pushed(worktree, id.trim()).await,
    }))
}

/// Whether a remote-tracking branch contains the commit.
async fn is_pushed(worktree: &Path, id: &str) -> bool {
    git(worktree, &["branch", "-r", "--contains", id])
        .await
        .is_ok_and(|out| !out.trim().is_empty())
}

/// Whether `id` is in HEAD's history.
pub async fn in_head(worktree: &Path, id: &str) -> bool {
    git(worktree, &["merge-base", "--is-ancestor", id, "HEAD"])
        .await
        .is_ok()
}

/// Whether `rev` names a commit, as its full id.
pub async fn resolve_commit(worktree: &Path, rev: &str) -> Result<Option<String>> {
    let spec = format!("{rev}^{{commit}}");
    match git(worktree, &["rev-parse", "--verify", "-q", "--end-of-options", &spec]).await {
        Ok(out) => Ok(Some(out.trim().to_owned())),
        Err(GitError::Failed { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The files one commit changed (against its first parent), sorted by path.
pub async fn commit_changes(worktree: &Path, commit: &str) -> Result<Vec<FileChange>> {
    let tree_args = |format: &'static str| {
        [
            "diff-tree",
            "-r",
            "-z",
            "-M",
            "--root",
            "--no-commit-id",
            format,
            commit,
        ]
    };
    let names = git(worktree, &tree_args("--name-status")).await?;
    let stats = git(worktree, &tree_args("--numstat")).await?;
    let mut counts = parse_numstat(&stats);
    let mut out: Vec<FileChange> = parse_name_status(&names)
        .into_iter()
        .map(|(kind, path, old_path)| {
            let (additions, deletions, binary) = counts.remove(&path).unwrap_or((0, 0, false));
            FileChange {
                path,
                old_path,
                kind,
                additions,
                deletions,
                binary,
            }
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The unified diff of one file in one commit, and whether it was cut off.
pub async fn commit_file_diff(
    worktree: &Path,
    commit: &str,
    path: &str,
    old_path: Option<&str>,
) -> Result<(String, bool)> {
    let mut args = vec!["diff-tree", "-p", "-M", "--root", "--no-commit-id", commit, "--"];
    args.extend(old_path);
    args.push(path);
    Ok(truncate(git(worktree, &args).await?))
}

/// Files that differ between two commits (e.g. a base and a snapshot), sorted by path.
pub async fn tree_changes(dir: &Path, from: &str, to: &str) -> Result<Vec<FileChange>> {
    let names = git(dir, &["diff", "--name-status", "-z", "-M", from, to]).await?;
    let stats = git(dir, &["diff", "--numstat", "-z", "-M", from, to]).await?;
    let mut counts = parse_numstat(&stats);
    let mut out: Vec<FileChange> = parse_name_status(&names)
        .into_iter()
        .map(|(kind, path, old_path)| {
            let (additions, deletions, binary) = counts.remove(&path).unwrap_or((0, 0, false));
            FileChange {
                path,
                old_path,
                kind,
                additions,
                deletions,
                binary,
            }
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The unified diff of one file between two commits, and whether it was cut off.
pub async fn tree_file_diff(
    dir: &Path,
    from: &str,
    to: &str,
    path: &str,
    old_path: Option<&str>,
) -> Result<(String, bool)> {
    let mut args = vec!["diff", "-M", from, to, "--"];
    args.extend(old_path);
    args.push(path);
    Ok(truncate(git(dir, &args).await?))
}

/// The oldest commit on HEAD after `since` that changed `path`.
pub async fn first_commit_touching(dir: &Path, since: &str, path: &str) -> Result<Option<Commit>> {
    let range = format!("{since}..HEAD");
    let out = match git(
        dir,
        &[
            "log",
            "--reverse",
            "--format=%H%x1f%h%x1f%s%x1f%an%x1f%at",
            &range,
            "--",
            path,
        ],
    )
    .await
    {
        Ok(out) => out,
        // `since` is gone (rewritten history): nothing to say.
        Err(GitError::Failed { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(out.lines().next().and_then(|line| {
        let mut f = line.split('\x1f');
        Some(Commit {
            id: f.next()?.to_owned(),
            short_id: f.next()?.to_owned(),
            summary: f.next()?.to_owned(),
            author: f.next()?.to_owned(),
            time: f.next()?.trim().parse().ok()?,
            body: String::new(),
            pushed: false,
        })
    }))
}

/// Whether the worktree has changes that aren't committed, new files included.
pub async fn has_uncommitted(worktree: &Path) -> Result<bool> {
    Ok(!git(worktree, &["status", "--porcelain", "-z"]).await?.is_empty())
}

/// Paths of the worktree's files that git doesn't ignore (tracked or not),
/// at most `limit`; the flag says whether there were more.
pub async fn list_files(worktree: &Path, limit: usize) -> Result<(Vec<String>, bool)> {
    let out = git(
        worktree,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--deduplicate",
            "-z",
        ],
    )
    .await?;
    let mut paths: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect();
    let truncated = paths.len() > limit;
    paths.truncate(limit);
    Ok((paths, truncated))
}

/// Names of the entries directly in `dir` (relative to the worktree, "" for
/// its root) that git ignores.
pub async fn ignored_in(worktree: &Path, dir: &str) -> Result<Vec<String>> {
    let spec = if dir.is_empty() { ".".to_owned() } else { dir.to_owned() };
    let out = git(
        worktree,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
            "--",
            &spec,
        ],
    )
    .await?;
    let prefix = if dir.is_empty() {
        String::new()
    } else {
        format!("{}/", dir.trim_end_matches('/'))
    };
    Ok(out
        .split('\0')
        .filter_map(|p| p.strip_prefix(prefix.as_str()))
        .filter_map(|rest| {
            let name = rest.trim_end_matches('/');
            (!name.is_empty() && !name.contains('/')).then(|| name.to_owned())
        })
        .collect())
}

/// Like `git`, but treats the given exit codes as success.
async fn git_allow(dir: &Path, args: &[&str], ok: &[i32]) -> Result<String> {
    let output = crate::command(dir).args(args).output().await?;
    if !output.status.code().is_some_and(|c| ok.contains(&c)) {
        return Err(GitError::Failed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn truncate(mut s: String) -> (String, bool) {
    if s.len() <= MAX_DIFF {
        return (s, false);
    }
    let mut end = MAX_DIFF;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    // Cut at a line end so the last line isn't half shown.
    let end = s[..end].rfind('\n').map_or(end, |i| i + 1);
    s.truncate(end);
    (s, true)
}

/// Line count and binary flag of a file on disk; (0, true) for unreadable or large files.
async fn count_lines(path: &Path) -> (u32, bool) {
    match tokio::fs::metadata(path).await {
        Ok(m) if m.is_file() && m.len() <= MAX_TEXT_FILE => {}
        _ => return (0, true),
    }
    let Ok(bytes) = tokio::fs::read(path).await else {
        return (0, true);
    };
    if is_binary(&bytes) {
        return (0, true);
    }
    let lines = bytes.iter().filter(|&&b| b == b'\n').count() + usize::from(bytes.last().is_some_and(|&b| b != b'\n'));
    (u32::try_from(lines).unwrap_or(u32::MAX), false)
}

/// git's own heuristic: a NUL byte in the first 8000 bytes.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|&b| b == 0)
}

/// `-z --name-status`: `M\0path\0`, `R100\0old\0new\0`.
fn parse_name_status(out: &str) -> Vec<(ChangeKind, String, Option<String>)> {
    let mut fields = out.split('\0').filter(|f| !f.is_empty());
    let mut result = Vec::new();
    while let Some(status) = fields.next() {
        let kind = match status.as_bytes()[0] {
            b'A' => ChangeKind::Added,
            b'D' => ChangeKind::Deleted,
            b'R' | b'C' => ChangeKind::Renamed,
            b'T' => ChangeKind::TypeChanged,
            _ => ChangeKind::Modified,
        };
        if kind == ChangeKind::Renamed {
            let (Some(old), Some(new)) = (fields.next(), fields.next()) else {
                break;
            };
            result.push((kind, new.to_owned(), Some(old.to_owned())));
        } else {
            let Some(path) = fields.next() else { break };
            result.push((kind, path.to_owned(), None));
        }
    }
    result
}

/// `-z --numstat`: `add\tdel\tpath\0`, or `add\tdel\t\0old\0new\0` for renames;
/// `-` counts mean binary. Keyed by the (new) path.
fn parse_numstat(out: &str) -> HashMap<String, (u32, u32, bool)> {
    let mut fields = out.split('\0');
    let mut result = HashMap::new();
    while let Some(rec) = fields.next() {
        if rec.is_empty() {
            continue;
        }
        let mut parts = rec.splitn(3, '\t');
        let (Some(add), Some(del), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let path = if path.is_empty() {
            // A rename: the old and new path follow as their own fields.
            let _old = fields.next();
            fields.next().unwrap_or_default()
        } else {
            path
        };
        let binary = add == "-";
        result.insert(
            path.to_owned(),
            (add.parse().unwrap_or(0), del.parse().unwrap_or(0), binary),
        );
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "T"],
        ] {
            git(p, args).await.unwrap();
        }
        dir
    }

    #[tokio::test]
    async fn unborn_branch_compares_to_the_empty_tree() {
        let dir = repo().await;
        let p = dir.path();
        std::fs::write(p.join("a.txt"), "one\ntwo\n").unwrap();
        let base = base_commit(p, Some("main")).await.unwrap();
        assert_eq!(base, EMPTY_TREE);
        let files = changes(p, &base).await.unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].kind, files[0].additions), (ChangeKind::Untracked, 2));
        assert!(commits(p, &base).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn branch_changes_commits_and_diffs() {
        let dir = repo().await;
        let p = dir.path();
        std::fs::write(p.join("keep.txt"), "a\nb\nc\n").unwrap();
        std::fs::write(p.join("old.txt"), "x\ny\nz\nw\n").unwrap();
        std::fs::write(p.join("gone.txt"), "bye\n").unwrap();
        git(p, &["add", "."]).await.unwrap();
        git(p, &["commit", "-qm", "init"]).await.unwrap();
        git(p, &["switch", "-qc", "feat"]).await.unwrap();

        // Committed on the branch: a rename and a new file.
        git(p, &["mv", "old.txt", "new.txt"]).await.unwrap();
        std::fs::write(p.join("added.txt"), "1\n").unwrap();
        git(p, &["add", "."]).await.unwrap();
        git(p, &["commit", "-qm", "Rename and add"]).await.unwrap();
        // Uncommitted: an edit, a deletion, an untracked and a binary file.
        std::fs::write(p.join("keep.txt"), "a\nB\nc\nd\n").unwrap();
        std::fs::remove_file(p.join("gone.txt")).unwrap();
        std::fs::write(p.join("notes.md"), "hello").unwrap();
        std::fs::write(p.join("blob.bin"), [0u8, 1, 2]).unwrap();

        let base = base_commit(p, Some("main")).await.unwrap();
        let files = changes(p, &base).await.unwrap();
        let summary: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.kind, f.additions, f.deletions, f.binary))
            .collect();
        assert_eq!(
            summary,
            [
                ("added.txt", ChangeKind::Added, 1, 0, false),
                ("blob.bin", ChangeKind::Untracked, 0, 0, true),
                ("gone.txt", ChangeKind::Deleted, 0, 1, false),
                ("keep.txt", ChangeKind::Modified, 2, 1, false),
                ("new.txt", ChangeKind::Renamed, 0, 0, false),
                ("notes.md", ChangeKind::Untracked, 1, 0, false),
            ]
        );
        assert_eq!(files[4].old_path.as_deref(), Some("old.txt"));

        let log = commits(p, &base).await.unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].summary, "Rename and add");

        // Only uncommitted work against HEAD.
        let head = base_commit(p, None).await.unwrap();
        let paths: Vec<_> = changes(p, &head).await.unwrap().into_iter().map(|f| f.path).collect();
        assert_eq!(paths, ["blob.bin", "gone.txt", "keep.txt", "notes.md"]);

        let (diff, cut) = file_diff(p, &base, "keep.txt", None).await.unwrap();
        assert!(!cut);
        assert!(diff.contains("-b\n+B\n") && diff.contains("+d\n"), "{diff}");
        let (diff, _) = file_diff(p, &base, "notes.md", None).await.unwrap();
        assert!(diff.contains("+hello"), "{diff}");
        let (diff, _) = file_diff(p, &base, "new.txt", Some("old.txt")).await.unwrap();
        assert!(diff.contains("rename from old.txt"), "{diff}");
        let (diff, _) = file_diff(p, &base, "gone.txt", None).await.unwrap();
        assert!(diff.contains("-bye"), "{diff}");
    }

    #[tokio::test]
    async fn an_amended_commit_stays_in_the_branch_history() {
        let dir = repo().await;
        let p = dir.path();
        std::fs::write(p.join("a.txt"), "a\n").unwrap();
        git(p, &["add", "."]).await.unwrap();
        git(p, &["commit", "-qm", "init"]).await.unwrap();
        git(p, &["switch", "-qc", "feat"]).await.unwrap();
        std::fs::write(p.join("a.txt"), "b\n").unwrap();
        git(p, &["commit", "-qam", "change"]).await.unwrap();
        let first = git(p, &["rev-parse", "HEAD"]).await.unwrap().trim().to_owned();
        std::fs::write(p.join("a.txt"), "c\n").unwrap();
        git(p, &["commit", "-qa", "--amend", "--no-edit"]).await.unwrap();
        let amend = git(p, &["rev-parse", "HEAD"]).await.unwrap().trim().to_owned();

        let made = made_on(p, "feat").await.unwrap();
        let shown: Vec<_> = made.iter().map(|m| (m.id.as_str(), m.amend)).collect();
        assert_eq!(shown, [(first.as_str(), false), (amend.as_str(), true)]);
        // The replaced one is still there to open, and no longer on the branch.
        assert!(!in_head(p, &first).await);
        assert!(in_head(p, &amend).await);
        let replaced = commit_info(p, &first).await.unwrap().unwrap();
        assert_eq!(
            (replaced.id.as_str(), replaced.summary.as_str()),
            (first.as_str(), "change")
        );
        assert!(commit_info(p, "0123456789abcdef0123").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn lists_files_git_does_not_ignore() {
        let dir = repo().await;
        let p = dir.path();
        std::fs::create_dir_all(p.join("src/build")).unwrap();
        std::fs::write(p.join(".gitignore"), "build/\n").unwrap();
        std::fs::write(p.join("src/build/x.o"), "").unwrap();
        std::fs::write(p.join("src/a.rs"), "").unwrap();
        std::fs::write(p.join("b.txt"), "").unwrap();
        git(p, &["add", "b.txt"]).await.unwrap();
        let (mut paths, truncated) = list_files(p, 100).await.unwrap();
        paths.sort();
        assert_eq!(
            (paths.as_slice(), truncated),
            ([".gitignore", "b.txt", "src/a.rs"].map(String::from).as_slice(), false)
        );
        assert_eq!(list_files(p, 2).await.unwrap().0.len(), 2);
        assert!(list_files(p, 2).await.unwrap().1);
    }

    #[tokio::test]
    async fn ignored_entries_of_a_directory() {
        let dir = repo().await;
        let p = dir.path();
        std::fs::create_dir_all(p.join("src/build")).unwrap();
        std::fs::write(p.join(".gitignore"), "build/\n*.log\n").unwrap();
        std::fs::write(p.join("src/build/x.o"), "").unwrap();
        std::fs::write(p.join("src/a.log"), "").unwrap();
        std::fs::write(p.join("src/a.rs"), "").unwrap();
        std::fs::write(p.join("top.log"), "").unwrap();
        let mut found = ignored_in(p, "src").await.unwrap();
        found.sort();
        assert_eq!(found, ["a.log", "build"]);
        assert_eq!(ignored_in(p, "").await.unwrap(), ["top.log"]);
    }

    #[tokio::test]
    async fn single_commits_and_what_is_pushed() {
        let dir = repo().await;
        let p = dir.path();
        std::fs::write(p.join("a.txt"), "one\n").unwrap();
        git(p, &["add", "a.txt"]).await.unwrap();
        git(p, &["commit", "-qm", "First"]).await.unwrap();
        let base = base_commit(p, None).await.unwrap();
        git(p, &["switch", "-qc", "work"]).await.unwrap();
        std::fs::write(p.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(p.join("b.txt"), "new\n").unwrap();
        git(p, &["add", "-A"]).await.unwrap();
        git(p, &["commit", "-qm", "Second\n\nWhy it matters."]).await.unwrap();
        assert!(!has_uncommitted(p).await.unwrap());

        // A remote has the first commit of the branch only.
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "-q", "--bare"]).await.unwrap();
        git(p, &["remote", "add", "origin", remote.path().to_str().unwrap()])
            .await
            .unwrap();
        git(p, &["push", "-q", "origin", "HEAD~0:refs/heads/work"])
            .await
            .unwrap();
        std::fs::write(p.join("b.txt"), "newer\n").unwrap();
        assert!(has_uncommitted(p).await.unwrap());
        git(p, &["commit", "-qam", "Third"]).await.unwrap();

        let commits = commits(p, &base).await.unwrap();
        let shown: Vec<_> = commits
            .iter()
            .map(|c| (c.summary.as_str(), c.body.as_str(), c.pushed))
            .collect();
        assert_eq!(shown, [("Third", "", false), ("Second", "Why it matters.", true)]);

        let second = &commits[1].id;
        // One commit on its own says the same of being pushed.
        assert!(commit_info(p, second).await.unwrap().unwrap().pushed);
        assert!(!commit_info(p, &commits[0].id).await.unwrap().unwrap().pushed);
        let files = commit_changes(p, second).await.unwrap();
        let files: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.kind, f.additions)).collect();
        assert_eq!(
            files,
            [("a.txt", ChangeKind::Modified, 1), ("b.txt", ChangeKind::Added, 1)]
        );
        let (diff, cut) = commit_file_diff(p, second, "b.txt", None).await.unwrap();
        assert!(diff.contains("+new") && !diff.contains("newer") && !cut, "{diff}");
        assert_eq!(resolve_commit(p, &second[..8]).await.unwrap().as_ref(), Some(second));
        assert_eq!(resolve_commit(p, "deadbeef").await.unwrap(), None);
    }

    #[test]
    fn truncates_at_a_line_end() {
        let s = "line\n".repeat(MAX_DIFF / 5 + 10);
        let (out, cut) = truncate(s);
        assert!(cut && out.len() <= MAX_DIFF && out.ends_with('\n'));
    }
}
