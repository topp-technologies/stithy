//! Steps of the catalog run for plugins (`steps.start`): the
//! kernel's kinds (create a task, start an agent, ask the board assistant,
//! review a workflow, run a command, check a text) and plugins' kinds, for a
//! project as a person, the way a workflow runs them on the board. A step
//! that waits for an agent ends when its turn did; its end goes to the
//! plugin that started it (op `step-ended`), like an event.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};
use stithy_core::schedule::time_zone;
use stithy_core::workflow::{Node, Step, render_template};
use stithy_core::{AgentSession, Outcome, Project, ProjectId, SessionId, SessionState, Task, TaskId, User, now_unix};
use tokio::sync::broadcast;

use super::flows::{self, FlowVars, agent::TurnEnd};
use super::{NewSession, ServiceError, SessionTransition, board_worktree};
use crate::http::AppState;

/// What a step passes on is kept to its last this many bytes.
const MAX_OUTPUT: usize = 64 * 1024;
/// A command's log is kept to its last this many bytes.
const MAX_LOG: usize = 256 * 1024;

/// What a step works with, as a plugin gives it.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub input: String,
    pub output: Option<String>,
    pub task: Option<Task>,
    /// More placeholders (`{{automation.name}}`).
    pub values: HashMap<String, String>,
    /// More environment for a command.
    pub env: Vec<(String, String)>,
    /// The title of an agent it starts.
    pub title: Option<String>,
    /// Who did it, as the board says (`<plugin>:<label>`).
    pub actor: String,
}

impl Context {
    pub async fn of(state: &AppState, plugin: &str, project: ProjectId, ctx: &Value) -> Result<Self, ServiceError> {
        let text = |k: &str| ctx.get(k).and_then(Value::as_str).map(str::to_owned);
        let task = match text("task").and_then(|t| t.parse().ok()).map(TaskId) {
            Some(id) => state.tasks().get(id).await.ok().filter(|t| t.project_id == project),
            None => None,
        };
        let map = |k: &str| -> Vec<(String, String)> {
            ctx.get(k)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        };
        // Who did it: the plugin, and which of its parts (`automations:Nightly`).
        let actor = match text("actor") {
            Some(label) => format!("{plugin}:{}", label.trim()),
            None => plugin.to_owned(),
        };
        Ok(Self {
            input: text("input").unwrap_or_default(),
            output: text("output"),
            task,
            values: map("values").into_iter().collect(),
            env: map("env")
                .into_iter()
                .filter(|(k, _)| k.starts_with("STITHY_") && k.len() < 64)
                .collect(),
            title: text("title"),
            actor,
        })
    }

    fn vars<'a>(&'a self, project: &'a Project, zone: &'a jiff::tz::TimeZone) -> FlowVars<'a> {
        FlowVars {
            input: &self.input,
            output: self.output.as_deref(),
            project,
            task: self.task.as_ref(),
            zone,
        }
    }

    /// A text filled as the step fills it.
    pub fn fill(&self, text: &str, project: &Project, zone: &jiff::tz::TimeZone) -> String {
        let mut values = self.vars(project, zone).values();
        values.extend(self.values.clone());
        render_template(text, |key| values.get(key).cloned())
    }

    /// The same, its input and output with their lines kept for Markdown.
    fn lines_kept(&self) -> Self {
        Self {
            input: keep_lines(&self.input),
            output: self.output.as_deref().map(keep_lines),
            ..self.clone()
        }
    }
}

/// A text's single line breaks as Markdown's hard breaks: a command's output
/// or a webhook's body in a task's description keeps its lines.
fn keep_lines(text: &str) -> String {
    text.split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("  \n")
        .replace("  \n  \n", "\n\n")
}

/// The end of `text`, at most `max` bytes.
fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut from = text.len() - max;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    format!("…\n{}", &text[from..])
}

/// How a step ended, as the plugin hears it.
#[derive(Debug, Clone, Default)]
pub struct End {
    pub outcome: Outcome,
    pub output: Option<String>,
    pub error: Option<String>,
    pub task: Option<TaskId>,
    pub session: Option<SessionId>,
    pub log: Option<String>,
    pub cost_usd: Option<f64>,
}

impl End {
    fn failed(error: String) -> Self {
        Self {
            outcome: Outcome::Failed,
            error: Some(error),
            ..Self::default()
        }
    }

    fn json(&self, handle: &str) -> Value {
        json!({
            "handle": handle, "outcome": self.outcome, "output": self.output, "error": self.error,
            "task": self.task, "session": self.session, "log": self.log, "cost_usd": self.cost_usd,
        })
    }
}

