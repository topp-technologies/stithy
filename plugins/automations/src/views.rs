//! What the page asks, as the person looking: the paths it uses
//! (`/projects/<project>/automations…`, `/automations/<id>…`,
//! `/automation-runs/<id>/…`), and what other plugins ask (`request`).

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Value, json};
use stithy_core::flow::{Flow, name as node_name};
use stithy_core::workflow::Step as Kind;

use crate::bindings::stithy::plugin::{api, people, tables, timers};
use crate::check;
use crate::engine::{self, Cause};
use crate::model::{Run, RunState, Step, Stored, TriggerState, TriggerStates};
use crate::triggers::{self, hash, schedule_timer};
use crate::{Res, find_by, now, one, s};

/// How many runs the history shows.
const HISTORY: usize = 30;

/// Who looks, and where.
pub struct Viewer {
    pub project: String,
    pub person: String,
    pub username: String,
    /// Whether they manage the project.
    pub manages: bool,
}

impl Viewer {
    fn may_change(&self, stored: &Stored) -> bool {
        self.manages || stored.created_by == self.person
    }
}

pub fn call(req: &Value) -> Res<Value> {
    let ctx = req.get("context").cloned().unwrap_or_default();
    let viewer = ctx.get("viewer").cloned().unwrap_or_default();
    let who = Viewer {
        project: s(&ctx, "project")
            .ok_or("automations' views are a project's")?
            .to_owned(),
        person: s(&viewer, "id").ok_or("nobody is looking")?.to_owned(),
        username: s(&viewer, "username").unwrap_or("someone").to_owned(),
        manages: viewer.get("manages").and_then(Value::as_bool).unwrap_or(false),
    };
    let args = req.get("args").cloned().unwrap_or_default();
    match s(req, "name").unwrap_or("") {
        "api" => {
            let method = s(&args, "method").unwrap_or("GET").to_uppercase();
            let path = s(&args, "path").ok_or("which path?")?;
            let body = args.get("body").cloned().unwrap_or(Value::Null);
            route(&who, &method, path, body)
        }
        // Beside the assistant: whether a proposal waits (its badge).
        "proposed" => Ok(json!(u8::from(proposal(&who.project)?.is_some()))),
        other => Err(format!("automations' views don't call “{other}”")),
    }
}

/// An automation from the marketplace, added paused to the project picked:
/// its triggers start nothing until someone looks at it and turns it on.
pub fn catalog_item(req: &Value) -> Res<Value> {
    if s(req, "category") != Some("automation") {
        return Err("automations takes only automations".into());
    }
    let person = req.get("person").cloned().unwrap_or_default();
    let who = Viewer {
        project: s(req, "project").ok_or("which project?")?.to_owned(),
        person: s(&person, "id").ok_or("whose?")?.to_owned(),
        username: s(&person, "username").unwrap_or("someone").to_owned(),
        manages: person.get("manages").and_then(Value::as_bool).unwrap_or(false),
    };
    let item = req.get("item").cloned().unwrap_or_default();
    let flow: Flow =
        serde_json::from_value(item.get("flow").cloned().unwrap_or_default()).map_err(|e| format!("its flow: {e}"))?;
    let name = s(req, "name")
        .or_else(|| s(&item, "name"))
        .unwrap_or("Automation")
        .to_owned();
    let saved = create(
        &who,
        Save {
            name,
            enabled: false,
            flow,
            options: Value::Null,
        },
    )?;
    let id = saved["automation"]["id"].as_str().unwrap_or_default();
    Ok(json!({"link": format!("/p/{}/views/automations/automations?at={id}", who.project)}))
}

