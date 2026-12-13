use sqlx::{AnyPool, Row};
use stithy_core::ProjectId;

use crate::{Result, parse_uuid};

/// Needs a person should act on, kept from when they were first told, so a
/// build that escalates can find the ones nobody acted on.
pub struct WaitingNeeds<'a> {
    pool: &'a AnyPool,
}

/// One need not yet escalated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingNeed {
    pub key: String,
    pub project_id: ProjectId,
    /// The need, as JSON.
    pub need: String,
    pub raised_at: i64,
}

impl<'a> WaitingNeeds<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Keeps it unless it's kept already (the first time counts).
    pub async fn add(&self, key: &str, project: ProjectId, need: &str, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO waiting_needs (need_key, project_id, need, raised_at) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (need_key) DO NOTHING",
        )
        .bind(key)
        .bind(project.to_string())
        .bind(need)
        .bind(at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Those not escalated yet, first raised at or before `before`.
    pub async fn due(&self, before: i64) -> Result<Vec<WaitingNeed>> {
        sqlx::query(
            "SELECT need_key, project_id, need, raised_at FROM waiting_needs \
             WHERE escalated = 0 AND raised_at <= $1 ORDER BY raised_at",
        )
        .bind(before)
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|r| {
            Ok(WaitingNeed {
                key: r.try_get("need_key")?,
                project_id: ProjectId(parse_uuid(&r.try_get::<String, _>("project_id")?)?),
                need: r.try_get("need")?,
                raised_at: r.try_get("raised_at")?,
            })
        })
        .collect()
    }

    pub async fn set_escalated(&self, key: &str) -> Result<()> {
        sqlx::query("UPDATE waiting_needs SET escalated = 1 WHERE need_key = $1")
            .bind(key)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Whether it still waits.
    pub async fn has(&self, key: &str) -> Result<bool> {
        let row = sqlx::query("SELECT 1 FROM waiting_needs WHERE need_key = $1")
            .bind(key)
            .fetch_optional(self.pool)
            .await?;
        Ok(row.is_some())
    }

    pub async fn remove(&self, key: &str) -> Result<()> {
        sqlx::query("DELETE FROM waiting_needs WHERE need_key = $1")
            .bind(key)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Drops what was raised before `before`.
    pub async fn prune(&self, before: i64) -> Result<()> {
        sqlx::query("DELETE FROM waiting_needs WHERE raised_at < $1")
            .bind(before)
            .execute(self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{store, task};

    #[tokio::test]
    async fn the_first_time_counts() {
        let store = store().await;
        let (project, _) = task(&store).await;
        let w = store.waiting_needs();
        w.add("a", project, "{}", 10).await.unwrap();
        w.add("a", project, "{}", 50).await.unwrap();
        w.add("b", project, "{}", 40).await.unwrap();
        let due = w.due(20).await.unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!((due[0].key.as_str(), due[0].raised_at), ("a", 10));
        w.set_escalated("a").await.unwrap();
        assert!(w.due(100).await.unwrap().iter().all(|n| n.key == "b"));
        w.prune(45).await.unwrap();
        assert!(w.due(100).await.unwrap().is_empty());
    }
}