/// Checks a flow's steps for a project (their kinds, what each needs) and
/// seals the secrets in their settings: the nodes to keep. Triggers are the
/// plugin's to check.
pub fn prepare(state: &AppState, project: ProjectId, mut nodes: Vec<Node>) -> Result<Vec<Node>, ServiceError> {
    let kinds = state.plugins().catalog().kinds();
    let steps: Vec<&Node> = nodes.iter().filter(|n| n.step.trigger().is_none()).collect();
    stithy_core::flow::check_kinds(steps.iter().copied(), stithy_core::flow::FlowContext::Project, &kinds)
        .map_err(ServiceError::Invalid)?;
    let several = steps.len() > 1;
    for node in &steps {
        check_step(&node.step).map_err(|why| {
            ServiceError::Invalid(if several {
                format!("“{}”: {why}", stithy_core::flow::name(node))
            } else {
                why
            })
        })?;
    }
    state
        .plugins()
        .seal_nodes(project, &mut nodes)
        .map_err(ServiceError::Internal)?;
    Ok(nodes)
}

fn check_step(step: &Step) -> Result<(), String> {
    use stithy_core::workflow::MAX_COMMAND_MINUTES;
    match step {
        Step::CreateTask { title, .. } if title.trim().is_empty() => Err("the task needs a title".into()),
        Step::StartSession { prompt, .. } | Step::AskAssistant { prompt } if prompt.trim().is_empty() => {
            Err("the prompt is empty".into())
        }
        Step::RunCommand { command, .. } if command.trim().is_empty() => Err("the command is empty".into()),
        Step::RunCommand {
            timeout_minutes: Some(m),
            ..
        } if *m == 0 || *m > MAX_COMMAND_MINUTES => {
            Err(format!("a command may run 1 to {MAX_COMMAND_MINUTES} minutes"))
        }
        Step::If { test, pattern, .. } => stithy_core::condition::check_test(*test, pattern),
        _ => Ok(()),
    }
}

/// What a person needs to have let a plugin do to run `step` as them.
pub fn scope_of(step: &Step) -> Result<stithy_core::plugin::ApiScope, String> {
    use stithy_core::plugin::ApiScope;
    match step {
        Step::CreateTask { .. } => Ok(ApiScope::TasksWrite),
        Step::StartSession { .. } | Step::AskAssistant { .. } => Ok(ApiScope::AgentsStart),
        Step::RunCommand { .. } => Ok(ApiScope::CodeWrite),
        Step::If { .. } | Step::Plugin(_) => Ok(ApiScope::TasksRead),
        other => Err(format!("“{}” isn't a step a plugin runs", other.describe())),
    }
}

/// A text filled as a step would fill it now (`example`: what only a run
/// knows in ‹angle quotes›).
pub async fn fill(
    state: &AppState,
    plugin: &str,
    project: ProjectId,
    text: &str,
    ctx: &Value,
) -> Result<String, ServiceError> {
    let p = state.projects().project(project).await?;
    let zone = zone(state);
    let mut context = Context::of(state, plugin, project, ctx).await?;
    if ctx.get("example").and_then(Value::as_bool).unwrap_or(false) {
        if context.input.is_empty() {
            context.input = "‹input›".into();
        }
        if context.output.is_none() {
            context.output = Some("‹output›".into());
        }
    }
    Ok(context.fill(text, &p, &zone))
}

fn zone(state: &AppState) -> jiff::tz::TimeZone {
    time_zone(state.config().time_zone.as_deref()).unwrap_or_else(|_| jiff::tz::TimeZone::system())
}

/// Starts a step for a plugin: its handle. The kind's grant is checked by the caller.
pub async fn start(
    state: &AppState,
    plugin: &str,
    project: ProjectId,
    person: &User,
    node: Node,
    ctx: Context,
) -> Result<String, ServiceError> {
    let handle = uuid::Uuid::now_v7().to_string();
    state
        .store()
        .plugin_steps()
        .add(&handle, plugin, project, person.id, now_unix())
        .await?;
    let (state, plugin, person) = (state.clone(), plugin.to_owned(), person.clone());
    let h = handle.clone();
    tokio::spawn(async move {
        let end = match act(&state, project, &person, &node, &ctx, &h).await {
            Ok(Some(end)) => end,
            // Its agent goes on; the step ends when it finished its turn.
            Ok(None) => return,
            Err(e) => End::failed(error_text(&e)),
        };
        finish(&state, &plugin, &h, end).await;
    });
    Ok(handle)
}

