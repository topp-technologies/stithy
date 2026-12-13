//! The review: an agent gets what was recorded about a workflow (the
//! digest) and proposes a change through this plugin's `propose` tool, or
//! says none is needed. A person asks for it in the panel; an automation's
//! "Review a workflow" step asks as its person.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use stithy_core::workflow::WORKFLOW_GUIDE;
use stithy_core::{ProjectWorkflow, TokenUsage};

use crate::health::{friction_of, median, pick, place_name, times, usage};
use crate::{Res, call_api, find, kinds, now, s};

/// The days of friction a review looks at.
pub const REVIEW_DAYS: i64 = 30;

/// What the agent is told first; Stithy's demo agent knows a review by it.
pub const OPENING: &str = "Review the workflow";

/// Starts the reviewer, as the person of the call: its session.
pub fn start(project: &str, which: Option<&str>, args: &Value) -> Res<Value> {
    let pw = pick(project, which)?;
    let harness = match s(args, "harness") {
        Some(h) => h.to_owned(),
        None => installed_harness()?,
    };
    let mut body = json!({
        "harness": harness,
        "prompt": digest(project, &pw)?,
        "title": format!("Review of “{}”", pw.workflow.name),
    });
    if let Some(model) = s(args, "model") {
        body["model"] = json!(model);
    }
    if let Some(agent) = s(args, "agent") {
        body["agent"] = json!(agent);
    }
    call_api("POST", &format!("/projects/{project}/sessions"), Some(&body))
}

/// The first harness installed for the person.
fn installed_harness() -> Res<String> {
    let all = call_api("GET", "/harnesses", None)?;
    all.as_array()
        .into_iter()
        .flatten()
        .find(|h| h["installed"].as_bool() == Some(true))
        .and_then(|h| s(h, "harness"))
        .map(str::to_owned)
        .ok_or_else(|| "no coding agent is installed to review it".into())
}

/// An automation's step: starts the review as its person.
pub fn run_step(req: &Value) -> Res<Value> {
    let ctx = req.get("context").cloned().unwrap_or_default();
    let project = s(&ctx, "project_id").ok_or("a review is a project's")?;
    let config = req.get("config").cloned().unwrap_or_default();
    match start(project, s(&config, "workflow"), &config) {
        Ok(session) => {
            let number = session["number"].as_i64().unwrap_or_default();
            Ok(json!({"outcome": "done", "output": format!("Agent #{number} reviews the workflow")}))
        }
        Err(why) => Ok(json!({"outcome": "failed", "output": why})),
    }
}

pub fn tool(req: &Value) -> Res<Value> {
    let args = req.get("args").cloned().unwrap_or_default();
    let ctx = req.get("context").cloned().unwrap_or_default();
    let project = s(&ctx, "project_id").ok_or("Workflow health's tools are a project's")?;
    let text = match s(req, "tool").unwrap_or("") {
        "friction" => friction_tool(project, &args)?,
        "propose" => propose(project, s(&ctx, "session_id"), &args)?,
        other => return Err(format!("Workflow health has no tool “{other}”")),
    };
    Ok(Value::String(text))
}

fn friction_tool(project: &str, args: &Value) -> Res<String> {
    let pw = pick(project, s(args, "workflow"))?;
    let days = args.get("days").and_then(Value::as_i64).unwrap_or(30).clamp(1, 365);
    let task = args.get("task").and_then(Value::as_i64);
    let place = s(args, "place");
    let since = if task.is_some() { 0 } else { now() - days * 86_400 };
    let items: Vec<Value> = friction_of(project, &pw, since)?
        .into_iter()
        .filter(|f| {
            let at = s(f, "place").unwrap_or("");
            task.is_none_or(|n| f["number"].as_i64() == Some(n))
                && place.is_none_or(|p| at == p || at.split(':').next() == Some(p))
        })
        .map(|f| {
            let at = s(&f, "place").unwrap_or("");
            json!({
                "task": f["number"], "title": f["title"], "place": place_name(&pw.workflow, at),
                "kind": kinds::label(s(&f, "kind").unwrap_or("")), "detail": f["detail"],
            })
        })
        .collect();
    if items.is_empty() {
        return Ok("No friction recorded there.".into());
    }
    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())
}

