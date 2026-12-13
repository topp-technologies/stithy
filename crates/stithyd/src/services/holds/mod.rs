//! What pauses agents: holds that plugins set (`holds` in their
//! permissions), of a project's agents, a task's or a person's (in a
//! project, or anywhere). Budgets are one: at a limit, its plugin sets a
//! hold, and clears it when the limit allows them again. A hold refuses
//! agents that would start, and stops those that run; they go on by
//! themselves once nothing holds them any more.

use std::sync::LazyLock;
use std::time::Duration;

use serde::Serialize;
use stithy_core::{AgentSession, Event, ProjectId, TaskId, UserId};
use stithy_store::{Hold, HoldAction, Store};
use tokio::sync::Notify;
use ts_rs::TS;

use crate::http::AppState;
use crate::services::ServiceError;

#[cfg(test)]
mod tests;

/// How often stopped agents are looked at again, besides when a hold goes.
const RECHECK: Duration = Duration::from_secs(60);
/// What a stopped agent is told when it goes on.
pub const GO_ON: &str = "What paused you allows it again. Carry on where you stopped.";
/// Who notes on a task that its agent went on.
const ACTOR: &str = "stithy";

/// Wakes the loop that lets stopped agents go on.
static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Looks at the stopped agents now, e.g. after a hold was cleared.
pub fn wake() {
    WAKE.notify_one();
}

/// The holds that count now.
async fn counting(store: &Store) -> stithy_store::Result<Vec<Hold>> {
    store.holds().list().await
}

/// Ok, or why an agent of `user` in `project`, on `task`, can't run now.
pub async fn check(
    store: &Store,
    project: ProjectId,
    task: Option<TaskId>,
    user: Option<UserId>,
) -> Result<(), String> {
    let holds = counting(store)
        .await
        .map_err(|e| format!("what pauses agents couldn't be read: {e}"))?;
    match holds.into_iter().find(|h| h.holds(project, task, user)) {
        Some(hold) => Err(hold.reason),
        None => Ok(()),
    }
}

/// Sets a plugin's hold, and stops the agents it holds that run.
pub async fn set(state: &AppState, hold: Hold) -> anyhow::Result<()> {
    let before = state
        .store()
        .holds()
        .list()
        .await?
        .into_iter()
        .find(|h| h.plugin == hold.plugin && h.key == hold.key);
    state.store().holds().set(&hold).await?;
    if before
        .as_ref()
        .is_none_or(|b| b.reason != hold.reason || b.action != hold.action)
    {
        state.bus().publish(Event::HoldsChanged {
            project_id: hold.project_id,
        });
    }
    // Others of the same key held other agents: they may go on.
    if before.is_some() {
        wake();
    }
    stop(state, &hold).await?;
    Ok(())
}

/// Clears a plugin's hold: the agents it stopped go on, unless another holds them.
pub async fn clear(state: &AppState, plugin: &str, key: &str) -> anyhow::Result<()> {
    let project = state
        .store()
        .holds()
        .list()
        .await?
        .into_iter()
        .find(|h| h.plugin == plugin && h.key == key)
        .map(|h| h.project_id);
    if let Some(project_id) = project
        && state.store().holds().clear(plugin, key).await?
    {
        state.bus().publish(Event::HoldsChanged { project_id });
        wake();
    }
    Ok(())
}

/// Stops the running agents a hold holds, and keeps them to go on later.
async fn stop(state: &AppState, hold: &Hold) -> anyhow::Result<()> {
    let running: Vec<AgentSession> = state
        .store()
        .sessions()
        .list_running()
        .await?
        .into_iter()
        .filter(|s| s.state.is_running() && hold.holds(s.project_id, s.task_id, s.user_id))
        .collect();
    for session in running {
        match state.sessions().stop(&session).await {
            Ok(_) => {
                state
                    .store()
                    .held_stops()
                    .add(session.id, session.project_id, stithy_core::now_unix())
                    .await?;
                if let Some(task) = session.task_id {
                    let t = state.tasks().get(task).await?;
                    let note = format!("Agent #{} paused: {}", session.number, hold.reason);
                    state.tasks().add_note(&t, &note, &hold.plugin, None).await?;
                }
            }
            Err(e) => tracing::warn!(session = %session.id, error = %e, "stopping an agent a hold holds failed"),
        }
    }
    Ok(())
}

