//! A workflow's runs on a task: each chain that started, the steps it ran,
//! and the steps that wait (for an agent's turn, a command).

use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{FlowRunId, FlowStepId, SessionId, TaskId};

use crate::{Result, parse_uuid};

/// A step of a run: one node of its flow, run once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredStep {
    pub id: FlowStepId,
    pub run_id: FlowRunId,
    pub node_id: String,
    /// `running`, `succeeded` or `failed`.
    pub state: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub task_id: Option<TaskId>,
    pub session_id: Option<SessionId>,
    /// What it passed on (`{{output}}`).
    pub output: Option<String>,
    pub log: Option<String>,
    pub error: Option<String>,
    pub cost_nanos: Option<i64>,
}

/// How many runs are kept per task.
pub const RUNS_KEPT: i64 = 100;

fn step_from_row(row: &AnyRow) -> Result<StoredStep> {
    let id = |name: &str| -> Result<Option<uuid::Uuid>> {
        row.try_get::<Option<String>, _>(name)?
            .map(|s| parse_uuid(&s))
            .transpose()
    };
    Ok(StoredStep {
        id: FlowStepId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        run_id: FlowRunId(parse_uuid(&row.try_get::<String, _>("run_id")?)?),
        node_id: row.try_get("node_id")?,
        state: row.try_get("state")?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
        task_id: id("task_id")?.map(TaskId),
        session_id: id("session_id")?.map(SessionId),
        output: row.try_get("output")?,
        log: row.try_get("log")?,
        error: row.try_get("error")?,
        cost_nanos: row.try_get("cost_nanos")?,
    })
}

/// A run of a task's workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRun {
    pub id: FlowRunId,
    pub task_id: TaskId,
    /// What started it, as the activity names it ("Approve plan").
    pub cause: String,
    /// `running`, `succeeded` or `failed`.
    pub state: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub error: Option<String>,
    /// The chain's input (a button's text, what a trigger brought).
    pub input: Option<String>,
    pub trigger_node: String,
}

macro_rules! run_cols {
    () => {
        "id, flow_task_id, cause, state, started_at, ended_at, error, input, trigger_node"
    };
}

macro_rules! step_cols {
    () => {
        "id, run_id, node_id, state, started_at, ended_at, task_id, session_id, output, log, error, cost_nanos"
    };
}

fn run_from_row(row: &AnyRow) -> Result<TaskRun> {
    Ok(TaskRun {
        id: FlowRunId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("flow_task_id")?)?),
        cause: row.try_get("cause")?,
        state: row.try_get("state")?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
        error: row.try_get("error")?,
        input: row.try_get("input")?,
        trigger_node: row.try_get::<Option<String>, _>("trigger_node")?.unwrap_or_default(),
    })
}

/// A task's workflow runs.
pub struct FlowRuns<'a> {
    pool: &'a AnyPool,
}