fn error_text(e: &ServiceError) -> String {
    match e {
        ServiceError::Internal(e) => format!("{e:#}"),
        other => other.to_string(),
    }
}

/// Tells the plugin how its step ended, and forgets the step.
async fn finish(state: &AppState, plugin: &str, handle: &str, end: End) {
    let store = state.store().plugin_steps();
    match store.take(handle).await {
        Ok(Some(_)) => {}
        // Stopped meanwhile, or told already.
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(plugin, error = %e, "ending a plugin's step failed");
            return;
        }
    }
    state.plugins().tell_step(plugin, handle, end.json(handle)).await;
}

/// Stops a step that still runs: its agent stops, the plugin isn't told.
pub async fn stop(state: &AppState, plugin: &str, handle: &str) {
    let Ok(Some(step)) = state.store().plugin_steps().take(handle).await else {
        return;
    };
    if step.plugin != plugin {
        return;
    }
    if let Some(session) = step.session_id
        && let Ok(s) = state.sessions().get(session).await
        && s.state != SessionState::Exited
        && let Err(e) = state.sessions().stop(&s).await
    {
        tracing::warn!(plugin, error = %e, "stopping a plugin step's agent failed");
    }
}

/// How a running step goes: `{session, cost_usd}`, its agent and what that
/// spent since the step started, in US dollars.
pub async fn progress(state: &AppState, plugin: &str, handle: &str) -> Option<serde_json::Value> {
    let step = state
        .store()
        .plugin_steps()
        .get(handle)
        .await
        .ok()
        .flatten()
        .filter(|s| s.plugin == plugin)?;
    let cost = match step.session_id {
        Some(session) => spent(state, session, step.started_at, now_unix()).await.unwrap_or(0.0),
        None => 0.0,
    };
    Some(serde_json::json!({"session": step.session_id, "cost_usd": cost}))
}

/// What it costs: what the agent spent between two times, in US dollars.
async fn spent(state: &AppState, session: SessionId, from: i64, to: i64) -> Result<f64, ServiceError> {
    Ok(state.store().usage().session_between(session, from, to).await?.cost_usd)
}

