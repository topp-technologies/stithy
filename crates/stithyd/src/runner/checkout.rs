//! The runner's own checkouts of the daemon's worktrees: in a
//! repository of its person's whose remote is the project's, or in a clone
//! it makes; the worktrees always in its data folder, so the person's own
//! working tree, index and branches stay as they are.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use stithy_core::{RunnerError, RunnerResult, SessionId};

use super::wire::{Checkout, Placed, Prepared};

/// The ref a worktree's snapshots travel under, the same on both sides.
pub fn sync_ref(key: &str) -> String {
    format!("refs/stithy/sync/{key}")
}

/// A worktree key: hex, as the daemon makes them.
pub fn check_key(key: &str) -> RunnerResult<()> {
    if (8..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(RunnerError::Invalid(format!("invalid worktree key {key:?}")))
    }
}

fn failed(e: impl Into<anyhow::Error>) -> RunnerError {
    RunnerError::Failed(e.into())
}

/// One worktree the runner keeps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kept {
    pub path: PathBuf,
    /// Where repository-wide git commands run (its folder, or the bare repository).
    pub repo: PathBuf,
    pub daemon_path: PathBuf,
    /// The tree the two sides last agreed on.
    pub base: Option<String>,
    /// A snapshot commit both sides have.
    pub last: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    /// By the daemon's repository key: where its repository is here.
    repos: BTreeMap<String, PathBuf>,
    /// By worktree key.
    worktrees: BTreeMap<String, Kept>,
    /// Which worktree each session works in, to send its files up first.
    sessions: BTreeMap<String, String>,
}

pub struct Checkouts {
    data: PathBuf,
    /// Folders whose repositories the runner may use.
    folders: Vec<PathBuf>,
    /// Repositories named for a remote in the runner's config.
    named: BTreeMap<String, PathBuf>,
    state: Mutex<State>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

/// A remote's URL as a key: without scheme, user, `.git` and trailing slashes.
pub fn remote_key(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    // scp-like `host:path` and `host/path` are the same place.
    rest.replacen(':', "/", 1).to_lowercase()
}

impl Checkouts {
    pub fn new(data: PathBuf, folders: Vec<PathBuf>, named: BTreeMap<String, PathBuf>) -> Self {
        let state = std::fs::read(data.join("checkouts.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            data,
            folders,
            named,
            state: Mutex::new(state),
            locks: Mutex::new(HashMap::new()),
        }
    }

    /// Where agents may work: the runner's worktrees and the person's folders.
    pub fn roots(&self) -> Vec<PathBuf> {
        // Its worktrees and its own clones (a project's main checkout).
        let mut roots = vec![self.data.join("worktrees"), self.data.join("repos")];
        roots.extend(self.folders.iter().cloned());
        roots.extend(self.named.values().cloned());
        // Beside a bare repository named in `repos`, its worktrees.
        roots.extend(self.named.values().filter_map(|p| worktree_base(p)));
        roots
    }

    fn save(&self, state: &State) {
        let write = || -> anyhow::Result<()> {
            std::fs::create_dir_all(&self.data)?;
            let tmp = self.data.join("checkouts.json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
            std::fs::rename(tmp, self.data.join("checkouts.json"))?;
            Ok(())
        };
        if let Err(e) = write() {
            tracing::warn!(error = %e, "keeping the checkouts failed");
        }
    }

    /// One at a time per worktree.
    pub fn lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(key.to_owned()).or_default().clone()
    }

    pub fn kept(&self, key: &str) -> Option<Kept> {
        self.state.lock().unwrap().worktrees.get(key).cloned()
    }

    /// The worktree a session works in, by its working directory.
    pub fn note_session(&self, session: SessionId, cwd: &Path) {
        let mut state = self.state.lock().unwrap();
        let Some(key) = state
            .worktrees
            .iter()
            .find(|(_, k)| cwd.starts_with(&k.path))
            .map(|(key, _)| key.clone())
        else {
            return;
        };
        state.sessions.insert(session.to_string(), key);
        // Only the newest ones matter.
        while state.sessions.len() > 500 {
            let first = state.sessions.keys().next().cloned();
            if let Some(first) = first {
                state.sessions.remove(&first);
            }
        }
        self.save(&state);
    }

    pub fn session_worktree(&self, session: &str) -> Option<String> {
        self.state.lock().unwrap().sessions.get(session).cloned()
    }

    /// The worktrees with sessions, to look at now and then.
    pub fn busy(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        let mut keys: Vec<String> = state.sessions.values().cloned().collect();
        keys.sort();
        keys.dedup();
        keys.retain(|k| state.worktrees.contains_key(k));
        keys
    }

    /// The worktree kept for a worktree of the daemon's.
    pub fn busy_key_for(&self, daemon_path: &Path) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .worktrees
            .iter()
            .find(|(_, k)| k.daemon_path == daemon_path)
            .map(|(key, _)| key.clone())
    }

