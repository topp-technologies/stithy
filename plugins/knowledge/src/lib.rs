//! Knowledge, as a plugin that comes with Stithy: what a project's tasks
//! learned, kept as short facts with where each came from. Agents propose
//! entries (their task uses them at once) and read them through their tools;
//! a person accepts them for every task; answers people give are entries of
//! their own; Stithy checks the sources and says when one changed.
//!
//! Everything it does is one `call(op, request)` (the `app` world):
//! `tool` (knowledge_search, _get, _propose, _dispute), `view` (its pages'
//! API, as the person looking), `agent-context` (what an agent starts with),
//! `event` (`question.answered`, `project.removed`) and `timer` (capturing new sources, the
//! hourly check).

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../crates/plugin-host/wit", world: "app" });

    use super::Knowledge;
    export!(Knowledge);
}

mod freshness;
mod model;
mod service;
mod store;
mod team;
mod views;

use bindings::stithy::plugin::{log, timers};
use serde_json::{Value, json};

use model::{Input, Source};
use service::{Agent, Proposed, Reader, TaskWords};

struct Knowledge;

/// The time now, in seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn warn(message: &str) {
    log::log(log::Level::Warn, message);
}

pub fn debug(message: &str) {
    log::log(log::Level::Debug, message);
}

pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty())
}

impl bindings::Guest for Knowledge {
    fn call(op: String, request: String) -> Result<String, String> {
        let req: Value = serde_json::from_str(&request).map_err(|e| format!("the request isn't JSON: {e}"))?;
        team::keep_tidying();
        match op.as_str() {
            "tool" => tool(&req),
            // An entry's audience and shares, the reviewers and the record of reads.
            "view"
                if matches!(
                    req.pointer("/context/view").and_then(Value::as_str),
                    Some("entry" | "team")
                ) =>
            {
                team::views::call(&req).map(|v| v.to_string())
            }
            "view" => views::call(&req).map(|v| v.to_string()),
            "agent-context" => agent_context(&req),
            "event" => event(&req).map(|()| "null".into()),
            "timer" => timer(&req).map(|()| "null".into()),
            "request" => answer_request(&req).map(|v| v.to_string()),
            other => Err(format!("knowledge isn't called for “{other}”")),
        }
    }
}

/// The hourly check, set once.
fn keep_checking() {
    if let Err(e) = timers::every("check", "17 * * * *", "null") {
        warn(&format!("the hourly check couldn't be set: {e}"));
    }
}

fn timer(req: &Value) -> Result<(), String> {
    match s(req, "name") {
        Some("check") => service::check_due(),
        // Its payload may name the time to tidy as of (a test's days later).
        Some("tidy") => team::tidy(
            &team::policy(),
            req.pointer("/payload/now").and_then(Value::as_i64).unwrap_or_else(now),
        ),
        Some(name) if name.starts_with("capture:") => {
            let payload = req.get("payload").cloned().unwrap_or_default();
            match s(&payload, "entry") {
                Some(id) => service::capture(id),
                None => Ok(()),
            }
        }
        _ => Ok(()),
    }
}

