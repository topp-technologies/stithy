//! Automations, as a plugin that comes with Stithy: work that
//! starts by itself. A flow of triggers (a schedule, an issue a tracker sync
//! saw, a webhook, a push, a tag, CI, another automation finishing, Run now)
//! wired to steps of the catalog (create a task, start an agent, run a
//! command, ask the board assistant, check the text, a plugin's step), each
//! going on by how the one before ended. Each run is kept with its steps and
//! what they made; a run never overlaps the one before it, times missed while
//! the server was down run once, and a failure is told like any other need.
//!
//! Stithy runs the steps (`steps.start`), as the automation's author, whose
//! delegation it needs. What it does for a team (whom it runs as, asking
//! first, a budget: `team`) answers the hooks it offers, which other plugins
//! may implement too.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../crates/plugin-host/wit", world: "app" });

    use super::Automations;
    export!(Automations);
}

mod check;
mod engine;
mod model;
mod team;
mod tools;
mod triggers;
mod views;

use bindings::stithy::plugin::{hooks, log, tables};
use serde_json::{Value, json};

struct Automations;

pub type Res<T> = Result<T, String>;

/// The time now, in seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn warn(message: &str) {
    log::log(log::Level::Warn, message);
}

pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty())
}

/// Every row of a table that matches.
pub fn find(table: &str, filter: &Value) -> Res<Vec<Value>> {
    find_by(table, filter, None, None)
}

/// Rows of a table that match, ordered (`"-started_at"`: newest first), at most `limit`.
pub fn find_by(table: &str, filter: &Value, order: Option<&str>, limit: Option<usize>) -> Res<Vec<Value>> {
    let mut out = Vec::new();
    loop {
        let page_size = limit.map_or(1000, |l| (l - out.len()).min(1000));
        let mut query = json!({"where": filter, "limit": page_size, "offset": out.len()});
        if let Some(order) = order {
            query["order"] = json!([order]);
        }
        let page: Vec<Value> =
            serde_json::from_str(&tables::find(table, &query.to_string())?).map_err(|e| e.to_string())?;
        let n = page.len();
        out.extend(page);
        if n < page_size || limit.is_some_and(|l| out.len() >= l) {
            return Ok(out);
        }
    }
}

pub fn one(table: &str, filter: &Value) -> Res<Option<Value>> {
    Ok(find_by(table, filter, None, Some(1))?.into_iter().next())
}

/// What the plugins that implement the hook `name` answer, each named, its
/// answer parsed. Automations' own part for a team is asked directly
/// (`team`), before them.
pub fn others(name: &str, request: &Value) -> Vec<(String, Result<Value, String>)> {
    hooks::call(name, &request.to_string())
        .into_iter()
        .map(|a| {
            let answer = a
                .answer
                .and_then(|text| serde_json::from_str(&text).map_err(|e| format!("{}: {e}", a.plugin)));
            (a.plugin, answer)
        })
        .collect()
}

impl bindings::Guest for Automations {
    fn call(op: String, request: String) -> Result<String, String> {
        let req: Value = serde_json::from_str(&request).map_err(|e| format!("the request isn't JSON: {e}"))?;
        triggers::keep_looking();
        team::keep_looking();
        let out = match op.as_str() {
            "view" if req.pointer("/context/view").and_then(Value::as_str) == Some("runs") => team::runs_view(&req)?,
            "view" => views::call(&req)?,
            "tool" => tools::call(&req)?,
            "step-ended" => engine::step_ended(&req).map(|()| Value::Null)?,
            "timer" => triggers::timer(&req).map(|()| Value::Null)?,
            "event" => triggers::event(&req).map(|()| Value::Null)?,
            "webhook" => triggers::webhook(&req)?,
            "request" => views::request(&req)?,
            "catalog-item" => views::catalog_item(&req)?,
            "catalog-export" => views::catalog_export(&req)?,
            other => return Err(format!("automations isn't called for “{other}”")),
        };
        Ok(out.to_string())
    }
}
