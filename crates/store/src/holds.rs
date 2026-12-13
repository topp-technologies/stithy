use serde::{Deserialize, Serialize};
use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, TaskId, UserId};

use crate::{Result, parse_uuid};

/// What a person can do about a hold: one of its plugin's views, opened in a dialog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct HoldAction {
    pub label: String,
    pub view: String,
}

/// A plugin pauses agents: a project's, a task's or a person's (in a
/// project, or anywhere). Set with a key of the plugin's own, until it
/// clears it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct Hold {
    pub plugin: String,
    pub key: String,
    pub project_id: Option<ProjectId>,
    pub task_id: Option<TaskId>,
    pub user_id: Option<UserId>,
    /// Why, for people: "The project reached this month's budget ($50 of $50)."
    pub reason: String,
    pub action: Option<HoldAction>,
    pub set_at: i64,
}

impl Hold {
    /// Whether it holds an agent of `user` in `project`, on `task`.
    pub fn holds(&self, project: ProjectId, task: Option<TaskId>, user: Option<UserId>) -> bool {
        self.project_id.is_none_or(|p| p == project)
            && self.task_id.is_none_or(|t| Some(t) == task)
            && self.user_id.is_none_or(|u| Some(u) == user)
            // A hold of nothing in particular would hold every agent: only with a project.
            && (self.project_id.is_some() || self.task_id.is_some() || self.user_id.is_some())
    }
}

/// What pauses agents, set by plugins.
pub struct Holds<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "plugin, hold_key, project_id, task_id, user_id, reason, action, set_at"
    };
}

fn hold_of(row: &sqlx::any::AnyRow) -> Result<Hold> {
    let id = |name: &str| -> Result<Option<uuid::Uuid>> {
        row.try_get::<Option<String>, _>(name)?
            .map(|s| parse_uuid(&s))
            .transpose()
    };
    let action: Option<String> = row.try_get("action")?;
    Ok(Hold {
        plugin: row.try_get("plugin")?,
        key: row.try_get("hold_key")?,
        project_id: id("project_id")?.map(ProjectId),
        task_id: id("task_id")?.map(TaskId),
        user_id: id("user_id")?.map(UserId),
        reason: row.try_get("reason")?,
        action: action.and_then(|a| serde_json::from_str(&a).ok()),
        set_at: row.try_get("set_at")?,
    })
}

impl<'a> Holds<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Sets it, or replaces the plugin's hold of the same key.
    pub async fn set(&self, hold: &Hold) -> Result<()> {
        let action = hold
            .action
            .as_ref()
            .map(|a| serde_json::to_string(a).unwrap_or_default());
        sqlx::query(concat!(
            "INSERT INTO agent_holds (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (plugin, hold_key) DO UPDATE SET project_id = excluded.project_id, \
             task_id = excluded.task_id, user_id = excluded.user_id, reason = excluded.reason, \
             action = excluded.action, set_at = excluded.set_at"
        ))
        .bind(&hold.plugin)
        .bind(&hold.key)
        .bind(hold.project_id.map(|p| p.to_string()))
        .bind(hold.task_id.map(|t| t.to_string()))
        .bind(hold.user_id.map(|u| u.to_string()))
        .bind(&hold.reason)
        .bind(action)
        .bind(hold.set_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Clears it; whether there was one.
    pub async fn clear(&self, plugin: &str, key: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM agent_holds WHERE plugin = $1 AND hold_key = $2")
            .bind(plugin)
            .bind(key)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Clears every hold of a plugin (it was removed or turned off).
    pub async fn clear_all(&self, plugin: &str) -> Result<u64> {
        let done = sqlx::query("DELETE FROM agent_holds WHERE plugin = $1")
            .bind(plugin)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Every hold, oldest first.
    pub async fn list(&self) -> Result<Vec<Hold>> {
        sqlx::query(concat!("SELECT ", columns!(), " FROM agent_holds ORDER BY set_at"))
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(hold_of)
            .collect()
    }
}
