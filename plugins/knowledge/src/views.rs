//! What knowledge's views ask, as the person looking: the paths its pages
//! use (`/projects/<project>/knowledge…`, `/tasks/<task>/knowledge/…`), and
//! the count beside the page's and the task tab's name (`badge`).

use serde::Deserialize;
use serde_json::{Value, json};

use crate::bindings::stithy::plugin::{api, mcp, repository};
use crate::model::{BranchChange, Input, Label, Settings, Settle, Source, State};
use crate::service::{self, Query};
use crate::store::{self, Res};
use crate::{freshness, s};

/// The most a list returns.
const LIMIT: usize = 500;

/// Who looks, and where.
struct Viewer<'a> {
    project: &'a str,
    /// Their id, as the API gives it.
    person: &'a str,
    /// `user:<username>`.
    actor: String,
    /// Whether they may change the project's settings.
    manages: bool,
}

pub fn call(req: &Value) -> Res<Value> {
    let ctx = req.get("context").cloned().unwrap_or_default();
    let viewer = ctx.get("viewer").cloned().unwrap_or_default();
    let project = s(&ctx, "project").ok_or("knowledge's views are a project's")?;
    let who = Viewer {
        project,
        person: s(&viewer, "id").ok_or("nobody is looking")?,
        actor: format!("user:{}", s(&viewer, "username").unwrap_or("someone")),
        manages: viewer.get("manages").and_then(Value::as_bool).unwrap_or(false),
    };
    let args = req.get("args").cloned().unwrap_or_default();
    match s(req, "name").unwrap_or("") {
        // On a task: what it learned; beside the page's name: how many proposals wait for review.
        "badge" => {
            let all = store::project(project)?;
            let counted = match s(&ctx, "task") {
                Some(task) => all.into_iter().filter(|k| k.task_id.as_deref() == Some(task)).collect(),
                None => all.into_iter().filter(|k| k.state == State::Proposed).collect(),
            };
            Ok(json!(service::for_person(project, Some(who.person), counted).len()))
        }
        "api" => {
            let method = s(&args, "method").unwrap_or("GET").to_uppercase();
            let path = s(&args, "path").ok_or("which path?")?;
            let body = args.get("body").cloned().unwrap_or(Value::Null);
            route(&who, &method, path, body)
        }
        other => Err(format!("knowledge's views don't call “{other}”")),
    }
}

/// `a=1&b=x%20y` → pairs.
fn query_of(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse<T: for<'de> Deserialize<'de>>(body: Value) -> Res<T> {
    serde_json::from_value(body).map_err(|e| format!("the request: {e}"))
}

/// The entry, when it is the project's and the person may see it.
fn entry_for(who: &Viewer<'_>, id: &str) -> Res<crate::model::Entry> {
    let k = store::get(id)?
        .filter(|k| k.project_id == who.project)
        .ok_or("that entry isn't there")?;
    service::for_person(who.project, Some(who.person), vec![k])
        .pop()
        .ok_or_else(|| "that entry isn't there".to_owned())
}

fn route(who: &Viewer<'_>, method: &str, path: &str, body: Value) -> Res<Value> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match parts.as_slice() {
        ["projects", p, "knowledge", rest @ ..] => {
            if *p != who.project {
                return Err("that is another project's knowledge".into());
            }
            project_route(who, method, rest, query, body)
        }
        ["tasks", task, "knowledge", what] if method == "GET" => task_route(who, task, what),
        _ => Err(format!("knowledge has no {method} {path}")),
    }
}

