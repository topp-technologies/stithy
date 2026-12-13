use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{CommandRun, CommandRunId, CommandRunState, OutputId, TaskId};

use crate::{Result, StoreError, parse_uuid};

/// Runs of workflows' own commands.
pub struct CommandRuns<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, task_id, node_id, name, command, state, exit_code, timed_out, output_id, started_at, ended_at"
    };
}

fn from_row(row: &AnyRow) -> Result<CommandRun> {
    let state: String = row.try_get("state")?;
    Ok(CommandRun {
        id: CommandRunId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        node_id: row.try_get("node_id")?,
        name: row.try_get("name")?,
        command: row.try_get("command")?,
        state: CommandRunState::parse(&state).ok_or_else(|| StoreError::Corrupt(format!("command state {state:?}")))?,
        exit_code: row.try_get("exit_code")?,
        timed_out: row.try_get::<i64, _>("timed_out")? != 0,
        output_id: row
            .try_get::<Option<String>, _>("output_id")?
            .map(|s| parse_uuid(&s).map(OutputId))
            .transpose()?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
    })
}

impl<'a> CommandRuns<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, r: &CommandRun) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO command_runs (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)"
        ))
        .bind(r.id.to_string())
        .bind(r.task_id.to_string())
        .bind(&r.node_id)
        .bind(&r.name)
        .bind(&r.command)
        .bind(r.state.as_str())
        .bind(r.exit_code)
        .bind(i64::from(r.timed_out))
        .bind(r.output_id.map(|o| o.to_string()))
        .bind(r.started_at)
        .bind(r.ended_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: CommandRunId) -> Result<Option<CommandRun>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM command_runs WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// Records how a running run ended; false when it had already ended
    /// (e.g. it was stopped meanwhile).
    pub async fn finish(&self, r: &CommandRun) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE command_runs SET state = $1, exit_code = $2, timed_out = $3, output_id = $4, ended_at = $5 \
             WHERE id = $6 AND state = 'running'",
        )
        .bind(r.state.as_str())
        .bind(r.exit_code)
        .bind(i64::from(r.timed_out))
        .bind(r.output_id.map(|o| o.to_string()))
        .bind(r.ended_at)
        .bind(r.id.to_string())
        .execute(self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// A task's runs, oldest first.
    pub async fn list_for_task(&self, task: TaskId) -> Result<Vec<CommandRun>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM command_runs WHERE task_id = $1 ORDER BY started_at, id"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// Marks the runs still running as interrupted (the daemon stopped
    /// while they ran); returns them.
    pub async fn interrupt_all(&self, at: i64) -> Result<Vec<CommandRun>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM command_runs WHERE state = 'running'"
        ))
        .fetch_all(self.pool)
        .await?;
        let mut runs: Vec<CommandRun> = rows.iter().map(from_row).collect::<Result<_>>()?;
        for r in &mut runs {
            r.state = CommandRunState::Interrupted;
            r.ended_at = Some(at);
            self.finish(r).await?;
        }
        Ok(runs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn runs_of_a_task() {
        for store in crate::testing::stores().await {
            let (_, task) = crate::testing::task(&store).await;
            let runs = store.command_runs();
            let run = |name: &str, at| CommandRun {
                id: CommandRunId::new(),
                task_id: task,
                node_id: "run".into(),
                name: name.into(),
                command: "make test".into(),
                state: CommandRunState::Running,
                exit_code: None,
                timed_out: false,
                output_id: None,
                started_at: at,
                ended_at: None,
            };
            let mut tests = run("tests", 10);
            let lint = run("lint", 20);
            runs.create(&tests).await.unwrap();
            runs.create(&lint).await.unwrap();

            tests.state = CommandRunState::Failed;
            tests.exit_code = Some(2);
            tests.ended_at = Some(30);
            assert!(runs.finish(&tests).await.unwrap());
            // Only once: a run that ended stays as it ended.
            let mut again = tests.clone();
            again.state = CommandRunState::Succeeded;
            assert!(!runs.finish(&again).await.unwrap());
            assert_eq!(runs.get(tests.id).await.unwrap().unwrap(), tests);

            let interrupted = runs.interrupt_all(40).await.unwrap();
            assert_eq!(interrupted.len(), 1);
            assert_eq!(interrupted[0].id, lint.id);
            let all = runs.list_for_task(task).await.unwrap();
            assert_eq!(
                all.iter().map(|r| (r.name.as_str(), r.state)).collect::<Vec<_>>(),
                [
                    ("tests", CommandRunState::Failed),
                    ("lint", CommandRunState::Interrupted)
                ]
            );
        }
    }
}