/// Another plugin's request (`[[requests]]` in the manifest), as the person of its call.
pub fn answer_request(req: &Value) -> Result<Value, String> {
    let person = s(req, "person");
    let r = req.get("request").cloned().unwrap_or_default();
    match s(req, "name") {
        Some("entries") => {
            let ids: Vec<&str> = r
                .get("ids")
                .and_then(Value::as_array)
                .map(|l| l.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut out = Vec::new();
            for id in ids {
                let Some(k) = store::get(id)? else { continue };
                let project = k.project_id.clone();
                out.extend(service::for_person(&project, person, vec![k]));
            }
            Ok(json!(
                out.iter()
                    .map(|k| json!({
                        "id": k.id, "project": k.project_id, "number": k.number, "title": k.title,
                        "state": k.state, "author": k.author, "label": k.label,
                    }))
                    .collect::<Vec<_>>()
            ))
        }
        Some("copy") => {
            let (Some(entry), Some(project)) = (s(&r, "entry"), s(&r, "project")) else {
                return Err("copy which entry into which project?".into());
            };
            let k = store::get(entry)?.ok_or("there is no such entry")?;
            let k = service::for_person(&k.project_id.clone(), person, vec![k])
                .pop()
                .ok_or("there is no such entry")?;
            let follows = s(&r, "follows").map_or_else(|| format!("K{}", k.number), str::to_owned);
            let copy = service::copy(&k, project, &follows, s(&r, "by").unwrap_or("user:someone"))?;
            Ok(json!({"id": copy.id, "number": copy.number}))
        }
        Some("forget_ended") => {
            let before = r
                .get("before")
                .and_then(Value::as_i64)
                .ok_or("forget what ended before when?")?;
            let ended = store::ended_before(before)?;
            for k in &ended {
                service::delete(k)?;
            }
            Ok(json!(ended.len()))
        }
        other => Err(format!("knowledge takes no request “{}”", other.unwrap_or(""))),
    }
}

/// A person answered an agent: their answer is a decision of the project.
fn event(req: &Value) -> Result<(), String> {
    keep_checking();
    let project = s(req, "project").ok_or("an event without its project")?;
    match s(req, "name") {
        Some("question.answered") => {}
        Some("project.removed") => {
            team::forget_project(project)?;
            return store::forget_project(project);
        }
        _ => return Ok(()),
    }
    let p = req.get("payload").cloned().unwrap_or_default();
    let task = p.get("task").cloned().unwrap_or_default();
    let (Some(task_id), Some(question), Some(answer)) = (s(&task, "id"), s(&p, "question"), s(&p, "answer")) else {
        return Ok(());
    };
    let actor = s(&p, "actor").unwrap_or("user:someone");
    service::record_answer(
        project,
        task_id,
        task.get("number").and_then(Value::as_i64),
        question,
        answer,
        s(&p, "context"),
        actor,
    )
    .map(|_| ())
}

/// What an agent starts with: the entries likely to matter, and how to use knowledge.
fn agent_context(req: &Value) -> Result<String, String> {
    keep_checking();
    let project = s(req, "project").ok_or("an agent without a project")?;
    let task = req.get("task").filter(|t| t.is_object());
    let task_id = task.and_then(|t| s(t, "id"));
    let words = task.map(|t| {
        let labels: Vec<&str> = t
            .get("labels")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        format!(
            "{} {} {}",
            s(t, "title").unwrap_or(""),
            s(t, "description").unwrap_or(""),
            labels.join(" ")
        )
    });
    let reader = Reader {
        project,
        task: task_id,
        model: s(req, "model"),
        person: s(req, "person"),
    };
    let task = task_id.zip(words).map(|(id, words)| TaskWords { id, words });
    service::index(&reader, task.as_ref())
}

/// 12, "12" or "K12".
fn number(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().trim_start_matches(['K', 'k']).parse().ok(),
        _ => None,
    }
}

/// A source as an agent names it: `ref` or `reference`.
fn agent_source(s: &Value) -> Result<Source, String> {
    serde_json::from_value(json!({
        "kind": s.get("kind").cloned().unwrap_or(Value::Null),
        "reference": s.get("ref").or_else(|| s.get("reference")).cloned().unwrap_or(json!("")),
        "url": s.get("url"),
        "quote": s.get("quote"),
    }))
    .map_err(|e| format!("a source: {e}"))
}

/// The transcript of the agent's session, for the MCP calls it cites.
fn transcript(session: &str) -> Vec<Value> {
    use bindings::stithy::plugin::api;
    match api::request("GET", &format!("/sessions/{session}/chat"), None) {
        Ok(r) if r.status == 200 => serde_json::from_str::<Value>(&r.body)
            .ok()
            .and_then(|c| c.get("items").and_then(Value::as_array).cloned())
            .unwrap_or_default(),
        Ok(r) => {
            debug(&format!("reading the transcript: HTTP {}", r.status));
            Vec::new()
        }
        Err(e) => {
            debug(&format!("reading the transcript: {e}"));
            Vec::new()
        }
    }
}