fn project_route(who: &Viewer<'_>, method: &str, rest: &[&str], query: &str, body: Value) -> Res<Value> {
    let project = who.project;
    match (method, rest) {
        ("GET", []) => list(who, query),
        ("POST", []) => {
            let input: Input = parse(body)?;
            Ok(json!(service::add(project, &who.actor, Some(who.person), input)?))
        }
        ("POST", ["review"]) => {
            #[derive(Deserialize)]
            struct Review {
                ids: Vec<String>,
                accept: bool,
            }
            let r: Review = parse(body)?;
            service::may_review(project, who.person)?;
            let mut done = Vec::new();
            for id in r.ids {
                let entry = entry_for(who, &id)?;
                done.push(service::review(&entry, &who.actor, r.accept)?);
            }
            Ok(json!(done))
        }
        ("PUT", ["settings"]) => {
            if !who.manages {
                return Err("only the project's owners change how its knowledge is written".into());
            }
            let settings: Settings = parse(body)?;
            Ok(json!(service::set_settings(project, settings)?))
        }
        ("GET", ["mcp-tools"]) => mcp_tools(who),
        ("GET", ["mcp-tools", server]) => {
            if !who.manages {
                return Err("only the project's owners see its MCP servers".into());
            }
            Ok(match mcp::tools(project, Some(who.person), server) {
                Ok(tools) => json!({"tools": serde_json::from_str::<Value>(&tools).unwrap_or_default()}),
                Err(e) => json!({"tools": [], "error": e}),
            })
        }
        ("POST", ["disputes", id, "settle"]) => {
            #[derive(Deserialize)]
            struct SettleDispute {
                how: Settle,
                #[serde(default)]
                note: Option<String>,
            }
            let req: SettleDispute = parse(body)?;
            let d = store::dispute(id)?.ok_or("that dispute isn't there")?;
            // Both entries must be the person's to see.
            for k in std::iter::once(&d.knowledge_id).chain(d.against_id.as_ref()) {
                entry_for(who, k)?;
            }
            service::settle(project, &d, req.how, req.note.as_deref(), &who.actor)?;
            Ok(Value::Null)
        }
        ("PUT", [id]) => {
            let entry = entry_for(who, id)?;
            let input: Input = parse(body)?;
            Ok(json!(service::edit(&entry, &who.actor, input)?))
        }
        ("DELETE", [id]) => {
            let entry = entry_for(who, id)?;
            service::delete(&entry)?;
            Ok(Value::Null)
        }
        ("POST", [id, "check"]) => {
            let entry = entry_for(who, id)?;
            Ok(json!(service::check(&entry, 0, None)?))
        }
        ("POST", [id, "confirm"]) => {
            let entry = entry_for(who, id)?;
            Ok(json!(service::confirm(&entry, &who.actor)?))
        }
        ("POST", [id, "disputes"]) => {
            #[derive(Deserialize)]
            struct NewDispute {
                #[serde(default)]
                against: Option<i64>,
                reason: String,
            }
            let req: NewDispute = parse(body)?;
            let entry = entry_for(who, id)?;
            let against = match req.against {
                Some(n) => {
                    let found = store::by_number(project, n)?.ok_or_else(|| format!("there is no K{n}"))?;
                    // One limited to other people is as if it weren't there.
                    Some(entry_for(who, &found.id).map_err(|_| format!("there is no K{n}"))?)
                }
                None => None,
            };
            // Without another entry, the person's word is the source.
            let username = who.actor.trim_start_matches("user:");
            let source = against
                .is_none()
                .then(|| Source::new(crate::model::Kind::Person, username));
            service::dispute(&entry, against.as_ref(), source, &req.reason, &who.actor)?;
            Ok(Value::Null)
        }
        ("GET", [id, "sources", position, "change"]) => {
            let entry = entry_for(who, id)?;
            let position: usize = position.parse().map_err(|_| "a source's position is a number")?;
            let s = entry.sources.get(position).ok_or("that source isn't there")?;
            let lines = match (&s.snapshot, &s.current) {
                (Some(then), Some(now)) => freshness::diff(then, now),
                _ => Vec::new(),
            };
            Ok(json!({"lines": lines}))
        }
        _ => Err(format!("knowledge has no {method} …/knowledge/{}", rest.join("/"))),
    }
}

/// The entries a filter asks for, how many wait for review, and what the person may do.
fn list(who: &Viewer<'_>, query: &str) -> Res<Value> {
    let project = who.project;
    let q = query_of(query);
    let get = |key: &str| {
        q.iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.trim().is_empty())
    };
    let states: Vec<State> = match get("state") {
        None => Vec::new(),
        Some(list) => list
            .split(',')
            .map(|s| State::parse(s.trim()).ok_or_else(|| format!("no state {s}")))
            .collect::<Res<_>>()?,
    };
    let all = store::project(project)?;
    let all = service::for_person(project, Some(who.person), all);
    let looker = service::Looker {
        person: who.person,
        actor: &who.actor,
        manages: who.manages,
    };
    // Other plugins' filters, with how many of the entries the person sees each lets through.
    let filters = service::filters(project, &looker);
    let only = get("only").map(|key| {
        filters
            .iter()
            .find(|f| f.key == key)
            .map(|f| f.entries.clone())
            .unwrap_or_default()
    });
    let pool: Vec<_> = match &only {
        Some(ids) => all.iter().filter(|k| ids.contains(&k.id)).cloned().collect(),
        None => all.clone(),
    };
    let entries = service::list(
        project,
        &pool,
        &Query {
            states: &states,
            task: get("task"),
            category: get("category"),
            tag: get("tag"),
            text: get("q"),
            stale: get("stale") == Some("true"),
            disputed: get("disputed") == Some("true"),
            topic: get("topic"),
            label: get("label").and_then(Label::parse),
            limit: LIMIT,
            ..Query::default()
        },
    )?;
    let in_use = |k: &&crate::model::Entry| matches!(k.state, State::Accepted | State::Proposed);
    let panels = service::panels(project, &looker, &entries);
    let filters: Vec<Value> = filters
        .iter()
        .map(|f| json!({"key": f.key, "name": f.name, "count": all.iter().filter(|k| f.entries.contains(&k.id)).count()}))
        .collect();
    Ok(json!({
        "entries": entries,
        "panels": panels,
        "filters": filters,
        "to_review": all.iter().filter(|k| k.state == State::Proposed).count(),
        "out_of_date": all.iter().filter(|k| k.state == State::Accepted && k.is_stale()).count(),
        "disputed": all.iter().filter(in_use).filter(|k| k.is_disputed()).count(),
        "topics": service::topics(&all),
        "settings": store::settings(project)?,
        "can_manage": who.manages,
        "can_review": service::may_review(project, who.person).is_ok(),
        "min_label": service::label_floor(),
    }))
}

