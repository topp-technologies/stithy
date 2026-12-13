//! What its views show: a workflow's health (the editor's panel and its
//! badge), and every workflow's across the person's projects (its page).
//! The view calls are the person's: what Stithy answers is what they may see.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use stithy_core::{ProjectWorkflow, TokenUsage, Workflow};

use crate::{Res, call_api, find, kinds, now, s};

/// How many recent items the panel lists.
const RECENT: usize = 50;

pub fn view(req: &Value) -> Res<Value> {
    let ctx = req.get("context").cloned().unwrap_or_default();
    let args = req.get("args").cloned().unwrap_or_default();
    let days = args.get("days").and_then(Value::as_i64).unwrap_or(30).clamp(1, 365);
    match s(req, "name").unwrap_or("") {
        "across" => across(days),
        name => {
            let project = s(&ctx, "project").ok_or("this view is a project's")?;
            let workflow = s(&args, "workflow");
            match name {
                // In the editor's bar: how many places held tasks up over the last 30 days.
                "badge" => {
                    let pw = pick(project, workflow)?;
                    let rows = friction_of(project, &pw, now() - 30 * 86_400)?;
                    let mut places: Vec<&str> = rows.iter().filter_map(|r| s(r, "place")).collect();
                    places.sort_unstable();
                    places.dedup();
                    Ok(json!(places.len()))
                }
                "friction" => friction(project, workflow, days),
                "review" => crate::review::start(project, workflow, &args),
                other => Err(format!("Workflow health's views don't call “{other}”")),
            }
        }
    }
}

/// The project's workflows, as the person sees them.
pub fn workflows(project: &str) -> Res<Vec<ProjectWorkflow>> {
    serde_json::from_value(call_api("GET", &format!("/projects/{project}/workflows"), None)?)
        .map_err(|e| format!("the workflows: {e}"))
}

/// One of the project's workflows by its id or name; none: the default.
pub fn pick(project: &str, which: Option<&str>) -> Res<ProjectWorkflow> {
    let all = workflows(project)?;
    let found = match which.map(str::trim).filter(|w| !w.is_empty()) {
        Some(w) => all
            .into_iter()
            .find(|pw| pw.id.to_string() == w || pw.workflow.name.trim().eq_ignore_ascii_case(w)),
        None => all.into_iter().find(|pw| pw.is_default),
    };
    found.ok_or_else(|| format!("the project has no workflow “{}”", which.unwrap_or("default")))
}

/// Whether a row (friction, a spell) is of the workflow: tasks without one are the default's.
fn of_workflow(row: &Value, pw: &ProjectWorkflow) -> bool {
    match s(row, "workflow") {
        Some(id) => id == pw.id.to_string(),
        None => pw.is_default,
    }
}

/// The workflow's friction since `since`, oldest first.
pub fn friction_of(project: &str, pw: &ProjectWorkflow, since: i64) -> Res<Vec<Value>> {
    let mut rows = find("friction", &json!({"project": project, "at": {">=": since}}))?;
    rows.retain(|r| of_workflow(r, pw));
    rows.sort_by_key(|r| r["at"].as_i64().unwrap_or_default());
    Ok(rows)
}

/// How long tasks stayed in each place: the spells that ended since `since`, in seconds.
pub fn times(project: &str, pw: &ProjectWorkflow, since: i64) -> Res<BTreeMap<String, Vec<i64>>> {
    let mut out: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for spell in find("spells", &json!({"project": project, "ended": {">=": since}}))? {
        if !of_workflow(&spell, pw) {
            continue;
        }
        let (Some(place), Some(entered), Some(left)) =
            (s(&spell, "place"), spell["entered"].as_i64(), spell["ended"].as_i64())
        else {
            continue;
        };
        out.entry(place.to_owned()).or_default().push((left - entered).max(0));
    }
    Ok(out)
}

/// What agents used per place of the workflow since `since`; none when the person may not see it.
pub fn usage(project: &str, pw: &ProjectWorkflow, since: i64) -> BTreeMap<String, TokenUsage> {
    let path = format!("/projects/{project}/usage?by=place&workflow={}&since={since}", pw.id);
    let Ok(Value::Array(rows)) = call_api("GET", &path, None) else {
        return BTreeMap::new();
    };
    rows.into_iter()
        .filter_map(|r| {
            Some((
                s(&r, "key")?.to_owned(),
                serde_json::from_value(r["usage"].clone()).ok()?,
            ))
        })
        .collect()
}

/// A place key (`state` or `state:stage`) in words.
pub fn place_name(workflow: &Workflow, place: &str) -> String {
    let (state, stage) = place.split_once(':').map_or((place, None), |(a, b)| (a, Some(b)));
    workflow.place_name(state, stage)
}

/// The middle value (the lower of the two middle ones for an even count).
pub fn median(mut values: Vec<i64>) -> Option<i64> {
    values.sort_unstable();
    values.get(values.len().saturating_sub(1) / 2).copied()
}

/// A place's friction while it's summed up: weighted, by kind, its tasks.
#[derive(Default)]
struct Tally {
    total: i64,
    kinds: BTreeMap<String, i64>,
    /// The tasks it happened on: their numbers and ids.
    tasks: Vec<(i64, String)>,
}