/// One of its automations as an item of its category, for the team
/// library: its triggers and steps, without what belongs to its project,
/// and in words. Only one the person sees.
pub fn catalog_export(req: &Value) -> Res<Value> {
    if s(req, "category") != Some("automation") {
        return Err("automations gives only automations".into());
    }
    let person = req.pointer("/person/id").and_then(Value::as_str).ok_or("whose?")?;
    let stored = Stored::get(s(req, "id").ok_or("which automation?")?)?
        .filter(|a| projects_of(person).contains(&a.project))
        .ok_or("that automation isn't there")?;
    let summary = summary(&stored.flow);
    Ok(json!({"name": stored.name, "summary": summary, "item": {"flow": check::portable(stored.flow)}}))
}

/// In words, for the team library's list: "A webhook: starts an agent, then creates a task".
fn summary(flow: &Flow) -> String {
    let when: Vec<String> = flow
        .triggers()
        .map(|(_, t)| match t {
            Kind::Schedule { cron } => format!("On a schedule ({cron})"),
            Kind::Issue { labels, .. } if !labels.is_empty() => {
                format!("An issue on the tracker labelled {}", labels.join(" or "))
            }
            Kind::BranchPushed { branch, .. } => format!("A push to {branch}"),
            Kind::Tag { pattern, .. } => format!("A tag {pattern}"),
            other => other.describe().into(),
        })
        .collect();
    let what: Vec<&str> = flow
        .in_order()
        .into_iter()
        .filter(|n| n.step.trigger().is_none())
        .map(|n| match &n.step {
            Kind::CreateTask { .. } => "creates a task",
            Kind::StartSession { .. } => "starts an agent",
            Kind::RunCommand { .. } => "runs a command",
            Kind::AskAssistant { .. } => "asks the board assistant",
            Kind::If { .. } => "checks",
            _ => "does something",
        })
        .collect();
    format!("{}: {}", when.join(" or "), what.join(", then "))
}

fn body_of<T: for<'de> Deserialize<'de>>(body: Value) -> Res<T> {
    serde_json::from_value(body).map_err(|e| format!("the request: {e}"))
}

fn route(who: &Viewer, method: &str, path: &str, body: Value) -> Res<Value> {
    let path = path.split_once('?').map_or(path, |(p, _)| p);
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (method, parts.as_slice()) {
        (_, ["projects", p, ..]) if *p != who.project => Err("that is another project's".into()),
        ("GET", ["projects", _, "automations"]) => list(who),
        ("POST", ["projects", _, "automations"]) => create(who, body_of(body)?),
        ("GET", ["projects", _, "automations", "fields"]) => Ok(fields(who)),
        // What other plugins add to the page itself (their panels' "*").
        ("GET", ["projects", _, "automations", "panels"]) => {
            Ok(panels(who, &[]).remove("*").unwrap_or_else(|| json!([])))
        }
        ("GET", ["projects", _, "automations", "proposal"]) => Ok(proposal(&who.project)?.unwrap_or(Value::Null)),
        ("DELETE", ["projects", _, "automations", "proposal"]) => {
            crate::tools::discarded(&who.project)?;
            Ok(Value::Null)
        }
        ("POST", ["projects", _, "automations", "proposal", "reply"]) => {
            crate::tools::reply(&who.project, s(&body, "text").unwrap_or(""))?;
            Ok(Value::Null)
        }
        ("POST", ["projects", _, "automations", "proposal", "saved"]) => {
            crate::tools::saved(&who.project, s(&body, "automation_id").ok_or("which automation?")?)?;
            Ok(Value::Null)
        }
        ("PUT", ["automations", id]) => change(who, id, body_of(body)?),
        ("DELETE", ["automations", id]) => remove(who, id),
        ("POST", ["automations", id, "run"]) => run_now(who, id, body),
        ("GET", ["automations", id, "runs"]) => runs(who, id),
        ("POST", ["automations", id, "token"]) => new_token(who, id),
        ("POST", ["automation-runs", id, what @ ("approve" | "decline")]) => answer_approval(who, id, what),
        _ => Err(format!("automations has no {method} {path}")),
    }
}

/// What the editor sends.
#[derive(Debug, Deserialize)]
pub struct Save {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub flow: Flow,
    #[serde(default)]
    pub options: Value,
}

