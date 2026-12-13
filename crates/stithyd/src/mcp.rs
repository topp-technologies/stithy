//! `stithyd mcp`: the Stithy MCP server, spoken over stdio to the harness
//! (Claude Code starts it via `--mcp-config`). It is a thin JSON-RPC front for
//! the daemon's agent tool API; the session's URL and token come from the
//! terminal environment, so no secrets appear on command lines.

use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::local_http;

const DEFAULT_PROTOCOL: &str = "2025-06-18";
/// Longer than the longest tool (`wait_for_session`).
const TOOL_TIMEOUT: Duration = Duration::from_secs(960);

const INSTRUCTIONS: &str = "Stithy is the control plane this agent runs in. Its tools expose the task the \
     session works on (details, documents such as the plan, a progress log, workflow buttons) and let you \
     delegate work to separate agent sessions and wait for their results.";

struct Backend {
    url: Option<String>,
    token: String,
}

pub fn serve_stdio() {
    let backend = Arc::new(Backend {
        url: std::env::var("STITHY_AGENT_URL").ok(),
        token: std::env::var("STITHY_HOOK_TOKEN").unwrap_or_default(),
    });
    let out = Arc::new(Mutex::new(std::io::stdout()));
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                write(&out, &error_response(Value::Null, -32700, "parse error"));
                continue;
            }
        };
        // Requests run concurrently: a long `wait_for_session` must not block others.
        let (backend, out) = (backend.clone(), out.clone());
        std::thread::spawn(move || {
            if let Some(response) = handle(&backend, &message) {
                write(&out, &response);
            }
        });
    }
}

fn write(out: &Mutex<std::io::Stdout>, message: &Value) {
    let mut out = out.lock().unwrap();
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn handle(backend: &Backend, message: &Value) -> Option<Value> {
    // Notifications (no id) need no answer.
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "stithy", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })),
        "ping" => Ok(json!({})),
        "tools/list" => list_tools(backend),
        "tools/call" => Ok(call_tool(backend, &params)),
        _ => Err((-32601, format!("method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, msg)) => error_response(id, code, &msg),
    })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn list_tools(backend: &Backend) -> Result<Value, (i64, String)> {
    let Some(url) = &backend.url else {
        return Ok(json!({ "tools": [] }));
    };
    let res = local_http::request(
        "GET",
        &format!("{url}/tools"),
        &backend.token,
        None,
        Duration::from_secs(10),
    )
    .map_err(|e| (-32603, format!("Stithy daemon unreachable: {e}")))?;
    let body: Value = serde_json::from_slice(&res.body).map_err(|e| (-32603, format!("bad response: {e}")))?;
    let tools: Vec<Value> = body
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| json!({ "name": t["name"], "description": t["description"], "inputSchema": t["input_schema"] }))
        .collect();
    Ok(json!({ "tools": tools }))
}

fn call_tool(backend: &Backend, params: &Value) -> Value {
    let text_result =
        |text: String, is_error: bool| json!({ "content": [{ "type": "text", "text": text }], "isError": is_error });
    let Some(url) = &backend.url else {
        return text_result("Stithy tools are not available in this session.".into(), true);
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return text_result("missing tool name".into(), true);
    };
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return text_result(format!("unknown tool {name:?}"), true);
    }
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let body = serde_json::to_vec(&args).unwrap_or_default();
    match local_http::request(
        "POST",
        &format!("{url}/tools/{name}"),
        &backend.token,
        Some(&body),
        TOOL_TIMEOUT,
    ) {
        Ok(res) => match serde_json::from_slice::<Value>(&res.body) {
            Ok(v) if res.status == 200 => text_result(
                v.get("text").and_then(Value::as_str).unwrap_or_default().to_owned(),
                v.get("is_error").and_then(Value::as_bool).unwrap_or(false),
            ),
            Ok(v) => text_result(
                v.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("request failed")
                    .to_owned(),
                true,
            ),
            Err(_) => text_result(format!("Stithy returned HTTP {}", res.status), true),
        },
        Err(e) => text_result(format!("Stithy daemon unreachable: {e}"), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offline() -> Backend {
        Backend {
            url: None,
            token: String::new(),
        }
    }

    #[test]
    fn initialize_and_unknown_methods() {
        let init = handle(
            &offline(),
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
        )
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "stithy");
        assert!(
            handle(
                &offline(),
                &json!({"jsonrpc":"2.0","method":"notifications/initialized"})
            )
            .is_none()
        );
        let unknown = handle(&offline(), &json!({"jsonrpc":"2.0","id":"x","method":"resources/list"})).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        let list = handle(&offline(), &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"], json!([]));
        let call = handle(
            &offline(),
            &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_task"}}),
        )
        .unwrap();
        assert_eq!(call["result"]["isError"], true);
    }
}
