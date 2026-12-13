use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{RoundId, SessionId, TaskId, TaskRound, Verdict};

use crate::{Result, StoreError, parse_uuid};

/// Review rounds of tasks.
pub struct Rounds<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, task_id, loop_name, series, number, verdict, review, reviewer_session_id, builder_session_id, \
         summary_version, round_limit, handed_over, started_at, ended_at"
    };
}

fn session(row: &AnyRow, column: &str) -> Result<Option<SessionId>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|s| parse_uuid(&s).map(SessionId))
        .transpose()
}

fn from_row(row: &AnyRow) -> Result<TaskRound> {
    let verdict: String = row.try_get("verdict")?;
    Ok(TaskRound {
        id: RoundId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        loop_name: row.try_get("loop_name")?,
        series: row.try_get("series")?,
        number: row.try_get("number")?,
        verdict: Verdict::parse(&verdict).ok_or_else(|| StoreError::Corrupt(format!("verdict {verdict:?}")))?,
        review: row.try_get("review")?,
        reviewer_session_id: session(row, "reviewer_session_id")?,
        builder_session_id: session(row, "builder_session_id")?,
        summary_version: row.try_get("summary_version")?,
        limit: row.try_get("round_limit")?,
        handed_over: row.try_get::<i64, _>("handed_over")? != 0,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
    })
}

impl<'a> Rounds<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, r: &TaskRound) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO task_rounds (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)"
        ))
        .bind(r.id.to_string())
        .bind(r.task_id.to_string())
        .bind(&r.loop_name)
        .bind(r.series)
        .bind(r.number)
        .bind(r.verdict.as_str())
        .bind(&r.review)
        .bind(r.reviewer_session_id.map(|s| s.to_string()))
        .bind(r.builder_session_id.map(|s| s.to_string()))
        .bind(r.summary_version)
        .bind(r.limit)
        .bind(i64::from(r.handed_over))
        .bind(r.started_at)
        .bind(r.ended_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// The latest round of each task of a project that has rounds.
    pub async fn latest_per_task(&self, project: stithy_core::ProjectId) -> Result<Vec<TaskRound>> {
        let rows = sqlx::query(
            "SELECT r.id, r.task_id, r.loop_name, r.series, r.number, r.verdict, r.review, r.reviewer_session_id, \
             r.builder_session_id, r.summary_version, r.round_limit, r.handed_over, r.started_at, r.ended_at \
             FROM task_rounds r JOIN tasks t ON t.id = r.task_id WHERE t.project_id = $1 \
             ORDER BY r.ended_at, r.series, r.number",
        )
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        let mut latest: std::collections::HashMap<TaskId, TaskRound> = std::collections::HashMap::new();
        for row in &rows {
            let round = from_row(row)?;
            latest.insert(round.task_id, round);
        }
        Ok(latest.into_values().collect())
    }

    /// A task's rounds, oldest first.
    pub async fn list_for_task(&self, task: TaskId) -> Result<Vec<TaskRound>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM task_rounds WHERE task_id = $1 ORDER BY ended_at, series, number"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rounds_of_a_task() {
        for store in crate::testing::stores().await {
            let (_, task) = crate::testing::task(&store).await;
            let round = |number, verdict, at| TaskRound {
                id: RoundId::new(),
                task_id: task,
                loop_name: "review".into(),
                series: 1,
                number,
                verdict,
                review: format!("round {number}"),
                reviewer_session_id: None,
                builder_session_id: None,
                summary_version: Some(number),
                limit: Some(3),
                handed_over: false,
                started_at: at - 5,
                ended_at: at,
            };
            let first = round(1, Verdict::Changes, 10);
            let second = round(2, Verdict::Approved, 20);
            store.rounds().create(&second).await.unwrap();
            store.rounds().create(&first).await.unwrap();
            assert_eq!(store.rounds().list_for_task(task).await.unwrap(), vec![first, second]);
        }
    }
}