fn yes() -> bool {
    true
}

/// An automation the person may see, in their project.
fn load(who: &Viewer, id: &str) -> Res<Stored> {
    Stored::get(id)?
        .filter(|a| a.project == who.project)
        .ok_or_else(|| "that automation isn't there".to_owned())
}

fn changeable(who: &Viewer, id: &str) -> Res<Stored> {
    let stored = load(who, id)?;
    if !who.may_change(&stored) {
        return Err("only its author and the project's owners change it".into());
    }
    Ok(stored)
}

/// What its team part, then the plugins implementing `may_save`, say of
/// saving it with these options: asked for every change but pausing, as an
/// option (whom it runs as) may limit who changes the rest.
fn may_save(who: &Viewer, options: &Value, before: Option<&Value>) -> Res<()> {
    let none = |o: &Value| o.is_null() || o.as_object().is_some_and(|o| o.is_empty());
    if none(options) && before.is_none_or(none) {
        return Ok(());
    }
    let request = json!({
        "project": who.project, "person": who.person, "manages": who.manages,
        "options": options, "before": before,
    });
    crate::team::may_save(&request)?;
    for (_, answer) in crate::others("may_save", &request) {
        answer?;
    }
    Ok(())
}

/// Notes who wrote each command of the flow: kept as it was, it stays its
/// author's; new or changed, it is `by`'s.
fn stamp_authors(flow: &mut Flow, before: Option<&Stored>, by: &str) {
    let by_id = serde_json::from_value(json!(by)).ok();
    for node in &mut flow.nodes {
        let Kind::RunCommand { command, author, .. } = &mut node.step else {
            continue;
        };
        let kept = before.and_then(|b| match b.flow.node(&node.id).map(|n| &n.step) {
            Some(Kind::RunCommand {
                command: was,
                author: was_by,
                ..
            }) if was == command => Some(was_by.or_else(|| serde_json::from_value(json!(b.created_by)).ok())),
            _ => None,
        });
        *author = kept.flatten().or(by_id);
    }
}

/// What the flow's triggers keep: a webhook its token (a new one gets one,
/// shown once), a push trigger the head it saw while its branch stays, a
/// schedule when it last fired.
fn trigger_states(flow: &Flow, old: Option<(&Flow, &TriggerStates)>) -> Res<(TriggerStates, Option<String>)> {
    let mut states = TriggerStates::default();
    let mut token = None;
    for (node, trigger) in flow.triggers() {
        let was = old.and_then(|(f, st)| {
            let same_trigger = f.node(&node.id).is_some_and(|n| n.step == node.step);
            Some((same_trigger, st.nodes.get(&node.id)?.clone()))
        });
        let at = match trigger {
            Kind::Webhook => match was.and_then(|(_, w)| w.token_hash) {
                Some(hashed) => TriggerState {
                    token_hash: Some(hashed),
                    ..TriggerState::default()
                },
                None => {
                    let new = random_token()?;
                    let hashed = hash(&new);
                    token = Some(new);
                    TriggerState {
                        token_hash: Some(hashed),
                        ..TriggerState::default()
                    }
                }
            },
            Kind::BranchPushed { .. } => TriggerState {
                head: was.filter(|(same, _)| *same).and_then(|(_, w)| w.head),
                ..TriggerState::default()
            },
            Kind::Schedule { .. } => TriggerState {
                fired_at: was.and_then(|(_, w)| w.fired_at),
                ..TriggerState::default()
            },
            // What it saw stays while it watches the same.
            Kind::Checks { .. } | Kind::Tag { .. } => match was.filter(|(same, _)| *same) {
                Some((_, w)) => TriggerState {
                    head: w.head,
                    checks: w.checks,
                    tags: w.tags,
                    ..TriggerState::default()
                },
                None => TriggerState::default(),
            },
            _ => TriggerState::default(),
        };
        states.nodes.insert(node.id.clone(), at);
    }
    Ok((states, token))
}

