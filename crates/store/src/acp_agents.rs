use sqlx::{AnyPool, Row};
use stithy_core::acp_agent::AcpAgent;

use crate::{Result, StoreError};

/// ACP agents an admin added. Their variables are each runner's own.
pub struct AcpAgents<'a> {
    pool: &'a AnyPool,
}

fn json<T: serde::Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| StoreError::Corrupt(e.to_string()))
}

fn read<T: serde::de::DeserializeOwned>(r: &sqlx::any::AnyRow, column: &str) -> Result<T> {
    serde_json::from_str(&r.try_get::<String, _>(column)?).map_err(|e| StoreError::Corrupt(e.to_string()))
}

impl<'a> AcpAgents<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Adds it; [`StoreError::Conflict`] when its slug is taken.
    pub async fn add(&self, a: &AcpAgent, at: i64) -> Result<()> {
        let done = sqlx::query(
            "INSERT INTO acp_agents (slug, name, command, args, files, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (slug) DO NOTHING",
        )
        .bind(&a.slug)
        .bind(&a.name)
        .bind(&a.command)
        .bind(json(&a.args)?)
        .bind(json(&a.files)?)
        .bind(at)
        .execute(self.pool)
        .await?;
        if done.rows_affected() == 0 {
            return Err(StoreError::Conflict);
        }
        Ok(())
    }

    /// Changes everything but its slug; whether it was there.
    pub async fn update(&self, a: &AcpAgent) -> Result<bool> {
        let done = sqlx::query("UPDATE acp_agents SET name = $2, command = $3, args = $4, files = $5 WHERE slug = $1")
            .bind(&a.slug)
            .bind(&a.name)
            .bind(&a.command)
            .bind(json(&a.args)?)
            .bind(json(&a.files)?)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn remove(&self, slug: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM acp_agents WHERE slug = $1")
            .bind(slug)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn get(&self, slug: &str) -> Result<Option<AcpAgent>> {
        Ok(self.all().await?.into_iter().find(|a| a.slug == slug))
    }

    /// Every one, by name.
    pub async fn all(&self) -> Result<Vec<AcpAgent>> {
        sqlx::query("SELECT slug, name, command, args, files FROM acp_agents ORDER BY name")
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(|r| {
                Ok(AcpAgent {
                    slug: r.try_get("slug")?,
                    name: r.try_get("name")?,
                    command: r.try_get("command")?,
                    args: read(r, "args")?,
                    files: read(r, "files")?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::store;

    use super::*;

    #[tokio::test]
    async fn adds_changes_and_removes_agents() {
        let store = store().await;
        let mut agent = AcpAgent {
            slug: "gemini".into(),
            name: "Gemini".into(),
            command: "gemini".into(),
            args: vec!["--experimental-acp".into()],
            files: vec!["~/.gemini".into()],
        };
        store.acp_agents().add(&agent, 1).await.unwrap();
        assert!(matches!(
            store.acp_agents().add(&agent, 2).await,
            Err(StoreError::Conflict)
        ));
        agent.name = "Gemini CLI".into();
        assert!(store.acp_agents().update(&agent).await.unwrap());
        assert_eq!(store.acp_agents().get("gemini").await.unwrap(), Some(agent));
        assert!(store.acp_agents().remove("gemini").await.unwrap());
        assert!(store.acp_agents().all().await.unwrap().is_empty());
    }
}
