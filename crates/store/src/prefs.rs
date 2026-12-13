use sqlx::{AnyPool, Row};
use stithy_core::UserId;

use crate::{Result, parse_uuid};

/// Per-user preferences stored as JSON text under a name.
pub struct Prefs<'a> {
    pool: &'a AnyPool,
}

impl<'a> Prefs<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, user: UserId, name: &str) -> Result<Option<String>> {
        let row = sqlx::query("SELECT value FROM user_prefs WHERE user_id = $1 AND name = $2")
            .bind(user.to_string())
            .bind(name)
            .fetch_optional(self.pool)
            .await?;
        row.map(|r| r.try_get("value")).transpose().map_err(Into::into)
    }

    pub async fn set(&self, user: UserId, name: &str, value: &str, now: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO user_prefs (user_id, name, value, updated_at) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (user_id, name) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(user.to_string())
        .bind(name)
        .bind(value)
        .bind(now)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Everyone's preference `name`.
    pub async fn named(&self, name: &str) -> Result<Vec<(UserId, String)>> {
        let rows = sqlx::query("SELECT user_id, value FROM user_prefs WHERE name = $1")
            .bind(name)
            .fetch_all(self.pool)
            .await?;
        rows.into_iter()
            .map(|r| {
                let user = UserId(parse_uuid(&r.try_get::<String, _>("user_id")?)?);
                Ok((user, r.try_get("value")?))
            })
            .collect()
    }

    pub async fn delete(&self, user: UserId, name: &str) -> Result<()> {
        sqlx::query("DELETE FROM user_prefs WHERE user_id = $1 AND name = $2")
            .bind(user.to_string())
            .bind(name)
            .execute(self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::Username;

    use crate::testing::stores;

    #[tokio::test]
    async fn upserts() {
        for store in stores().await {
            let user = store
                .users()
                .create(&Username::parse("ada").unwrap(), "hash", false)
                .await
                .unwrap();
            assert_eq!(store.prefs().get(user.id, "x").await.unwrap(), None);
            store.prefs().set(user.id, "x", "[1]", 1).await.unwrap();
            store.prefs().set(user.id, "x", "[2]", 2).await.unwrap();
            assert_eq!(store.prefs().get(user.id, "x").await.unwrap().as_deref(), Some("[2]"));
            assert_eq!(
                store.prefs().named("x").await.unwrap(),
                vec![(user.id, "[2]".to_owned())]
            );
            store.prefs().delete(user.id, "x").await.unwrap();
            assert_eq!(store.prefs().get(user.id, "x").await.unwrap(), None);
        }
    }
}