fn random_token() -> Res<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| format!("no randomness: {e}"))?;
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        for shift in [18, 12, 6, 0] {
            out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
        }
    }
    Ok(out)
}

fn checked(who: &Viewer, save: &mut Save, id: Option<&str>) -> Res<()> {
    check::save(&save.name, save.enabled, &save.flow)?;
    check::finished(&who.project, id, &save.flow)?;
    engine::prepared(&who.project, &mut save.flow)
}

fn create(who: &Viewer, mut save: Save) -> Res<Value> {
    checked(who, &mut save, None)?;
    may_save(who, &save.options, None)?;
    stamp_authors(&mut save.flow, None, &who.person);
    let (mut states, token) = trigger_states(&save.flow, None)?;
    // A new schedule counts from now.
    let at = now();
    for (node, trigger) in save.flow.triggers() {
        if matches!(trigger, Kind::Schedule { .. }) {
            states.nodes.entry(node.id.clone()).or_default().fired_at = Some(at);
        }
    }
    let row = json!({
        "project": who.project, "name": save.name.trim(), "enabled": save.enabled, "flow": save.flow,
        "states": states, "options": save.options, "created_by": who.person, "created_at": at, "updated_at": at,
    });
    let id = tables::insert("automations", &row.to_string())?;
    let stored = Stored::get(&id)?.ok_or("the automation went missing")?;
    triggers::set_timers(&stored, None)?;
    engine::changed(&who.project);
    Ok(json!({"automation": view(who, &stored)?, "token": token}))
}

fn change(who: &Viewer, id: &str, mut save: Save) -> Res<Value> {
    let before = changeable(who, id)?;
    // Only switched on or off: nothing else is checked again.
    let only_switched = save.name.trim() == before.name && save.options == before.options && {
        let mut a = save.flow.clone();
        let mut b = before.flow.clone();
        stamp_authors(&mut a, None, "");
        stamp_authors(&mut b, None, "");
        a == b
    };
    if only_switched {
        save.flow = before.flow.clone();
    } else {
        checked(who, &mut save, Some(id))?;
        may_save(who, &save.options, Some(&before.options))?;
        stamp_authors(&mut save.flow, Some(&before), &who.person);
    }
    // Paused or resumed, a push trigger forgets the head it saw: pushes
    // while it was off don't run, the first look after only notes it.
    let mut old_states = before.states.clone();
    if !(before.enabled && save.enabled) {
        for at in old_states.nodes.values_mut() {
            at.head = None;
        }
    }
    let (mut states, token) = trigger_states(&save.flow, Some((&before.flow, &old_states)))?;
    let at = now();
    for (node, trigger) in save.flow.triggers() {
        if matches!(trigger, Kind::Schedule { .. }) {
            states
                .nodes
                .entry(node.id.clone())
                .or_default()
                .fired_at
                .get_or_insert(at);
        }
    }
    let set = json!({
        "name": save.name.trim(), "enabled": save.enabled, "flow": save.flow, "states": states,
        "options": save.options, "updated_at": at,
    });
    tables::update("automations", &json!({"id": id}).to_string(), &set.to_string())?;
    let stored = Stored::get(id)?.ok_or("the automation went missing")?;
    triggers::set_timers(&stored, Some(&before))?;
    engine::changed(&who.project);
    Ok(json!({"automation": view(who, &stored)?, "token": token}))
}

fn remove(who: &Viewer, id: &str) -> Res<Value> {
    let stored = changeable(who, id)?;
    triggers::cancel_timers(&stored);
    let runs: Vec<String> = crate::find("runs", &json!({"automation": id}))?
        .iter()
        .filter_map(|r| s(r, "id").map(str::to_owned))
        .collect();
    tables::delete("steps", &json!({"run": {"in": runs}}).to_string())?;
    tables::delete("runs", &json!({"automation": id}).to_string())?;
    tables::delete("running", &json!({"automation": id}).to_string())?;
    tables::delete("automations", &json!({"id": id}).to_string())?;
    engine::changed(&who.project);
    Ok(Value::Null)
}