    /// Records what the two sides agree on now.
    pub fn agreed(&self, key: &str, base: &str, last: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(kept) = state.worktrees.get_mut(key) {
            kept.base = Some(base.to_owned());
            kept.last = Some(last.to_owned());
        }
        self.save(&state);
    }

    /// The repository of the person's whose remote is `remote`: named in
    /// the config, or found in the folders the runner may use.
    async fn find_own(&self, remote: &str) -> Option<PathBuf> {
        let wanted = remote_key(remote);
        if let Some(path) = self.named.iter().find(|(r, _)| remote_key(r) == wanted).map(|(_, p)| p) {
            return Some(path.clone());
        }
        for folder in &self.folders {
            for candidate in repositories_in(folder, 3) {
                let Ok(remotes) = git(&candidate, &["remote", "-v"]).await else {
                    continue;
                };
                if remotes
                    .lines()
                    .filter_map(|l| l.split_whitespace().nth(1))
                    .any(|url| remote_key(url) == wanted)
                {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// The repository for the daemon's, made or found the first time.
    async fn repo(&self, checkout: &Checkout) -> RunnerResult<PathBuf> {
        if let Some(path) = self.state.lock().unwrap().repos.get(&checkout.repo).cloned()
            && path.exists()
        {
            return Ok(path);
        }
        let path = match checkout.remote.as_deref() {
            Some(remote) => self.find_own(remote).await,
            None => None,
        };
        let path = match path {
            Some(path) => {
                tracing::info!(repo = %path.display(), "working in the person's own repository");
                path
            }
            None => {
                let path = self.data.join("repos").join(&checkout.repo);
                if !path.exists() {
                    std::fs::create_dir_all(&path).map_err(failed)?;
                    git(&path, &["init", "-q", "--bare"]).await?;
                    if let Some(remote) = &checkout.remote {
                        // Pulls and pushes of the person's go there (their credentials).
                        git(&path, &["remote", "add", "origin", remote]).await?;
                    }
                }
                path
            }
        };
        let mut state = self.state.lock().unwrap();
        state.repos.insert(checkout.repo.clone(), path.clone());
        self.save(&state);
        Ok(path)
    }

    /// What the runner has of a worktree.
    pub async fn prepare(&self, checkout: &Checkout) -> RunnerResult<Prepared> {
        check_key(&checkout.key)?;
        let kept = self.kept(&checkout.key).filter(|k| k.path.exists());
        let mut have = Vec::new();
        if let Some(kept) = &kept {
            have.extend(kept.last.clone());
            if let Ok(head) = git(&kept.path, &["rev-parse", "HEAD"]).await {
                have.push(head.trim().to_owned());
            }
        }
        let repo = kept
            .as_ref()
            .map(|k| k.repo.clone())
            .or_else(|| self.state.lock().unwrap().repos.get(&checkout.repo).cloned());
        // Heads of the repository: most of a bundle's history is there already.
        if let Some(repo) = repo
            && let Ok(heads) = git(
                &repo,
                &[
                    "for-each-ref",
                    "--count=30",
                    "--sort=-committerdate",
                    "--format=%(objectname)",
                    "refs/heads",
                    "refs/remotes",
                    "refs/stithy",
                ],
            )
            .await
        {
            have.extend(heads.lines().map(str::to_owned));
        }
        have.sort();
        have.dedup();
        Ok(Prepared {
            exists: kept.is_some(),
            have,
            base: kept.and_then(|k| k.base),
        })
    }

    /// Brings the daemon's files (`commit`, from `bundle`) into the runner's
    /// worktree, made the first time.
    pub async fn down(&self, checkout: &Checkout, commit: &str, bundle: Option<&Path>) -> RunnerResult<Placed> {
        check_key(&checkout.key)?;
        let reference = sync_ref(&checkout.key);
        let repo = self.repo(checkout).await?;
        if let Some(bundle) = bundle {
            stithy_git::sync::unbundle(&repo, bundle, &reference)
                .await
                .map_err(failed)?;
        }
        let kept = self.kept(&checkout.key).filter(|k| k.path.exists());
        let kept = match kept {
            Some(kept) => kept,
            None => self.add_worktree(checkout, &repo, commit).await?,
        };
        let applied = stithy_git::sync::apply(&kept.path, commit, kept.base.as_deref())
            .await
            .map_err(failed)?;
        let sent = git(&kept.path, &["rev-parse", &format!("{commit}^{{tree}}")]).await?;
        {
            let mut state = self.state.lock().unwrap();
            let mut kept = kept.clone();
            kept.base = Some(sent.trim().to_owned());
            kept.last = Some(commit.to_owned());
            kept.daemon_path = checkout.daemon_path.clone();
            state.worktrees.insert(checkout.key.clone(), kept);
            self.save(&state);
        }
        let repo_info = stithy_git::discover(&kept.path).await.map_err(failed)?;
        // A clone of the runner's is bare: no working tree of its own, so the
        // worktree stands for the repository's root.
        let bare = git(&repo, &["rev-parse", "--is-bare-repository"])
            .await
            .is_ok_and(|b| b.trim() == "true");
        Ok(Placed {
            root: if bare { kept.path.clone() } else { repo_info.root },
            worktree: kept.path,
            git_dir: repo_info.git_dir,
            conflicts: applied.conflicts,
        })
    }

    async fn add_worktree(&self, checkout: &Checkout, repo: &Path, commit: &str) -> RunnerResult<Kept> {
        let name: String = checkout
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .take(60)
            .collect();
        let name = name.trim_start_matches('.');
        let own_clone = repo.starts_with(&self.data);
        let bare = git(repo, &["rev-parse", "--is-bare-repository"])
            .await
            .is_ok_and(|b| b.trim() == "true");
        // A bare repository of the person's keeps its worktrees beside it, as
        // theirs are; otherwise they go in the runner's folder.
        let path = match worktree_base(repo).filter(|_| bare && !own_clone) {
            Some(base) if !base.join(name).exists() => base.join(name),
            Some(base) => base.join(format!("{name}-{}", &checkout.key[..8])),
            None => {
                let short: String = checkout.repo.chars().take(12).collect();
                self.data
                    .join("worktrees")
                    .join(short)
                    .join(format!("{name}-{}", &checkout.key[..8]))
            }
        };
        std::fs::create_dir_all(path.parent().unwrap_or(&self.data)).map_err(failed)?;
        let start = git(repo, &["rev-parse", "--verify", "-q", &format!("{commit}^1")])
            .await
            .map(|s| s.trim().to_owned())
            .map_err(|_| RunnerError::Invalid("the project has no commit yet".into()))?;
        let wanted = checkout
            .branch
            .clone()
            .unwrap_or_else(|| format!("stithy/{}", checkout.key));
        let branch = if own_clone
            || git(repo, &["rev-parse", "--verify", "-q", &format!("refs/heads/{wanted}")])
                .await
                .is_err()
        {
            wanted
        } else {
            // A branch of the person's has the name: theirs stays theirs.
            format!("stithy/{wanted}")
        };
        let path_text = path.to_string_lossy().into_owned();
        git(repo, &["worktree", "add", "-q", "-B", &branch, &path_text, &start]).await?;
        Ok(Kept {
            path,
            repo: repo.to_owned(),
            daemon_path: checkout.daemon_path.clone(),
            base: None,
            last: None,
        })
    }
}

/// Whether `dir` is a bare repository itself (`app.git`, `.bare`).
fn is_bare_dir(dir: &Path) -> bool {
    dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir()
}

/// Where the worktrees of a bare repository go, beside it as people keep
/// theirs: `app/.bare` (or `app/.git`, or `app` whose `.git` file points
/// to one) → `app/`; `app.git` → `app/`; another bare `app` → `app.worktrees/`.
/// `None` for a repository with a working tree of its own.
pub fn worktree_base(repo: &Path) -> Option<PathBuf> {
    let file_name = repo.file_name()?.to_string_lossy().into_owned();
    if file_name == ".bare" || file_name == ".git" {
        return repo.parent().map(Path::to_path_buf);
    }
    // `app/` with a `.git` file pointing to its bare repository.
    if repo.join(".git").is_file() {
        return Some(repo.to_owned());
    }
    if !is_bare_dir(repo) {
        return None;
    }
    let parent = repo.parent()?;
    Some(match file_name.strip_suffix(".git") {
        Some(stem) if !stem.is_empty() => parent.join(stem),
        _ => parent.join(format!("{file_name}.worktrees")),
    })
}

/// Git repositories in `folder`, `depth` levels down at most: with a
/// working tree, or bare (`app.git`, `app/.bare`).
fn repositories_in(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if folder.join(".git").exists() || is_bare_dir(folder) {
        out.push(folder.to_owned());
        return out;
    }
    if folder.join(".bare").is_dir() {
        out.push(folder.join(".bare"));
        return out;
    }
    if depth == 0 {
        return out;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for dir in dirs.into_iter().take(500) {
        out.extend(repositories_in(&dir, depth - 1));
    }
    out
}

pub async fn git(dir: &Path, args: &[&str]) -> RunnerResult<String> {
    let output = stithy_git::command(dir)
        .args(args)
        .output()
        .await
        .context("running git")
        .map_err(RunnerError::Failed)?;
    if !output.status.success() {
        return Err(RunnerError::Failed(anyhow::anyhow!(
            "git {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_match_however_written() {
        let a = remote_key("git@github.com:Acme/Todo.git");
        assert_eq!(a, remote_key("https://github.com/acme/todo"));
        assert_eq!(a, remote_key("ssh://git@github.com/acme/todo.git/"));
        assert_ne!(a, remote_key("https://github.com/acme/todo-cli"));
    }

    #[test]
    fn bare_repositories_are_found_and_keep_their_worktrees_beside_them() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path();
        let init = |path: &Path, bare: bool| {
            std::fs::create_dir_all(path).unwrap();
            let mut git = std::process::Command::new("git");
            git.arg("-C").arg(path).args(["init", "-q"]);
            if bare {
                git.arg("--bare");
            }
            assert!(git.status().unwrap().success());
        };
        // app.git, beside its worktrees
        init(&src.join("app.git"), true);
        // tool/.bare with a .git file pointing to it
        init(&src.join("tool/.bare"), true);
        std::fs::write(src.join("tool/.git"), "gitdir: ./.bare\n").unwrap();
        // lib/.bare alone
        init(&src.join("lib/.bare"), true);
        // an ordinary checkout
        init(&src.join("site"), false);

        let mut found = repositories_in(src, 3);
        found.sort();
        assert_eq!(
            found,
            vec![
                src.join("app.git"),
                src.join("lib/.bare"),
                src.join("site"),
                src.join("tool")
            ]
        );
        assert_eq!(worktree_base(&src.join("app.git")), Some(src.join("app")));
        assert_eq!(worktree_base(&src.join("tool")), Some(src.join("tool")));
        assert_eq!(worktree_base(&src.join("lib/.bare")), Some(src.join("lib")));
        assert_eq!(worktree_base(&src.join("site")), None);
    }
}
