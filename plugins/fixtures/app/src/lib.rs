//! The test plugin for long-lived plugins (world `app`). Each `op` does one
//! thing with the host's APIs, so the host's and the daemon's tests can
//! check them one by one:
//!
//! - `insert`, `find`, `search`, `count`: its table `notes` (request: the
//!   row, the query, `{text, query}`, the filter);
//! - `sql`: `{statement, params}` on its own SQL, answering the backend and
//!   the rows; `migrate` makes its table `items`;
//! - `half`: begins a transaction, inserts the note it is given, then
//!   fails: nothing stays;
//! - `set-timer`: `{name, at, payload}` or `{name, every, payload}`;
//!   `timer` and `event` are counted in storage (`seen`), `seen` answers it;
//! - `mail`: sends the e-mail it is given (`{to, subject, text}`);
//! - `ask`: calls its hook `check` with the request, answering the answers;
//!   `hook` answers another plugin's hook, refusing a request with `"no"`;
//! - `api`: GET the path as the call's person; `as`: `{person, path}` as
//!   someone who let it act as them;
//! - `webhook` answers 201 with the body back; `agent-context` a line;
//!   `run-step` ends done with `stepped`; `tool`, `view` echo;
//! - `changed`: `{project, payload}` tells its views; `issue`: `{project,
//!   reference}` through the project's connections; `mcp`: `{project}`
//!   lists the project's MCP servers;
//! - `trap` crashes.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../../crates/plugin-host/wit", world: "app" });

    use super::App;
    export!(App);
}

use bindings::stithy::plugin::{
    api, connections, hooks, mail, mcp, people, sql, storage, tables, timers, transaction, views,
};
use serde_json::{Value, json};

struct App;

fn parse(request: &str) -> Value {
    serde_json::from_str(request).unwrap_or(Value::Null)
}

fn seen(add: Option<&str>) -> Result<Value, String> {
    let mut list: Vec<Value> = storage::get("seen")
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if let Some(item) = add {
        list.push(Value::String(item.to_owned()));
        storage::set("seen", serde_json::to_string(&list).unwrap().as_bytes())?;
    }
    Ok(Value::Array(list))
}

impl bindings::Guest for App {
    fn call(op: String, request: String) -> Result<String, String> {
        let req = parse(&request);
        let text = |v: &Value| v.to_string();
        match op.as_str() {
            "insert" => tables::insert("notes", &request),
            "find" => tables::find("notes", &request),
            "search" => tables::search("notes", req["text"].as_str().unwrap_or(""), &text(&req["query"])),
            "count" => tables::count("notes", &request).map(|n| n.to_string()),
            "migrate" => sql::execute("CREATE TABLE IF NOT EXISTS items (id TEXT PRIMARY KEY, n BIGINT)", "[]")
                .map(|n| n.to_string()),
            "sql" => {
                let rows = sql::query(req["statement"].as_str().unwrap_or(""), &text(&req["params"]))?;
                Ok(json!({"backend": sql::backend(), "rows": parse(&rows)}).to_string())
            }
            "half" => {
                transaction::begin()?;
                tables::insert("notes", &request)?;
                Err("failed halfway".into())
            }
            "set-timer" => {
                let name = req["name"].as_str().unwrap_or("t");
                let payload = text(&req["payload"]);
                match req["every"].as_str() {
                    Some(schedule) => timers::every(name, schedule, &payload)?,
                    None => timers::at(name, req["at"].as_i64().unwrap_or(0), &payload)?,
                }
                Ok("set".into())
            }
            "timer" | "event" => {
                let name = req["name"].as_str().unwrap_or("?");
                seen(Some(&format!("{op}:{name}")))?;
                Ok("ok".into())
            }
            "seen" => Ok(seen(None)?.to_string()),
            "mail" => {
                mail::send(&request)?;
                Ok("sent".into())
            }
            "ask" => {
                let answers: Vec<Value> = hooks::call("check", &request)
                    .into_iter()
                    .map(|a| match a.answer {
                        Ok(ok) => json!({"plugin": a.plugin, "ok": parse(&ok)}),
                        Err(e) => json!({"plugin": a.plugin, "error": e}),
                    })
                    .collect();
                Ok(Value::Array(answers).to_string())
            }
            "hook" => {
                if req["request"] == json!("no") {
                    Err("refused".into())
                } else {
                    Ok(json!({"hook": req["hook"], "from": req["plugin"], "seen": req["request"]}).to_string())
                }
            }
            "api" => {
                let res = api::request("GET", req["path"].as_str().unwrap_or("/"), None)?;
                Ok(json!({"status": res.status}).to_string())
            }
            "as" => {
                let res = people::request_as(
                    req["person"].as_str().unwrap_or(""),
                    "GET",
                    req["path"].as_str().unwrap_or("/"),
                    None,
                )?;
                Ok(json!({"status": res.status, "body": parse(&res.body)}).to_string())
            }
            "webhook" => {
                Ok(json!({"status": 201, "body": format!("got {}", req["body"].as_str().unwrap_or(""))}).to_string())
            }
            "agent-context" => Ok(format!(
                "Fixture knows project {}",
                req["project"].as_str().unwrap_or("?")
            )),
            "run-step" => Ok(json!({"outcome": "done", "output": "stepped"}).to_string()),
            "tool" | "view" => Ok(request),
            "changed" => {
                views::changed(req["project"].as_str(), &req["payload"].to_string());
                Ok("told".into())
            }
            "issue" => connections::issue(
                req["project"].as_str().unwrap_or(""),
                req["reference"].as_str().unwrap_or(""),
                None,
            )
            .map(|found| found.unwrap_or_else(|| "none".into())),
            "mcp" => mcp::servers(req["project"].as_str().unwrap_or("")).map(|names| json!(names).to_string()),
            "trap" => panic!("trapped"),
            other => Err(format!("no op {other}")),
        }
    }
}
