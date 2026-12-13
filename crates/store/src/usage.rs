use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, SessionId, TaskId, TokenUsage, UserId, WorkflowId};

use crate::{Result, parse_uuid};

/// Tokens a session used since the last read, at the place its task was in.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageRow {
    pub project_id: ProjectId,
    pub task_id: Option<TaskId>,
    pub session_id: SessionId,
    /// Whose agent it was.
    pub user_id: Option<UserId>,
    /// The task's state, or `state:stage`; none outside tasks.
    pub place: Option<String>,
    pub model: String,
    pub usage: TokenUsage,
    pub at: i64,
}

/// Usage summed by some key.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageSum<K> {
    pub key: K,
    pub usage: TokenUsage,
}

/// What usage is summed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageBy {
    Place,
    Task,
    Session,
    Person,
    Model,
    Workflow,
    Day,
}

/// Which usage is summed.
#[derive(Debug, Clone, Default)]
pub struct UsageFilter {
    pub since: i64,
    pub until: Option<i64>,
    pub workflow: Option<WorkflowId>,
    pub task: Option<TaskId>,
}

/// Where tokens went: per session and task, over time.
pub struct Usage<'a> {
    pool: &'a AnyPool,
}

const NANOS: f64 = 1e9;

// Postgres sums BIGINT as NUMERIC, which the Any driver can't read: back to BIGINT.
macro_rules! sums {
    () => {
        "CAST(COALESCE(SUM(input), 0) AS BIGINT) AS input, CAST(COALESCE(SUM(output), 0) AS BIGINT) AS output, \
         CAST(COALESCE(SUM(cache_read), 0) AS BIGINT) AS cache_read, \
         CAST(COALESCE(SUM(cache_write), 0) AS BIGINT) AS cache_write, \
         CAST(COALESCE(SUM(cost_nanos), 0) AS BIGINT) AS cost_nanos, \
         CAST(COALESCE(SUM(unpriced), 0) AS BIGINT) AS unpriced"
    };
}

fn sum_of(row: &sqlx::any::AnyRow) -> Result<TokenUsage> {
    let int = |name: &str| -> Result<i64> { Ok(row.try_get::<i64, _>(name)?) };
    Ok(TokenUsage {
        input: int("input")?,
        output: int("output")?,
        cache_read: int("cache_read")?,
        cache_write: int("cache_write")?,
        cost_usd: int("cost_nanos")? as f64 / NANOS,
        unpriced_tokens: int("unpriced")?,
    })
}

