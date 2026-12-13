use std::collections::HashMap;

use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, TaskId};

use crate::{Result, parse_uuid};

/// When time triggers last fired, per task and node.
pub struct TimedFires<'a> {
    pool: &'a AnyPool,
}

/// What the timer needs of a task beyond the task itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimedTask {
    /// When the task entered its stage, if it moved between stages since it
    /// entered its state.
    pub stage_entered_at: Option<i64>,
    /// When each node last fired for it.
    pub fired: HashMap<String, i64>,
}

impl<'a> TimedFires<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// The project's tasks' stage entries and fires.
    pub async fn for_project(&self, project: ProjectId) -> Result<HashMap<TaskId, TimedTask>> {
        let mut out: HashMap<TaskId, TimedTask> = HashMap::new();
        let rows = sqlx::query("SELECT id, stage_entered_at FROM tasks WHERE project_id = $1")
            .bind(project.to_string())
            .fetch_all(self.pool)
            .await?;
        for row in rows {
            let id = TaskId(parse_uuid(&row.try_get::<String, _>("id")?)?);
            out.entry(id).or_default().stage_entered_at = row.try_get("stage_entered_at")?;
        }
        let rows = sqlx::query(
            "SELECT f.task_id, f.node_id, f.fired_at FROM timed_fires f \
             JOIN tasks t ON t.id = f.task_id WHERE t.project_id = $1",
        )
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        for row in rows {
            let id = TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?);
            out.entry(id)
                .or_default()
                .fired
                .insert(row.try_get("node_id")?, row.try_get("fired_at")?);
        }
        Ok(out)
    }

    /// Notes that `node` fired for `task` at `at`.
    pub async fn record(&self, task: TaskId, node: &str, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO timed_fires (task_id, node_id, fired_at) VALUES ($1, $2, $3) \
             ON CONFLICT (task_id, node_id) DO UPDATE SET fired_at = excluded.fired_at",
        )
        .bind(task.to_string())
        .bind(node)
        .bind(at)
        .execute(self.pool)
        .await?;
        Ok(())
    }
}
