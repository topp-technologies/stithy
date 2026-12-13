//! Watches every worktree's files (and the shared git directory) and publishes
//! a debounced `WorktreeChanged` event when something changes, so the UI's
//! changes, diffs and file views update live.
//!
//! Directories are watched one by one (not recursively) so ignored and heavy
//! folders such as `node_modules` or `target` never cost inotify watches.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use stithy_core::{Event, Project, ProjectId, WorktreeId};
use stithy_store::Store;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::EventBus;

/// Quiet time before changes are reported; agents write in bursts.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// Folders never watched, ignored or not.
const SKIP: &[&str] = &[
    ".git",
    ".stithy",
    "node_modules",
    "target",
    ".direnv",
    ".devenv",
    "__pycache__",
    ".venv",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Worktree(ProjectId, WorktreeId),
    /// The shared git directory: commits, index and HEAD of all worktrees.
    GitDir(ProjectId),
}

pub fn spawn(store: Store, bus: EventBus) {
    tokio::spawn(async move {
        if let Err(e) = run(store, bus).await {
            tracing::error!(error = %e, "worktree watcher stopped");
        }
    });
}

struct State {
    watcher: RecommendedWatcher,
    dirs: HashMap<PathBuf, Target>,
    /// Ignored paths per worktree root, from git.
    ignored: HashMap<PathBuf, HashSet<PathBuf>>,
    worktrees: HashMap<ProjectId, Vec<WorktreeId>>,
}

async fn run(store: Store, bus: EventBus) -> anyhow::Result<()> {
    let (tx, mut fs_events) = mpsc::unbounded_channel();
    let watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })?;
    let mut state = State {
        watcher,
        dirs: HashMap::new(),
        ignored: HashMap::new(),
        worktrees: HashMap::new(),
    };
    let mut bus_events = bus.subscribe();
    for project in store.projects().list_all().await? {
        state.sync(&store, &project).await;
    }

    let mut pending: HashSet<(ProjectId, WorktreeId)> = HashSet::new();
    let mut deadline: Option<Instant> = None;
    loop {
        tokio::select! {
            ev = bus_events.recv() => match ev {
                Ok(Event::WorktreesChanged { project_id }) => {
                    match store.projects().get(project_id).await {
                        Ok(Some(project)) => state.sync(&store, &project).await,
                        Ok(None) => state.forget(project_id),
                        Err(e) => tracing::warn!(error = %e, "watcher: loading project"),
                    }
                }
                Ok(Event::ProjectsChanged) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let projects = store.projects().list_all().await.unwrap_or_default();
                    let alive: HashSet<_> = projects.iter().map(|p| p.id).collect();
                    let gone: Vec<_> = state.worktrees.keys().filter(|id| !alive.contains(id)).copied().collect();
                    for id in gone {
                        state.forget(id);
                    }
                    let new: Vec<_> = projects.iter().filter(|p| !state.worktrees.contains_key(&p.id)).collect();
                    for project in new {
                        state.sync(&store, project).await;
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
            },
            Some(res) = fs_events.recv() => {
                let Ok(event) = res else { continue };
                for target in state.handle(&event).await {
                    match target {
                        Target::Worktree(p, w) => { pending.insert((p, w)); }
                        Target::GitDir(p) => {
                            for w in state.worktrees.get(&p).into_iter().flatten() {
                                pending.insert((p, *w));
                            }
                        }
                    }
                }
                if !pending.is_empty() {
                    deadline = Some(Instant::now() + DEBOUNCE);
                }
            },
            () = sleep_until(deadline) => {
                deadline = None;
                for (project_id, worktree_id) in pending.drain() {
                    bus.publish(Event::WorktreeChanged { project_id, worktree_id });
                }
            }
        }
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

impl State {
    /// (Re)watches all worktrees of a project.
    async fn sync(&mut self, store: &Store, project: &Project) {
        self.forget(project.id);
        let worktrees = match store.worktrees().list_for_project(project.id).await {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!(error = %e, "watcher: loading worktrees");
                return;
            }
        };
        self.worktrees
            .insert(project.id, worktrees.iter().map(|w| w.id).collect());
        for wt in &worktrees {
            let ignored = ignored_paths(&wt.path).await;
            let target = Target::Worktree(project.id, wt.id);
            self.ignored.insert(wt.path.clone(), ignored);
            self.watch_tree(&wt.path, target).await;
        }
        // Commits, staging and checkouts show up in the git directory.
        let git_dir = project.git_dir.clone();
        let mut git_dirs = vec![git_dir.clone()];
        git_dirs.extend(subdirs(&git_dir.join("refs/heads")).await);
        if let Ok(mut rd) = tokio::fs::read_dir(git_dir.join("worktrees")).await {
            while let Ok(Some(e)) = rd.next_entry().await {
                git_dirs.push(e.path());
            }
        }
        for dir in git_dirs {
            self.watch(dir, Target::GitDir(project.id));
        }
    }

    fn forget(&mut self, project: ProjectId) {
        let dirs: Vec<PathBuf> = self
            .dirs
            .iter()
            .filter(|(_, t)| matches!(t, Target::Worktree(p, _) | Target::GitDir(p) if *p == project))
            .map(|(d, _)| d.clone())
            .collect();
        for dir in dirs {
            let _ = self.watcher.unwatch(&dir);
            self.dirs.remove(&dir);
            self.ignored.remove(&dir);
        }
        self.worktrees.remove(&project);
    }

    fn watch(&mut self, dir: PathBuf, target: Target) {
        if self.dirs.contains_key(&dir) {
            return;
        }
        match self.watcher.watch(&dir, RecursiveMode::NonRecursive) {
            Ok(()) => {
                self.dirs.insert(dir, target);
            }
            Err(e) => tracing::debug!(error = %e, dir = %dir.display(), "watcher: can't watch"),
        }
    }

    /// Watches `root` and every directory below it that isn't skipped.
    async fn watch_tree(&mut self, root: &Path, target: Target) {
        let ignored = self.ignored_for(root).cloned().unwrap_or_default();
        let start = root.to_owned();
        let dirs = tokio::task::spawn_blocking(move || walk(&start, &ignored))
            .await
            .unwrap_or_default();
        for dir in dirs {
            self.watch(dir, target);
        }
    }

    /// The ignore set of the worktree containing `path`.
    fn ignored_for(&self, path: &Path) -> Option<&HashSet<PathBuf>> {
        self.ignored
            .iter()
            .filter(|(root, _)| path.starts_with(root))
            .max_by_key(|(root, _)| root.as_os_str().len())
            .map(|(_, set)| set)
    }

    /// The targets an fs event touches; starts watching new directories.
    async fn handle(&mut self, event: &notify::Event) -> Vec<Target> {
        if matches!(event.kind, EventKind::Access(_)) {
            return Vec::new();
        }
        let mut hit = Vec::new();
        for path in &event.paths {
            let Some(target) = path
                .parent()
                .and_then(|p| self.dirs.get(p))
                .or_else(|| self.dirs.get(path))
                .copied()
            else {
                continue;
            };
            if let Target::GitDir(_) = target {
                // Object and lock churn isn't a change by itself.
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                if name.ends_with(".lock") || name == "objects" || name == "logs" {
                    continue;
                }
            } else if skipped(path, self.ignored_for(path)) {
                continue;
            }
            if matches!(event.kind, EventKind::Create(_)) && path.is_dir() {
                self.watch_tree(path, target).await;
            }
            if matches!(event.kind, EventKind::Remove(_)) {
                self.dirs.remove(path);
            }
            hit.push(target);
        }
        hit
    }
}

fn skipped(path: &Path, ignored: Option<&HashSet<PathBuf>>) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| SKIP.contains(&n))
        || ignored.is_some_and(|set| path.ancestors().any(|a| set.contains(a)))
}

