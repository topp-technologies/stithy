use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{CommentAction, ForgeComment, PrComment, PrCommentId, ReviewVerdict, TaskId};

use crate::{Result, StoreError, parse_uuid};

/// What a sync of a pull request's comments changed.
#[derive(Debug, Default)]
pub struct SyncedPrComments {
    /// Comments seen for the first time.
    pub added: Vec<PrComment>,
    /// Known comments whose thread the forge marks resolved since the last sync.
    pub resolved: Vec<PrComment>,
    /// Known comments whose thread was resolved and is open again.
    pub reopened: Vec<PrComment>,
}

/// What reviewers said on tasks' pull requests (see [`PrComment`]).
pub struct PrComments<'a> {
    pool: &'a AnyPool,
}

fn action(row: &AnyRow, column: &str) -> Result<Option<CommentAction>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|a| CommentAction::parse(&a).ok_or_else(|| StoreError::Corrupt(format!("comment action {a:?}"))))
        .transpose()
}

fn from_row(row: &AnyRow) -> Result<PrComment> {
    Ok(PrComment {
        id: PrCommentId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        pull_request: row.try_get("pull_request")?,
        external_id: row.try_get("external_id")?,
        thread: row.try_get("thread")?,
        in_reply_to: row.try_get("in_reply_to")?,
        author: row.try_get("author")?,
        body: row.try_get("body")?,
        path: row.try_get("path")?,
        line: row.try_get("line")?,
        url: row.try_get("url")?,
        verdict: row
            .try_get::<Option<String>, _>("verdict")?
            .and_then(|v| ReviewVerdict::parse(&v)),
        resolved: row.try_get::<i64, _>("resolved")? != 0,
        ours: row.try_get::<i64, _>("ours")? != 0,
        created_at: row.try_get("created_at")?,
        seen_at: row.try_get("seen_at")?,
        assessment: row.try_get("assessment")?,
        recommendation: action(row, "recommendation")?,
        action: action(row, "action")?,
        reply: row.try_get("reply")?,
        sent_at: row.try_get("sent_at")?,
        replied_at: row.try_get("replied_at")?,
        done_at: row.try_get("done_at")?,
        notified_at: row.try_get("notified_at")?,
    })
}

