use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{OutputId, TaskId, TaskTerminal, TaskTerminalId};

use crate::{Result, parse_uuid};

/// Terminals people opened on tasks.
pub struct TaskTerminals<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, task_id, number, terminal, cwd, sandboxed, opened_by, output_id, started_at, ended_at"
    };
}

fn from_row(row: &AnyRow) -> Result<TaskTerminal> {
    Ok(TaskTerminal {
        id: TaskTerminalId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        number: row.try_get("number")?,
        terminal: row.try_get("terminal")?,
        cwd: row.try_get("cwd")?,
        sandboxed: row.try_get::<i64, _>("sandboxed")? != 0,
        opened_by: row.try_get("opened_by")?,
        output_id: row
            .try_get::<Option<String>, _>("output_id")?
            .map(|s| parse_uuid(&s).map(OutputId))
            .transpose()?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
    })
}

impl<'a> TaskTerminals<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, t: &TaskTerminal) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO task_terminals (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"
        ))
        .bind(t.id.to_string())
        .bind(t.task_id.to_string())
        .bind(t.number)
        .bind(&t.terminal)
        .bind(&t.cwd)
        .bind(i64::from(t.sandboxed))
        .bind(&t.opened_by)
        .bind(t.output_id.map(|o| o.to_string()))
        .bind(t.started_at)
        .bind(t.ended_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: TaskTerminalId) -> Result<Option<TaskTerminal>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM task_terminals WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// The number the task's next terminal gets.
    pub async fn next_number(&self, task: TaskId) -> Result<i64> {
        let row = sqlx::query("SELECT MAX(number) AS n FROM task_terminals WHERE task_id = $1")
            .bind(task.to_string())
            .fetch_one(self.pool)
            .await?;
        Ok(row.try_get::<Option<i64>, _>("n")?.unwrap_or(0) + 1)
    }

    /// Records that an open terminal ended; false when it had already.
    pub async fn finish(&self, id: TaskTerminalId, ended_at: i64, output: Option<OutputId>) -> Result<bool> {
        let done =
            sqlx::query("UPDATE task_terminals SET ended_at = $1, output_id = $2 WHERE id = $3 AND ended_at IS NULL")
                .bind(ended_at)
                .bind(output.map(|o| o.to_string()))
                .bind(id.to_string())
                .execute(self.pool)
                .await?;
        Ok(done.rows_affected() > 0)
    }

    /// A task's terminals, oldest first.
    pub async fn list_for_task(&self, task: TaskId) -> Result<Vec<TaskTerminal>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM task_terminals WHERE task_id = $1 ORDER BY number"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// All terminals still open, of every task.
    pub async fn open(&self) -> Result<Vec<TaskTerminal>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM task_terminals WHERE ended_at IS NULL ORDER BY started_at"
        ))
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn terminals_of_a_task() {
        for store in crate::testing::stores().await {
            let (_, task) = crate::testing::task(&store).await;
            let terminals = store.task_terminals();
            assert_eq!(terminals.next_number(task).await.unwrap(), 1);
            let terminal = |number| TaskTerminal {
                id: TaskTerminalId::new(),
                task_id: task,
                number,
                terminal: format!("sh{number}"),
                cwd: "/work".into(),
                sandboxed: number == 2,
                opened_by: "user:".into(),
                output_id: None,
                started_at: 10 * number,
                ended_at: None,
            };
            let first = terminal(1);
            terminals.create(&first).await.unwrap();
            assert_eq!(terminals.next_number(task).await.unwrap(), 2);
            let second = terminal(2);
            terminals.create(&second).await.unwrap();

            let log = OutputId::new();
            assert!(terminals.finish(first.id, 30, Some(log)).await.unwrap());
            // Only once.
            assert!(!terminals.finish(first.id, 40, None).await.unwrap());
            let ended = terminals.get(first.id).await.unwrap().unwrap();
            assert_eq!((ended.ended_at, ended.output_id), (Some(30), Some(log)));

            assert_eq!(terminals.open().await.unwrap(), std::slice::from_ref(&second));
            let all = terminals.list_for_task(task).await.unwrap();
            assert_eq!(all.iter().map(|t| t.number).collect::<Vec<_>>(), [1, 2]);
            assert!(all[1].sandboxed);
        }
    }
}