fn propose(project: &str, session: Option<&str>, args: &Value) -> Res<String> {
    let new = args.get("new").and_then(Value::as_bool).unwrap_or(false);
    let workflow = args
        .get("workflow")
        .cloned()
        .ok_or("`workflow`: the whole workflow as it is to be")?;
    let summary = s(args, "summary").ok_or("`summary`: what changes and why")?;
    let target = if new {
        None
    } else {
        Some(pick(project, s(args, "board"))?.id)
    };
    let body = json!({
        "workflow_id": target, "new": new, "workflow": workflow, "summary": summary,
        "changes": args.get("changes").cloned().unwrap_or(json!([])), "session_id": session,
    });
    call_api("POST", &format!("/projects/{project}/workflow-proposal"), Some(&body))?;
    Ok(
        "Proposed: it waits in the workflow's editor for a person to apply, change, answer or discard. You'll be \
        told which."
            .into(),
    )
}

/// How many stays a median is over.
fn stays(n: usize) -> String {
    if n == 1 { "1 stay".into() } else { format!("{n} stays") }
}

/// A duration in words: "2 h 10 min", "3 d 4 h", "under a minute".
pub fn duration(secs: i64) -> String {
    let (d, h, m) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    match (d, h, m) {
        (0, 0, 0) => "under a minute".into(),
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, 0, _) => format!("{d} d"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

/// What a review starts with: the workflow in short, the friction by place
/// and by task, where time and tokens go, the workflow's JSON and how to answer.
pub fn digest(project: &str, pw: &ProjectWorkflow) -> Res<String> {
    let workflow = &pw.workflow;
    let since = now() - REVIEW_DAYS * 86_400;
    let frictions = friction_of(project, pw, since)?;
    let done = workflow.states.last().map(|s| s.id.as_str()).unwrap_or_default();
    // The time per place of the tasks that got done in the period.
    let finished: Vec<String> = find(
        "spells",
        &json!({"project": project, "place": done, "entered": {">=": since}}),
    )?
    .iter()
    .filter_map(|s| crate::s(s, "task").map(str::to_owned))
    .collect();
    let mut times = times(project, pw, 0)?;
    if !finished.is_empty() {
        let spells = find("spells", &json!({"task": {"in": finished}, "ended": {">=": 0}}))?;
        times = BTreeMap::new();
        for spell in spells {
            if let (Some(place), Some(a), Some(b)) =
                (s(&spell, "place"), spell["entered"].as_i64(), spell["ended"].as_i64())
            {
                times.entry(place.to_owned()).or_default().push((b - a).max(0));
            }
        }
    }
    let usage: BTreeMap<String, TokenUsage> = usage(project, pw, since);

    let mut out = format!(
        "{OPENING} “{}” of this project. Workflow health recorded where its tasks were held up over the last \
         {REVIEW_DAYS} days (weights in brackets: how much each kind counts).\n\nThe workflow, column by column:\n",
        workflow.name
    );
    for st in &workflow.states {
        let stages = st.stages.iter().map(|x| x.name.as_str()).collect::<Vec<_>>();
        let mut buttons: Vec<String> = Vec::new();
        let places: Vec<Option<&str>> = match stages.is_empty() {
            true => vec![None],
            false => st.stages.iter().map(|x| Some(x.id.as_str())).collect(),
        };
        for stage in places {
            for b in workflow.buttons(&st.id, stage) {
                if !buttons.contains(&b.label) {
                    buttons.push(b.label);
                }
            }
        }
        out.push_str(&format!("- {}", st.name));
        if !stages.is_empty() {
            out.push_str(&format!(" (stages: {})", stages.join(" → ")));
        }
        if !buttons.is_empty() {
            out.push_str(&format!(" — buttons: {}", buttons.join(", ")));
        }
        out.push('\n');
    }
    let mut by_place: BTreeMap<&str, BTreeMap<&str, i64>> = BTreeMap::new();
    for f in &frictions {
        if let (Some(place), Some(kind)) = (s(f, "place"), s(f, "kind")) {
            *by_place.entry(place).or_default().entry(kind).or_default() += 1;
        }
    }
    out.push_str("\nFriction by place:\n");
    if by_place.is_empty() {
        out.push_str("- none recorded\n");
    }
    for (place, kinds) in &by_place {
        let kinds = kinds
            .iter()
            .map(|(k, n)| format!("{n}× {} [{}]", kinds::label(k), kinds::weight(k)))
            .collect::<Vec<_>>()
            .join(", ");
        let time = times
            .get(*place)
            .and_then(|t| median(t.clone()).map(|m| format!(" (usually {}, {})", duration(m), stays(t.len()))))
            .unwrap_or_default();
        out.push_str(&format!("- {}{time}: {kinds}\n", place_name(workflow, place)));
    }
    let mut slow: Vec<(&String, i64, usize)> = times
        .iter()
        .filter_map(|(p, t)| median(t.clone()).map(|m| (p, m, t.len())))
        .collect();
    slow.sort_by_key(|s| std::cmp::Reverse(s.1));
    if !slow.is_empty() {
        out.push_str("\nWhere time goes (median per place, finished tasks):\n");
        for (place, m, n) in slow {
            out.push_str(&format!(
                "- {}: {} over {}\n",
                place_name(workflow, place),
                duration(m),
                stays(n)
            ));
        }
    }
    let mut costly: Vec<(&String, &TokenUsage)> = usage.iter().filter(|(_, u)| !u.is_empty()).collect();
    costly.sort_by(|a, b| {
        b.1.cost_usd
            .total_cmp(&a.1.cost_usd)
            .then(b.1.tokens().cmp(&a.1.tokens()))
    });
    if !costly.is_empty() {
        out.push_str("\nWhere tokens go (agents' usage per place in that time, at API prices):\n");
        for (place, u) in costly {
            out.push_str(&format!(
                "- {}: ${:.2}, {} tokens ({} output)\n",
                place_name(workflow, place),
                u.cost_usd,
                u.tokens(),
                u.output
            ));
        }
    }
    let mut by_task: BTreeMap<i64, (String, Vec<&Value>)> = BTreeMap::new();
    for f in &frictions {
        let n = f["number"].as_i64().unwrap_or_default();
        by_task
            .entry(n)
            .or_insert_with(|| (s(f, "title").unwrap_or("").to_owned(), Vec::new()))
            .1
            .push(f);
    }
    out.push_str("\nBy task:\n");
    for (number, (title, items)) in &by_task {
        out.push_str(&format!("- #{number} “{title}”:\n"));
        for f in items {
            out.push_str(&format!(
                "  - {}: {} — {}\n",
                place_name(workflow, s(f, "place").unwrap_or("")),
                kinds::label(s(f, "kind").unwrap_or("")),
                s(f, "detail").unwrap_or("")
            ));
        }
    }
    let json = serde_json::to_string_pretty(workflow).map_err(|e| e.to_string())?;
    out.push_str(&format!(
        "\nLook closer where you need to (workflow_health_friction with workflow “{name}”, the task's own tools), \
         then propose a change (workflow_health_propose with board “{name}”) or say in one line that nothing needs \
         changing.\n\n\
         Rules:\n\
         - Propose at most three focused changes, each tied to its evidence (task numbers). Prefer small edits: \
           a round limit, a review step, a stage, a prompt's wording. Keep everything else of the workflow as \
           it is.\n\
         - workflow_health_propose takes the whole workflow JSON, a short summary, and `changes`: one {{what, why, \
           tasks}} per change. A person applies, discards or answers it.\n\
         - “Commands run by hand” friction holds the end of what a person's terminal on a task showed. Commands \
           that come back across tasks (tests, a linter, a build, a git chore) may belong in a “Run a command” \
           step, or in an agent's instructions.\n\
         - If nothing is worth changing, say so in one line and propose nothing.\n\n\
         The workflow “{name}” as it is:\n\n{json}\n\n{WORKFLOW_GUIDE}",
        name = workflow.name
    ));
    Ok(out)
}
