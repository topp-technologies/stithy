use sqlx::{AnyPool, Row};
use stithy_core::TaskId;

use crate::Result;

/// The checks outcome last seen on each task's pull request.
pub struct PrChecks<'a> {
    pool: &'a AnyPool,
}

impl<'a> PrChecks<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// The head commit and outcome last seen.
    pub async fn get(&self, task: TaskId) -> Result<Option<(String, String)>> {
        let row = sqlx::query("SELECT head, outcome FROM pr_checks WHERE task_id = $1")
            .bind(task.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.map(|r| Ok((r.try_get("head")?, r.try_get("outcome")?))).transpose()
    }

    pub async fn set(&self, task: TaskId, head: &str, outcome: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO pr_checks (task_id, head, outcome) VALUES ($1, $2, $3) \
             ON CONFLICT (task_id) DO UPDATE SET head = excluded.head, outcome = excluded.outcome",
        )
        .bind(task.to_string())
        .bind(head)
        .bind(outcome)
        .execute(self.pool)
        .await?;
        Ok(())
    }
}