fn run_now(who: &Viewer, id: &str, body: Value) -> Res<Value> {
    let stored = changeable(who, id)?;
    let flow = &stored.flow;
    let trigger = match s(&body, "trigger") {
        Some(t) if flow.triggers().any(|(n, _)| n.id == t) => t.to_owned(),
        Some(_) => return Err("no such trigger".into()),
        None => flow
            .triggers()
            .next()
            .map(|(n, _)| n.id.clone())
            .ok_or("it has no trigger")?,
    };
    let input = s(&body, "input").unwrap_or("").to_owned();
    if let Some((_, Kind::Manual { ask: Some(ask) })) = flow.triggers().find(|(n, _)| n.id == trigger)
        && !ask.trim().is_empty()
        && input.trim().is_empty()
    {
        return Err(format!("it asks for “{}”: fill it in", ask.trim()));
    }
    let label = match flow.triggers().find(|(n, _)| n.id == trigger) {
        Some((node, _)) if flow.triggers().count() > 1 => {
            format!("Run now by {} as “{}”", who.username, node_name(node))
        }
        _ => format!("Run now by {}", who.username),
    };
    let cause = Cause {
        label,
        input,
        task: None,
        by: Some(who.person.clone()),
        trigger,
    };
    let run = engine::start(&stored, cause)?;
    run_view(Run::get(&run.id)?.unwrap_or(run), Some(&stored.flow))
}

fn runs(who: &Viewer, id: &str) -> Res<Value> {
    let stored = load(who, id)?;
    let runs = Run::of(id, HISTORY)?;
    let out: Res<Vec<Value>> = runs.into_iter().map(|r| run_view(r, Some(&stored.flow))).collect();
    Ok(json!(out?))
}

fn new_token(who: &Viewer, id: &str) -> Res<Value> {
    let stored = changeable(who, id)?;
    let Some((node, _)) = stored.flow.triggers().find(|(_, t)| matches!(t, Kind::Webhook)) else {
        return Err("only a webhook has a token".into());
    };
    let mut states = stored.states.clone();
    states.nodes.remove(&node.id);
    let (states, token) = trigger_states(&stored.flow, Some((&stored.flow, &states)))?;
    tables::update(
        "automations",
        &json!({"id": id}).to_string(),
        &json!({"states": states, "updated_at": now()}).to_string(),
    )?;
    let stored = Stored::get(id)?.ok_or("the automation went missing")?;
    engine::changed(&who.project);
    Ok(json!({"automation": view(who, &stored)?, "token": token}))
}

fn answer_approval(who: &Viewer, id: &str, what: &str) -> Res<Value> {
    let run = Run::get(id)?
        .filter(|r| r.project == who.project)
        .ok_or("that run isn't there")?;
    let stored = load(who, &run.automation)?;
    if run.state != RunState::Approval {
        return Err("the run doesn't wait for approval".into());
    }
    // Who may answer: whom the build asked, its author and the project's owners.
    if !who.may_change(&stored) {
        return Err("only its author and the project's owners answer it".into());
    }
    let run = if what == "approve" {
        engine::approve(&stored, run, &who.username)?
    } else {
        engine::decline(&stored, run, format!("Declined by {}.", who.username))?
    };
    run_view(run, Some(&stored.flow))
}

