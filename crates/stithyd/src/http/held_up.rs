//! The events that say where tasks are held up, for plugins (Workflow
//! health records them): `task.moved`, `step.failed`, `gate.refused`,
//! `rounds.used_up`, `terminal.closed`, `task.feedback` and `session.stuck`.

use std::collections::HashSet;

use serde_json::{Value, json};
use stithy_core::{AgentSession, Event, Relation, SessionId, SessionState, Task, TaskEventKind, Workflow};
use tokio::sync::broadcast::error::RecvError;

use super::AppState;
use crate::services::{COULD_NOT_START, PlaceChange, TaskSignal};

/// The task as these events name it.
fn brief(task: &Task) -> Value {
    json!({
        "id": task.id,
        "number": task.number,
        "title": task.title,
        "state": task.state,
        "stage": task.stage,
        "workflow_id": task.workflow_id,
    })
}

/// An agent doing a task's work: not its assistant, not a helper it spawned.
fn works_on_task(session: &AgentSession) -> bool {
    session.task_id.is_some() && !session.is_task_assistant() && session.relation != Relation::Spawned
}

/// Where a place is in the workflow: its state's index, then its stage's.
fn order(workflow: &Workflow, state: &str, stage: Option<&str>) -> (usize, usize) {
    let index = workflow.states.iter().position(|s| s.id == state).unwrap_or(0);
    let stage = workflow
        .state(state)
        .zip(stage)
        .and_then(|(s, stage)| s.stages.iter().position(|x| x.id == stage))
        .unwrap_or(0);
    (index, stage)
}

pub(crate) fn spawn(state: &AppState) {
    moves(state);
    signals(state);
    board(state);
}

fn moves(state: &AppState) {
    let mut moves = state.tasks().subscribe_places();
    let (plugins, tasks) = (state.plugins().clone(), state.tasks().clone());
    tokio::spawn(async move {
        loop {
            let change: PlaceChange = match moves.recv().await {
                Ok(change) => change,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let task = &change.task;
            let (from_state, from_stage) = (&change.from.0, change.from.1.as_deref());
            let (names, back) = match tasks.task_workflow(task).await {
                Ok(pw) => {
                    let w = &pw.workflow;
                    let back = order(w, &task.state, task.stage.as_deref()) < order(w, from_state, from_stage);
                    let names = (
                        w.place_name(from_state, from_stage),
                        w.place_name(&task.state, task.stage.as_deref()),
                    );
                    (Some(names), back)
                }
                Err(_) => (None, false),
            };
            let (from_name, to_name) = names.unzip();
            let payload = json!({
                "task": brief(task),
                "from": { "state": from_state, "stage": from_stage, "name": from_name },
                "to": { "state": task.state, "stage": task.stage, "name": to_name },
                "from_since": change.from_since,
                "actor": change.actor,
                "dragged": change.dragged,
                "back": back,
                "at": stithy_core::now_unix(),
            });
            plugins.emit("task.moved", Some(task.project_id), payload).await;
        }
    });
}

fn signals(state: &AppState) {
    let mut signals = state.tasks().subscribe_signals();
    let plugins = state.plugins().clone();
    tokio::spawn(async move {
        loop {
            let TaskSignal {
                task,
                event,
                kind,
                detail,
            } = match signals.recv().await {
                Ok(signal) => signal,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let payload = json!({ "task": brief(&task), "kind": kind, "detail": detail });
            plugins.emit(event, Some(task.project_id), payload).await;
        }
    });
}

/// From the board's events: steps that failed (an action), rounds used up,
/// agents quiet while working.
fn board(state: &AppState) {
    let mut events = state.bus().subscribe();
    let (plugins, tasks) = (state.plugins().clone(), state.tasks().clone());
    tokio::spawn(async move {
        // Quiet spells already told: the session and since when.
        let mut stuck: HashSet<(SessionId, i64)> = HashSet::new();
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let (task_id, name, detail) = match event {
                Event::TaskActivity { event, .. }
                    if event.kind == TaskEventKind::ActionFailed && !event.message.starts_with(COULD_NOT_START) =>
                {
                    (event.task_id, "step.failed", event.message)
                }
                Event::TaskRounds {
                    task_id,
                    limit_reached: true,
                    ..
                } => (
                    task_id,
                    "rounds.used_up",
                    "the review loop ran out of rounds".to_owned(),
                ),
                Event::Session { session } => {
                    if let (Some(since), true) = (session.quiet_since, works_on_task(&session))
                        && session.state == SessionState::Working
                        && stuck.insert((session.id, since))
                    {
                        let task = match session.task_id {
                            Some(id) => tasks.get(id).await.ok(),
                            None => None,
                        };
                        let payload = json!({
                            "session": session,
                            "task": task.as_ref().map(brief),
                        });
                        plugins.emit("session.stuck", Some(session.project_id), payload).await;
                    }
                    if session.state == SessionState::Exited {
                        stuck.retain(|(id, _)| *id != session.id);
                    }
                    continue;
                }
                _ => continue,
            };
            let Ok(task) = tasks.get(task_id).await else { continue };
            let payload = json!({ "task": brief(&task), "kind": null, "detail": detail });
            plugins.emit(name, Some(task.project_id), payload).await;
        }
    });
}
