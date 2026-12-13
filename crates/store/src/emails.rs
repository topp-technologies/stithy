use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, UserId};

use crate::{Result, parse_uuid};

/// A need waiting to be emailed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedEmail {
    pub user_id: UserId,
    /// Identifies the need: the same one is queued once per person.
    pub need_key: String,
    /// The need itself, as JSON.
    pub need: String,
    pub due_at: i64,
    pub created_at: i64,
}

/// Email addresses, who hears about a project, and what waits to be emailed.
pub struct Emails<'a> {
    pool: &'a AnyPool,
}

impl<'a> Emails<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn address(&self, user: UserId) -> Result<Option<String>> {
        let row = sqlx::query("SELECT email FROM users WHERE id = $1")
            .bind(user.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(match row {
            Some(row) => row.try_get("email")?,
            None => None,
        })
    }

    pub async fn set_address(&self, user: UserId, email: Option<&str>) -> Result<bool> {
        let done = sqlx::query("UPDATE users SET email = $1 WHERE id = $2")
            .bind(email)
            .bind(user.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Who hears about a project: its members and the admins, enabled ones.
    pub async fn recipients(&self, project: ProjectId) -> Result<Vec<UserId>> {
        sqlx::query(
            "SELECT u.id FROM users u WHERE u.disabled = 0 AND (u.is_admin = 1 OR EXISTS \
             (SELECT 1 FROM project_members m WHERE m.project_id = $1 AND m.user_id = u.id)) \
             ORDER BY u.created_at",
        )
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|row| Ok(UserId(parse_uuid(&row.try_get::<String, _>("id")?)?)))
        .collect()
    }

    /// Queues a need; false when it already waits for this person.
    pub async fn enqueue(&self, email: &QueuedEmail) -> Result<bool> {
        let done = sqlx::query(
            "INSERT INTO email_queue (user_id, need_key, need, due_at, created_at) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (user_id, need_key) DO NOTHING",
        )
        .bind(email.user_id.to_string())
        .bind(&email.need_key)
        .bind(&email.need)
        .bind(email.due_at)
        .bind(email.created_at)
        .execute(self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Everything queued for the people who have something due by `now`,
    /// per person, oldest first: what's due goes out with what isn't due yet.
    pub async fn due(&self, now: i64) -> Result<Vec<QueuedEmail>> {
        sqlx::query(
            "SELECT user_id, need_key, need, due_at, created_at FROM email_queue \
             WHERE user_id IN (SELECT user_id FROM email_queue WHERE due_at <= $1) \
             ORDER BY user_id, created_at, need_key",
        )
        .bind(now)
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(QueuedEmail {
                user_id: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
                need_key: row.try_get("need_key")?,
                need: row.try_get("need")?,
                due_at: row.try_get("due_at")?,
                created_at: row.try_get("created_at")?,
            })
        })
        .collect()
    }

    pub async fn queued(&self, user: UserId) -> Result<Vec<String>> {
        sqlx::query("SELECT need_key FROM email_queue WHERE user_id = $1 ORDER BY created_at, need_key")
            .bind(user.to_string())
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(|row| row.try_get("need_key").map_err(Into::into))
            .collect()
    }

    /// Puts a person's queue off until `due_at` (they're looking at Stithy).
    pub async fn postpone(&self, user: UserId, due_at: i64) -> Result<()> {
        sqlx::query("UPDATE email_queue SET due_at = $1 WHERE user_id = $2 AND due_at < $1")
            .bind(due_at)
            .bind(user.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Takes a need off a person's queue: sent, or dealt with.
    pub async fn remove(&self, user: UserId, need_key: &str) -> Result<()> {
        sqlx::query("DELETE FROM email_queue WHERE user_id = $1 AND need_key = $2")
            .bind(user.to_string())
            .bind(need_key)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Empties a person's queue (they turned email off).
    pub async fn clear(&self, user: UserId) -> Result<()> {
        sqlx::query("DELETE FROM email_queue WHERE user_id = $1")
            .bind(user.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::Username;

    use super::*;
    use crate::testing::{stores, task};

    fn queued(user: UserId, key: &str, due_at: i64) -> QueuedEmail {
        QueuedEmail {
            user_id: user,
            need_key: key.into(),
            need: "{}".into(),
            due_at,
            created_at: due_at,
        }
    }

    #[tokio::test]
    async fn needs_wait_once_per_person_until_due() {
        for store in stores().await {
            let (project, _) = task(&store).await;
            let owner = store.projects().get(project).await.unwrap().unwrap().owner_id;
            let admin = store
                .users()
                .create(&Username::parse("root").unwrap(), "h", true)
                .await
                .unwrap();
            let other = store
                .users()
                .create(&Username::parse("eve").unwrap(), "h", false)
                .await
                .unwrap();
            let mut got = store.emails().recipients(project).await.unwrap();
            got.sort_by_key(|u| u.0);
            let mut want = vec![owner, admin.id];
            want.sort_by_key(|u| u.0);
            assert_eq!(got, want, "members and admins, not {}", other.id);

            let emails = store.emails();
            assert_eq!(emails.address(owner).await.unwrap(), None);
            assert!(emails.set_address(owner, Some("ada@example.com")).await.unwrap());
            assert_eq!(emails.address(owner).await.unwrap().as_deref(), Some("ada@example.com"));

            assert!(emails.enqueue(&queued(owner, "a", 10)).await.unwrap());
            assert!(!emails.enqueue(&queued(owner, "a", 20)).await.unwrap(), "once");
            assert!(emails.enqueue(&queued(owner, "b", 30)).await.unwrap());
            assert!(emails.enqueue(&queued(admin.id, "a", 40)).await.unwrap());
            assert!(emails.due(5).await.unwrap().is_empty());
            // "a" is due, and "b" goes along with it.
            let due = emails.due(15).await.unwrap();
            assert_eq!(due.iter().map(|e| e.need_key.as_str()).collect::<Vec<_>>(), ["a", "b"]);
            emails.postpone(owner, 100).await.unwrap();
            assert!(emails.due(15).await.unwrap().is_empty());
            emails.remove(owner, "a").await.unwrap();
            assert_eq!(emails.queued(owner).await.unwrap(), ["b"]);
            emails.clear(owner).await.unwrap();
            assert!(emails.queued(owner).await.unwrap().is_empty());
            assert_eq!(emails.queued(admin.id).await.unwrap(), ["a"]);
        }
    }
}