impl<'a> Usage<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn add(&self, row: &UsageRow) -> Result<()> {
        let u = &row.usage;
        // A task's tokens count in the workflow it is in now.
        let workflow = match row.task_id {
            Some(_) => crate::task_workflow_sql("$2", "$1"),
            None => "NULL".into(),
        };
        let sql = format!(
            "INSERT INTO token_usage (project_id, task_id, session_id, place, model, input, output, cache_read, \
             cache_write, cost_nanos, unpriced, at, workflow_id, user_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, {workflow}, $13)"
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(row.project_id.to_string())
            .bind(row.task_id.map(|t| t.to_string()))
            .bind(row.session_id.to_string())
            .bind(row.place.clone())
            .bind(&row.model)
            .bind(u.input)
            .bind(u.output)
            .bind(u.cache_read)
            .bind(u.cache_write)
            .bind((u.cost_usd * NANOS).round() as i64)
            .bind(u.unpriced_tokens)
            .bind(row.at)
            .bind(row.user_id.map(|u| u.to_string()))
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// A task's usage per place.
    pub async fn task_by_place(&self, task: TaskId) -> Result<Vec<UsageSum<Option<String>>>> {
        sqlx::query(concat!(
            "SELECT place, ",
            sums!(),
            " FROM token_usage WHERE task_id = $1 GROUP BY place ORDER BY place"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(UsageSum {
                key: row.try_get("place")?,
                usage: sum_of(row)?,
            })
        })
        .collect()
    }

    /// A task's usage per session.
    pub async fn task_by_session(&self, task: TaskId) -> Result<Vec<UsageSum<SessionId>>> {
        sqlx::query(concat!(
            "SELECT session_id, ",
            sums!(),
            " FROM token_usage WHERE task_id = $1 GROUP BY session_id"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(UsageSum {
                key: SessionId(parse_uuid(&row.try_get::<String, _>("session_id")?)?),
                usage: sum_of(row)?,
            })
        })
        .collect()
    }

    /// What the project's agents used, summed by `by`, between `since`
    /// and `until` (exclusive), of one workflow's tasks or one task. Keys are
    /// text; a place, task, person or workflow is none outside tasks (or
    /// unknown), a day is its first second (UTC) as text.
    pub async fn grouped(
        &self,
        project: ProjectId,
        by: UsageBy,
        filter: &UsageFilter,
    ) -> Result<Vec<UsageSum<Option<String>>>> {
        let key = match by {
            UsageBy::Place => "CASE WHEN task_id IS NULL THEN NULL ELSE place END",
            UsageBy::Task => "task_id",
            UsageBy::Session => "session_id",
            UsageBy::Person => "user_id",
            UsageBy::Model => "model",
            UsageBy::Workflow => "workflow_id",
            UsageBy::Day => "CAST((at / 86400) * 86400 AS TEXT)",
        };
        let mut sql = format!(
            "SELECT {key} AS k, {} FROM token_usage WHERE project_id = $1 AND at >= $2 AND at < $3",
            sums!()
        );
        let mut n = 3;
        if filter.workflow.is_some() {
            n += 1;
            // Outside tasks counts with every workflow.
            sql.push_str(&format!(" AND (task_id IS NULL OR workflow_id = ${n})"));
        }
        if filter.task.is_some() {
            n += 1;
            sql.push_str(&format!(" AND task_id = ${n}"));
        }
        sql.push_str(&format!(" GROUP BY {key}"));
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(project.to_string())
            .bind(filter.since)
            .bind(filter.until.unwrap_or(i64::MAX));
        if let Some(w) = filter.workflow {
            query = query.bind(w.to_string());
        }
        if let Some(t) = filter.task {
            query = query.bind(t.to_string());
        }
        query
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(|row| {
                Ok(UsageSum {
                    key: row.try_get("k")?,
                    usage: sum_of(row)?,
                })
            })
            .collect()
    }

    /// What each of the project's tasks used, over its whole life.
    pub async fn by_task(&self, project: ProjectId) -> Result<Vec<UsageSum<TaskId>>> {
        sqlx::query(concat!(
            "SELECT task_id, ",
            sums!(),
            " FROM token_usage WHERE project_id = $1 AND task_id IS NOT NULL GROUP BY task_id"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(UsageSum {
                key: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
                usage: sum_of(row)?,
            })
        })
        .collect()
    }

    /// What a task used in all.
    pub async fn task_total(&self, task: TaskId) -> Result<TokenUsage> {
        let row = sqlx::query(concat!("SELECT ", sums!(), " FROM token_usage WHERE task_id = $1"))
            .bind(task.to_string())
            .fetch_one(self.pool)
            .await?;
        sum_of(&row)
    }

    /// What a session used from `from` up to `to` (inclusive).
    pub async fn session_between(&self, session: SessionId, from: i64, to: i64) -> Result<TokenUsage> {
        let row = sqlx::query(concat!(
            "SELECT ",
            sums!(),
            " FROM token_usage WHERE session_id = $1 AND at >= $2 AND at <= $3"
        ))
        .bind(session.to_string())
        .bind(from)
        .bind(to)
        .fetch_one(self.pool)
        .await?;
        sum_of(&row)
    }

    /// What the project used since `since`, in and outside tasks.
    pub async fn project_total(&self, project: ProjectId, since: i64) -> Result<TokenUsage> {
        let row = sqlx::query(concat!(
            "SELECT ",
            sums!(),
            " FROM token_usage WHERE project_id = $1 AND at >= $2"
        ))
        .bind(project.to_string())
        .bind(since)
        .fetch_one(self.pool)
        .await?;
        sum_of(&row)
    }

    /// What a person's agents used since `since`, in one project or in all.
    pub async fn user_total(&self, user: UserId, project: Option<ProjectId>, since: i64) -> Result<TokenUsage> {
        let row = sqlx::query(concat!(
            "SELECT ",
            sums!(),
            " FROM token_usage WHERE user_id = $1 AND at >= $2 AND ($3 IS NULL OR project_id = $3)"
        ))
        .bind(user.to_string())
        .bind(since)
        .bind(project.map(|p| p.to_string()))
        .fetch_one(self.pool)
        .await?;
        sum_of(&row)
    }

    /// Every project's usage since `since`.
    pub async fn by_project(&self, since: i64) -> Result<Vec<UsageSum<ProjectId>>> {
        sqlx::query(concat!(
            "SELECT project_id, ",
            sums!(),
            " FROM token_usage WHERE at >= $1 GROUP BY project_id"
        ))
        .bind(since)
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(UsageSum {
                key: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
                usage: sum_of(row)?,
            })
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{stores, task};

    fn row(
        project: ProjectId,
        task: Option<TaskId>,
        session: SessionId,
        place: Option<&str>,
        input: i64,
        at: i64,
    ) -> UsageRow {
        UsageRow {
            project_id: project,
            task_id: task,
            session_id: session,
            user_id: None,
            place: place.map(Into::into),
            model: "m".into(),
            usage: TokenUsage {
                input,
                output: 1,
                cost_usd: 0.25,
                ..TokenUsage::default()
            },
            at,
        }
    }

    #[tokio::test]
    async fn sums_per_place_session_and_project() {
        for store in stores().await {
            let (project, task) = task(&store).await;
            let (s1, s2) = (SessionId::new(), SessionId::new());
            let usage = store.usage();
            for r in [
                row(project, Some(task), s1, Some("plan"), 10, 100),
                row(project, Some(task), s1, Some("build"), 20, 200),
                row(project, Some(task), s2, Some("build"), 30, 300),
                row(project, None, s2, Some("build"), 5, 400),
            ] {
                usage.add(&r).await.unwrap();
            }
            let places = usage.task_by_place(task).await.unwrap();
            assert_eq!(
                places
                    .iter()
                    .map(|p| (p.key.as_deref(), p.usage.input))
                    .collect::<Vec<_>>(),
                [(Some("build"), 50), (Some("plan"), 10)]
            );
            assert!((places[0].usage.cost_usd - 0.5).abs() < 1e-9);
            let sessions = usage.task_by_session(task).await.unwrap();
            assert_eq!(sessions.len(), 2);
            let filter = crate::UsageFilter {
                since: 150,
                ..Default::default()
            };
            let mut project_places = usage.grouped(project, crate::UsageBy::Place, &filter).await.unwrap();
            project_places.sort_by(|a, b| a.key.cmp(&b.key));
            assert_eq!(
                project_places
                    .iter()
                    .map(|p| (p.key.as_deref(), p.usage.input))
                    .collect::<Vec<_>>(),
                [(None, 5), (Some("build"), 50)]
            );
            let per_task = usage.by_task(project).await.unwrap();
            assert_eq!(per_task.len(), 1);
            assert_eq!((per_task[0].key, per_task[0].usage.input), (task, 60));
            assert_eq!(usage.task_total(task).await.unwrap().input, 60);
            assert_eq!(usage.project_total(project, 250).await.unwrap().input, 35);
            assert_eq!(usage.task_total(TaskId::new()).await.unwrap(), TokenUsage::default());
            let all = usage.by_project(0).await.unwrap();
            assert_eq!(all[0].usage.input, 65);
            assert_eq!(all[0].usage.output, 4);
        }
    }
}
