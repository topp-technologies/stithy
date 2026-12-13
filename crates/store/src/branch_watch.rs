use sqlx::{AnyPool, Row};
use stithy_core::TaskId;

use crate::Result;

/// What the "Branch activity" trigger last saw of each task's branch.
pub struct BranchWatch<'a> {
    pool: &'a AnyPool,
}

/// One task's row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchSeen {
    /// The default branch's head the branch was last found behind.
    pub behind_head: Option<String>,
    /// The branch's head whose checks were last told, and their outcome.
    pub checks_head: Option<String>,
    pub checks_outcome: Option<String>,
}

impl<'a> BranchWatch<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, task: TaskId) -> Result<BranchSeen> {
        let row = sqlx::query("SELECT behind_head, checks_head, checks_outcome FROM branch_watch WHERE task_id = $1")
            .bind(task.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.map_or(Ok(BranchSeen::default()), |r| {
            Ok(BranchSeen {
                behind_head: r.try_get("behind_head")?,
                checks_head: r.try_get("checks_head")?,
                checks_outcome: r.try_get("checks_outcome")?,
            })
        })
    }

    pub async fn set(&self, task: TaskId, seen: &BranchSeen) -> Result<()> {
        sqlx::query(
            "INSERT INTO branch_watch (task_id, behind_head, checks_head, checks_outcome) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (task_id) DO UPDATE SET behind_head = excluded.behind_head, \
             checks_head = excluded.checks_head, checks_outcome = excluded.checks_outcome",
        )
        .bind(task.to_string())
        .bind(seen.behind_head.clone())
        .bind(seen.checks_head.clone())
        .bind(seen.checks_outcome.clone())
        .execute(self.pool)
        .await?;
        Ok(())
    }
}