/// Does what a step does. `Some(end)` when it's done, `None` when its agent
/// goes on.
async fn act(
    state: &AppState,
    project_id: ProjectId,
    person: &User,
    node: &Node,
    ctx: &Context,
    handle: &str,
) -> Result<Option<End>, ServiceError> {
    let project = state.projects().project(project_id).await?;
    let zone = zone(state);
    let name = stithy_core::flow::name(node);
    let started = |session: AgentSession| async move {
        state.store().sessions().set_started_by(session.id, &ctx.actor).await?;
        if let Some(session) = state.store().sessions().get(session.id).await? {
            state.bus().publish(stithy_core::Event::Session { session });
        }
        state.store().plugin_steps().set_session(handle, session.id).await?;
        Ok::<_, ServiceError>(None)
    };
    match &node.step {
        Step::CreateTask {
            title,
            description,
            labels,
            workflow,
            state: place,
        } => {
            let title = ctx.fill(title, &project, &zone);
            let description = ctx.lines_kept().fill(description, &project, &zone);
            let mut task = state
                .tasks()
                .create(&project, &title, &description, labels, *workflow, &ctx.actor)
                .await?;
            if let Some(place) = place.as_deref().filter(|p| *p != task.state) {
                task = state.engine().move_task(task.id, place, None, &ctx.actor).await?;
            }
            Ok(Some(End {
                outcome: Outcome::Done,
                output: Some(task.title.clone()),
                task: Some(task.id),
                ..End::default()
            }))
        }
        Step::StartSession {
            harness,
            prompt,
            model,
            profile,
            mode,
            agent,
            ..
        } => {
            let worktree = board_worktree(state.projects(), &project).await?;
            let session = state
                .sessions()
                .start(NewSession {
                    terminal: None,
                    project: &project,
                    worktree: &worktree,
                    harness: harness.clone(),
                    prompt: Some(ctx.fill(prompt, &project, &zone)),
                    model: model.clone(),
                    title: ctx.title.clone(),
                    task_id: None,
                    spawned_by: None,
                    system_prompt: None,
                    profile: profile.clone(),
                    user: Some(person.id),
                    attachments: Vec::new(),
                    permission_mode: mode.clone(),
                    agent: agent.clone(),
                    role: None,
                    plugin_id: None,
                    leave_out: Vec::new(),
                    runner: None,
                })
                .await?;
            started(session).await
        }
        Step::AskAssistant { prompt } => {
            let prompt = ctx.fill(prompt, &project, &zone);
            let assistant = state.assistant();
            match assistant.current(&project).await? {
                Some(s) if s.state == SessionState::Idle => {
                    state.sessions().send_prompt(&s, &prompt, true).await?;
                    state.store().plugin_steps().set_session(handle, s.id).await?;
                    Ok(None)
                }
                Some(s) if s.state.is_running() => Err(ServiceError::Conflict(
                    "the board assistant is busy; it gets the next one".into(),
                )),
                _ => started(assistant.start(person, &project, Some(prompt), Vec::new()).await?).await,
            }
        }
        Step::RunCommand {
            command,
            timeout_minutes,
            ..
        } => {
            let (runner, sandbox) =
                flows::command::runner(state.sessions(), project.id, Some(person.id), &name).await?;
            let vars = ctx.vars(&project, &zone);
            let job = flows::command::job(
                command,
                *timeout_minutes,
                &vars,
                &project.path,
                &name,
                sandbox,
                ctx.env.clone(),
            );
            let minutes = flows::command::minutes(*timeout_minutes);
            let out = runner
                .run_job(&job)
                .await
                .map_err(|e| ServiceError::Internal(e.into()))?;
            let ok = out.success();
            let error = if out.timed_out {
                format!("the command took longer than {minutes} min")
            } else {
                match out.code {
                    Some(code) => format!("the command exited with {code}"),
                    None => "the command was killed".to_owned(),
                }
            };
            Ok(Some(End {
                outcome: if ok { Outcome::Done } else { Outcome::Failed },
                output: Some(tail(out.result.as_deref().unwrap_or(&out.stdout), MAX_OUTPUT)),
                error: (!ok).then_some(error),
                log: Some(tail(&out.log, MAX_LOG)),
                ..End::default()
            }))
        }
        Step::If { value, test, pattern } => {
            let text = ctx.fill(value, &project, &zone);
            let holds = stithy_core::condition::passes(*test, pattern, &text).map_err(ServiceError::Invalid)?;
            Ok(Some(End {
                outcome: if holds { Outcome::Yes } else { Outcome::No },
                // What it got goes on as it was.
                output: ctx.output.clone(),
                ..End::default()
            }))
        }
        Step::Plugin(plugin) => {
            let mut values = ctx.vars(&project, &zone).values();
            values.extend(ctx.values.clone());
            let call = crate::services::plugins::Call {
                project: &project,
                input: &ctx.input,
                output: ctx.output.as_deref(),
                values: &values,
                person: Some(person.id),
            };
            Ok(Some(match state.plugins().run_step(plugin, call).await {
                Ok((outcome, output)) => End {
                    outcome,
                    output,
                    ..End::default()
                },
                Err(why) => End {
                    outcome: Outcome::Failed,
                    output: Some(why.clone()),
                    error: Some(why),
                    ..End::default()
                },
            }))
        }
        other => Err(ServiceError::Invalid(format!(
            "“{}” isn't a step a plugin runs",
            other.describe()
        ))),
    }
}

/// An agent's turn ended: the step waiting for it ends.
async fn on_transition(state: &AppState, change: SessionTransition) -> Result<(), ServiceError> {
    let steps = state.store().plugin_steps().of_session(change.session.id).await?;
    if steps.is_empty() {
        return Ok(());
    }
    let Some(end) = flows::agent::turn_end(state.sessions(), state.store(), &change.session, change.from).await? else {
        return Ok(());
    };
    for step in steps {
        ended_turn(state, step, change.session.id, end.clone()).await?;
    }
    Ok(())
}

async fn ended_turn(
    state: &AppState,
    step: stithy_store::StoredPluginStep,
    session: SessionId,
    end: TurnEnd,
) -> Result<(), ServiceError> {
    let cost = spent(state, session, step.started_at, now_unix()).await?;
    let end = End {
        outcome: end.outcome,
        output: Some(end.output).filter(|o| !o.is_empty()),
        error: end.error,
        session: Some(session),
        cost_usd: Some(cost),
        ..End::default()
    };
    finish(state, &step.plugin, &step.id, end).await;
    Ok(())
}