/// A run with its steps, as the history shows it.
pub fn run_view(run: Run, flow: Option<&Flow>) -> Res<Value> {
    let mut steps = Step::of(&run.id)?;
    // A running step's agent, as soon as it started: the page shows when it waits for someone.
    for st in &mut steps {
        if let (Some(handle), "running", None) = (&st.handle, st.state.as_str(), &st.session) {
            st.session = progress(handle).and_then(|(session, _)| session);
        }
    }
    let session = run.session.clone().or_else(|| {
        steps
            .iter()
            .rev()
            .find(|st| st.state == "running")
            .and_then(|st| st.session.clone())
    });
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|st| {
            let label = flow
                .and_then(|f| f.node(&st.node))
                .map_or_else(|| "A step since removed".to_owned(), node_name);
            let outcome = matches!(st.state.as_str(), "done" | "failed" | "yes" | "no").then_some(st.state.clone());
            json!({
                "id": st.id, "node_id": st.node, "label": label, "outcome": outcome,
                "started_at": st.started_at, "ended_at": st.ended_at, "task_id": st.task, "session_id": st.session,
                "output": st.output, "log": st.log, "error": st.error, "cost_usd": st.cost_usd,
            })
        })
        .collect();
    Ok(json!({
        "id": run.id, "cause": run.cause, "state": run.state, "started_at": run.started_at,
        "ended_at": run.ended_at, "task_id": run.task, "session_id": session, "log": run.log,
        "error": run.error, "cost_usd": run.cost_usd, "trigger_node": run.trigger_node,
        "input": run.input.filter(|i| !i.trim().is_empty()), "steps": steps,
    }))
}

/// The people by id, for "made by" and "runs as": the project's, and the
/// server's (a service account isn't the project's).
fn people(project: &str) -> Vec<Value> {
    let list = |path: &str| -> Vec<Value> {
        api::request("GET", path, None)
            .ok()
            .filter(|a| a.status < 300)
            .and_then(|a| serde_json::from_str::<Value>(&a.body).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
    };
    let mut out = list(&format!("/projects/{project}/people"));
    out.extend(list("/users"));
    out
}

fn names(project: &str) -> HashMap<String, String> {
    people(project)
        .iter()
        .filter_map(|p| {
            let id = s(p, "id")?.to_owned();
            let name = s(p, "display_name").or_else(|| s(p, "username"))?.to_owned();
            Some((id, name))
        })
        .collect()
}

fn usernames(project: &str) -> HashMap<String, String> {
    people(project)
        .iter()
        .filter_map(|p| Some((s(p, "id")?.to_owned(), s(p, "username")?.to_owned())))
        .collect()
}

/// The project's automations, as the page lists them.
fn list(who: &Viewer) -> Res<Value> {
    let all = Stored::of_project(&who.project)?;
    let (display, user) = (names(&who.project), usernames(&who.project));
    let ids: Vec<&str> = all.iter().map(|a| a.id.as_str()).collect();
    let panels = panels(who, &ids);
    let out: Res<Vec<Value>> = all
        .iter()
        .map(|a| {
            let mut v = view_with(who, a, &display, &user)?;
            v["panels"] = panels.get(&a.id).cloned().unwrap_or_else(|| json!([]));
            Ok(v)
        })
        .collect();
    Ok(json!(out?))
}

/// The options its team part and other plugins add to the editor.
fn fields(who: &Viewer) -> Value {
    let request = json!({"project": who.project, "person": who.person, "manages": who.manages});
    let mut out = Vec::new();
    let answers = std::iter::once(Ok(crate::team::fields(&request)))
        .chain(crate::others("fields", &request).into_iter().map(|(_, a)| a));
    for answer in answers {
        let Ok(Value::Array(list)) = answer else {
            continue;
        };
        out.extend(
            list.into_iter()
                .filter(|f| f.get("key").and_then(Value::as_str).is_some()),
        );
    }
    json!(out)
}

/// What its team part and other plugins add to automations, batched.
fn panels(who: &Viewer, ids: &[&str]) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    let request = json!({"project": who.project, "person": who.person, "automations": ids});
    let answers = std::iter::once(crate::team::panels(&who.project, &request))
        .chain(crate::others("panels", &request).into_iter().map(|(_, a)| a));
    for answer in answers {
        let Ok(Value::Object(map)) = answer else {
            continue;
        };
        for (id, list) in map {
            if let (Value::Array(add), Value::Array(have)) = (list, out.entry(id).or_insert_with(|| json!([]))) {
                have.extend(add);
            }
        }
    }
    out
}