impl<'a> FlowRuns<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Starts a run, and forgets the task's oldest beyond [`RUNS_KEPT`].
    pub async fn start(&self, run: &TaskRun) -> Result<()> {
        sqlx::query(
            "INSERT INTO flow_runs (id, flow_task_id, cause, state, started_at, ended_at, error, input, trigger_node) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(run.id.to_string())
        .bind(run.task_id.to_string())
        .bind(&run.cause)
        .bind(&run.state)
        .bind(run.started_at)
        .bind(run.ended_at)
        .bind(&run.error)
        .bind(&run.input)
        .bind(&run.trigger_node)
        .execute(self.pool)
        .await?;
        sqlx::query(
            "DELETE FROM flow_runs WHERE flow_task_id = $1 AND state <> 'running' AND id NOT IN \
             (SELECT id FROM flow_runs WHERE flow_task_id = $1 ORDER BY started_at DESC, id DESC LIMIT $2)",
        )
        .bind(run.task_id.to_string())
        .bind(RUNS_KEPT)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: FlowRunId) -> Result<Option<TaskRun>> {
        sqlx::query(concat!(
            "SELECT ",
            run_cols!(),
            " FROM flow_runs WHERE id = $1 AND flow_task_id IS NOT NULL"
        ))
        .bind(id.to_string())
        .fetch_optional(self.pool)
        .await?
        .as_ref()
        .map(run_from_row)
        .transpose()
    }

    /// Ends a run.
    pub async fn end(&self, id: FlowRunId, state: &str, error: Option<&str>, at: i64) -> Result<()> {
        sqlx::query("UPDATE flow_runs SET state = $1, error = $2, ended_at = $3 WHERE id = $4")
            .bind(state)
            .bind(error)
            .bind(at)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// The task's runs, newest first.
    pub async fn for_task(&self, task: TaskId, limit: i64) -> Result<Vec<TaskRun>> {
        sqlx::query(concat!(
            "SELECT ",
            run_cols!(),
            " FROM flow_runs WHERE flow_task_id = $1 ORDER BY started_at DESC, id DESC LIMIT $2"
        ))
        .bind(task.to_string())
        .bind(limit)
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(run_from_row)
        .collect()
    }

    /// Notes a step: ended (`state` is its outcome) or still `running`.
    pub async fn add_step(&self, s: &StoredStep) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO flow_run_steps (",
            step_cols!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)"
        ))
        .bind(s.id.to_string())
        .bind(s.run_id.to_string())
        .bind(&s.node_id)
        .bind(&s.state)
        .bind(s.started_at)
        .bind(s.ended_at)
        .bind(s.task_id.map(|t| t.to_string()))
        .bind(s.session_id.map(|t| t.to_string()))
        .bind(&s.output)
        .bind(&s.log)
        .bind(&s.error)
        .bind(s.cost_nanos)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Ends a running step by how it went; false when it had ended already.
    pub async fn end_step(
        &self,
        id: FlowStepId,
        state: &str,
        output: Option<&str>,
        error: Option<&str>,
        at: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE flow_run_steps SET state = $1, output = $2, error = $3, ended_at = $4 \
             WHERE id = $5 AND state IN ('running', 'claimed')",
        )
        .bind(state)
        .bind(output)
        .bind(error)
        .bind(at)
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Takes a running step to end it: of two callers (a turn's end, the
    /// agent's exit) one gets it. False when it isn't running.
    pub async fn claim_step(&self, id: FlowStepId) -> Result<bool> {
        let done = sqlx::query("UPDATE flow_run_steps SET state = 'claimed' WHERE id = $1 AND state = 'running'")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// A claimed step waits again (the agent was asked once more).
    pub async fn unclaim_step(&self, id: FlowStepId) -> Result<()> {
        sqlx::query("UPDATE flow_run_steps SET state = 'running' WHERE id = $1 AND state = 'claimed'")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Steps claimed when Stithy stopped wait again.
    pub async fn unclaim_all(&self) -> Result<()> {
        sqlx::query("UPDATE flow_run_steps SET state = 'running' WHERE state = 'claimed'")
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// The step waits for this agent's turn.
    pub async fn set_step_session(&self, id: FlowStepId, session: SessionId) -> Result<()> {
        sqlx::query("UPDATE flow_run_steps SET session_id = $1 WHERE id = $2")
            .bind(session.to_string())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn steps(&self, run: FlowRunId) -> Result<Vec<StoredStep>> {
        sqlx::query(concat!(
            "SELECT ",
            step_cols!(),
            " FROM flow_run_steps WHERE run_id = $1 ORDER BY started_at, id"
        ))
        .bind(run.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(step_from_row)
        .collect()
    }

    /// How many of the run's steps still run.
    pub async fn running_steps(&self, run: FlowRunId) -> Result<i64> {
        Ok(sqlx::query(
            "SELECT COUNT(*) AS n FROM flow_run_steps WHERE run_id = $1 AND state IN ('running', 'claimed')",
        )
        .bind(run.to_string())
        .fetch_one(self.pool)
        .await?
        .try_get("n")?)
    }

    /// The workflow step that waits for this agent's turn, with its run.
    pub async fn waiting_for(&self, session: SessionId) -> Result<Option<(TaskRun, StoredStep)>> {
        let step = sqlx::query(concat!(
            "SELECT ",
            step_cols!(),
            " FROM flow_run_steps WHERE session_id = $1 AND state = 'running' \
             AND run_id IN (SELECT id FROM flow_runs WHERE flow_task_id IS NOT NULL) \
             ORDER BY started_at DESC LIMIT 1"
        ))
        .bind(session.to_string())
        .fetch_optional(self.pool)
        .await?
        .as_ref()
        .map(step_from_row)
        .transpose()?;
        let Some(step) = step else { return Ok(None) };
        Ok(self.get(step.run_id).await?.map(|run| (run, step)))
    }

    /// The workflow steps that ran without an agent (commands) when Stithy
    /// stopped: nothing will end them now.
    pub async fn running_without_agent(&self) -> Result<Vec<StoredStep>> {
        sqlx::query(concat!(
            "SELECT ",
            step_cols!(),
            " FROM flow_run_steps WHERE state = 'running' AND session_id IS NULL \
             AND run_id IN (SELECT id FROM flow_runs WHERE flow_task_id IS NOT NULL) ORDER BY started_at"
        ))
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(step_from_row)
        .collect()
    }
}
