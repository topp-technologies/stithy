use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, SessionId};

use crate::{Result, parse_uuid};

/// Agents a hold stopped, to go on when nothing holds them any more.
pub struct HeldStops<'a> {
    pool: &'a AnyPool,
}

impl<'a> HeldStops<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn add(&self, session: SessionId, project: ProjectId, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO held_stops (session_id, project_id, at) VALUES ($1, $2, $3) \
             ON CONFLICT (session_id) DO UPDATE SET at = excluded.at",
        )
        .bind(session.to_string())
        .bind(project.to_string())
        .bind(at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn remove(&self, session: SessionId) -> Result<()> {
        sqlx::query("DELETE FROM held_stops WHERE session_id = $1")
            .bind(session.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Every stopped agent, oldest first, with its project and when it stopped.
    pub async fn list(&self) -> Result<Vec<(SessionId, ProjectId, i64)>> {
        sqlx::query("SELECT session_id, project_id, at FROM held_stops ORDER BY at")
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(|r| {
                Ok((
                    SessionId(parse_uuid(&r.try_get::<String, _>("session_id")?)?),
                    ProjectId(parse_uuid(&r.try_get::<String, _>("project_id")?)?),
                    r.try_get("at")?,
                ))
            })
            .collect()
    }
}
