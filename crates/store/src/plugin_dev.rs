use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{PluginCollectionId, PluginDev, PluginTrial, UserId, WorktreeId};

use crate::{Result, parse_uuid};

/// Who develops which plugin of a collection.
pub struct PluginDevs<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "user_id, plugin_id, collection_id, worktree_id, token, created_at"
    };
}

fn from_row(row: &AnyRow) -> Result<PluginDev> {
    Ok(PluginDev {
        user_id: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
        plugin_id: row.try_get("plugin_id")?,
        collection_id: PluginCollectionId(parse_uuid(&row.try_get::<String, _>("collection_id")?)?),
        worktree_id: WorktreeId(parse_uuid(&row.try_get::<String, _>("worktree_id")?)?),
        token: row.try_get("token")?,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> PluginDevs<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Starts (or moves) `d.user_id`'s development of `d.plugin_id`.
    pub async fn set(&self, d: &PluginDev) -> Result<()> {
        sqlx::query("DELETE FROM plugin_dev WHERE user_id = $1 AND plugin_id = $2")
            .bind(d.user_id.to_string())
            .bind(&d.plugin_id)
            .execute(self.pool)
            .await?;
        sqlx::query(concat!(
            "INSERT INTO plugin_dev (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6)"
        ))
        .bind(d.user_id.to_string())
        .bind(&d.plugin_id)
        .bind(d.collection_id.to_string())
        .bind(d.worktree_id.to_string())
        .bind(&d.token)
        .bind(d.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn remove(&self, user: UserId, plugin: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM plugin_dev WHERE user_id = $1 AND plugin_id = $2")
            .bind(user.to_string())
            .bind(plugin)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn of_user(&self, user: UserId) -> Result<Vec<PluginDev>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM plugin_dev WHERE user_id = $1 ORDER BY plugin_id"
        ))
        .bind(user.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn all(&self) -> Result<Vec<PluginDev>> {
        let rows = sqlx::query(concat!("SELECT ", columns!(), " FROM plugin_dev"))
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn by_token(&self, token: &str) -> Result<Option<PluginDev>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM plugin_dev WHERE token = $1"))
            .bind(token)
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(from_row).transpose()
    }
}

/// Working copies installed for everyone to try.
pub struct PluginTrials<'a> {
    pool: &'a AnyPool,
}

fn trial_from_row(row: &AnyRow) -> Result<PluginTrial> {
    Ok(PluginTrial {
        plugin_id: row.try_get("plugin_id")?,
        user_id: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
        collection_id: PluginCollectionId(parse_uuid(&row.try_get::<String, _>("collection_id")?)?),
        worktree_id: WorktreeId(parse_uuid(&row.try_get::<String, _>("worktree_id")?)?),
        problem: row.try_get("problem")?,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> PluginTrials<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn set(&self, t: &PluginTrial) -> Result<()> {
        sqlx::query("DELETE FROM plugin_trials WHERE plugin_id = $1")
            .bind(&t.plugin_id)
            .execute(self.pool)
            .await?;
        sqlx::query(
            "INSERT INTO plugin_trials (plugin_id, user_id, collection_id, worktree_id, problem, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(&t.plugin_id)
        .bind(t.user_id.to_string())
        .bind(t.collection_id.to_string())
        .bind(t.worktree_id.to_string())
        .bind(t.problem.as_deref())
        .bind(t.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_problem(&self, plugin: &str, problem: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE plugin_trials SET problem = $1 WHERE plugin_id = $2")
            .bind(problem)
            .bind(plugin)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn remove(&self, plugin: &str) -> Result<()> {
        sqlx::query("DELETE FROM plugin_trials WHERE plugin_id = $1")
            .bind(plugin)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn all(&self) -> Result<Vec<PluginTrial>> {
        let rows = sqlx::query(
            "SELECT plugin_id, user_id, collection_id, worktree_id, problem, created_at FROM plugin_trials",
        )
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(trial_from_row).collect()
    }
}