fn view(who: &Viewer, stored: &Stored) -> Res<Value> {
    view_with(who, stored, &names(&who.project), &usernames(&who.project))
}

/// An automation, as the page shows it.
fn view_with(
    who: &Viewer,
    stored: &Stored,
    display: &HashMap<String, String>,
    user: &HashMap<String, String>,
) -> Res<Value> {
    let runs = Run::of(&stored.id, 10)?;
    // Skipped ones only say another still ran: that one is the last run.
    let last = runs
        .iter()
        .find(|r| r.state != RunState::Skipped)
        .or(runs.first())
        .cloned()
        .map(|r| run_view(r, Some(&stored.flow)))
        .transpose()?;
    let mut next_run: Option<i64> = None;
    let mut scheduled = false;
    for (node, trigger) in stored.flow.triggers() {
        if !matches!(trigger, Kind::Schedule { .. }) {
            continue;
        }
        scheduled = true;
        if stored.enabled
            && let Some(next) = timers::next(&schedule_timer(&stored.id, &node.id))
        {
            next_run = Some(next_run.map_or(next, |n: i64| n.min(next)));
        }
    }
    let first_command = stored.flow.actions().find_map(|(_, a)| match a {
        Kind::RunCommand { author, .. } => Some(author.map_or_else(|| stored.created_by.clone(), |a| a.to_string())),
        _ => None,
    });
    let runs_as = engine::runs_as(stored)
        .or(first_command)
        .map(|id| display.get(&id).cloned().unwrap_or_else(|| "someone gone".into()));
    let mut examples = serde_json::Map::new();
    for (node, action) in stored.flow.actions() {
        let text = match action {
            Kind::CreateTask { title, .. } => title,
            Kind::StartSession { prompt, .. } | Kind::AskAssistant { prompt } => prompt,
            Kind::RunCommand { command, .. } => command,
            Kind::If { value, .. } => value,
            _ => continue,
        };
        let context = json!({"example": true, "values": {"automation.name": stored.name}});
        let filled = crate::bindings::stithy::plugin::steps::fill(&stored.project, text, &context.to_string())
            .unwrap_or_else(|_| text.clone());
        examples.insert(node.id.clone(), Value::String(filled));
    }
    Ok(json!({
        "id": stored.id, "project_id": stored.project, "name": stored.name, "enabled": stored.enabled,
        "flow": stored.flow,
        "created_by": user.get(&stored.created_by).map_or_else(|| "someone".into(), |u| format!("user:{u}")),
        "created_at": stored.created_at, "updated_at": stored.updated_at,
        "next_run": next_run, "zone": scheduled.then(timers::zone),
        "examples": examples, "last_run": last, "can_change": who.may_change(stored),
        "runs_as": runs_as, "options": stored.options,
    }))
}

/// The proposal the assistant left, for a person to open in the editor.
pub fn proposal(project: &str) -> Res<Option<Value>> {
    Ok(one("proposals", &json!({"project": project}))?.map(|p| {
        json!({
            "automation_id": p.get("automation").filter(|a| !a.is_null()), "name": p.get("name"),
            "summary": p.get("summary"), "flow": p.get("flow"), "created_at": p.get("created_at"),
            "session_id": p.get("session").filter(|s| !s.is_null()),
        })
    }))
}

