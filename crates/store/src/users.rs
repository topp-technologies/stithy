use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{User, UserId, Username, now_unix};

use crate::{Result, StoreError, map_unique, parse_uuid};

pub struct Users<'a> {
    pool: &'a AnyPool,
}

pub struct UserWithHash {
    pub user: User,
    pub password_hash: String,
}

macro_rules! columns {
    () => {
        "id, username, display_name, password_hash, is_admin, disabled, service, created_at"
    };
}

/// SQL condition: an enabled admin other than user `$2` exists.
macro_rules! other_admin_exists {
    () => {
        "EXISTS (SELECT 1 FROM users o WHERE o.is_admin = 1 AND o.disabled = 0 AND o.id <> $2)"
    };
}

pub(crate) fn user_from_row(row: &AnyRow) -> Result<User> {
    let username: String = row.try_get("username")?;
    Ok(User {
        id: UserId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        username: Username::parse(&username).map_err(|e| StoreError::Corrupt(format!("username {username:?}: {e}")))?,
        display_name: row.try_get("display_name")?,
        is_admin: row.try_get::<i64, _>("is_admin")? != 0,
        disabled: row.try_get::<i64, _>("disabled")? != 0,
        service: row.try_get::<i64, _>("service")? != 0,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> Users<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, username: &Username, password_hash: &str, is_admin: bool) -> Result<User> {
        let user = User {
            id: UserId::new(),
            username: username.clone(),
            display_name: None,
            is_admin,
            disabled: false,
            service: false,
            created_at: now_unix(),
        };
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, is_admin, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $5)",
        )
        .bind(user.id.to_string())
        .bind(user.username.as_str())
        .bind(password_hash)
        .bind(i64::from(is_admin))
        .bind(user.created_at)
        .execute(self.pool)
        .await
        .map_err(map_unique)?;
        Ok(user)
    }

    /// Adds a service account: no password that any sign-in matches.
    pub async fn create_service(&self, username: &Username) -> Result<User> {
        let user = User {
            id: UserId::new(),
            username: username.clone(),
            display_name: None,
            is_admin: false,
            disabled: false,
            service: true,
            created_at: now_unix(),
        };
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, is_admin, service, created_at, updated_at) \
             VALUES ($1, $2, '!', 0, 1, $3, $3)",
        )
        .bind(user.id.to_string())
        .bind(user.username.as_str())
        .bind(user.created_at)
        .execute(self.pool)
        .await
        .map_err(map_unique)?;
        Ok(user)
    }

    pub async fn find_by_username(&self, username: &Username) -> Result<Option<UserWithHash>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM users WHERE username = $1"))
            .bind(username.as_str())
            .fetch_optional(self.pool)
            .await?;
        row.map(|row| {
            Ok(UserWithHash {
                user: user_from_row(&row)?,
                password_hash: row.try_get("password_hash")?,
            })
        })
        .transpose()
    }

    pub async fn get(&self, id: UserId) -> Result<Option<User>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM users WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(user_from_row).transpose()
    }

    pub async fn list(&self) -> Result<Vec<User>> {
        let rows = sqlx::query(concat!("SELECT ", columns!(), " FROM users ORDER BY username"))
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(user_from_row).collect()
    }

    pub async fn count(&self) -> Result<i64> {
        Ok(sqlx::query("SELECT COUNT(*) AS n FROM users")
            .fetch_one(self.pool)
            .await?
            .try_get("n")?)
    }

    /// Returns false if no such user exists.
    pub async fn set_password(&self, id: UserId, password_hash: &str) -> Result<bool> {
        let done = sqlx::query("UPDATE users SET password_hash = $1, updated_at = $2 WHERE id = $3")
            .bind(password_hash)
            .bind(now_unix())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn set_display_name(&self, id: UserId, display_name: Option<&str>) -> Result<bool> {
        let done = sqlx::query("UPDATE users SET display_name = $1, updated_at = $2 WHERE id = $3")
            .bind(display_name.map(str::to_owned))
            .bind(now_unix())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Grants or revokes admin. Revoking is refused (returns false) when it
    /// would leave no enabled admin; the check and update are one statement.
    pub async fn set_admin(&self, id: UserId, is_admin: bool) -> Result<bool> {
        let sql = if is_admin {
            "UPDATE users SET is_admin = 1, updated_at = $1 WHERE id = $2"
        } else {
            concat!(
                "UPDATE users SET is_admin = 0, updated_at = $1 WHERE id = $2 AND ",
                other_admin_exists!()
            )
        };
        let done = sqlx::query(sql)
            .bind(now_unix())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Disables or enables a login. Disabling is refused (returns false) when it
    /// would leave no enabled admin.
    pub async fn set_disabled(&self, id: UserId, disabled: bool) -> Result<bool> {
        let sql = if disabled {
            concat!(
                "UPDATE users SET disabled = 1, updated_at = $1 WHERE id = $2 AND (is_admin = 0 OR ",
                other_admin_exists!(),
                ")"
            )
        } else {
            "UPDATE users SET disabled = 0, updated_at = $1 WHERE id = $2"
        };
        let done = sqlx::query(sql)
            .bind(now_unix())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::stores;

    #[tokio::test]
    async fn create_find_and_conflict() {
        for store in stores().await {
            let name = Username::parse("alice").unwrap();
            let user = store.users().create(&name, "hash", true).await.unwrap();

            let found = store.users().find_by_username(&name).await.unwrap().unwrap();
            assert_eq!(found.user.id, user.id);
            assert!(found.user.is_admin);
            assert_eq!(found.password_hash, "hash");
            assert_eq!(store.users().count().await.unwrap(), 1);

            assert!(matches!(
                store.users().create(&name, "other", false).await,
                Err(StoreError::Conflict)
            ));

            assert!(store.users().set_password(user.id, "new").await.unwrap());
            let found = store.users().find_by_username(&name).await.unwrap().unwrap();
            assert_eq!(found.password_hash, "new");
        }
    }

    #[tokio::test]
    async fn keeps_one_enabled_admin() {
        for store in crate::testing::stores().await {
            let users = store.users();
            let alice = users
                .create(&Username::parse("alice").unwrap(), "h", true)
                .await
                .unwrap();
            let bob = users
                .create(&Username::parse("bob").unwrap(), "h", false)
                .await
                .unwrap();

            assert!(!users.set_admin(alice.id, false).await.unwrap());
            assert!(!users.set_disabled(alice.id, true).await.unwrap());
            assert!(users.set_disabled(bob.id, true).await.unwrap());

            // A disabled admin does not count.
            assert!(users.set_admin(bob.id, true).await.unwrap());
            assert!(!users.set_admin(alice.id, false).await.unwrap());
            assert!(users.set_disabled(bob.id, false).await.unwrap());
            assert!(users.set_admin(alice.id, false).await.unwrap());
            assert!(!users.get(alice.id).await.unwrap().unwrap().is_admin);

            assert!(users.set_display_name(bob.id, Some("Bob B.")).await.unwrap());
            assert_eq!(
                users.get(bob.id).await.unwrap().unwrap().display_name.as_deref(),
                Some("Bob B.")
            );
        }
    }
}