impl<'a> PrComments<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Keeps what the forge reports: new comments are added, known ones
    /// follow edits and resolving; returns both.
    pub async fn sync(
        &self,
        task: TaskId,
        pull_request: &str,
        comments: &[ForgeComment],
        now: i64,
    ) -> Result<SyncedPrComments> {
        let mut synced = SyncedPrComments::default();
        for c in comments {
            let known = sqlx::query(
                "SELECT id, body, resolved FROM pr_comments WHERE task_id = $1 AND pull_request = $2 AND external_id = $3",
            )
            .bind(task.to_string())
            .bind(pull_request)
            .bind(&c.external_id)
            .fetch_optional(self.pool)
            .await?;
            if let Some(row) = known {
                let (body, resolved): (String, i64) = (row.try_get("body")?, row.try_get("resolved")?);
                let id: String = row.try_get("id")?;
                if body != c.body || (resolved != 0) != c.resolved {
                    sqlx::query("UPDATE pr_comments SET body = $1, resolved = $2 WHERE id = $3")
                        .bind(&c.body)
                        .bind(i64::from(c.resolved))
                        .bind(&id)
                        .execute(self.pool)
                        .await?;
                }
                if (resolved != 0) != c.resolved
                    && let Some(now) = self.get(PrCommentId(parse_uuid(&id)?)).await?
                {
                    if c.resolved {
                        synced.resolved.push(now);
                    } else {
                        synced.reopened.push(now);
                    }
                }
                continue;
            }
            let comment = PrComment {
                id: PrCommentId::new(),
                task_id: task,
                pull_request: pull_request.to_owned(),
                external_id: c.external_id.clone(),
                thread: c.thread.clone(),
                in_reply_to: c.in_reply_to.clone(),
                author: c.author.clone(),
                body: c.body.clone(),
                path: c.path.clone(),
                line: c.line,
                url: c.url.clone(),
                verdict: c.verdict,
                resolved: c.resolved,
                ours: false,
                created_at: if c.created_at > 0 { c.created_at } else { now },
                seen_at: now,
                assessment: None,
                recommendation: None,
                action: None,
                reply: None,
                sent_at: None,
                replied_at: None,
                done_at: None,
                notified_at: None,
            };
            self.insert(&comment).await?;
            synced.added.push(comment);
        }
        Ok(synced)
    }

    pub async fn insert(&self, c: &PrComment) -> Result<()> {
        sqlx::query(
            "INSERT INTO pr_comments (id, task_id, pull_request, external_id, thread, in_reply_to, author, body, path, \
             line, url, verdict, resolved, ours, created_at, seen_at, assessment, recommendation, action, reply, \
             sent_at, replied_at, done_at, notified_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, \
             $23, $24)",
        )
        .bind(c.id.to_string())
        .bind(c.task_id.to_string())
        .bind(&c.pull_request)
        .bind(&c.external_id)
        .bind(c.thread.clone())
        .bind(c.in_reply_to.clone())
        .bind(&c.author)
        .bind(&c.body)
        .bind(c.path.clone())
        .bind(c.line)
        .bind(c.url.clone())
        .bind(c.verdict.map(|v| v.as_str().to_owned()))
        .bind(i64::from(c.resolved))
        .bind(i64::from(c.ours))
        .bind(c.created_at)
        .bind(c.seen_at)
        .bind(c.assessment.clone())
        .bind(c.recommendation.map(|a| a.as_str().to_owned()))
        .bind(c.action.map(|a| a.as_str().to_owned()))
        .bind(c.reply.clone())
        .bind(c.sent_at)
        .bind(c.replied_at)
        .bind(c.done_at)
        .bind(c.notified_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// The task's comments, oldest first.
    pub async fn list(&self, task: TaskId) -> Result<Vec<PrComment>> {
        sqlx::query("SELECT * FROM pr_comments WHERE task_id = $1 ORDER BY created_at, seen_at, id")
            .bind(task.to_string())
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(from_row)
            .collect()
    }

    pub async fn get(&self, id: PrCommentId) -> Result<Option<PrComment>> {
        sqlx::query("SELECT * FROM pr_comments WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?
            .as_ref()
            .map(from_row)
            .transpose()
    }

    /// The triage agent's reading: what the comment asks and what to do.
    pub async fn assess(
        &self,
        id: PrCommentId,
        assessment: &str,
        recommendation: CommentAction,
        reply: Option<&str>,
    ) -> Result<()> {
        // The agent's reply draft doesn't replace one the user wrote.
        sqlx::query(
            "UPDATE pr_comments SET assessment = $1, recommendation = $2, \
             reply = CASE WHEN action IS NULL THEN $3 ELSE reply END WHERE id = $4",
        )
        .bind(assessment)
        .bind(recommendation.as_str())
        .bind(reply.map(str::to_owned))
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// What the user decided, and the reply to post.
    pub async fn decide(&self, id: PrCommentId, action: Option<CommentAction>, reply: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE pr_comments SET action = $1, reply = $2 WHERE id = $3")
            .bind(action.map(|a| a.as_str().to_owned()))
            .bind(reply.map(str::to_owned))
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn mark_notified(&self, ids: &[PrCommentId], at: i64) -> Result<()> {
        for id in ids {
            sqlx::query("UPDATE pr_comments SET notified_at = $1 WHERE id = $2")
                .bind(at)
                .bind(id.to_string())
                .execute(self.pool)
                .await?;
        }
        Ok(())
    }

    pub async fn mark_sent(&self, ids: &[PrCommentId], at: i64) -> Result<()> {
        for id in ids {
            sqlx::query("UPDATE pr_comments SET sent_at = $1 WHERE id = $2")
                .bind(at)
                .bind(id.to_string())
                .execute(self.pool)
                .await?;
        }
        Ok(())
    }

    /// Asks for a decision again: not done, not assessed, not yet announced.
    pub async fn reopen(&self, id: PrCommentId) -> Result<()> {
        sqlx::query(
            "UPDATE pr_comments SET done_at = NULL, notified_at = NULL, assessment = NULL, recommendation = NULL \
             WHERE id = $1",
        )
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Dealt with; `replied` when its reply was posted.
    pub async fn mark_done(&self, id: PrCommentId, replied: bool, at: i64) -> Result<()> {
        sqlx::query(
            "UPDATE pr_comments SET done_at = $1, replied_at = CASE WHEN $2 = 1 THEN $1 ELSE replied_at END WHERE id = $3",
        )
        .bind(at)
        .bind(i64::from(replied))
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(id: &str, body: &str) -> ForgeComment {
        ForgeComment {
            external_id: id.into(),
            thread: None,
            in_reply_to: None,
            author: "ann".into(),
            body: body.into(),
            path: Some("src/x.rs".into()),
            line: Some(4),
            url: None,
            verdict: None,
            resolved: false,
            created_at: 10,
        }
    }

    #[tokio::test]
    async fn comments_are_kept_once_and_decided() {
        let store = crate::testing::store().await;
        let (_, task) = crate::testing::task(&store).await;
        let prs = store.pr_comments();
        let added = prs
            .sync(task, "acme/app#5", &[said("c:1", "Rename"), said("c:2", "Test?")], 100)
            .await
            .unwrap();
        assert_eq!(added.added.len(), 2);
        // Seen again, edited: nothing new, the text follows.
        let again = prs
            .sync(
                task,
                "acme/app#5",
                &[said("c:1", "Rename it"), said("c:2", "Test?")],
                200,
            )
            .await
            .unwrap();
        assert!(again.added.is_empty() && again.resolved.is_empty() && again.reopened.is_empty());
        let list = prs.list(task).await.unwrap();
        assert_eq!(list[0].body, "Rename it");
        assert!(list.iter().all(PrComment::is_open));

        let id = list[0].id;
        prs.assess(id, "Wants a clearer name", CommentAction::Change, Some("Renamed."))
            .await
            .unwrap();
        prs.decide(id, Some(CommentAction::Change), Some("Renamed to total."))
            .await
            .unwrap();
        // A later assessment keeps the user's reply.
        prs.assess(id, "Still a name", CommentAction::Change, Some("Other"))
            .await
            .unwrap();
        prs.mark_sent(&[id], 300).await.unwrap();
        prs.mark_done(id, true, 400).await.unwrap();
        let c = prs.get(id).await.unwrap().unwrap();
        assert_eq!(
            (c.action, c.reply.as_deref(), c.sent_at, c.replied_at, c.done_at),
            (
                Some(CommentAction::Change),
                Some("Renamed to total."),
                Some(300),
                Some(400),
                Some(400)
            )
        );
        assert!(!c.is_open());
        prs.mark_done(list[1].id, false, 500).await.unwrap();
        let skipped = prs.get(list[1].id).await.unwrap().unwrap();
        assert_eq!((skipped.replied_at, skipped.done_at), (None, Some(500)));
    }

    #[tokio::test]
    async fn resolving_on_the_forge_is_followed() {
        let store = crate::testing::store().await;
        let (_, task) = crate::testing::task(&store).await;
        let prs = store.pr_comments();
        prs.sync(task, "acme/app#5", &[said("c:1", "Rename")], 100)
            .await
            .unwrap();
        let resolved = ForgeComment {
            resolved: true,
            ..said("c:1", "Rename")
        };
        let synced = prs
            .sync(task, "acme/app#5", std::slice::from_ref(&resolved), 200)
            .await
            .unwrap();
        assert_eq!(synced.resolved.len(), 1);
        assert!(synced.resolved[0].resolved && synced.reopened.is_empty());
        // Still resolved: nothing changed.
        let same = prs.sync(task, "acme/app#5", &[resolved], 300).await.unwrap();
        assert!(same.resolved.is_empty() && same.reopened.is_empty());

        let id = synced.resolved[0].id;
        prs.mark_done(id, false, 300).await.unwrap();
        prs.mark_notified(&[id], 300).await.unwrap();
        let reopened = prs
            .sync(task, "acme/app#5", &[said("c:1", "Rename")], 400)
            .await
            .unwrap();
        assert_eq!(reopened.reopened.len(), 1);
        prs.reopen(id).await.unwrap();
        let c = prs.get(id).await.unwrap().unwrap();
        assert!(c.is_new() && !c.resolved && c.notified_at.is_none());
    }
}
