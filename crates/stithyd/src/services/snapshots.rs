//! Snapshots of task worktrees at moments of their story (an agent's turn
//! ended, the task moved), and the task as it was at a moment: the code then,
//! and the line comments with what became of them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use stithy_core::{
    Event, Project, ReviewComment, SessionId, SessionState, SnapshotId, SnapshotReason, Task, TaskId, TaskSnapshot,
    Worktree, now_unix,
};
use stithy_git::review::{self as git, Commit, FileChange};
use stithy_store::Store;
use tokio::sync::broadcast;
use ts_rs::TS;

use super::review::FileDiff;
use super::{EventBus, ServiceError, ServiceResult, SessionManager, TaskService};

/// How far after a moment its snapshot may be taken: the button that ends a
/// round moves the task, and the snapshot of that move follows a moment later.
const SNAPSHOT_SLACK: i64 = 2;

#[derive(Clone)]
pub struct SnapshotService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    bus: EventBus,
    tasks: TaskService,
    sessions: SessionManager,
    /// One snapshot at a time per task.
    locks: Mutex<HashMap<TaskId, Arc<tokio::sync::Mutex<()>>>>,
}

/// The task as it was at `at`.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Moment {
    pub at: i64,
    /// The worktree's files then; none for tasks from before snapshots.
    pub snapshot: Option<TaskSnapshot>,
    /// The files the task had changed then, against its base then.
    pub files: Vec<FileChange>,
    /// Commits on the task's branch since.
    pub commits_since: u32,
    /// The files differ in a later snapshot, committed or not.
    pub changed_since: bool,
    /// Line comments written by then, with what became of them.
    pub comments: Vec<MomentComment>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MomentComment {
    pub comment: ReviewComment,
    /// The first commit after the comment that changed its file, once its lines changed.
    pub fixed_in: Option<Commit>,
}

/// The ref that keeps a task's snapshots: all of them sit under the task's.
fn ref_prefix(task: TaskId) -> String {
    format!("refs/stithy/snapshots/{task}/")
}

