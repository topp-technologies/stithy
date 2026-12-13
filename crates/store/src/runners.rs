//! People's runners and the codes that pair them.

use sqlx::{AnyPool, Row};
use stithy_core::{RunnerId, UserId};

use crate::{Result, parse_uuid};

/// A paired runner: a machine of one person's, known by its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRunner {
    pub id: RunnerId,
    pub user_id: UserId,
    pub name: String,
    /// Its Ed25519 public key, base64.
    pub public_key: String,
    pub is_default: bool,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
}

fn runner_of(row: &sqlx::any::AnyRow) -> Result<StoredRunner> {
    Ok(StoredRunner {
        id: RunnerId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        user_id: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
        name: row.try_get("name")?,
        public_key: row.try_get("public_key")?,
        is_default: row.try_get::<i64, _>("is_default")? != 0,
        created_at: row.try_get("created_at")?,
        last_seen_at: row.try_get("last_seen_at")?,
    })
}

macro_rules! columns {
    () => {
        "id, user_id, name, public_key, is_default, created_at, last_seen_at"
    };
}

pub struct Runners<'a> {
    pool: &'a AnyPool,
}

impl<'a> Runners<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Pairs a runner with its person; their first is their default.
    pub async fn create(&self, user: UserId, name: &str, public_key: &str, at: i64) -> Result<StoredRunner> {
        let first = self.list_for(user).await?.is_empty();
        let runner = StoredRunner {
            id: RunnerId::new(),
            user_id: user,
            name: name.to_owned(),
            public_key: public_key.to_owned(),
            is_default: first,
            created_at: at,
            last_seen_at: None,
        };
        sqlx::query(concat!(
            "INSERT INTO runners (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7)"
        ))
        .bind(runner.id.to_string())
        .bind(user.to_string())
        .bind(&runner.name)
        .bind(&runner.public_key)
        .bind(i64::from(first))
        .bind(at)
        .bind(None::<i64>)
        .execute(self.pool)
        .await?;
        Ok(runner)
    }

    pub async fn list(&self) -> Result<Vec<StoredRunner>> {
        sqlx::query(concat!("SELECT ", columns!(), " FROM runners ORDER BY created_at"))
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(runner_of)
            .collect()
    }

    pub async fn list_for(&self, user: UserId) -> Result<Vec<StoredRunner>> {
        sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM runners WHERE user_id = $1 ORDER BY created_at"
        ))
        .bind(user.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(runner_of)
        .collect()
    }

    pub async fn get(&self, id: RunnerId) -> Result<Option<StoredRunner>> {
        sqlx::query(concat!("SELECT ", columns!(), " FROM runners WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?
            .as_ref()
            .map(runner_of)
            .transpose()
    }

    /// Revokes a runner; its person's next one becomes their default if it was.
    pub async fn delete(&self, id: RunnerId) -> Result<bool> {
        let Some(gone) = self.get(id).await? else {
            return Ok(false);
        };
        sqlx::query("DELETE FROM runners WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        if gone.is_default
            && let Some(next) = self.list_for(gone.user_id).await?.first()
        {
            self.set_default(gone.user_id, next.id).await?;
        }
        Ok(true)
    }

    /// Makes one of the person's runners their default.
    pub async fn set_default(&self, user: UserId, id: RunnerId) -> Result<bool> {
        let mut tx = crate::writing(self.pool).await?;
        let done = sqlx::query("UPDATE runners SET is_default = 1 WHERE id = $1 AND user_id = $2")
            .bind(id.to_string())
            .bind(user.to_string())
            .execute(&mut *tx)
            .await?
            .rows_affected()
            > 0;
        if done {
            sqlx::query("UPDATE runners SET is_default = 0 WHERE user_id = $1 AND id <> $2")
                .bind(user.to_string())
                .bind(id.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(done)
    }

    pub async fn rename(&self, id: RunnerId, name: &str) -> Result<bool> {
        Ok(sqlx::query("UPDATE runners SET name = $1 WHERE id = $2")
            .bind(name)
            .bind(id.to_string())
            .execute(self.pool)
            .await?
            .rows_affected()
            > 0)
    }

    pub async fn seen(&self, id: RunnerId, at: i64) -> Result<()> {
        sqlx::query("UPDATE runners SET last_seen_at = $1 WHERE id = $2")
            .bind(at)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Keeps a pairing code (its hash) for `user` until `expires_at`.
    pub async fn add_code(&self, code_hash: &str, user: UserId, expires_at: i64) -> Result<()> {
        sqlx::query("INSERT INTO runner_codes (code_hash, user_id, expires_at) VALUES ($1, $2, $3)")
            .bind(code_hash)
            .bind(user.to_string())
            .bind(expires_at)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Uses a pairing code up: whose it was, if it is still good.
    pub async fn take_code(&self, code_hash: &str, now: i64) -> Result<Option<UserId>> {
        sqlx::query("DELETE FROM runner_codes WHERE expires_at < $1")
            .bind(now)
            .execute(self.pool)
            .await?;
        let row = sqlx::query("SELECT user_id FROM runner_codes WHERE code_hash = $1")
            .bind(code_hash)
            .fetch_optional(self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let deleted = sqlx::query("DELETE FROM runner_codes WHERE code_hash = $1")
            .bind(code_hash)
            .execute(self.pool)
            .await?
            .rows_affected();
        if deleted == 0 {
            // Someone else used it at the same moment.
            return Ok(None);
        }
        Ok(Some(UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?)))
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::Username;

    #[tokio::test]
    async fn runners_pair_once_and_keep_one_default() {
        for store in crate::testing::stores().await {
            let user = store
                .users()
                .create(&Username::parse("alice").unwrap(), "h", false)
                .await
                .unwrap()
                .id;
            pairing(&store, user).await;
        }
    }

    async fn pairing(store: &crate::Store, user: stithy_core::UserId) {
        let runners = store.runners();
        runners.add_code("h", user, 100).await.unwrap();
        assert_eq!(runners.take_code("h", 200).await.unwrap(), None, "expired");
        runners.add_code("h2", user, 100).await.unwrap();
        assert_eq!(runners.take_code("h2", 50).await.unwrap(), Some(user));
        assert_eq!(runners.take_code("h2", 50).await.unwrap(), None, "used up");

        let laptop = runners.create(user, "laptop", "k1", 1).await.unwrap();
        let desk = runners.create(user, "desk", "k2", 2).await.unwrap();
        assert!(laptop.is_default && !desk.is_default);
        assert!(runners.set_default(user, desk.id).await.unwrap());
        assert!(!runners.get(laptop.id).await.unwrap().unwrap().is_default);
        assert!(runners.delete(desk.id).await.unwrap());
        assert!(runners.get(laptop.id).await.unwrap().unwrap().is_default);
        assert!(
            runners.create(user, "again", "k1", 3).await.is_err(),
            "a key pairs once"
        );
    }
}
