//! What it records from the core's events: friction, and spells (how long
//! a task stayed in a place). Nobody looks when an event comes, so it reads
//! only what the event says and its own tables.

use serde_json::{Value, json};

use crate::bindings::stithy::plugin::{tables, views};
use crate::{Res, find_by, kinds, now, s};

/// The task as an event names it.
struct Brief {
    id: String,
    number: i64,
    title: String,
    workflow: String,
    place: String,
}

impl Brief {
    fn of(task: &Value) -> Option<Self> {
        let state = s(task, "state")?;
        Some(Self {
            id: s(task, "id")?.to_owned(),
            number: task.get("number").and_then(Value::as_i64).unwrap_or_default(),
            title: s(task, "title").unwrap_or("").to_owned(),
            workflow: s(task, "workflow_id").unwrap_or("").to_owned(),
            place: place(state, s(task, "stage")),
        })
    }
}

/// `state`, or `state:stage`.
pub fn place(state: &str, stage: Option<&str>) -> String {
    match stage {
        Some(stage) => format!("{state}:{stage}"),
        None => state.to_owned(),
    }
}

pub fn event(req: &Value) -> Res<()> {
    let payload = req.get("payload").cloned().unwrap_or_default();
    let project = s(req, "project").unwrap_or("").to_owned();
    let name = s(req, "name").unwrap_or("");
    match name {
        "task.created" => created(&project, &payload),
        "task.moved" => moved(&project, &payload),
        "session.stuck" => stuck(&project, &payload),
        "session.ended" => ended(&project, &payload),
        "task.removed" => {
            let task = s(&payload, "task").unwrap_or("");
            tables::delete("friction", &json!({"task": task}).to_string())?;
            tables::delete("spells", &json!({"task": task}).to_string())?;
            Ok(())
        }
        "project.removed" => {
            let project = s(&payload, "id").unwrap_or(&project);
            tables::delete("friction", &json!({"project": project}).to_string())?;
            tables::delete("spells", &json!({"project": project}).to_string())?;
            Ok(())
        }
        other => {
            let Some(kind) = kinds::of_event(other, s(&payload, "kind")) else {
                return Ok(());
            };
            let Some(task) = payload.get("task").and_then(Brief::of) else {
                return Ok(());
            };
            note(&project, &task, kind, s(&payload, "detail").unwrap_or(""))
        }
    }
}

fn note(project: &str, task: &Brief, kind: &str, detail: &str) -> Res<()> {
    let row = json!({
        "project": project, "task": task.id, "number": task.number, "title": task.title,
        "workflow": task.workflow, "place": task.place, "kind": kind, "detail": detail.trim(), "at": now(),
    });
    tables::insert("friction", &row.to_string())?;
    // Its panel and badge count again.
    views::changed(Some(project), &json!({"friction": task.id}).to_string());
    Ok(())
}

fn open_spell(project: &str, task: &Brief, entered: i64) -> Res<()> {
    let row = json!({
        "project": project, "task": task.id, "number": task.number, "title": task.title,
        "workflow": task.workflow, "place": task.place, "entered": entered, "ended": null,
    });
    tables::insert("spells", &row.to_string()).map(|_| ())
}

/// Where a task is now, from its open spell: the friction's place without an event saying it.
fn where_is(task: &str) -> Res<Option<Value>> {
    Ok(find_by(
        "spells",
        &json!({"task": task, "ended": {"null": true}}),
        Some("-entered"),
        Some(1),
    )?
    .into_iter()
    .next())
}

fn created(project: &str, task: &Value) -> Res<()> {
    let Some(brief) = Brief::of(task) else { return Ok(()) };
    if where_is(&brief.id)?.is_some() {
        return Ok(());
    }
    let entered = task.get("created_at").and_then(Value::as_i64).unwrap_or_else(now);
    open_spell(project, &brief, entered)
}

/// A move: the spell where it was ends, one where it is starts; a person
/// sending it back or dragging it is friction.
fn moved(project: &str, payload: &Value) -> Res<()> {
    let Some(task) = payload.get("task").and_then(Brief::of) else {
        return Ok(());
    };
    let at = payload.get("at").and_then(Value::as_i64).unwrap_or_else(now);
    let from = payload.get("from").cloned().unwrap_or_default();
    let closed = tables::update(
        "spells",
        &json!({"task": task.id, "ended": {"null": true}}).to_string(),
        &json!({"ended": at}).to_string(),
    )?;
    // A task from before it was installed: when it got where it was, roughly.
    if closed == 0
        && let Some(state) = s(&from, "state")
    {
        let since = payload.get("from_since").and_then(Value::as_i64).unwrap_or(at);
        let row = json!({
            "project": project, "task": task.id, "number": task.number, "title": task.title,
            "workflow": task.workflow, "place": place(state, s(&from, "stage")), "entered": since, "ended": at,
        });
        tables::insert("spells", &row.to_string())?;
    }
    open_spell(project, &task, at)?;

    let by_person = s(payload, "actor").is_some_and(|a| a.starts_with("user:"));
    let to = payload.get("to").cloned().unwrap_or_default();
    let (from_name, to_name) = (s(&from, "name").unwrap_or("?"), s(&to, "name").unwrap_or("?"));
    if by_person && payload.get("back").and_then(Value::as_bool) == Some(true) {
        note(
            project,
            &task,
            "sent_back",
            &format!("from {from_name} back to {to_name}"),
        )
    } else if by_person && payload.get("dragged").and_then(Value::as_bool) == Some(true) {
        note(
            project,
            &task,
            "manual_move",
            &format!("moved by hand from {from_name} to {to_name}"),
        )
    } else {
        Ok(())
    }
}

fn agent_name(session: &Value) -> String {
    let number = session.get("number").and_then(Value::as_i64).unwrap_or_default();
    match s(session, "role") {
        Some(role) => format!("the {role} (#{number})"),
        None => format!("agent #{number}"),
    }
}

fn stuck(project: &str, payload: &Value) -> Res<()> {
    let session = payload.get("session").cloned().unwrap_or_default();
    let Some(task) = payload.get("task").and_then(Brief::of) else {
        return Ok(());
    };
    let doing = s(&session, "activity").unwrap_or("nothing it reports");
    note(
        project,
        &task,
        "agent_stuck",
        &format!("{} stuck at: {doing}", agent_name(&session)),
    )
}

/// An agent doing a task's work that exited with an error.
fn ended(project: &str, session: &Value) -> Res<()> {
    let Some(task) = s(session, "task_id") else {
        return Ok(());
    };
    let code = session.pointer("/exit/code").and_then(Value::as_i64).unwrap_or(0);
    if code == 0 || s(session, "role") == Some("assistant") || s(session, "relation") == Some("spawned") {
        return Ok(());
    }
    // Where the task is: its open spell (none: it isn't known here).
    let Some(spell) = where_is(task)? else { return Ok(()) };
    let brief = Brief {
        id: task.to_owned(),
        number: spell["number"].as_i64().unwrap_or_default(),
        title: s(&spell, "title").unwrap_or("").to_owned(),
        workflow: s(&spell, "workflow").unwrap_or("").to_owned(),
        place: s(&spell, "place").unwrap_or("").to_owned(),
    };
    note(
        project,
        &brief,
        "agent_crashed",
        &format!("{} exited with code {code}", agent_name(session)),
    )
}