/// What other plugins ask (`hooks.send`), as the person of their call.
pub fn request(req: &Value) -> Res<Value> {
    let body = req.get("request").cloned().unwrap_or_default();
    let person = s(req, "person");
    match s(req, "name").unwrap_or("") {
        "runs" => {
            let person = person.ok_or("runs are listed for someone")?;
            let limit = body.get("limit").and_then(Value::as_u64).unwrap_or(50).min(200) as usize;
            let rows = find_by("runs", &json!({}), Some("-started_at"), Some(limit * 4))?;
            let mut out = Vec::new();
            let mut seen: HashMap<String, Option<Stored>> = HashMap::new();
            let sees = projects_of(person);
            for row in rows {
                let run: Run = serde_json::from_value(row).map_err(|e| e.to_string())?;
                let stored = seen
                    .entry(run.automation.clone())
                    .or_insert_with(|| Stored::get(&run.automation).ok().flatten())
                    .clone();
                let Some(stored) = stored else { continue };
                // Only projects the person sees.
                if !sees.contains(&stored.project) {
                    continue;
                }
                let flow = stored.flow.clone();
                out.push(json!({"run": run_view(run, Some(&flow))?, "automation": {"id": stored.id, "name": stored.name}, "project": stored.project}));
                if out.len() >= limit {
                    break;
                }
            }
            Ok(json!(out))
        }
        "running" => {
            let mut out = Vec::new();
            for run in Run::in_state(RunState::Running)? {
                let Some(stored) = Stored::get(&run.automation)? else {
                    continue;
                };
                let sessions: Vec<String> = Step::of(&run.id)?
                    .into_iter()
                    .filter(|st| st.state == "running")
                    .filter_map(|st| st.session)
                    .collect();
                out.push(json!({
                    "run": run.id, "automation": stored.brief(), "project": stored.project,
                    "sessions": sessions, "started_at": run.started_at,
                }));
            }
            Ok(json!(out))
        }
        "stop" => {
            let run = Run::get(s(&body, "run").ok_or("which run?")?)?.ok_or("that run isn't there")?;
            if run.state == RunState::Running {
                let error = s(&body, "error").unwrap_or("Stopped.").to_owned();
                engine::finish(run, RunState::Failed, Some(error))?;
            }
            Ok(Value::Null)
        }
        "automation" => {
            let stored =
                Stored::get(s(&body, "id").ok_or("which automation?")?)?.ok_or("that automation isn't there")?;
            Ok(stored.brief())
        }
        "spent" => {
            let id = s(&body, "automation").ok_or("which automation?")?;
            let since = body.get("since").and_then(Value::as_i64).unwrap_or(0);
            Ok(json!(spent_since(id, since)?))
        }
        other => Err(format!("automations answers no request “{other}”")),
    }
}

/// The projects a person sees (none when Stithy doesn't say).
fn projects_of(person: &str) -> std::collections::HashSet<String> {
    let Ok(answer) = people::request_as(person, "GET", "/projects", None) else {
        return Default::default();
    };
    if answer.status >= 300 {
        return Default::default();
    }
    let list: Vec<Value> = serde_json::from_str(&answer.body).unwrap_or_default();
    list.iter()
        .filter_map(|p| p["id"].as_str().map(str::to_owned))
        .collect()
}

/// How a running step goes: its agent, and what it spent so far.
fn progress(handle: &str) -> Option<(Option<String>, f64)> {
    let p: Value = serde_json::from_str(&crate::bindings::stithy::plugin::steps::progress(handle)?).ok()?;
    Some((
        p["session"].as_str().map(str::to_owned),
        p["cost_usd"].as_f64().unwrap_or(0.0),
    ))
}

/// What an automation's runs spent since a time, in US dollars: those that
/// ended, and what the agents of those still running spent so far.
pub fn spent_since(automation: &str, since: i64) -> Res<f64> {
    let rows = find_by(
        "runs",
        &json!({"automation": automation, "started_at": {">=": since}}),
        None,
        None,
    )?;
    let mut total = 0.0;
    for row in rows {
        let run: Run = serde_json::from_value(row).map_err(|e| e.to_string())?;
        if run.state != RunState::Running {
            total += run.cost_usd.unwrap_or(0.0);
            continue;
        }
        for step in Step::of(&run.id)? {
            total += match (&step.handle, step.state.as_str()) {
                (Some(handle), "running") => progress(handle).map_or(0.0, |(_, cost)| cost),
                _ => step.cost_usd.unwrap_or(0.0),
            };
        }
    }
    Ok(total)
}
