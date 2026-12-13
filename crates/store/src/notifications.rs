use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, UserId};

use crate::{Result, parse_uuid};

/// How many a person keeps: older ones go.
pub const KEPT: i64 = 200;

/// What each person was told, for the list in the app.
pub struct Notifications<'a> {
    pool: &'a AnyPool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredNotification {
    pub need_key: String,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub body: String,
    pub url: String,
    pub created_at: i64,
    pub read_at: Option<i64>,
}

impl<'a> Notifications<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Keeps it for `user`, unread; the same need told again replaces it.
    pub async fn add(&self, user: UserId, n: &StoredNotification) -> Result<()> {
        sqlx::query(
            "INSERT INTO notifications (user_id, need_key, project_id, title, body, url, created_at, read_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, NULL) \
             ON CONFLICT (user_id, need_key) DO UPDATE SET project_id = excluded.project_id, title = excluded.title, \
             body = excluded.body, url = excluded.url, created_at = excluded.created_at, read_at = NULL",
        )
        .bind(user.to_string())
        .bind(&n.need_key)
        .bind(n.project_id.map(|p| p.to_string()))
        .bind(&n.title)
        .bind(&n.body)
        .bind(&n.url)
        .bind(n.created_at)
        .execute(self.pool)
        .await?;
        // The newest KEPT stay.
        sqlx::query(
            "DELETE FROM notifications WHERE user_id = $1 AND created_at < \
             (SELECT MIN(created_at) FROM (SELECT created_at FROM notifications WHERE user_id = $1 \
              ORDER BY created_at DESC LIMIT $2) AS newest)",
        )
        .bind(user.to_string())
        .bind(KEPT)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// The newest first, at most `limit`.
    pub async fn list(&self, user: UserId, limit: i64) -> Result<Vec<StoredNotification>> {
        sqlx::query(
            "SELECT need_key, project_id, title, body, url, created_at, read_at FROM notifications \
             WHERE user_id = $1 ORDER BY created_at DESC, need_key LIMIT $2",
        )
        .bind(user.to_string())
        .bind(limit)
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|r| {
            Ok(StoredNotification {
                need_key: r.try_get("need_key")?,
                project_id: r
                    .try_get::<Option<String>, _>("project_id")?
                    .map(|p| parse_uuid(&p).map(ProjectId))
                    .transpose()?,
                title: r.try_get("title")?,
                body: r.try_get("body")?,
                url: r.try_get("url")?,
                created_at: r.try_get("created_at")?,
                read_at: r.try_get("read_at")?,
            })
        })
        .collect()
    }

    pub async fn unread(&self, user: UserId) -> Result<i64> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM notifications WHERE user_id = $1 AND read_at IS NULL")
            .bind(user.to_string())
            .fetch_one(self.pool)
            .await?;
        Ok(row.try_get("n")?)
    }

    /// Takes the link out of everyone's notifications that lead to `path`
    /// or below it (a task or session that was deleted): they stay, as what
    /// was told, but lead nowhere.
    pub async fn unlink(&self, path: &str) -> Result<u64> {
        let done = sqlx::query("UPDATE notifications SET url = '' WHERE url = $1 OR url LIKE $2")
            .bind(path)
            .bind(format!("{path}/%"))
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Marks those named read (all of the person's when `keys` is `None`).
    pub async fn mark_read(&self, user: UserId, keys: Option<&[String]>, at: i64) -> Result<u64> {
        let done = match keys {
            None => {
                sqlx::query("UPDATE notifications SET read_at = $2 WHERE user_id = $1 AND read_at IS NULL")
                    .bind(user.to_string())
                    .bind(at)
                    .execute(self.pool)
                    .await?
            }
            Some(keys) => {
                let mut n = 0;
                for key in keys {
                    n += sqlx::query(
                        "UPDATE notifications SET read_at = $3 WHERE user_id = $1 AND need_key = $2 AND read_at IS NULL",
                    )
                    .bind(user.to_string())
                    .bind(key)
                    .bind(at)
                    .execute(self.pool)
                    .await?
                    .rows_affected();
                }
                return Ok(n);
            }
        };
        Ok(done.rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    fn told(key: &str, at: i64) -> StoredNotification {
        StoredNotification {
            need_key: key.into(),
            project_id: None,
            title: format!("about {key}"),
            body: "body".into(),
            url: "/".into(),
            created_at: at,
            read_at: None,
        }
    }

    #[tokio::test]
    async fn each_person_keeps_what_they_were_told_newest_first_and_marks_it_read() {
        for store in testing::stores().await {
            let user = store
                .users()
                .create(&stithy_core::Username::parse("ann").unwrap(), "h", false)
                .await
                .unwrap()
                .id;
            let n = store.notifications();
            n.add(user, &told("a", 1)).await.unwrap();
            n.add(user, &told("b", 2)).await.unwrap();
            assert_eq!(n.unread(user).await.unwrap(), 2);
            n.mark_read(user, Some(&["a".to_owned()]), 3).await.unwrap();
            assert_eq!(n.unread(user).await.unwrap(), 1);
            // Told again: newest, unread again.
            n.add(user, &told("a", 4)).await.unwrap();
            let list = n.list(user, 10).await.unwrap();
            assert_eq!(
                list.iter()
                    .map(|x| (x.need_key.as_str(), x.read_at))
                    .collect::<Vec<_>>(),
                [("a", None), ("b", None)]
            );
            n.mark_read(user, None, 5).await.unwrap();
            assert_eq!(n.unread(user).await.unwrap(), 0);
            // At most KEPT.
            for i in 0..KEPT + 5 {
                n.add(user, &told(&format!("k{i}"), 10 + i)).await.unwrap();
            }
            let list = n.list(user, 1000).await.unwrap();
            assert_eq!(list.len() as i64, KEPT);
            assert_eq!(list[0].need_key, format!("k{}", KEPT + 4));
        }
    }

    #[tokio::test]
    async fn a_deleted_tasks_notifications_stay_without_their_link() {
        for store in testing::stores().await {
            let user = store
                .users()
                .create(&stithy_core::Username::parse("ann").unwrap(), "h", false)
                .await
                .unwrap()
                .id;
            let n = store.notifications();
            let at = |key: &str, url: &str| StoredNotification {
                url: url.into(),
                ..told(key, 1)
            };
            n.add(user, &at("task", "/p/1/tasks/t1")).await.unwrap();
            n.add(user, &at("output", "/p/1/tasks/t1/outputs")).await.unwrap();
            n.add(user, &at("other", "/p/1/tasks/t10")).await.unwrap();
            assert_eq!(n.unlink("/p/1/tasks/t1").await.unwrap(), 2);
            let mut urls: Vec<_> = n
                .list(user, 10)
                .await
                .unwrap()
                .into_iter()
                .map(|x| (x.need_key, x.url))
                .collect();
            urls.sort();
            assert_eq!(
                urls,
                [
                    ("other".into(), "/p/1/tasks/t10".into()),
                    ("output".into(), String::new()),
                    ("task".into(), String::new())
                ]
            );
        }
    }
}
