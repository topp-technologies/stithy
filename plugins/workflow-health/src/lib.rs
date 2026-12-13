//! Workflow health, as a plugin that comes with Stithy: it notices where
//! tasks are held up (a person sending work back or dragging it, a step
//! failing, a gate refusing, a review loop running out of rounds, an agent
//! stuck or crashing, commands run by hand in a task's terminal, what the
//! user told a task's assistant) and how long tasks stay in each column,
//! from the events the core sends. Its panel in a workflow's editor and its
//! page across projects show it; an agent reviews a workflow from it and
//! proposes a change (`workflows.propose`), which a person applies.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../crates/plugin-host/wit", world: "app" });

    use super::Health;
    export!(Health);
}

mod health;
mod kinds;
mod record;
mod review;

use bindings::stithy::plugin::{api, tables};
use serde_json::{Value, json};

struct Health;

pub type Res<T> = Result<T, String>;

/// The time now, in seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty())
}

/// Rows of a table that match, ordered (`"-at"`: newest first), at most `limit`.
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

pub fn find(table: &str, filter: &Value) -> Res<Vec<Value>> {
    find_by(table, filter, None, None)
}

/// A request to Stithy's API as the person of the call: its answer, or why not.
pub fn call_api(method: &str, path: &str, body: Option<&Value>) -> Res<Value> {
    let body = body.map(Value::to_string);
    let res = api::request(method, path, body.as_deref())?;
    let answer: Value = serde_json::from_str(&res.body).unwrap_or(Value::Null);
    if (200..300).contains(&res.status) {
        return Ok(answer);
    }
    Err(s(&answer, "error")
        .or_else(|| s(&answer, "message"))
        .map_or_else(|| format!("Stithy answered {}", res.status), str::to_owned))
}

impl bindings::Guest for Health {
    fn call(op: String, request: String) -> Result<String, String> {
        let req: Value = serde_json::from_str(&request).map_err(|e| format!("the request isn't JSON: {e}"))?;
        let out = match op.as_str() {
            "event" => record::event(&req).map(|()| Value::Null)?,
            "view" => health::view(&req)?,
            "tool" => review::tool(&req)?,
            "run-step" => review::run_step(&req)?,
            other => return Err(format!("Workflow health isn't called for “{other}”")),
        };
        Ok(out.to_string())
    }
}