impl SnapshotService {
    pub fn new(store: Store, bus: EventBus, tasks: TaskService, sessions: SessionManager) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                bus,
                tasks,
                sessions,
                locks: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Snapshots when a task moves or one of its agents ends a turn, and drops
    /// a task's snapshots with it.
    pub fn spawn(&self) {
        let this = self.clone();
        let mut places = self.inner.tasks.subscribe_places();
        tokio::spawn(async move {
            loop {
                match places.recv().await {
                    Ok(change) => this.take_logged(&change.task, SnapshotReason::Moved, None).await,
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "snapshots fell behind on task moves");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        let this = self.clone();
        let mut transitions = self.inner.sessions.subscribe_transitions();
        tokio::spawn(async move {
            loop {
                match transitions.recv().await {
                    Ok(change) => {
                        let s = &change.session;
                        let turn_over = matches!(
                            (change.from, s.state),
                            (SessionState::Working, SessionState::Idle | SessionState::Waiting)
                                | (SessionState::Working | SessionState::Waiting, SessionState::Exited)
                        );
                        let Some(task) = s.task_id.filter(|_| turn_over && !s.is_task_assistant()) else {
                            continue;
                        };
                        match this.inner.tasks.get(task).await {
                            Ok(task) => this.take_logged(&task, SnapshotReason::TurnEnd, Some(s.id)).await,
                            Err(ServiceError::NotFound) => {}
                            Err(e) => tracing::debug!(error = %e, "reading a task to snapshot failed"),
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "snapshots fell behind on session events");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        let this = self.clone();
        let mut events = self.inner.bus.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::TaskRemoved { project_id, task_id }) => {
                        let project = match this.inner.store.projects().get(project_id).await {
                            Ok(Some(p)) => p,
                            _ => continue,
                        };
                        if let Err(e) = stithy_git::snapshot::delete_refs(&project.path, &ref_prefix(task_id)).await {
                            tracing::debug!(error = %e, task = %task_id, "deleting a task's snapshots failed");
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    async fn take_logged(&self, task: &Task, reason: SnapshotReason, session: Option<SessionId>) {
        if let Err(e) = self.take(task, reason, session).await {
            tracing::debug!(error = %e, task = %task.id, "snapshotting a task's worktree failed");
        }
    }

    /// Snapshots the task's worktree, unless its files are as in the last snapshot.
    pub async fn take(
        &self,
        task: &Task,
        reason: SnapshotReason,
        session: Option<SessionId>,
    ) -> ServiceResult<Option<TaskSnapshot>> {
        let Some(wt_id) = task.worktree_id else { return Ok(None) };
        let store = &self.inner.store;
        let Some(wt) = store.worktrees().get(wt_id).await? else {
            return Ok(None);
        };
        if !wt.path.is_dir() {
            return Ok(None);
        }
        let Some(project) = store.projects().get(task.project_id).await? else {
            return Ok(None);
        };
        let lock = self
            .inner
            .locks
            .lock()
            .expect("snapshot locks")
            .entry(task.id)
            .or_default()
            .clone();
        let _guard = lock.lock().await;
        let base_ref = wt.base_ref.clone().unwrap_or_else(|| project.default_branch.clone());
        let base_commit = git::base_commit(&wt.path, Some(&base_ref)).await?;
        let previous = store.snapshots().latest(task.id, wt_id).await?;
        let id = SnapshotId::new();
        let name = format!("{}{id}", ref_prefix(task.id));
        let Some(snap) =
            stithy_git::snapshot::snapshot(&wt.path, &name, previous.as_ref().map(|p| p.tree.as_str())).await?
        else {
            return Ok(None);
        };
        let snapshot = TaskSnapshot {
            id,
            task_id: task.id,
            worktree_id: wt_id,
            commit: snap.commit,
            tree: snap.tree,
            base_commit,
            reason,
            session_id: session,
            created_at: now_unix(),
        };
        store.snapshots().add(&snapshot).await?;
        Ok(Some(snapshot))
    }
}

/// Where git runs for a task's snapshots: its worktree, or the project's
/// checkout once the worktree is gone (they share the objects).
fn git_dir<'a>(project: &'a Project, worktree: Option<&'a Worktree>) -> &'a Path {
    match worktree {
        Some(wt) if wt.path.is_dir() => &wt.path,
        _ => &project.path,
    }
}

/// The task as it was at `at`.
pub async fn moment(
    store: &Store,
    project: &Project,
    task: &Task,
    worktree: Option<&Worktree>,
    at: i64,
) -> ServiceResult<Moment> {
    let dir = git_dir(project, worktree);
    let snapshot = store.snapshots().at(task.id, at + SNAPSHOT_SLACK).await?;
    let mut files = Vec::new();
    let mut commits_since = 0;
    let mut changed_since = false;
    if let Some(s) = &snapshot {
        let latest = store.snapshots().at(task.id, i64::MAX).await?;
        changed_since = latest.is_some_and(|l| l.tree != s.tree);
        // A snapshot whose objects are gone (a deleted repository) shows no files.
        files = git::tree_changes(dir, &s.base_commit, &s.commit)
            .await
            .unwrap_or_default();
        if let Some(wt) = worktree.filter(|wt| wt.path.is_dir()) {
            let base_ref = wt.base_ref.clone().unwrap_or_else(|| project.default_branch.clone());
            if let Ok(base) = git::base_commit(&wt.path, Some(&base_ref)).await {
                let commits = git::commits(&wt.path, &base).await.unwrap_or_default();
                commits_since = u32::try_from(commits.iter().filter(|c| c.time > s.created_at).count()).unwrap_or(0);
            }
        }
    }
    let mut comments = Vec::new();
    if let Some(wt) = task.worktree_id {
        for c in store.reviews().list_for_worktree(wt).await? {
            // Later, or a draft: only its author sees that, and it's no part of the story yet.
            if c.created_at > at || c.is_draft() {
                continue;
            }
            let fixed_in = match (&c.commit, c.code_changed_at) {
                (Some(commit), Some(_)) => git::first_commit_touching(dir, commit, &c.path).await.unwrap_or(None),
                _ => None,
            };
            comments.push(MomentComment { comment: c, fixed_in });
        }
    }
    Ok(Moment {
        at,
        snapshot,
        files,
        commits_since,
        changed_since: changed_since || commits_since > 0,
        comments,
    })
}

/// The task's snapshot `id`.
async fn snapshot_of(store: &Store, task: &Task, id: SnapshotId) -> ServiceResult<TaskSnapshot> {
    store
        .snapshots()
        .get(id)
        .await?
        .filter(|s| s.task_id == task.id)
        .ok_or(ServiceError::NotFound)
}

/// The worktree as it is now, to compare with a snapshot.
fn current(worktree: Option<&Worktree>) -> ServiceResult<&Worktree> {
    worktree
        .filter(|wt| wt.path.is_dir())
        .ok_or_else(|| ServiceError::Invalid("the task's worktree is gone: there is no now to compare with".into()))
}

/// What changed in the task's worktree since the snapshot: commits and
/// uncommitted work, new files included.
pub async fn changes_since(
    store: &Store,
    task: &Task,
    worktree: Option<&Worktree>,
    snapshot: SnapshotId,
) -> ServiceResult<Vec<FileChange>> {
    let s = snapshot_of(store, task, snapshot).await?;
    let dir = &current(worktree)?.path;
    // Against a tree of now: files never committed are in both.
    let now = stithy_git::snapshot::tree_now(dir).await?;
    Ok(git::tree_changes(dir, &s.commit, &now).await?)
}

/// One file's diff in a snapshot against the task's base then, or with
/// `since`, from the snapshot to the worktree now.
#[allow(clippy::too_many_arguments)]
pub async fn snapshot_diff(
    store: &Store,
    project: &Project,
    task: &Task,
    worktree: Option<&Worktree>,
    snapshot: SnapshotId,
    path: &str,
    old_path: Option<&str>,
    since: bool,
) -> ServiceResult<FileDiff> {
    let s = snapshot_of(store, task, snapshot).await?;
    for p in std::iter::once(path).chain(old_path) {
        if p.is_empty() || p.starts_with('/') || p.split('/').any(|c| c == "..") {
            return Err(ServiceError::Invalid("not a path in the worktree".into()));
        }
    }
    let (diff, truncated) = if since {
        let dir = &current(worktree)?.path;
        let now = stithy_git::snapshot::tree_now(dir).await?;
        git::tree_file_diff(dir, &s.commit, &now, path, old_path).await?
    } else {
        git::tree_file_diff(git_dir(project, worktree), &s.base_commit, &s.commit, path, old_path).await?
    };
    Ok(FileDiff { diff, truncated })
}
