use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, UserId};

use crate::{Result, parse_uuid};

/// A browser that receives Web Push notifications for its user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushSubscription {
    pub endpoint: String,
    pub user_id: UserId,
    /// The browser's P-256 public key, base64url.
    pub p256dh: String,
    /// The browser's auth secret, base64url.
    pub auth: String,
    pub user_agent: Option<String>,
    pub created_at: i64,
    pub last_ok_at: Option<i64>,
    pub failures: i64,
}

macro_rules! columns {
    () => {
        "s.endpoint, s.user_id, s.p256dh, s.auth, s.user_agent, s.created_at, s.last_ok_at, s.failures"
    };
}

fn from_row(row: &AnyRow) -> Result<PushSubscription> {
    Ok(PushSubscription {
        endpoint: row.try_get("endpoint")?,
        user_id: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
        p256dh: row.try_get("p256dh")?,
        auth: row.try_get("auth")?,
        user_agent: row.try_get("user_agent")?,
        created_at: row.try_get("created_at")?,
        last_ok_at: row.try_get("last_ok_at")?,
        failures: row.try_get("failures")?,
    })
}

pub struct PushSubscriptions<'a> {
    pool: &'a AnyPool,
}

impl<'a> PushSubscriptions<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Adds the subscription, or takes over the endpoint (a browser can only
    /// have one) with fresh keys and a clean record.
    pub async fn upsert(&self, sub: &PushSubscription) -> Result<()> {
        sqlx::query(
            "INSERT INTO push_subscriptions \
             (endpoint, user_id, p256dh, auth, user_agent, created_at, last_ok_at, failures) \
             VALUES ($1, $2, $3, $4, $5, $6, NULL, 0) \
             ON CONFLICT (endpoint) DO UPDATE SET user_id = excluded.user_id, p256dh = excluded.p256dh, \
             auth = excluded.auth, user_agent = excluded.user_agent, failures = 0",
        )
        .bind(&sub.endpoint)
        .bind(sub.user_id.to_string())
        .bind(&sub.p256dh)
        .bind(&sub.auth)
        .bind(sub.user_agent.clone())
        .bind(sub.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Removes one of the user's subscriptions.
    pub async fn delete_for_user(&self, user: UserId, endpoint: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM push_subscriptions WHERE user_id = $1 AND endpoint = $2")
            .bind(user.to_string())
            .bind(endpoint)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn delete(&self, endpoint: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = $1")
            .bind(endpoint)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn list_for_user(&self, user: UserId) -> Result<Vec<PushSubscription>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM push_subscriptions s WHERE s.user_id = $1 ORDER BY s.created_at"
        ))
        .bind(user.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// Subscriptions of everyone who may access the project: its members and
    /// the admins, not disabled.
    pub async fn list_for_project(&self, project: ProjectId) -> Result<Vec<PushSubscription>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM push_subscriptions s JOIN users u ON u.id = s.user_id \
             WHERE u.disabled = 0 AND (u.is_admin = 1 OR EXISTS \
             (SELECT 1 FROM project_members m WHERE m.project_id = $1 AND m.user_id = u.id)) \
             ORDER BY s.created_at"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn mark_ok(&self, endpoint: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE push_subscriptions SET last_ok_at = $1, failures = 0 WHERE endpoint = $2")
            .bind(now)
            .bind(endpoint)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Counts a failed delivery; returns the failures in a row so far.
    pub async fn mark_failed(&self, endpoint: &str) -> Result<i64> {
        sqlx::query("UPDATE push_subscriptions SET failures = failures + 1 WHERE endpoint = $1")
            .bind(endpoint)
            .execute(self.pool)
            .await?;
        let row = sqlx::query("SELECT failures FROM push_subscriptions WHERE endpoint = $1")
            .bind(endpoint)
            .fetch_optional(self.pool)
            .await?;
        Ok(row.map(|r| r.try_get("failures")).transpose()?.unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::{Project, ProjectId, ProjectRole, Username};

    use super::*;
    use crate::testing::stores;

    fn sub(user: UserId, endpoint: &str) -> PushSubscription {
        PushSubscription {
            endpoint: endpoint.into(),
            user_id: user,
            p256dh: "key".into(),
            auth: "auth".into(),
            user_agent: Some("test".into()),
            created_at: 1,
            last_ok_at: None,
            failures: 0,
        }
    }

    #[tokio::test]
    async fn recipients_follow_project_access() {
        for store in stores().await {
            let users = store.users();
            let admin = users
                .create(&Username::parse("root").unwrap(), "h", true)
                .await
                .unwrap();
            let member = users
                .create(&Username::parse("mia").unwrap(), "h", false)
                .await
                .unwrap();
            let outsider = users
                .create(&Username::parse("otto").unwrap(), "h", false)
                .await
                .unwrap();
            let project = Project {
                id: ProjectId::new(),
                owner_id: admin.id,
                name: "p".into(),
                path: "/p".into(),
                git_dir: "/p/.git".into(),
                bare: false,
                default_branch: "main".into(),
                created_at: 1,
            };
            store.projects().create(&project).await.unwrap();
            store
                .members()
                .set(project.id, member.id, ProjectRole::Member)
                .await
                .unwrap();

            let subs = store.push_subscriptions();
            for (user, endpoint) in [
                (admin.id, "https://a"),
                (member.id, "https://m"),
                (outsider.id, "https://o"),
            ] {
                subs.upsert(&sub(user, endpoint)).await.unwrap();
            }
            let to = |list: Vec<PushSubscription>| list.into_iter().map(|s| s.endpoint).collect::<Vec<_>>();
            let mut got = to(subs.list_for_project(project.id).await.unwrap());
            got.sort();
            assert_eq!(got, ["https://a", "https://m"]);

            // Disabled users get nothing.
            users.set_disabled(member.id, true).await.unwrap();
            assert_eq!(to(subs.list_for_project(project.id).await.unwrap()), ["https://a"]);

            // Failures count up and reset on success; another user can't remove it.
            assert_eq!(subs.mark_failed("https://o").await.unwrap(), 1);
            assert_eq!(subs.mark_failed("https://o").await.unwrap(), 2);
            subs.mark_ok("https://o", 5).await.unwrap();
            let o = &subs.list_for_user(outsider.id).await.unwrap()[0];
            assert_eq!((o.failures, o.last_ok_at), (0, Some(5)));
            assert!(!subs.delete_for_user(admin.id, "https://o").await.unwrap());
            assert!(subs.delete_for_user(outsider.id, "https://o").await.unwrap());

            // Subscribing again from the same browser moves it to the new user.
            subs.upsert(&sub(outsider.id, "https://a")).await.unwrap();
            assert!(subs.list_for_user(admin.id).await.unwrap().is_empty());
            assert!(subs.delete("https://a").await.unwrap());
        }
    }
}
