use sqlx::{AnyPool, Row};
use stithy_core::{User, UserId};

use crate::Result;
use crate::users::user_from_row;

/// A login session. Only a hash of the cookie token is stored, so a leaked
/// database does not hand out live sessions.
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub token_hash: String,
    pub user_id: UserId,
    pub csrf_token: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    /// "Remember me": the cookie outlives the browser and the session slides
    /// for the configured lifetime; otherwise it ends sooner (see the daemon).
    pub remember: bool,
}

pub struct AuthSessions<'a> {
    pool: &'a AnyPool,
}

impl<'a> AuthSessions<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, session: &AuthSession, user_agent: Option<&str>) -> Result<()> {
        sqlx::query(
            "INSERT INTO auth_sessions \
             (token_hash, user_id, csrf_token, created_at, last_seen_at, expires_at, user_agent, remember) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(&session.token_hash)
        .bind(session.user_id.to_string())
        .bind(&session.csrf_token)
        .bind(session.created_at)
        .bind(session.last_seen_at)
        .bind(session.expires_at)
        .bind(user_agent.map(str::to_owned))
        .bind(i64::from(session.remember))
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Looks up an unexpired session together with its user.
    pub async fn find_valid(&self, token_hash: &str, now: i64) -> Result<Option<(AuthSession, User)>> {
        let row = sqlx::query(
            "SELECT s.token_hash, s.csrf_token, s.created_at AS s_created_at, s.last_seen_at, s.expires_at, s.remember, \
                    u.id, u.username, u.display_name, u.password_hash, u.is_admin, u.disabled, u.service, u.created_at \
             FROM auth_sessions s JOIN users u ON u.id = s.user_id \
             WHERE s.token_hash = $1 AND s.expires_at > $2 AND u.disabled = 0",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let user = user_from_row(&row)?;
        let session = AuthSession {
            token_hash: row.try_get("token_hash")?,
            user_id: user.id,
            csrf_token: row.try_get("csrf_token")?,
            created_at: row.try_get("s_created_at")?,
            last_seen_at: row.try_get("last_seen_at")?,
            expires_at: row.try_get("expires_at")?,
            remember: row.try_get::<i64, _>("remember")? != 0,
        };
        Ok(Some((session, user)))
    }

    /// Records activity and slides the expiry forward.
    pub async fn touch(&self, token_hash: &str, now: i64, expires_at: i64) -> Result<()> {
        sqlx::query("UPDATE auth_sessions SET last_seen_at = $1, expires_at = $2 WHERE token_hash = $3")
            .bind(now)
            .bind(expires_at)
            .bind(token_hash)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, token_hash: &str) -> Result<()> {
        sqlx::query("DELETE FROM auth_sessions WHERE token_hash = $1")
            .bind(token_hash)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_for_user(&self, user_id: UserId) -> Result<u64> {
        Ok(sqlx::query("DELETE FROM auth_sessions WHERE user_id = $1")
            .bind(user_id.to_string())
            .execute(self.pool)
            .await?
            .rows_affected())
    }

    /// Logs a user out everywhere except the given session.
    pub async fn delete_others(&self, user_id: UserId, keep_token_hash: &str) -> Result<u64> {
        Ok(
            sqlx::query("DELETE FROM auth_sessions WHERE user_id = $1 AND token_hash <> $2")
                .bind(user_id.to_string())
                .bind(keep_token_hash)
                .execute(self.pool)
                .await?
                .rows_affected(),
        )
    }

    /// Whether the session still exists and its user may log in; open
    /// WebSockets poll this to end when a user is logged out or disabled.
    pub async fn is_live(&self, token_hash: &str, now: i64) -> Result<bool> {
        Ok(self.find_valid(token_hash, now).await?.is_some())
    }

    pub async fn delete_expired(&self, now: i64) -> Result<u64> {
        Ok(sqlx::query("DELETE FROM auth_sessions WHERE expires_at <= $1")
            .bind(now)
            .execute(self.pool)
            .await?
            .rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::stores;
    use stithy_core::Username;

    #[tokio::test]
    async fn session_lifecycle() {
        for store in stores().await {
            let user = store
                .users()
                .create(&Username::parse("bob").unwrap(), "h", false)
                .await
                .unwrap();
            let session = AuthSession {
                token_hash: "t1".into(),
                user_id: user.id,
                csrf_token: "c1".into(),
                created_at: 100,
                last_seen_at: 100,
                expires_at: 200,
                remember: true,
            };
            store.auth_sessions().create(&session, Some("test")).await.unwrap();

            let (found, found_user) = store.auth_sessions().find_valid("t1", 150).await.unwrap().unwrap();
            assert_eq!(found.csrf_token, "c1");
            assert_eq!(found_user.id, user.id);
            assert!(store.auth_sessions().find_valid("t1", 200).await.unwrap().is_none());

            store.auth_sessions().touch("t1", 190, 400).await.unwrap();
            assert!(store.auth_sessions().find_valid("t1", 300).await.unwrap().is_some());

            assert_eq!(store.auth_sessions().delete_expired(401).await.unwrap(), 1);
            assert!(store.auth_sessions().find_valid("t1", 300).await.unwrap().is_none());
        }
    }
}