/// Lets the agents holds stopped go on, once nothing holds them.
pub async fn go_on(state: &AppState) -> anyhow::Result<()> {
    let store = state.store();
    for (id, _, _) in store.held_stops().list().await? {
        let Some(session) = store.sessions().get(id).await? else {
            store.held_stops().remove(id).await?;
            continue;
        };
        // Someone started it again already.
        if session.state.is_running() {
            store.held_stops().remove(id).await?;
            continue;
        }
        if check(store, session.project_id, session.task_id, session.user_id)
            .await
            .is_err()
        {
            continue;
        }
        store.held_stops().remove(id).await?;
        // The assistant starts again with its next prompt.
        if session.role.as_deref() == Some(stithy_core::ASSISTANT_ROLE) {
            continue;
        }
        if let Err(e) = resume(state, &session).await {
            tracing::warn!(session = %id, error = %e, "an agent a hold stopped couldn't go on");
        }
    }
    Ok(())
}

async fn resume(state: &AppState, session: &AgentSession) -> Result<(), ServiceError> {
    let project = state.projects().project(session.project_id).await?;
    let worktree = state.projects().get_worktree(&project, session.worktree_id).await?;
    let system = state
        .engine()
        .system_prompt_for(
            session.project_id,
            session.task_id,
            session.model.as_deref(),
            session.user_id,
        )
        .await?;
    state
        .sessions()
        .resume_with(session, &worktree, system, Some(GO_ON.into()), Vec::new())
        .await?;
    if let Some(task) = session.task_id {
        let t = state.tasks().get(task).await?;
        state
            .tasks()
            .add_note(
                &t,
                &format!("Agent #{} went on: nothing pauses it any more.", session.number),
                ACTOR,
                None,
            )
            .await?;
    }
    Ok(())
}

/// Lets stopped agents go on when a hold goes, and looks again now and then.
pub fn spawn(state: &AppState) {
    let this = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = WAKE.notified() => {}
                () = tokio::time::sleep(RECHECK) => {}
            }
            if let Err(e) = go_on(&this).await {
                tracing::warn!(error = %e, "letting stopped agents go on failed");
            }
        }
    });
}

/// What pauses a task's agents, for its page.
#[derive(Debug, Clone, Serialize, TS)]
pub struct TaskHold {
    pub plugin: String,
    pub reason: String,
    /// What a person can do about it: a view of the plugin.
    pub action: Option<HoldAction>,
}

/// The holds that hold a task's agents: those of the task or its project,
/// and those of a person whose agent on it they stopped.
pub async fn of_task(state: &AppState, task: &stithy_core::Task) -> Result<Vec<TaskHold>, ServiceError> {
    let holds = counting(state.store()).await?;
    if holds.is_empty() {
        return Ok(Vec::new());
    }
    let stopped = state.store().held_stops().list().await?;
    let mut people: Vec<Option<UserId>> = vec![None];
    for session in state.store().sessions().list_for_task(task.id).await? {
        if !session.state.is_running() && stopped.iter().any(|(id, _, _)| *id == session.id) {
            people.push(session.user_id);
        }
    }
    let mut out: Vec<TaskHold> = Vec::new();
    for hold in holds {
        if people.iter().any(|u| hold.holds(task.project_id, Some(task.id), *u))
            && !out.iter().any(|h| h.plugin == hold.plugin && h.reason == hold.reason)
        {
            out.push(TaskHold {
                plugin: hold.plugin,
                reason: hold.reason,
                action: hold.action,
            });
        }
    }
    Ok(out)
}

/// Why a hold keeps a session that it stopped from going on, if one does.
pub async fn of_session(state: &AppState, session: &AgentSession) -> Result<Option<String>, ServiceError> {
    if session.state.is_running()
        || !state
            .store()
            .held_stops()
            .list()
            .await?
            .iter()
            .any(|(id, _, _)| *id == session.id)
    {
        return Ok(None);
    }
    Ok(
        check(state.store(), session.project_id, session.task_id, session.user_id)
            .await
            .err(),
    )
}
