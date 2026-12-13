use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{SessionId, SnapshotId, SnapshotReason, TaskId, TaskSnapshot, WorktreeId};

use crate::{Result, StoreError, parse_uuid};

/// Snapshots of task worktrees.
pub struct Snapshots<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, task_id, worktree_id, commit_id, tree, base_commit, reason, session_id, created_at"
    };
}

fn from_row(row: &AnyRow) -> Result<TaskSnapshot> {
    let reason: String = row.try_get("reason")?;
    Ok(TaskSnapshot {
        id: SnapshotId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        worktree_id: WorktreeId(parse_uuid(&row.try_get::<String, _>("worktree_id")?)?),
        commit: row.try_get("commit_id")?,
        tree: row.try_get("tree")?,
        base_commit: row.try_get("base_commit")?,
        reason: SnapshotReason::parse(&reason)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown snapshot reason {reason}")))?,
        session_id: row
            .try_get::<Option<String>, _>("session_id")?
            .map(|s| parse_uuid(&s).map(SessionId))
            .transpose()?,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> Snapshots<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn add(&self, s: &TaskSnapshot) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO task_snapshots (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"
        ))
        .bind(s.id.to_string())
        .bind(s.task_id.to_string())
        .bind(s.worktree_id.to_string())
        .bind(&s.commit)
        .bind(&s.tree)
        .bind(&s.base_commit)
        .bind(s.reason.as_str())
        .bind(s.session_id.map(|id| id.to_string()))
        .bind(s.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: SnapshotId) -> Result<Option<TaskSnapshot>> {
        sqlx::query(concat!("SELECT ", columns!(), " FROM task_snapshots WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?
            .as_ref()
            .map(from_row)
            .transpose()
    }

    /// The task's newest snapshot taken at or before `at`.
    pub async fn at(&self, task: TaskId, at: i64) -> Result<Option<TaskSnapshot>> {
        sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM task_snapshots WHERE task_id = $1 AND created_at <= $2 ORDER BY created_at DESC, id DESC LIMIT 1"
        ))
        .bind(task.to_string())
        .bind(at)
        .fetch_optional(self.pool)
        .await?
        .as_ref()
        .map(from_row)
        .transpose()
    }

    /// The newest snapshot of the task in `worktree`.
    pub async fn latest(&self, task: TaskId, worktree: WorktreeId) -> Result<Option<TaskSnapshot>> {
        sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM task_snapshots WHERE task_id = $1 AND worktree_id = $2 ORDER BY created_at DESC, id DESC LIMIT 1"
        ))
        .bind(task.to_string())
        .bind(worktree.to_string())
        .fetch_optional(self.pool)
        .await?
        .as_ref()
        .map(from_row)
        .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{stores, task};

    #[tokio::test]
    async fn the_snapshot_of_a_moment_is_the_newest_by_then() {
        for store in stores().await {
            let (_, task) = task(&store).await;
            let worktree = WorktreeId::new();
            let snap = |at: i64, tree: &str| TaskSnapshot {
                id: SnapshotId::new(),
                task_id: task,
                worktree_id: worktree,
                commit: format!("c{at}"),
                tree: tree.into(),
                base_commit: "base".into(),
                reason: SnapshotReason::TurnEnd,
                session_id: None,
                created_at: at,
            };
            for s in [snap(10, "t1"), snap(20, "t2")] {
                store.snapshots().add(&s).await.unwrap();
            }
            for (t, tree) in [(5, None), (15, Some("t1")), (20, Some("t2"))] {
                let found = store.snapshots().at(task, t).await.unwrap();
                assert_eq!(found.as_ref().map(|s| s.tree.as_str()), tree, "at {t}");
            }
            let latest = store.snapshots().latest(task, worktree).await.unwrap().unwrap();
            assert_eq!(latest.tree, "t2");
            assert_eq!(store.snapshots().get(latest.id).await.unwrap(), Some(latest));
        }
    }
}