fn tally(rows: &[Value]) -> BTreeMap<String, Tally> {
    let mut places: BTreeMap<String, Tally> = BTreeMap::new();
    for f in rows {
        let (Some(place), Some(kind)) = (s(f, "place"), s(f, "kind")) else {
            continue;
        };
        let t = places.entry(place.to_owned()).or_default();
        t.total += kinds::weight(kind);
        *t.kinds.entry(kind.to_owned()).or_default() += 1;
        if let (Some(n), Some(id)) = (f["number"].as_i64(), s(f, "task"))
            && !t.tasks.iter().any(|(m, _)| *m == n)
        {
            t.tasks.push((n, id.to_owned()));
        }
    }
    places
}

fn kinds_json(kinds: &BTreeMap<String, i64>) -> Value {
    let mut list: Vec<(&String, &i64)> = kinds.iter().collect();
    list.sort_by_key(|(k, n)| std::cmp::Reverse(kinds::weight(k) * **n));
    list.into_iter()
        .map(|(k, n)| json!({"kind": k, "label": kinds::label(k), "count": n}))
        .collect()
}

/// A workflow's health over the last `days`: by place, the most held up first.
fn friction(project: &str, which: Option<&str>, days: i64) -> Res<Value> {
    let pw = pick(project, which)?;
    let workflow = &pw.workflow;
    let since = now() - days * 86_400;
    let rows = friction_of(project, &pw, since)?;
    let mut places = tally(&rows);
    let mut times = times(project, &pw, since)?;
    let usage = usage(project, &pw, since);
    for place in times.keys().chain(usage.keys()) {
        places.entry(place.clone()).or_default();
    }
    let mut total_usage = TokenUsage::default();
    for u in usage.values() {
        total_usage.add(u);
    }
    // In the workflow's order, for places without friction.
    let order = |place: &str| {
        let state = place.split(':').next().unwrap_or(place);
        workflow.states.iter().position(|s| s.id == state).unwrap_or(usize::MAX)
    };
    let mut list: Vec<Value> = places
        .into_iter()
        .map(|(place, t)| {
            let spells = times.remove(&place).unwrap_or_default();
            json!({
                "place": place,
                "name": place_name(workflow, &place),
                "order": order(&place),
                "total": t.total,
                "kinds": kinds_json(&t.kinds),
                "tasks": t.tasks.iter().map(|(n, id)| json!({"number": n, "id": id})).collect::<Vec<_>>(),
                "spells": spells.len(),
                "median_secs": median(spells),
                "usage": usage.get(&place).copied().unwrap_or_default(),
            })
        })
        .collect();
    list.sort_by(|a, b| {
        b["total"]
            .as_i64()
            .cmp(&a["total"].as_i64())
            .then_with(|| a["order"].as_u64().cmp(&b["order"].as_u64()))
    });
    let recent: Vec<Value> = rows
        .iter()
        .rev()
        .take(RECENT)
        .map(|f| {
            let place = s(f, "place").unwrap_or("");
            let kind = s(f, "kind").unwrap_or("");
            json!({
                "task": f["task"], "task_number": f["number"], "task_title": f["title"], "place": place,
                "place_name": place_name(workflow, place), "kind": kind, "label": kinds::label(kind),
                "detail": f["detail"], "at": f["at"],
            })
        })
        .collect();
    Ok(json!({
        "workflow_id": pw.id,
        "workflow_name": workflow.name,
        "days": days,
        "places": list,
        "recent": recent,
        "usage_total": total_usage,
    }))
}

/// Every workflow's friction in the projects the person sees, the most held up first.
fn across(days: i64) -> Res<Value> {
    let since = now() - days * 86_400;
    let projects = call_api("GET", "/projects", None)?;
    let mut out = Vec::new();
    for p in projects.as_array().cloned().unwrap_or_default() {
        let Some(project) = s(&p, "id") else { continue };
        let Ok(all) = workflows(project) else { continue };
        let mut total = 0;
        let mut cost = 0.0;
        let mut flows = Vec::new();
        for pw in &all {
            let places = tally(&friction_of(project, pw, since)?);
            for u in usage(project, pw, since).values() {
                cost += u.cost_usd;
            }
            let mut held: Vec<(String, Tally)> = places.into_iter().collect();
            held.sort_by_key(|(_, t)| std::cmp::Reverse(t.total));
            let weight: i64 = held.iter().map(|(_, t)| t.total).sum();
            total += weight;
            if held.is_empty() {
                continue;
            }
            let summary: Vec<String> = held
                .iter()
                .take(3)
                .map(|(place, t)| {
                    let kinds = kinds_json(&t.kinds);
                    let words: Vec<String> = kinds
                        .as_array()
                        .into_iter()
                        .flatten()
                        .take(2)
                        .map(|k| format!("{}× {}", k["count"], k["label"].as_str().unwrap_or("")))
                        .collect();
                    format!("{}: {}", place_name(&pw.workflow, place), words.join(" · "))
                })
                .collect();
            flows.push(json!({
                "id": pw.id, "name": pw.workflow.name, "total": weight, "summary": summary.join(" · "),
            }));
        }
        out.push(json!({
            "id": project, "name": p["name"], "slug": p["slug"], "total": total,
            "cost_usd": cost, "workflows": flows,
        }));
    }
    out.sort_by(|a, b| b["total"].as_i64().cmp(&a["total"].as_i64()));
    Ok(json!({ "days": days, "projects": out }))
}