/// An agent's tool: what it answers, as text.
fn tool(req: &Value) -> Result<String, String> {
    keep_checking();
    let args = req.get("args").cloned().unwrap_or_default();
    let ctx = req.get("context").cloned().unwrap_or_default();
    let project = s(&ctx, "project_id").ok_or("knowledge is a project's: this agent has none")?;
    let task = ctx.get("task").filter(|t| t.is_object());
    let task_id = task.and_then(|t| s(t, "id"));
    let task_number = task.and_then(|t| t.get("number")).and_then(Value::as_i64);
    let session_number = ctx.get("session").and_then(Value::as_i64).unwrap_or(0);
    let actor = format!("agent:#{session_number}");
    let reader = Reader {
        project,
        task: task_id,
        model: s(&ctx, "model"),
        person: s(&ctx, "person"),
    };
    let text = |key: &str| s(&args, key);
    match s(req, "tool").unwrap_or("") {
        "search" => {
            let all = store::project(project)?;
            let found = service::list(
                project,
                &all,
                &service::Query {
                    text: text("query"),
                    category: text("category"),
                    tag: text("tag"),
                    topic: text("topic"),
                    limit: 20,
                    ..service::readable(&reader)
                },
            )?;
            let found = service::for_person(project, reader.person, found);
            if found.is_empty() {
                return Ok("Nothing found.".into());
            }
            Ok(found.iter().map(service::search_line).collect::<Vec<_>>().join("\n"))
        }
        "get" => {
            let numbers: Vec<i64> = match args.get("numbers") {
                Some(Value::Array(list)) => list.iter().filter_map(number).collect(),
                Some(one) => number(one).into_iter().collect(),
                None => Vec::new(),
            };
            let entries = match text("topic") {
                Some(topic) if numbers.is_empty() => service::read_topic(&reader, topic)?,
                _ => {
                    if numbers.is_empty() || numbers.len() > 10 {
                        return Err("give 1 to 10 entries in `numbers`, e.g. [3, 12], or a `topic`".into());
                    }
                    service::read(&reader, &numbers)?
                }
            };
            Ok(entries
                .iter()
                .map(|k| service::full_text(k, task_number.filter(|_| k.task_id.as_deref() == task_id)))
                .collect::<Vec<_>>()
                .join("\n\n---\n\n"))
        }
        "dispute" => {
            let one = |key: &str| -> Result<Option<i64>, String> {
                match args.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => number(v)
                        .map(Some)
                        .ok_or_else(|| format!("`{key}` is an entry's number, e.g. 12")),
                }
            };
            let n = one("number")?.ok_or("`number`: the entry that is wrong")?;
            let entry = service::read(&reader, &[n])?.remove(0);
            let against = match one("against")? {
                Some(a) => Some(service::read(&reader, &[a])?.remove(0)),
                None => None,
            };
            let source = match args.get("source") {
                Some(s) if s.is_object() => Some(agent_source(s)?),
                _ => None,
            };
            service::dispute(&entry, against.as_ref(), source, text("reason").unwrap_or(""), &actor)?;
            Ok(format!(
                "Noted: K{n} is marked as disputed for every agent until a person settles it. Go on with what the \
                 source says now, and say so in your answer."
            ))
        }
        "propose" => {
            let sources = args
                .get("sources")
                .and_then(Value::as_array)
                .map(|l| l.iter().map(agent_source).collect::<Result<Vec<_>, _>>())
                .transpose()?
                .unwrap_or_default();
            let input: Input = serde_json::from_value(json!({
                "title": args.get("title").cloned().unwrap_or(Value::Null),
                "body": args.get("body").cloned().unwrap_or(Value::Null),
                "category": args.get("category").cloned().unwrap_or(Value::Null),
                "tags": args.get("tags").cloned().unwrap_or(json!([])),
                "topic": args.get("topic").cloned().unwrap_or(Value::Null),
                "label": args.get("label").cloned().unwrap_or(Value::Null),
            }))
            .map_err(|e| format!("knowledge_propose: {e}"))?;
            let input = Input { sources, ..input };
            let seen = if input.sources.iter().any(|s| s.kind == model::Kind::Mcp) {
                s(&ctx, "session_id").map(transcript).unwrap_or_default()
            } else {
                Vec::new()
            };
            let agent = Agent {
                project,
                person: reader.person,
                task: task_id,
                number: session_number,
                session: s(&ctx, "session_id"),
                model: reader.model,
                worktree: s(&ctx, "worktree"),
            };
            let replaces = args.get("replaces").and_then(number);
            let new_anyway = args.get("new_anyway").and_then(Value::as_bool).unwrap_or(false);
            match service::propose(&agent, input, replaces, new_anyway, &seen)? {
                Proposed::Saved(k) if task_id.is_some() => Ok(format!(
                    "Saved as K{}. This task's agents can use it now; a person reviews it before other tasks do.",
                    k.number
                )),
                Proposed::Saved(k) => Ok(format!(
                    "Saved as K{}. A person reviews it before agents use it.",
                    k.number
                )),
                Proposed::Similar(similar) => Ok(format!(
                    "Not saved: the project knows something similar already:\n{}\nIf one of them says the same, \
                     there's nothing to add. If one is wrong or out of date, propose the corrected entry with \
                     `replaces` set to its number. If yours is a different fact, propose it again with \
                     `new_anyway: true`.",
                    similar.iter().map(service::index_line).collect::<Vec<_>>().join("\n")
                )),
            }
        }
        other => Err(format!("knowledge has no tool “{other}”")),
    }
}
