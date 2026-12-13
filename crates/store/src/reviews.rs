use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{
    DiffSide, ProjectId, ReplyKind, ReviewComment, ReviewCommentId, ReviewReply, ReviewReplyId, RoundId, SessionId,
    UserId, WorktreeId,
};

use crate::{Result, StoreError, parse_uuid};

/// Review comments on worktree diffs.
pub struct Reviews<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, project_id, worktree_id, path, side, line, end_line, line_text, body, author_id, created_at, sent_at, sent_to, \
         commit_id, code_changed_at, author_session_id, round_id, resolved_at, resolved_by_user, resolved_by_session"
    };
}

fn from_row(row: &AnyRow) -> Result<ReviewComment> {
    let side: String = row.try_get("side")?;
    Ok(ReviewComment {
        id: ReviewCommentId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        worktree_id: WorktreeId(parse_uuid(&row.try_get::<String, _>("worktree_id")?)?),
        path: row.try_get("path")?,
        side: DiffSide::parse(&side).ok_or_else(|| StoreError::Corrupt(format!("diff side {side:?}")))?,
        line: row.try_get("line")?,
        end_line: row.try_get("end_line")?,
        line_text: row.try_get("line_text")?,
        body: row.try_get("body")?,
        author_id: UserId(parse_uuid(&row.try_get::<String, _>("author_id")?)?),
        created_at: row.try_get("created_at")?,
        sent_at: row.try_get("sent_at")?,
        sent_to: row
            .try_get::<Option<String>, _>("sent_to")?
            .map(|s| parse_uuid(&s).map(SessionId))
            .transpose()?,
        commit: row.try_get("commit_id")?,
        code_changed_at: row.try_get("code_changed_at")?,
        author_session_id: row
            .try_get::<Option<String>, _>("author_session_id")?
            .map(|s| parse_uuid(&s).map(SessionId))
            .transpose()?,
        round_id: row
            .try_get::<Option<String>, _>("round_id")?
            .map(|s| parse_uuid(&s).map(RoundId))
            .transpose()?,
        resolved_at: row.try_get("resolved_at")?,
        resolved_by_user: row
            .try_get::<Option<String>, _>("resolved_by_user")?
            .map(|s| parse_uuid(&s).map(UserId))
            .transpose()?,
        resolved_by_session: row
            .try_get::<Option<String>, _>("resolved_by_session")?
            .map(|s| parse_uuid(&s).map(SessionId))
            .transpose()?,
        replies: Vec::new(),
    })
}