/// Directories below `root` (and `root`) to watch, skipping ignored ones and
/// nested repositories or worktrees (they have their own `.git`).
fn walk(root: &Path, ignored: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let mut out = vec![root.to_owned()];
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            // Symlinks aren't followed.
            if !entry.file_type().is_ok_and(|t| t.is_dir()) || skipped(&path, Some(ignored)) {
                continue;
            }
            if path.join(".git").exists() {
                continue;
            }
            out.push(path.clone());
            stack.push(path);
            if out.len() > 50_000 {
                tracing::warn!(root = %root.display(), "watcher: too many directories, watching only some");
                return out;
            }
        }
    }
    out
}

/// Directories git ignores in a worktree, as absolute paths.
async fn ignored_paths(worktree: &Path) -> HashSet<PathBuf> {
    let out = stithy_git::command(worktree)
        .args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(std::process::Stdio::null())
        .output()
        .await;
    let Ok(out) = out else { return HashSet::new() };
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|p| p.ends_with('/'))
        .map(|p| worktree.join(p.trim_end_matches('/')))
        .collect()
}

async fn subdirs(root: &Path) -> Vec<PathBuf> {
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || walk(&root, &HashSet::new()))
        .await
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_skips_ignored_heavy_and_nested() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in ["src/a", "node_modules/x", "build/out", "nested/inner", ".git/objects"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("nested/.git"), "gitdir: elsewhere").unwrap();
        let ignored = HashSet::from([root.join("build")]);
        let mut found: Vec<_> = walk(root, &ignored)
            .into_iter()
            .map(|p| p.strip_prefix(root).unwrap().to_string_lossy().into_owned())
            .collect();
        found.sort();
        assert_eq!(found, ["", "src", "src/a"]);
    }
}
