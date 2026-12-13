use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{
    AgentSession, ModelUsage, ProfileId, ProjectId, SessionExit, SessionId, SessionState, Subrun, SubrunId, TaskId,
    Unsandboxed, UserId, WorktreeId,
};

use crate::{Result, StoreError, insert_numbered, parse_uuid};

pub struct Sessions<'a> {
    pool: &'a AnyPool,
}

macro_rules! session_columns {
    () => {
        "id, project_id, worktree_id, task_id, harness, model, profile_id, harness_session_id, parent_id, relation, \
         title, state, number, terminal, activity, user_id, run_as, permission_mode, quiet_since, resume_at, agent, role, plugin_id, sandboxed, unsandboxed, chat, exit_code, exit_output, usage, usage_base, started_by, created_at, updated_at"
    };
}

fn parse<T: std::str::FromStr<Err = String>>(raw: String) -> Result<T> {
    raw.parse().map_err(StoreError::Corrupt)
}

fn session_from_row(row: &AnyRow) -> Result<AgentSession> {
    Ok(AgentSession {
        id: SessionId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        worktree_id: WorktreeId(parse_uuid(&row.try_get::<String, _>("worktree_id")?)?),
        task_id: row
            .try_get::<Option<String>, _>("task_id")?
            .map(|t| parse_uuid(&t).map(TaskId))
            .transpose()?,
        harness: parse(row.try_get("harness")?)?,
        model: row.try_get("model")?,
        profile_id: row
            .try_get::<Option<String>, _>("profile_id")?
            .map(|p| parse_uuid(&p).map(ProfileId))
            .transpose()?,
        harness_session_id: row.try_get("harness_session_id")?,
        parent_id: row
            .try_get::<Option<String>, _>("parent_id")?
            .map(|p| parse_uuid(&p).map(SessionId))
            .transpose()?,
        user_id: row
            .try_get::<Option<String>, _>("user_id")?
            .map(|u| parse_uuid(&u).map(UserId))
            .transpose()?,
        run_as: row.try_get("run_as")?,
        relation: parse(row.try_get("relation")?)?,
        title: row.try_get("title")?,
        state: parse(row.try_get("state")?)?,
        number: row.try_get("number")?,
        terminal: row.try_get("terminal")?,
        activity: row.try_get("activity")?,
        permission_mode: row.try_get("permission_mode")?,
        quiet_since: row.try_get("quiet_since")?,
        resume_at: row.try_get("resume_at")?,
        agent: row.try_get("agent")?,
        role: row.try_get("role")?,
        plugin_id: row.try_get("plugin_id")?,
        sandboxed: row.try_get::<i64, _>("sandboxed")? != 0,
        chat: row.try_get::<i64, _>("chat")? != 0,
        unsandboxed: row
            .try_get::<Option<String>, _>("unsandboxed")?
            .as_deref()
            .map(|u| Unsandboxed::parse(u).ok_or_else(|| StoreError::Corrupt(format!("unsandboxed {u:?}"))))
            .transpose()?,
        started_by: row.try_get("started_by")?,
        exit: match row.try_get::<Option<i64>, _>("exit_code")? {
            Some(code) => Some(SessionExit {
                code,
                output: row.try_get::<Option<String>, _>("exit_output")?.unwrap_or_default(),
            }),
            None => None,
        },
        spent: {
            let total = |column: &str| -> Result<Option<stithy_core::TokenUsage>> {
                Ok(row
                    .try_get::<Option<String>, _>(column)?
                    .and_then(|u| serde_json::from_str::<Vec<ModelUsage>>(&u).ok())
                    .map(|models| stithy_core::usage::total(&models)))
            };
            let base = total("usage_base")?.unwrap_or_default();
            total("usage")?.map(|u| u.since(&base))
        },
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

impl<'a> Sessions<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Inserts the session, assigning the next per-project `number`. Returns it as stored.
    pub async fn create(&self, s: &AgentSession, hook_token: &str) -> Result<AgentSession> {
        insert_numbered(|| {
            sqlx::query(
                "INSERT INTO agent_sessions (id, project_id, worktree_id, harness, harness_session_id, parent_id, \
                 relation, title, state, number, terminal, activity, hook_token, created_at, updated_at, task_id, \
                 model, profile_id, user_id, run_as, permission_mode, agent, role, plugin_id, chat) VALUES ($1, $2, $3, $4, $5, $6, $7, \
                 $8, $9, (SELECT COALESCE(MAX(number), 0) + 1 FROM agent_sessions WHERE project_id = $2), \
                 $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23, $24) ON CONFLICT (project_id, number) DO NOTHING",
            )
            .bind(s.id.to_string())
            .bind(s.project_id.to_string())
            .bind(s.worktree_id.to_string())
            .bind(s.harness.as_str())
            .bind(s.harness_session_id.clone())
            .bind(s.parent_id.map(|p| p.to_string()))
            .bind(s.relation.as_str())
            .bind(&s.title)
            .bind(s.state.as_str())
            .bind(&s.terminal)
            .bind(s.activity.clone())
            .bind(hook_token)
            .bind(s.created_at)
            .bind(s.updated_at)
            .bind(s.task_id.map(|t| t.to_string()))
            .bind(s.model.clone())
            .bind(s.profile_id.map(|p| p.to_string()))
            .bind(s.user_id.map(|u| u.to_string()))
            .bind(s.run_as.clone())
            .bind(s.permission_mode.clone())
            .bind(s.agent.clone())
            .bind(s.role.clone())
            .bind(s.plugin_id.clone())
            .bind(i64::from(s.chat))
            .execute(self.pool)
        })
        .await?;
        self.get(s.id)
            .await?
            .ok_or_else(|| StoreError::Corrupt("inserted session vanished".into()))
    }

    pub async fn get(&self, id: SessionId) -> Result<Option<AgentSession>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            session_columns!(),
            " FROM agent_sessions WHERE id = $1"
        ))
        .bind(id.to_string())
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(session_from_row).transpose()
    }

    /// Leaves the plugin tools `off` out of the session's (tool names, or plugin ids).
    pub async fn set_tools_off(&self, id: SessionId, off: &[String]) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET tools_off = $1 WHERE id = $2")
            .bind(serde_json::to_string(off).expect("strings serialize"))
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// The plugin tools the session's agent doesn't get.
    pub async fn tools_off(&self, id: SessionId) -> Result<Vec<String>> {
        let row = sqlx::query("SELECT tools_off FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        match row {
            Some(row) => {
                let raw: String = row.try_get("tools_off")?;
                serde_json::from_str(&raw).map_err(|e| crate::StoreError::Corrupt(format!("tools_off: {e}")))
            }
            None => Ok(Vec::new()),
        }
    }

    pub async fn hook_token(&self, id: SessionId) -> Result<Option<String>> {
        let row = sqlx::query("SELECT hook_token FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(row.map(|r| r.try_get("hook_token")).transpose()?)
    }

    pub async fn list_for_project(&self, project: ProjectId) -> Result<Vec<AgentSession>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            session_columns!(),
            " FROM agent_sessions WHERE project_id = $1 ORDER BY number DESC"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(session_from_row).collect()
    }

    pub async fn list_for_task(&self, task: TaskId) -> Result<Vec<AgentSession>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            session_columns!(),
            " FROM agent_sessions WHERE task_id = $1 ORDER BY number DESC"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(session_from_row).collect()
    }

    /// Sessions this one started through Stithy (`relation = spawned`).
    pub async fn spawned_children(&self, parent: SessionId) -> Result<Vec<AgentSession>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            session_columns!(),
            " FROM agent_sessions WHERE parent_id = $1 AND relation = 'spawned' ORDER BY number"
        ))
        .bind(parent.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(session_from_row).collect()
    }

    pub async fn set_last_message(&self, id: SessionId, text: &str) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET last_message = $1 WHERE id = $2")
            .bind(text)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_transcript_path(&self, id: SessionId, path: &str) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET transcript_path = $1 WHERE id = $2")
            .bind(path)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn transcript_path(&self, id: SessionId) -> Result<Option<String>> {
        let row = sqlx::query("SELECT transcript_path FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(match row {
            Some(row) => row.try_get("transcript_path")?,
            None => None,
        })
    }

    pub async fn last_message(&self, id: SessionId) -> Result<Option<String>> {
        let row = sqlx::query("SELECT last_message FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(row
            .map(|r| r.try_get::<Option<String>, _>("last_message"))
            .transpose()?
            .flatten())
    }

    pub async fn find_by_number(&self, project: ProjectId, number: i64) -> Result<Option<AgentSession>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            session_columns!(),
            " FROM agent_sessions WHERE project_id = $1 AND number = $2"
        ))
        .bind(project.to_string())
        .bind(number)
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(session_from_row).transpose()
    }

    /// Sessions not marked as exited, across all projects.
    pub async fn list_running(&self) -> Result<Vec<AgentSession>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            session_columns!(),
            " FROM agent_sessions WHERE state <> 'exited'"
        ))
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(session_from_row).collect()
    }

    /// The sessions that run on a runner (`run_as`), newest first.
    pub async fn list_by_run_as(&self, account: &str) -> Result<Vec<AgentSession>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            session_columns!(),
            " FROM agent_sessions WHERE run_as = $1 ORDER BY created_at DESC LIMIT 500"
        ))
        .bind(account)
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(session_from_row).collect()
    }

    pub async fn update_state(
        &self,
        id: SessionId,
        state: SessionState,
        activity: Option<&str>,
        now: i64,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE agent_sessions SET state = $1, activity = $2, updated_at = $3, quiet_since = NULL, resume_at = NULL WHERE id = $4",
        )
        .bind(state.as_str())
        .bind(activity.map(str::to_owned))
        .bind(now)
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// How the agent ended, or `None` again when it's launched anew.
    pub async fn set_exit(&self, id: SessionId, exit: Option<&SessionExit>) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET exit_code = $1, exit_output = $2 WHERE id = $3")
            .bind(exit.map(|e| e.code))
            .bind(exit.map(|e| e.output.clone()))
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Whether the agent runs sandboxed as last launched, and why not.
    pub async fn set_sandboxed(&self, id: SessionId, unsandboxed: Option<Unsandboxed>) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET sandboxed = $1, unsandboxed = $2 WHERE id = $3")
            .bind(i64::from(unsandboxed.is_none()))
            .bind(unsandboxed.map(|u| u.as_str().to_owned()))
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Notes who started the session when it wasn't a person.
    pub async fn set_started_by(&self, id: SessionId, actor: &str) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET started_by = $1 WHERE id = $2")
            .bind(actor)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Why the agent said its turn failed, or `None` again; true if it changed.
    pub async fn set_failure(&self, id: SessionId, why: Option<&str>) -> Result<bool> {
        let done = sqlx::query("UPDATE agent_sessions SET failure = $1 WHERE id = $2 AND failure IS DISTINCT FROM $1")
            .bind(why.map(str::to_owned))
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Why the agent said its turn failed, if it did.
    pub async fn failure(&self, id: SessionId) -> Result<Option<String>> {
        let row: Option<(Option<String>,)> = sqlx::query_as("SELECT failure FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(row.and_then(|(f,)| f))
    }

    /// The way a deciding agent took and why, or `None` again.
    pub async fn set_choice(&self, id: SessionId, choice: Option<(&str, &str)>) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET choice = $1, choice_reason = $2 WHERE id = $3")
            .bind(choice.map(|c| c.0.to_owned()))
            .bind(choice.map(|c| c.1.to_owned()))
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// The way a deciding agent took in this turn, and why, if it chose.
    pub async fn choice(&self, id: SessionId) -> Result<Option<(String, String)>> {
        let row: Option<(Option<String>, Option<String>)> =
            sqlx::query_as("SELECT choice, choice_reason FROM agent_sessions WHERE id = $1")
                .bind(id.to_string())
                .fetch_optional(self.pool)
                .await?;
        Ok(row.and_then(|(c, r)| Some((c?, r.unwrap_or_default()))))
    }

    /// Notes that the agent finished a turn now.
    pub async fn set_turn_ended(&self, id: SessionId, at: i64) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET turn_ended_at = $1 WHERE id = $2")
            .bind(at)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// When the agent last finished a turn, if it has.
    pub async fn turn_ended(&self, id: SessionId) -> Result<Option<i64>> {
        let row: Option<(Option<i64>,)> = sqlx::query_as("SELECT turn_ended_at FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(row.and_then(|(t,)| t))
    }

    /// When the session continues after a usage limit, or not (`None`);
    /// true if it changed.
    pub async fn set_resume_at(&self, id: SessionId, at: Option<i64>) -> Result<bool> {
        let done =
            sqlx::query("UPDATE agent_sessions SET resume_at = $1 WHERE id = $2 AND resume_at IS DISTINCT FROM $1")
                .bind(at)
                .bind(id.to_string())
                .execute(self.pool)
                .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Marks the session as quiet since `since`, or clears that; true if it changed.
    pub async fn set_quiet_since(&self, id: SessionId, since: Option<i64>) -> Result<bool> {
        let query = match since {
            Some(_) => "UPDATE agent_sessions SET quiet_since = $1 WHERE id = $2 AND quiet_since IS NULL",
            None => "UPDATE agent_sessions SET quiet_since = $1 WHERE id = $2 AND quiet_since IS NOT NULL",
        };
        let done = sqlx::query(query)
            .bind(since)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Records the session's permission mode; true if it changed.
    pub async fn set_permission_mode(&self, id: SessionId, mode: &str) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE agent_sessions SET permission_mode = $1 WHERE id = $2 \
             AND (permission_mode IS NULL OR permission_mode <> $1)",
        )
        .bind(mode)
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The tokens its transcript recorded when last read, per model.
    pub async fn usage(&self, id: SessionId) -> Result<Vec<ModelUsage>> {
        let raw: Option<Option<String>> = sqlx::query_scalar("SELECT usage FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(raw
            .flatten()
            .and_then(|u| serde_json::from_str(&u).ok())
            .unwrap_or_default())
    }

    /// A fork's start: the parent's usage, which its transcript copies.
    pub async fn set_usage_base(&self, id: SessionId, usage: &[ModelUsage]) -> Result<()> {
        let json = serde_json::to_string(usage).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        sqlx::query("UPDATE agent_sessions SET usage = $1, usage_base = $1 WHERE id = $2")
            .bind(json)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_usage(&self, id: SessionId, usage: &[ModelUsage]) -> Result<()> {
        let json = serde_json::to_string(usage).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        sqlx::query("UPDATE agent_sessions SET usage = $1 WHERE id = $2")
            .bind(json)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Records the model the session runs; true if it changed.
    pub async fn set_model(&self, id: SessionId, model: &str) -> Result<bool> {
        let done = sqlx::query("UPDATE agent_sessions SET model = $1 WHERE id = $2 AND (model IS NULL OR model <> $1)")
            .bind(model)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn set_harness_session_id(&self, id: SessionId, harness_session_id: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET harness_session_id = $1, updated_at = $2 WHERE id = $3")
            .bind(harness_session_id)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Re-arms an exited session for resuming in a fresh terminal.
    pub async fn restart(&self, id: SessionId, terminal: &str, hook_token: &str, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE agent_sessions SET state = 'starting', activity = NULL, terminal = $1, hook_token = $2, \
             updated_at = $3 WHERE id = $4",
        )
        .bind(terminal)
        .bind(hook_token)
        .bind(now)
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn rename(&self, id: SessionId, title: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE agent_sessions SET title = $1, updated_at = $2 WHERE id = $3")
            .bind(title)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: SessionId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM agent_sessions WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    // --- the conversation of a session without a terminal ---

    /// Writes one chat item (JSON) of a conversation, replacing the one at `seq`.
    pub async fn put_item(&self, id: SessionId, seq: i64, item: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO session_items (session_id, seq, item) VALUES ($1, $2, $3) \
             ON CONFLICT (session_id, seq) DO UPDATE SET item = excluded.item",
        )
        .bind(id.to_string())
        .bind(seq)
        .bind(item)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// A conversation's chat items (JSON), in order.
    pub async fn items(&self, id: SessionId) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as("SELECT item FROM session_items WHERE session_id = $1 ORDER BY seq")
            .bind(id.to_string())
            .fetch_all(self.pool)
            .await?;
        Ok(rows.into_iter().map(|(item,)| item).collect())
    }

    // --- sub-agent runs ---

    /// Records a sub-agent start; a repeated start for the same agent is ignored.
    pub async fn subrun_started(&self, run: &Subrun) -> Result<Option<Subrun>> {
        let done = sqlx::query(
            "INSERT INTO agent_subruns (id, session_id, agent_id, agent_type, description, state, started_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (session_id, agent_id) DO NOTHING",
        )
        .bind(run.id.to_string())
        .bind(run.session_id.to_string())
        .bind(&run.agent_id)
        .bind(run.agent_type.clone())
        .bind(run.description.clone())
        .bind(run.state.as_str())
        .bind(run.started_at)
        .execute(self.pool)
        .await?;
        Ok((done.rows_affected() > 0).then(|| run.clone()))
    }

    /// Marks a sub-agent finished; returns the updated run if it was known.
    pub async fn subrun_ended(&self, session: SessionId, agent_id: &str, now: i64) -> Result<Option<Subrun>> {
        sqlx::query(
            "UPDATE agent_subruns SET state = 'exited', ended_at = $1 \
             WHERE session_id = $2 AND agent_id = $3 AND ended_at IS NULL",
        )
        .bind(now)
        .bind(session.to_string())
        .bind(agent_id)
        .execute(self.pool)
        .await?;
        let row = sqlx::query(concat!(
            "SELECT ",
            subrun_columns!(),
            " FROM agent_subruns WHERE session_id = $1 AND agent_id = $2"
        ))
        .bind(session.to_string())
        .bind(agent_id)
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(subrun_from_row).transpose()
    }

    /// Ends all open sub-agents of a session (when the session itself stops).
    pub async fn end_open_subruns(&self, session: SessionId, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE agent_subruns SET state = 'exited', ended_at = $1 WHERE session_id = $2 AND ended_at IS NULL",
        )
        .bind(now)
        .bind(session.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Sub-agents that haven't ended, across all sessions.
    pub async fn open_subruns(&self) -> Result<Vec<Subrun>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            subrun_columns!(),
            " FROM agent_subruns WHERE ended_at IS NULL ORDER BY started_at"
        ))
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(subrun_from_row).collect()
    }

    pub async fn subruns_for_project(&self, project: ProjectId) -> Result<Vec<Subrun>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            subrun_columns!(r),
            " FROM agent_subruns r JOIN agent_sessions s ON s.id = r.session_id \
             WHERE s.project_id = $1 ORDER BY r.started_at"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(subrun_from_row).collect()
    }
}

macro_rules! subrun_columns {
    () => {
        "id, session_id, agent_id, agent_type, description, state, started_at, ended_at"
    };
    (r) => {
        "r.id, r.session_id, r.agent_id, r.agent_type, r.description, r.state, r.started_at, r.ended_at"
    };
}
use subrun_columns;

fn subrun_from_row(row: &AnyRow) -> Result<Subrun> {
    Ok(Subrun {
        id: SubrunId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        session_id: SessionId(parse_uuid(&row.try_get::<String, _>("session_id")?)?),
        agent_id: row.try_get("agent_id")?,
        agent_type: row.try_get("agent_type")?,
        description: row.try_get("description")?,
        state: parse(row.try_get("state")?)?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use stithy_core::{HarnessId, Project, Relation, Username, Worktree, now_unix};

    use super::*;
    use crate::testing::stores;

    #[tokio::test]
    async fn projects_worktrees_sessions_subruns() {
        for store in stores().await {
            let user = store
                .users()
                .create(&Username::parse("u").unwrap(), "h", true)
                .await
                .unwrap();
            let now = now_unix();
            let project = Project {
                id: ProjectId::new(),
                owner_id: user.id,
                name: "api".into(),
                path: PathBuf::from("/src/api"),
                git_dir: PathBuf::from("/src/api/.git"),
                bare: false,
                default_branch: "main".into(),
                created_at: now,
            };
            store.projects().create(&project).await.unwrap();
            assert!(matches!(
                store
                    .projects()
                    .create(&Project {
                        id: ProjectId::new(),
                        ..project.clone()
                    })
                    .await,
                Err(StoreError::Conflict)
            ));
            let wt = Worktree {
                id: WorktreeId::new(),
                project_id: project.id,
                name: "main".into(),
                path: project.path.clone(),
                branch: Some("main".into()),
                base_ref: None,
                is_main: true,
                created_at: now,
            };
            store.worktrees().create(&wt).await.unwrap();
            assert_eq!(store.worktrees().list_for_project(project.id).await.unwrap().len(), 1);

            let mk = |parent: Option<SessionId>| AgentSession {
                chat: false,
                id: SessionId::new(),
                project_id: project.id,
                worktree_id: wt.id,
                task_id: None,
                harness: HarnessId::CLAUDE,
                model: None,
                profile_id: None,
                user_id: None,
                run_as: Some("alice".into()),
                harness_session_id: None,
                parent_id: parent,
                relation: if parent.is_some() {
                    Relation::Fork
                } else {
                    Relation::Root
                },
                title: "t".into(),
                state: SessionState::Starting,
                number: 0,
                terminal: "stithy-x".into(),
                activity: None,
                permission_mode: None,
                quiet_since: None,
                resume_at: None,
                agent: None,
                role: None,
                plugin_id: None,
                sandboxed: false,
                unsandboxed: None,
                started_by: None,
                exit: None,
                spent: None,
                created_at: now,
                updated_at: now,
            };
            let s1 = store.sessions().create(&mk(None), "tok1").await.unwrap();
            let s2 = store.sessions().create(&mk(Some(s1.id)), "tok2").await.unwrap();
            assert_eq!((s1.number, s2.number), (1, 2));
            assert_eq!(s2.parent_id, Some(s1.id));
            assert_eq!(s2.run_as.as_deref(), Some("alice"));
            assert_eq!(
                store.sessions().hook_token(s2.id).await.unwrap().as_deref(),
                Some("tok2")
            );

            store
                .sessions()
                .update_state(s1.id, SessionState::Working, Some("Bash: ls"), now)
                .await
                .unwrap();
            store.sessions().set_harness_session_id(s1.id, "h1", now).await.unwrap();
            let got = store.sessions().get(s1.id).await.unwrap().unwrap();
            assert_eq!(
                (got.state, got.activity.as_deref(), got.harness_session_id.as_deref()),
                (SessionState::Working, Some("Bash: ls"), Some("h1"))
            );
            assert_eq!(store.sessions().list_running().await.unwrap().len(), 2);

            // The time an agent continues after a usage limit; any new state clears it.
            assert!(store.sessions().set_resume_at(s1.id, Some(now + 60)).await.unwrap());
            assert!(!store.sessions().set_resume_at(s1.id, Some(now + 60)).await.unwrap());
            let got = store.sessions().get(s1.id).await.unwrap().unwrap();
            assert_eq!(got.resume_at, Some(now + 60));
            assert!(store.sessions().set_resume_at(s1.id, None).await.unwrap());
            assert!(!store.sessions().set_resume_at(s1.id, None).await.unwrap());
            store.sessions().set_resume_at(s1.id, Some(now + 60)).await.unwrap();
            store
                .sessions()
                .update_state(s1.id, SessionState::Working, Some("Bash: ls"), now)
                .await
                .unwrap();
            assert_eq!(store.sessions().get(s1.id).await.unwrap().unwrap().resume_at, None);

            store
                .sessions()
                .set_sandboxed(s1.id, Some(Unsandboxed::Project))
                .await
                .unwrap();
            let got = store.sessions().get(s1.id).await.unwrap().unwrap();
            assert_eq!((got.sandboxed, got.unsandboxed), (false, Some(Unsandboxed::Project)));
            store.sessions().set_sandboxed(s1.id, None).await.unwrap();
            assert_eq!(got.started_by, None);
            store
                .sessions()
                .set_started_by(s1.id, "automation:Nightly")
                .await
                .unwrap();
            let got = store.sessions().get(s1.id).await.unwrap().unwrap();
            assert_eq!(got.started_by.as_deref(), Some("automation:Nightly"));
            let got = store.sessions().get(s1.id).await.unwrap().unwrap();
            assert_eq!((got.sandboxed, got.unsandboxed), (true, None));

            let exit = SessionExit {
                code: 1,
                output: "Error: no API key".into(),
            };
            store.sessions().set_exit(s1.id, Some(&exit)).await.unwrap();
            assert_eq!(store.sessions().get(s1.id).await.unwrap().unwrap().exit, Some(exit));
            store.sessions().set_exit(s1.id, None).await.unwrap();
            assert_eq!(store.sessions().get(s1.id).await.unwrap().unwrap().exit, None);

            let run = Subrun {
                id: SubrunId::new(),
                session_id: s1.id,
                agent_id: "a1".into(),
                agent_type: Some("Explore".into()),
                description: None,
                state: SessionState::Working,
                started_at: now,
                ended_at: None,
            };
            assert!(store.sessions().subrun_started(&run).await.unwrap().is_some());
            assert!(
                store
                    .sessions()
                    .subrun_started(&Subrun {
                        id: SubrunId::new(),
                        ..run.clone()
                    })
                    .await
                    .unwrap()
                    .is_none()
            );
            let ended = store
                .sessions()
                .subrun_ended(s1.id, "a1", now + 5)
                .await
                .unwrap()
                .unwrap();
            assert_eq!((ended.state, ended.ended_at), (SessionState::Exited, Some(now + 5)));
            assert_eq!(store.sessions().subruns_for_project(project.id).await.unwrap().len(), 1);

            let sessions = store.sessions();
            assert!(sessions.set_model(s1.id, "haiku").await.unwrap());
            assert!(!sessions.set_model(s1.id, "haiku").await.unwrap());
            sessions.put_item(s1.id, 0, "{\"a\":1}").await.unwrap();
            sessions.put_item(s1.id, 1, "{\"b\":1}").await.unwrap();
            sessions.put_item(s1.id, 0, "{\"a\":2}").await.unwrap();
            assert_eq!(sessions.items(s1.id).await.unwrap(), ["{\"a\":2}", "{\"b\":1}"]);
            assert!(sessions.items(s2.id).await.unwrap().is_empty());
            sessions.set_last_message(s1.id, "done").await.unwrap();
            sessions.set_transcript_path(s1.id, "/t.jsonl").await.unwrap();
            assert_eq!(sessions.last_message(s1.id).await.unwrap().as_deref(), Some("done"));
            assert_eq!(
                sessions.transcript_path(s1.id).await.unwrap().as_deref(),
                Some("/t.jsonl")
            );
            assert_eq!(sessions.transcript_path(s2.id).await.unwrap(), None);
            sessions.rename(s1.id, "renamed", now).await.unwrap();
            sessions.restart(s1.id, "stithy-y", "tok3", now).await.unwrap();
            let got = sessions.find_by_number(project.id, 1).await.unwrap().unwrap();
            assert_eq!(
                (got.title.as_str(), got.model.as_deref(), got.state, got.activity),
                ("renamed", Some("haiku"), SessionState::Starting, None)
            );
            assert_eq!(sessions.list_for_project(project.id).await.unwrap()[0].id, s2.id);
            assert!(sessions.spawned_children(s1.id).await.unwrap().is_empty());
            assert!(sessions.list_for_task(TaskId::new()).await.unwrap().is_empty());
            sessions
                .subrun_started(&Subrun {
                    id: SubrunId::new(),
                    agent_id: "a2".into(),
                    ..run.clone()
                })
                .await
                .unwrap();
            assert_eq!(sessions.open_subruns().await.unwrap().len(), 1);
            sessions.end_open_subruns(s1.id, now).await.unwrap();
            assert!(sessions.open_subruns().await.unwrap().is_empty());
            store.worktrees().update_branch(wt.id, None).await.unwrap();
            assert_eq!(store.worktrees().get(wt.id).await.unwrap().unwrap().branch, None);
            assert_eq!(store.projects().list_for_member(user.id).await.unwrap().len(), 1);
            assert_eq!(store.projects().list_all().await.unwrap()[0].id, project.id);

            // Deleting the project cascades to everything.
            assert!(store.projects().delete(project.id).await.unwrap());
            assert!(store.sessions().get(s1.id).await.unwrap().is_none());
        }
    }
}
