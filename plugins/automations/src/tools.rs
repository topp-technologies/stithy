//! The assistant's tools: the project's automations, and proposing one for
//! a person to open in the editor (saved or discarded there; the assistant
//! is told which).

use serde_json::{Value, json};
use stithy_core::flow::Flow;
use stithy_core::workflow::Step as Kind;

use crate::bindings::stithy::plugin::{api, tables};
use crate::model::Stored;
use crate::views::{proposal, run_view};
use crate::{Res, check, engine, now, one, s};

pub fn call(req: &Value) -> Res<Value> {
    let args = req.get("args").cloned().unwrap_or_default();
    let ctx = req.get("context").cloned().unwrap_or_default();
    let project = s(&ctx, "project_id").ok_or("automations' tools are a project's")?;
    let text = match s(req, "tool").unwrap_or("") {
        "list" => list(project)?,
        "propose" => propose(project, s(&ctx, "session_id"), &args)?,
        other => return Err(format!("automations has no tool “{other}”")),
    };
    Ok(Value::String(text))
}

fn list(project: &str) -> Res<String> {
    let mut out = Vec::new();
    for stored in Stored::of_project(project)? {
        let last = crate::model::Run::of(&stored.id, 1)?
            .into_iter()
            .next()
            .map(|r| run_view(r, Some(&stored.flow)))
            .transpose()?;
        out.push(json!({
            "id": stored.id, "name": stored.name, "enabled": stored.enabled, "flow": stored.flow,
            "last_run": last.map(|r| json!({"state": r["state"], "cause": r["cause"], "error": r["error"], "started_at": r["started_at"]})),
        }));
    }
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

fn propose(project: &str, session: Option<&str>, args: &Value) -> Res<String> {
    let name = s(args, "name").ok_or("name it")?.trim().to_owned();
    let summary = s(args, "summary").unwrap_or("").trim().to_owned();
    let flow: Flow =
        serde_json::from_value(args.get("flow").cloned().unwrap_or_default()).map_err(|e| format!("the flow: {e}"))?;
    let all = Stored::of_project(project)?;
    let waiting = one("proposals", &json!({"project": project}))?;
    // Naming its own unsaved proposal revises that one.
    let change = s(args, "automation").map(str::trim).filter(|c| {
        !waiting.as_ref().is_some_and(|w| {
            w.get("automation").is_none_or(Value::is_null)
                && s(w, "name").is_some_and(|n| n.trim().eq_ignore_ascii_case(c))
        })
    });
    let automation = match change {
        Some(change) => Some(
            all.iter()
                .find(|a| a.name.trim().eq_ignore_ascii_case(change))
                .map(|a| a.id.clone())
                .ok_or_else(|| {
                    format!(
                        "the project has no automation named “{change}” (automations_list); leave out `automation` to \
                         propose a new one"
                    )
                })?,
        ),
        None => None,
    };
    check::save(&name, true, &flow)?;
    let mut prepared = flow.clone();
    engine::prepared(project, &mut prepared)?;
    for (_, trigger) in flow.triggers() {
        if let Kind::Finished {
            automation: Some(id), ..
        } = trigger
            && !all.iter().any(|a| a.id == *id)
        {
            return Err(
                "“Another automation finished” names an automation that isn't in this project: use its id as \
                        automations_list shows it"
                    .into(),
            );
        }
    }
    // One proposal waits at a time: a different one replaces it.
    let replaced = waiting
        .filter(|w| {
            !s(w, "name").is_some_and(|n| n.trim().eq_ignore_ascii_case(&name))
                || s(w, "automation").map(str::to_owned) != automation
        })
        .and_then(|w| s(&w, "name").map(str::to_owned));
    tables::upsert(
        "proposals",
        &json!({
            "project": project, "automation": automation, "name": name, "summary": summary, "flow": flow,
            "session": session, "created_at": now(),
        })
        .to_string(),
    )?;
    engine::changed(project);
    let link = format!("/p/{project}/views/automations/automations");
    Ok(match replaced {
        Some(r) => format!(
            "Proposed; it replaces “{r}”, which waited. The user sees it above your conversation and on the Automations page ({link}), opens it in \
             the editor and saves or discards it; you are told which."
        ),
        None => format!(
            "Proposed. The user sees it above your conversation and on the Automations page ({link}), opens it in the editor and saves or \
             discards it; you are told which."
        ),
    })
}

/// Tells the assistant that proposed it what became of it.
fn tell(proposal: &Value, text: &str) {
    if let Some(session) = s(proposal, "session") {
        let body = json!({"text": text}).to_string();
        let _ = api::request("POST", &format!("/sessions/{session}/prompt"), Some(&body));
    }
}

/// The proposal was saved from the editor (perhaps changed).
pub fn saved(project: &str, id: &str) -> Res<()> {
    let Some(waiting) = one("proposals", &json!({"project": project}))? else {
        return Ok(());
    };
    let Some(saved) = Stored::get(id)? else { return Ok(()) };
    tables::delete("proposals", &json!({"project": project}).to_string())?;
    let flow: Option<Flow> = waiting
        .get("flow")
        .cloned()
        .and_then(|f| serde_json::from_value(f).ok());
    let same = flow.is_some_and(|f| f == saved.flow) && s(&waiting, "name") == Some(saved.name.as_str());
    let text = format!(
        "The user saved your proposed automation as “{}”{}, {}.",
        saved.name,
        if same {
            ""
        } else {
            " after changing it in the editor (automations_list shows it)"
        },
        if saved.enabled { "turned on" } else { "paused" }
    );
    tell(&waiting, &text);
    engine::changed(project);
    Ok(())
}

/// The proposal was discarded.
pub fn discarded(project: &str) -> Res<()> {
    if let Some(waiting) = one("proposals", &json!({"project": project}))? {
        tables::delete("proposals", &json!({"project": project}).to_string())?;
        let text = format!(
            "The user discarded your proposed automation “{}”; don't propose it again unless asked.",
            s(&waiting, "name").unwrap_or("")
        );
        tell(&waiting, &text);
        engine::changed(project);
    }
    Ok(())
}

/// The person answers the proposal: the assistant gets the words.
pub fn reply(project: &str, text: &str) -> Res<()> {
    let text = text.trim();
    if text.is_empty() {
        return Err("the reply is empty".into());
    }
    let waiting = proposal(project)?.ok_or("no automation is waiting")?;
    let row = one("proposals", &json!({"project": project}))?.unwrap_or_default();
    let session = s(&row, "session").ok_or("the proposal has no agent to answer")?;
    let prompt = format!(
        "The user answers your proposed automation “{}”:\n\n{text}\n\nRevise it (automations_propose again) or explain \
         why not.",
        s(&waiting, "name").unwrap_or("")
    );
    let body = json!({"text": prompt}).to_string();
    let answer = api::request("POST", &format!("/sessions/{session}/prompt"), Some(&body))?;
    if answer.status >= 300 {
        return Err(format!("the assistant couldn't be told: {}", answer.body));
    }
    Ok(())
}
