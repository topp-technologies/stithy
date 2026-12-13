//! What long-lived plugins are to be told: events and their
//! timers, kept until the plugin took each, and the people who let a plugin
//! act as them.

use sqlx::Row as _;
use sqlx::any::AnyRow;
use stithy_core::UserId;
use stithy_core::plugin::ApiScope;

use crate::{Result, Store, StoreError, parse_uuid};

/// One thing a plugin is to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub id: String,
    pub plugin: String,
    /// `event`, `timer` or `step` (how a step it started ended).
    pub kind: String,
    /// The event's name, the timer's, or the step's handle.
    pub name: String,
    /// JSON.
    pub payload: String,
    pub due_at: i64,
    /// A timer that repeats: its schedule (cron).
    pub schedule: Option<String>,
    pub attempts: i64,
}

pub struct PluginDeliveries<'a> {
    store: &'a Store,
}

impl Store {
    pub fn plugin_deliveries(&self) -> PluginDeliveries<'_> {
        PluginDeliveries { store: self }
    }
}

fn delivery(row: &AnyRow) -> Result<Delivery> {
    Ok(Delivery {
        id: row.try_get("id")?,
        plugin: row.try_get("plugin")?,
        kind: row.try_get("kind")?,
        name: row.try_get("name")?,
        payload: row.try_get("payload")?,
        due_at: row.try_get("due_at")?,
        schedule: row.try_get("schedule")?,
        attempts: row.try_get("attempts")?,
    })
}

fn scopes(raw: &str) -> Result<Vec<ApiScope>> {
    serde_json::from_str(raw).map_err(|e| StoreError::Corrupt(e.to_string()))
}