/// Steps waiting for agents: their turns' ends, as they come and (after a
/// restart) as they are; steps that ran in Stithy before a restart failed.
pub fn spawn(state: &AppState) {
    let this = state.clone();
    tokio::spawn(async move {
        // What ran in Stithy itself ended with it.
        match this.store().plugin_steps().all().await {
            Ok(steps) => {
                for step in steps.into_iter().filter(|s| s.session_id.is_none()) {
                    finish(
                        &this,
                        &step.plugin,
                        &step.id,
                        End::failed("Stithy restarted while it ran.".into()),
                    )
                    .await;
                }
            }
            Err(e) => tracing::warn!(error = %e, "reading the plugins' steps failed"),
        }
        let mut tick = tokio::time::interval(Duration::from_secs(this.config().timer_secs.max(1)));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            if let Err(e) = look(&this).await {
                tracing::warn!(error = %e, "looking at the plugins' steps failed");
            }
        }
    });
    let this = state.clone();
    let mut transitions = state.sessions().subscribe_transitions();
    tokio::spawn(async move {
        loop {
            match transitions.recv().await {
                Ok(change) => {
                    if let Err(e) = on_transition(&this, change).await {
                        tracing::warn!(error = %e, "ending a plugin's agent step failed");
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

/// Agents whose end was missed (Stithy restarted meanwhile).
async fn look(state: &AppState) -> Result<(), ServiceError> {
    for step in state.store().plugin_steps().all().await? {
        let Some(session) = step.session_id else { continue };
        let end = match state.sessions().get(session).await {
            Ok(s) => flows::agent::turn_end_now(state.sessions(), state.store(), &s).await?,
            Err(ServiceError::NotFound) => Some(TurnEnd {
                outcome: Outcome::Failed,
                output: "the agent's session is gone".into(),
                error: Some("the agent's session is gone".into()),
            }),
            Err(e) => return Err(e),
        };
        if let Some(end) = end {
            ended_turn(state, step, session, end).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use crate::services::SessionTransition;
    use crate::testing::{app_and_state, git_repo};

    #[tokio::test]
    async fn an_agents_turn_ending_ends_its_plugins_step_with_its_answer() {
        let (_app, store, state) = app_and_state().await;
        let user = store.users().list().await.unwrap().into_iter().next().unwrap();
        let project = state.projects().add(&user, &git_repo()).await.unwrap();
        let worktree = crate::services::board_worktree(state.projects(), &project)
            .await
            .unwrap();
        let now = stithy_core::now_unix();
        let session = stithy_core::AgentSession {
            chat: false,
            id: stithy_core::SessionId::new(),
            project_id: project.id,
            worktree_id: worktree.id,
            task_id: None,
            harness: stithy_core::HarnessId::CLAUDE,
            model: None,
            profile_id: None,
            user_id: Some(user.id),
            run_as: None,
            harness_session_id: None,
            parent_id: None,
            relation: stithy_core::Relation::Root,
            title: "Investigate".into(),
            state: stithy_core::SessionState::Working,
            number: 0,
            terminal: format!("stithy-none-{}", stithy_core::SessionId::new()),
            activity: None,
            permission_mode: None,
            quiet_since: None,
            resume_at: None,
            agent: None,
            role: None,
            plugin_id: None,
            sandboxed: false,
            unsandboxed: None,
            started_by: Some("automations:Investigate".into()),
            exit: None,
            spent: None,
            created_at: now,
            updated_at: now,
        };
        let session = store.sessions().create(&session, "hook").await.unwrap();
        // A plugin's step waits for the agent it started.
        let steps = store.plugin_steps();
        steps.add("h1", "automations", project.id, user.id, now).await.unwrap();
        steps.set_session("h1", session.id).await.unwrap();
        store
            .sessions()
            .set_last_message(session.id, "Nothing broke.")
            .await
            .unwrap();

        // Its turn ended, as the session manager announces it.
        let idle = stithy_core::AgentSession {
            state: stithy_core::SessionState::Idle,
            ..session
        };
        super::on_transition(
            &state,
            SessionTransition {
                session: idle,
                from: stithy_core::SessionState::Working,
            },
        )
        .await
        .unwrap();
        assert!(steps.get("h1").await.unwrap().is_none(), "the step ended");
        let told = store.plugin_deliveries().due(now + 10, 10).await.unwrap();
        let told = told
            .iter()
            .find(|d| d.kind == "step" && d.plugin == "automations")
            .expect("the plugin is told");
        let payload: Value = serde_json::from_str(&told.payload).unwrap();
        assert_eq!(payload["outcome"], "done", "{payload}");
        assert_eq!(payload["output"], "Nothing broke.", "{payload}");
    }
}