/// The MCP tools the project's knowledge cites, and the servers of its `.mcp.json`.
fn mcp_tools(who: &Viewer<'_>) -> Res<Value> {
    if !who.manages {
        return Err("only the project's owners see its MCP servers".into());
    }
    let (servers, error) = match mcp::servers(who.project) {
        Ok(s) => (s, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let all = store::project(who.project)?;
    let mut used: Vec<(String, String, u32)> = Vec::new();
    for call in all
        .iter()
        .filter(|k| matches!(k.state, State::Accepted | State::Proposed))
        .flat_map(|k| &k.sources)
        .filter_map(|s| s.mcp.as_ref())
    {
        match used.iter_mut().find(|u| u.0 == call.server && u.1 == call.tool) {
            Some(u) => u.2 += 1,
            None => used.push((call.server.clone(), call.tool.clone(), 1)),
        }
    }
    used.sort();
    let mut names = servers;
    names.sort();
    let used: Vec<Value> = used
        .into_iter()
        .map(|(server, tool, sources)| {
            json!({"known": names.contains(&server), "server": server, "tool": tool, "sources": sources})
        })
        .collect();
    let mut out = json!({"servers": names, "used": used});
    if let Some(e) = error {
        out["error"] = json!(e);
    }
    Ok(out)
}

/// A task as the API gives it to the person looking.
fn task_of(who: &Viewer<'_>, task: &str) -> Res<Value> {
    let r = api::request("GET", &format!("/tasks/{task}"), None)?;
    if r.status != 200 {
        return Err("that task isn't there".into());
    }
    let task: Value = serde_json::from_str(&r.body).map_err(|e| e.to_string())?;
    let task = task.get("task").cloned().unwrap_or(task);
    if s(&task, "project_id") != Some(who.project) {
        return Err("that is another project's task".into());
    }
    Ok(task)
}

fn task_route(who: &Viewer<'_>, task: &str, what: &str) -> Res<Value> {
    let found = task_of(who, task)?;
    match what {
        "seen" => {
            let r = api::request("GET", &format!("/tasks/{task}/sessions"), None)?;
            let sessions: Value = serde_json::from_str(&r.body).unwrap_or_default();
            let mut out = Vec::new();
            for session in sessions.as_array().map(Vec::as_slice).unwrap_or_default() {
                let Some(id) = s(session, "id") else { continue };
                let Ok(chat) = api::request("GET", &format!("/sessions/{id}/chat"), None) else {
                    continue;
                };
                let chat: Value = serde_json::from_str(&chat.body).unwrap_or_default();
                let items = chat.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
                let root = s(session, "worktree_id")
                    .and_then(|w| repository::worktree(who.project, w).ok())
                    .and_then(|w| serde_json::from_str::<Value>(&w).ok())
                    .and_then(|w| s(&w, "path").map(str::to_owned));
                service::seen(&items, root.as_deref(), &mut out);
            }
            Ok(json!(out))
        }
        "branch" => {
            let none = json!({"branch": null, "base": null, "changes": []});
            let Some(worktree) = s(&found, "worktree_id") else {
                return Ok(none);
            };
            let Ok(info) = repository::worktree(who.project, worktree) else {
                return Ok(none);
            };
            let info: Value = serde_json::from_str(&info).unwrap_or_default();
            let Some(base) = s(&info, "base") else {
                return Ok(none);
            };
            let changed = repository::changes(who.project, worktree)?;
            let mut changes: Vec<BranchChange> = Vec::new();
            if !changed.is_empty() {
                let all = store::project(who.project)?;
                let all = service::for_person(who.project, Some(who.person), all);
                for k in all
                    .iter()
                    .filter(|k| matches!(k.state, State::Accepted | State::Proposed))
                {
                    for src in k.sources.iter().filter(|s| s.kind == crate::model::Kind::Code) {
                        let (path, _) = freshness::code_ref(&src.reference);
                        if !changed.iter().any(|c| c == path) {
                            continue;
                        }
                        let Ok(Some(then)) = repository::file(who.project, Some(base), path) else {
                            continue;
                        };
                        let now = repository::worktree_file(who.project, worktree, path).ok().flatten();
                        if let Some((was, is)) = freshness::branch_change(&src.reference, &then, now.as_deref()) {
                            changes.push(BranchChange {
                                number: k.number,
                                title: k.title.clone(),
                                reference: src.reference.clone(),
                                gone: now.is_none(),
                                diff: freshness::diff(&was, &is),
                            });
                        }
                    }
                }
            }
            Ok(json!({"branch": info.get("branch"), "base": base, "changes": changes}))
        }
        other => Err(format!("knowledge has no GET /tasks/…/knowledge/{other}")),
    }
}