impl PluginDeliveries<'_> {
    /// An event for `plugin`, due now.
    pub async fn event(&self, plugin: &str, name: &str, payload: &str, now: i64) -> Result<()> {
        self.add(plugin, "event", name, payload, now).await
    }

    /// How a step `plugin` started ended (`name`: its handle), due now.
    pub async fn step(&self, plugin: &str, handle: &str, payload: &str, now: i64) -> Result<()> {
        self.add(plugin, "step", handle, payload, now).await
    }

    async fn add(&self, plugin: &str, kind: &str, name: &str, payload: &str, now: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO plugin_deliveries (id, plugin, kind, name, payload, due_at) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(plugin)
        .bind(kind)
        .bind(name)
        .bind(payload)
        .bind(now)
        .execute(&self.store.pool)
        .await?;
        Ok(())
    }

    /// Sets the plugin's timer `name` (one moves it), due at `due_at`, again
    /// by `schedule` when it repeats.
    pub async fn set_timer(
        &self,
        plugin: &str,
        name: &str,
        payload: &str,
        due_at: i64,
        schedule: Option<&str>,
    ) -> Result<()> {
        let mut tx = crate::writing(&self.store.pool).await?;
        sqlx::query("DELETE FROM plugin_deliveries WHERE plugin = $1 AND kind = 'timer' AND name = $2")
            .bind(plugin)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO plugin_deliveries (id, plugin, kind, name, payload, due_at, schedule) \
             VALUES ($1, $2, 'timer', $3, $4, $5, $6)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(plugin)
        .bind(name)
        .bind(payload)
        .bind(due_at)
        .bind(schedule)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn cancel_timer(&self, plugin: &str, name: &str) -> Result<()> {
        sqlx::query("DELETE FROM plugin_deliveries WHERE plugin = $1 AND kind = 'timer' AND name = $2")
            .bind(plugin)
            .bind(name)
            .execute(&self.store.pool)
            .await?;
        Ok(())
    }

    /// The plugin's timers.
    pub async fn timers(&self, plugin: &str) -> Result<Vec<Delivery>> {
        let rows = sqlx::query("SELECT * FROM plugin_deliveries WHERE plugin = $1 AND kind = 'timer' ORDER BY name")
            .bind(plugin)
            .fetch_all(&self.store.pool)
            .await?;
        rows.iter().map(delivery).collect()
    }

    /// What is due by `now`, the oldest first.
    pub async fn due(&self, now: i64, limit: i64) -> Result<Vec<Delivery>> {
        let rows = sqlx::query("SELECT * FROM plugin_deliveries WHERE due_at <= $1 ORDER BY due_at, id LIMIT $2")
            .bind(now)
            .bind(limit)
            .fetch_all(&self.store.pool)
            .await?;
        rows.iter().map(delivery).collect()
    }

    /// The earliest time something is due, if anything is waiting.
    pub async fn next_due(&self) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar("SELECT MIN(due_at) FROM plugin_deliveries")
            .fetch_one(&self.store.pool)
            .await?)
    }

    /// The plugin took it.
    pub async fn done(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM plugin_deliveries WHERE id = $1")
            .bind(id)
            .execute(&self.store.pool)
            .await?;
        Ok(())
    }

    /// A repeating timer taken: due again at `due_at`.
    pub async fn again_at(&self, id: &str, due_at: i64) -> Result<()> {
        sqlx::query("UPDATE plugin_deliveries SET due_at = $2, attempts = 0, last_error = NULL WHERE id = $1")
            .bind(id)
            .bind(due_at)
            .execute(&self.store.pool)
            .await?;
        Ok(())
    }

    /// It failed: tried again at `retry_at`.
    pub async fn failed(&self, id: &str, error: &str, retry_at: i64) -> Result<()> {
        sqlx::query("UPDATE plugin_deliveries SET attempts = attempts + 1, last_error = $2, due_at = $3 WHERE id = $1")
            .bind(id)
            .bind(error)
            .bind(retry_at)
            .execute(&self.store.pool)
            .await?;
        Ok(())
    }

    /// Everything the plugin was still to be told, and who let it act as them.
    pub async fn forget(&self, plugin: &str) -> Result<()> {
        sqlx::query("DELETE FROM plugin_deliveries WHERE plugin = $1")
            .bind(plugin)
            .execute(&self.store.pool)
            .await?;
        sqlx::query("DELETE FROM plugin_delegations WHERE plugin = $1")
            .bind(plugin)
            .execute(&self.store.pool)
            .await?;
        Ok(())
    }

    /// `user` lets `plugin` act as them in `scopes` (replacing what they let it before).
    pub async fn delegate(&self, plugin: &str, user: UserId, scopes: &[ApiScope], now: i64) -> Result<()> {
        let scopes = serde_json::to_string(scopes).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        sqlx::query(
            "INSERT INTO plugin_delegations (plugin, user_id, scopes, created_at) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (plugin, user_id) DO UPDATE SET scopes = excluded.scopes",
        )
        .bind(plugin)
        .bind(user.to_string())
        .bind(scopes)
        .bind(now)
        .execute(&self.store.pool)
        .await?;
        Ok(())
    }

    pub async fn revoke(&self, plugin: &str, user: UserId) -> Result<()> {
        sqlx::query("DELETE FROM plugin_delegations WHERE plugin = $1 AND user_id = $2")
            .bind(plugin)
            .bind(user.to_string())
            .execute(&self.store.pool)
            .await?;
        Ok(())
    }

    /// What `user` lets `plugin` do as them, if anything.
    pub async fn delegation(&self, plugin: &str, user: UserId) -> Result<Option<Vec<ApiScope>>> {
        let raw: Option<String> =
            sqlx::query_scalar("SELECT scopes FROM plugin_delegations WHERE plugin = $1 AND user_id = $2")
                .bind(plugin)
                .bind(user.to_string())
                .fetch_optional(&self.store.pool)
                .await?;
        raw.as_deref().map(scopes).transpose()
    }

    /// The plugins `user` lets act as them: each with what, and since when.
    pub async fn delegations_of(&self, user: UserId) -> Result<Vec<(String, Vec<ApiScope>, i64)>> {
        let rows =
            sqlx::query("SELECT plugin, scopes, created_at FROM plugin_delegations WHERE user_id = $1 ORDER BY plugin")
                .bind(user.to_string())
                .fetch_all(&self.store.pool)
                .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    r.try_get("plugin")?,
                    scopes(&r.try_get::<String, _>("scopes")?)?,
                    r.try_get("created_at")?,
                ))
            })
            .collect()
    }

    /// Who lets `plugin` act as them.
    pub async fn delegations(&self, plugin: &str) -> Result<Vec<(UserId, Vec<ApiScope>)>> {
        let rows = sqlx::query("SELECT user_id, scopes FROM plugin_delegations WHERE plugin = $1 ORDER BY user_id")
            .bind(plugin)
            .fetch_all(&self.store.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    UserId(parse_uuid(&r.try_get::<String, _>("user_id")?)?),
                    scopes(&r.try_get::<String, _>("scopes")?)?,
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::testing;

    #[tokio::test]
    async fn timers_move_and_events_wait_until_taken() {
        for store in testing::stores().await {
            let d = store.plugin_deliveries();
            d.event("auto", "task.created", "{}", 10).await.unwrap();
            d.set_timer("auto", "daily", "{}", 50, Some("0 9 * * *")).await.unwrap();
            d.set_timer("auto", "daily", "{\"n\":2}", 40, Some("0 9 * * *"))
                .await
                .unwrap();
            assert_eq!(
                d.timers("auto").await.unwrap().len(),
                1,
                "setting a timer again moves it"
            );
            assert_eq!(d.next_due().await.unwrap(), Some(10));
            let due = d.due(45, 10).await.unwrap();
            assert_eq!(
                due.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
                ["task.created", "daily"]
            );
            d.done(&due[0].id).await.unwrap();
            d.failed(&due[1].id, "boom", 100).await.unwrap();
            let again = d.due(100, 10).await.unwrap();
            assert_eq!(again[0].attempts, 1);
            d.again_at(&again[0].id, 200).await.unwrap();
            assert!(d.due(150, 10).await.unwrap().is_empty());
            d.cancel_timer("auto", "daily").await.unwrap();
            assert_eq!(d.next_due().await.unwrap(), None);
        }
    }
}
