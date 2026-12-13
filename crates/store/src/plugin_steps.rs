//! Steps of the catalog a plugin started (`steps.start`) while
//! they run: the agent whose turn a step waits for. Once it ended, the
//! plugin is told and the step is forgotten.

use sqlx::Row as _;
use sqlx::any::AnyRow;
use stithy_core::{ProjectId, SessionId, UserId};

use crate::{Result, Store, parse_uuid};

/// A step a plugin started that hasn't ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPluginStep {
    /// Its handle, as the plugin knows it.
    pub id: String,
    pub plugin: String,
    pub project_id: ProjectId,
    /// Whom it runs as.
    pub person: UserId,
    /// The agent its end waits for; none while Stithy itself runs it.
    pub session_id: Option<SessionId>,
    pub started_at: i64,
}

pub struct PluginSteps<'a> {
    store: &'a Store,
}

impl Store {
    pub fn plugin_steps(&self) -> PluginSteps<'_> {
        PluginSteps { store: self }
    }
}

fn row_to_step(row: &AnyRow) -> Result<StoredPluginStep> {
    let session: Option<String> = row.try_get("session_id")?;
    Ok(StoredPluginStep {
        id: row.try_get("id")?,
        plugin: row.try_get("plugin")?,
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        person: UserId(parse_uuid(&row.try_get::<String, _>("person")?)?),
        session_id: session.as_deref().map(parse_uuid).transpose()?.map(SessionId),
        started_at: row.try_get("started_at")?,
    })
}

impl PluginSteps<'_> {
    pub async fn add(&self, id: &str, plugin: &str, project: ProjectId, person: UserId, now: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO plugin_steps (id, plugin, project_id, person, started_at) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(plugin)
        .bind(project.to_string())
        .bind(person.to_string())
        .bind(now)
        .execute(&self.store.pool)
        .await?;
        Ok(())
    }

    /// The agent its end waits for.
    pub async fn set_session(&self, id: &str, session: SessionId) -> Result<()> {
        sqlx::query("UPDATE plugin_steps SET session_id = $1 WHERE id = $2")
            .bind(session.to_string())
            .bind(id)
            .execute(&self.store.pool)
            .await?;
        Ok(())
    }

    /// Removes it: the step, when it was still there (whoever takes it ends it).
    pub async fn take(&self, id: &str) -> Result<Option<StoredPluginStep>> {
        let row = sqlx::query("DELETE FROM plugin_steps WHERE id = $1 RETURNING *")
            .bind(id)
            .fetch_optional(&self.store.pool)
            .await?;
        row.as_ref().map(row_to_step).transpose()
    }

    pub async fn get(&self, id: &str) -> Result<Option<StoredPluginStep>> {
        let row = sqlx::query("SELECT * FROM plugin_steps WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.store.pool)
            .await?;
        row.as_ref().map(row_to_step).transpose()
    }

    /// The steps waiting for an agent.
    pub async fn of_session(&self, session: SessionId) -> Result<Vec<StoredPluginStep>> {
        let rows = sqlx::query("SELECT * FROM plugin_steps WHERE session_id = $1")
            .bind(session.to_string())
            .fetch_all(&self.store.pool)
            .await?;
        rows.iter().map(row_to_step).collect()
    }

    pub async fn all(&self) -> Result<Vec<StoredPluginStep>> {
        let rows = sqlx::query("SELECT * FROM plugin_steps ORDER BY started_at")
            .fetch_all(&self.store.pool)
            .await?;
        rows.iter().map(row_to_step).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[tokio::test]
    async fn a_step_is_taken_once() {
        for store in testing::stores().await {
            let (project, _) = testing::task(&store).await;
            let person = store.users().list().await.unwrap().remove(0).id;
            let steps = store.plugin_steps();
            steps.add("h1", "automations", project, person, 10).await.unwrap();
            let session = SessionId(uuid::Uuid::now_v7());
            steps.set_session("h1", session).await.unwrap();
            assert_eq!(steps.of_session(session).await.unwrap().len(), 1);
            let taken = steps.take("h1").await.unwrap().unwrap();
            assert_eq!(
                (taken.plugin.as_str(), taken.session_id),
                ("automations", Some(session))
            );
            assert!(steps.take("h1").await.unwrap().is_none(), "taken once");
            assert!(steps.all().await.unwrap().is_empty());
        }
    }
}