fn reply_from_row(row: &AnyRow) -> Result<ReviewReply> {
    let kind: Option<String> = row.try_get("kind")?;
    Ok(ReviewReply {
        id: ReviewReplyId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        comment_id: ReviewCommentId(parse_uuid(&row.try_get::<String, _>("comment_id")?)?),
        body: row.try_get("body")?,
        kind: kind
            .map(|k| ReplyKind::parse(&k).ok_or_else(|| StoreError::Corrupt(format!("reply kind {k:?}"))))
            .transpose()?,
        author_id: UserId(parse_uuid(&row.try_get::<String, _>("author_id")?)?),
        author_session_id: row
            .try_get::<Option<String>, _>("author_session_id")?
            .map(|s| parse_uuid(&s).map(SessionId))
            .transpose()?,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> Reviews<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, c: &ReviewComment) -> Result<()> {
        sqlx::query(
            "INSERT INTO review_comments (id, project_id, worktree_id, path, side, line, end_line, line_text, body, author_id, created_at, sent_at, sent_to, \
             commit_id, code_changed_at, author_session_id, round_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
        )
        .bind(c.id.to_string())
        .bind(c.project_id.to_string())
        .bind(c.worktree_id.to_string())
        .bind(&c.path)
        .bind(c.side.as_str())
        .bind(c.line)
        .bind(c.end_line)
        .bind(&c.line_text)
        .bind(&c.body)
        .bind(c.author_id.to_string())
        .bind(c.created_at)
        .bind(c.sent_at)
        .bind(c.sent_to.map(|s| s.to_string()))
        .bind(c.commit.clone())
        .bind(c.code_changed_at)
        .bind(c.author_session_id.map(|s| s.to_string()))
        .bind(c.round_id.map(|r| r.to_string()))
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Where a comment's lines are now, and since when they are gone (None while they exist).
    pub async fn set_anchor(
        &self,
        id: ReviewCommentId,
        line: i64,
        end_line: Option<i64>,
        changed_at: Option<i64>,
    ) -> Result<()> {
        sqlx::query("UPDATE review_comments SET line = $1, end_line = $2, code_changed_at = $3 WHERE id = $4")
            .bind(line)
            .bind(end_line)
            .bind(changed_at)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Gives an agent's comments that no round has yet to `round`; their ids.
    pub async fn claim_for_round(&self, author: SessionId, round: RoundId) -> Result<Vec<ReviewCommentId>> {
        let rows = sqlx::query("SELECT id FROM review_comments WHERE author_session_id = $1 AND round_id IS NULL")
            .bind(author.to_string())
            .fetch_all(self.pool)
            .await?;
        let ids: Vec<ReviewCommentId> = rows
            .iter()
            .map(|r| Ok(ReviewCommentId(parse_uuid(&r.try_get::<String, _>("id")?)?)))
            .collect::<Result<_>>()?;
        sqlx::query("UPDATE review_comments SET round_id = $1 WHERE author_session_id = $2 AND round_id IS NULL")
            .bind(round.to_string())
            .bind(author.to_string())
            .execute(self.pool)
            .await?;
        Ok(ids)
    }

    /// A round's comments, oldest first.
    pub async fn list_for_round(&self, round: RoundId) -> Result<Vec<ReviewComment>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM review_comments WHERE round_id = $1 ORDER BY created_at, id"
        ))
        .bind(round.to_string())
        .fetch_all(self.pool)
        .await?;
        self.with_replies(rows.iter().map(from_row).collect::<Result<_>>()?)
            .await
    }

    pub async fn get(&self, id: ReviewCommentId) -> Result<Option<ReviewComment>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM review_comments WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        match row.as_ref().map(from_row).transpose()? {
            Some(c) => Ok(self.with_replies(vec![c]).await?.pop()),
            None => Ok(None),
        }
    }

    /// A worktree's comments, oldest first.
    pub async fn list_for_worktree(&self, worktree: WorktreeId) -> Result<Vec<ReviewComment>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM review_comments WHERE worktree_id = $1 ORDER BY created_at, id"
        ))
        .bind(worktree.to_string())
        .fetch_all(self.pool)
        .await?;
        self.with_replies(rows.iter().map(from_row).collect::<Result<_>>()?)
            .await
    }

    /// Fills in the comments' threads.
    async fn with_replies(&self, mut comments: Vec<ReviewComment>) -> Result<Vec<ReviewComment>> {
        if comments.is_empty() {
            return Ok(comments);
        }
        let placeholders: Vec<String> = (1..=comments.len()).map(|i| format!("${i}")).collect();
        let sql = format!(
            "SELECT id, comment_id, body, kind, author_id, author_session_id, created_at FROM review_replies \
             WHERE comment_id IN ({}) ORDER BY created_at, id",
            placeholders.join(", ")
        );
        // Only numbered placeholders are put into it; the ids are bound.
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for c in &comments {
            query = query.bind(c.id.to_string());
        }
        for row in query.fetch_all(self.pool).await? {
            let reply = reply_from_row(&row)?;
            if let Some(c) = comments.iter_mut().find(|c| c.id == reply.comment_id) {
                c.replies.push(reply);
            }
        }
        Ok(comments)
    }

    pub async fn add_reply(&self, r: &ReviewReply) -> Result<()> {
        sqlx::query(
            "INSERT INTO review_replies (id, comment_id, body, kind, author_id, author_session_id, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(r.id.to_string())
        .bind(r.comment_id.to_string())
        .bind(&r.body)
        .bind(r.kind.map(ReplyKind::as_str))
        .bind(r.author_id.to_string())
        .bind(r.author_session_id.map(|s| s.to_string()))
        .bind(r.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Resolves a thread (at, by a person or an agent), or opens it again with None.
    pub async fn set_resolved(
        &self,
        id: ReviewCommentId,
        by: Option<(i64, Option<UserId>, Option<SessionId>)>,
    ) -> Result<()> {
        let (at, user, session) = by.map_or((None, None, None), |(at, u, s)| (Some(at), u, s));
        sqlx::query(
            "UPDATE review_comments SET resolved_at = $1, resolved_by_user = $2, resolved_by_session = $3 WHERE id = $4",
        )
        .bind(at)
        .bind(user.map(|u| u.to_string()))
        .bind(session.map(|s| s.to_string()))
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// A person's unsent comments per worktree of a project.
    pub async fn draft_counts(&self, project: ProjectId, author: UserId) -> Result<Vec<(WorktreeId, i64)>> {
        let rows = sqlx::query(
            "SELECT worktree_id, COUNT(*) AS n FROM review_comments \
             WHERE project_id = $1 AND author_id = $2 AND author_session_id IS NULL AND sent_at IS NULL \
             GROUP BY worktree_id",
        )
        .bind(project.to_string())
        .bind(author.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    WorktreeId(parse_uuid(&r.try_get::<String, _>("worktree_id")?)?),
                    r.try_get("n")?,
                ))
            })
            .collect()
    }

    pub async fn update_body(&self, id: ReviewCommentId, body: &str) -> Result<()> {
        sqlx::query("UPDATE review_comments SET body = $1 WHERE id = $2")
            .bind(body)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn mark_sent(&self, ids: &[ReviewCommentId], session: SessionId, at: i64) -> Result<()> {
        for id in ids {
            sqlx::query("UPDATE review_comments SET sent_at = $1, sent_to = $2 WHERE id = $3")
                .bind(at)
                .bind(session.to_string())
                .bind(id.to_string())
                .execute(self.pool)
                .await?;
        }
        Ok(())
    }

    /// Keeps the commented file's diff as it was when the comment was written.
    pub async fn save_diff(&self, c: &ReviewComment, diff: &str) -> Result<()> {
        sqlx::query("INSERT INTO review_comment_diffs (comment_id, diff, line, end_line) VALUES ($1, $2, $3, $4)")
            .bind(c.id.to_string())
            .bind(diff)
            .bind(c.line)
            .bind(c.end_line)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// The diff kept with a comment and the comment's lines in it, if any.
    pub async fn diff(&self, id: ReviewCommentId) -> Result<Option<(String, i64, Option<i64>)>> {
        let row = sqlx::query("SELECT diff, line, end_line FROM review_comment_diffs WHERE comment_id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.map(|r| Ok((r.try_get("diff")?, r.try_get("line")?, r.try_get("end_line")?)))
            .transpose()
    }

    pub async fn delete(&self, id: ReviewCommentId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM review_comments WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use stithy_core::{Project, Username, Worktree};

    use super::*;
    use crate::testing::stores;

    #[tokio::test]
    async fn drafts_sent_and_cascade() {
        for store in stores().await {
            let user = store
                .users()
                .create(&Username::parse("u").unwrap(), "h", true)
                .await
                .unwrap();
            let project = Project {
                id: ProjectId::new(),
                owner_id: user.id,
                name: "api".into(),
                path: PathBuf::from("/src/api"),
                git_dir: PathBuf::from("/src/api/.git"),
                bare: false,
                default_branch: "main".into(),
                created_at: 1,
            };
            store.projects().create(&project).await.unwrap();
            let wt = Worktree {
                id: WorktreeId::new(),
                project_id: project.id,
                name: "main".into(),
                path: project.path.clone(),
                branch: Some("main".into()),
                base_ref: None,
                is_main: true,
                created_at: 1,
            };
            store.worktrees().create(&wt).await.unwrap();
            let comment = |line, at| ReviewComment {
                id: ReviewCommentId::new(),
                project_id: project.id,
                worktree_id: wt.id,
                path: "src/lib.rs".into(),
                side: DiffSide::New,
                line,
                end_line: None,
                line_text: "fn main() {}".into(),
                body: "Rename this".into(),
                author_id: user.id,
                created_at: at,
                sent_at: None,
                sent_to: None,
                commit: None,
                code_changed_at: None,
                author_session_id: None,
                round_id: None,
                resolved_at: None,
                resolved_by_user: None,
                resolved_by_session: None,
                replies: Vec::new(),
            };
            let (a, b) = (
                comment(3, 10),
                ReviewComment {
                    end_line: Some(9),
                    ..comment(7, 11)
                },
            );
            store.reviews().create(&a).await.unwrap();
            store.reviews().create(&b).await.unwrap();
            store.reviews().update_body(b.id, "Better name").await.unwrap();
            assert_eq!(
                store.reviews().draft_counts(project.id, user.id).await.unwrap(),
                [(wt.id, 2)]
            );
            // Someone else's drafts aren't theirs to count.
            assert!(
                store
                    .reviews()
                    .draft_counts(project.id, UserId::new())
                    .await
                    .unwrap()
                    .is_empty()
            );

            let session = SessionId::new();
            store.reviews().mark_sent(&[a.id], session, 20).await.unwrap();
            let list = store.reviews().list_for_worktree(wt.id).await.unwrap();
            assert_eq!(list.len(), 2);
            assert_eq!((list[0].sent_at, list[0].sent_to), (Some(20), Some(session)));
            assert_eq!(list[1].body, "Better name");
            assert_eq!((list[1].line, list[1].end_line), (7, Some(9)));
            assert_eq!(
                store.reviews().draft_counts(project.id, user.id).await.unwrap(),
                [(wt.id, 1)]
            );

            // A thread: replies in order, resolved by an agent, opened again.
            let reply = |body: &str, kind, at| ReviewReply {
                id: ReviewReplyId::new(),
                comment_id: a.id,
                body: body.into(),
                kind,
                author_id: user.id,
                author_session_id: Some(session),
                created_at: at,
            };
            store
                .reviews()
                .add_reply(&reply("Renamed", Some(ReplyKind::Fixed), 30))
                .await
                .unwrap();
            store.reviews().add_reply(&reply("Thanks", None, 31)).await.unwrap();
            let reviewer = SessionId::new();
            store
                .reviews()
                .set_resolved(a.id, Some((32, None, Some(reviewer))))
                .await
                .unwrap();
            let got = store.reviews().get(a.id).await.unwrap().unwrap();
            assert_eq!(
                got.replies.iter().map(|r| r.body.as_str()).collect::<Vec<_>>(),
                ["Renamed", "Thanks"]
            );
            assert_eq!(got.answer(), Some(ReplyKind::Fixed));
            assert_eq!(
                (got.resolved_at, got.resolved_by_session, got.is_open()),
                (Some(32), Some(reviewer), false)
            );
            assert!(
                store.reviews().list_for_worktree(wt.id).await.unwrap()[1]
                    .replies
                    .is_empty()
            );
            store.reviews().set_resolved(a.id, None).await.unwrap();
            assert!(store.reviews().get(a.id).await.unwrap().unwrap().is_open());

            assert!(store.reviews().delete(b.id).await.unwrap());
            store.worktrees().delete(wt.id).await.unwrap();
            assert!(store.reviews().get(a.id).await.unwrap().is_none());
        }
    }
}
