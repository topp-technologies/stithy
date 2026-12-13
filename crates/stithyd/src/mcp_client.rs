//! A small MCP client, to call a read-only tool again for a knowledge check
//! (`stithyd mcp-call`). The server runs this inside the project's sandbox as
//! the account of whoever's agent made the call; it gets the server's entry
//! from the project's `.mcp.json`, the operation, and prints one JSON answer.
//!
//! Transports: stdio (`command`, `args`, `env`) and streamable HTTP (`url`,
//! `headers`), with `${VAR}` and `${VAR:-default}` taken from the
//! environment as Claude Code does. Servers that need signing in (OAuth) and
//! the old SSE transport aren't supported: they say so.

use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const PROTOCOL: &str = "2025-06-18";
const TIMEOUT: Duration = Duration::from_secs(60);
/// Text kept of a result.
const MAX_TEXT: usize = 200_000;

/// What `stithyd mcp-call` reads on stdin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    /// The server's entry in `.mcp.json`.
    pub server: Value,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// The server's tools, with whether it marks them read-only.
    List,
    /// A tool's result as text.
    Call { tool: String, args: Value },
}

/// What it prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Tools(Vec<Tool>),
    Text(String),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    /// The server says it only reads (`readOnlyHint`).
    pub read_only: bool,
}

/// Runs the request from stdin and prints the reply: never fails, the error is the reply.
pub async fn run_stdin() {
    let mut input = String::new();
    let reply = match tokio::io::AsyncReadExt::read_to_string(&mut tokio::io::stdin(), &mut input).await {
        Err(e) => Reply::Error(format!("reading the request: {e}")),
        Ok(_) => match serde_json::from_str::<Request>(&input) {
            Err(e) => Reply::Error(format!("the request: {e}")),
            Ok(req) => match tokio::time::timeout(TIMEOUT, run(&req)).await {
                Ok(reply) => reply,
                Err(_) => Reply::Error(format!("the MCP server didn't answer within {}s", TIMEOUT.as_secs())),
            },
        },
    };
    println!("{}", serde_json::to_string(&reply).expect("a reply as JSON"));
}

async fn run(req: &Request) -> Reply {
    let session = match Session::open(&req.server).await {
        Ok(s) => s,
        Err(e) => return Reply::Error(e),
    };
    let mut session = session;
    let out = match &req.op {
        Op::List => list(&mut session).await.map(Reply::Tools),
        Op::Call { tool, args } => call(&mut session, tool, args).await.map(Reply::Text),
    };
    session.close().await;
    out.unwrap_or_else(Reply::Error)
}

async fn list(s: &mut Session) -> Result<Vec<Tool>, String> {
    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..20 {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let r = s.request("tools/list", params).await?;
        for t in r["tools"].as_array().into_iter().flatten() {
            if let Some(name) = t["name"].as_str() {
                tools.push(Tool {
                    name: name.to_owned(),
                    read_only: t["annotations"]["readOnlyHint"].as_bool() == Some(true),
                });
            }
        }
        cursor = r["nextCursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    Ok(tools)
}

async fn call(s: &mut Session, tool: &str, args: &Value) -> Result<String, String> {
    let r = s
        .request("tools/call", json!({ "name": tool, "arguments": args }))
        .await?;
    let text = content_text(&r);
    if r["isError"].as_bool() == Some(true) {
        return Err(format!("the tool said: {}", text.chars().take(300).collect::<String>()));
    }
    Ok(text)
}

/// A tool result's content as text: its texts, resources' texts, structured content.
pub fn content_text(result: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    for c in result["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("text") => parts.extend(c["text"].as_str().map(str::to_owned)),
            Some("resource") => parts.extend(c["resource"]["text"].as_str().map(str::to_owned)),
            Some(other) => parts.push(format!("[{other}]")),
            None => {}
        }
    }
    if parts.is_empty()
        && let Some(v) = result.get("structuredContent")
    {
        parts.push(v.to_string());
    }
    let mut text = parts.join("\n");
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// `${VAR}` and `${VAR:-default}` from `env`.
pub fn expand(text: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[at..]);
            return out;
        };
        let inner = &after[..end];
        let (name, default) = match inner.split_once(":-") {
            Some((n, d)) => (n, Some(d)),
            None => (inner, None),
        };
        out.push_str(&env(name).or(default.map(str::to_owned)).unwrap_or_default());
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn from_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

// One session per `stithyd mcp-call`: its size doesn't matter.
#[expect(clippy::large_enum_variant)]
enum Session {
    Stdio {
        child: tokio::process::Child,
        stdin: tokio::process::ChildStdin,
        lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
        next: u64,
    },
    Http {
        client: reqwest::Client,
        url: String,
        headers: Vec<(String, String)>,
        session: Option<String>,
        next: u64,
    },
}

impl Session {
    async fn open(server: &Value) -> Result<Self, String> {
        let kind = server["type"]
            .as_str()
            .unwrap_or(if server.get("url").is_some() { "http" } else { "stdio" });
        let mut s = match kind {
            "stdio" => {
                let command = server["command"].as_str().ok_or("its entry has no command")?;
                let mut cmd = tokio::process::Command::new(expand(command, &from_env));
                for a in server["args"].as_array().into_iter().flatten() {
                    cmd.arg(expand(a.as_str().unwrap_or_default(), &from_env));
                }
                for (k, v) in server["env"].as_object().into_iter().flatten() {
                    cmd.env(k, expand(v.as_str().unwrap_or_default(), &from_env));
                }
                let mut child = cmd
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| format!("starting “{command}”: {e}"))?;
                let stdin = child.stdin.take().expect("piped stdin");
                let stdout = child.stdout.take().expect("piped stdout");
                Session::Stdio {
                    child,
                    stdin,
                    lines: BufReader::new(stdout).lines(),
                    next: 0,
                }
            }
            "http" => {
                let url = expand(server["url"].as_str().ok_or("its entry has no url")?, &from_env);
                let headers = server["headers"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| (k.clone(), expand(v.as_str().unwrap_or_default(), &from_env)))
                    .collect();
                Session::Http {
                    client: reqwest::Client::builder()
                        .timeout(TIMEOUT)
                        .build()
                        .map_err(|e| e.to_string())?,
                    url,
                    headers,
                    session: None,
                    next: 0,
                }
            }
            "sse" => return Err("it uses the old SSE transport, which Stithy doesn't call".into()),
            other => return Err(format!("its type “{other}” isn't one Stithy calls (stdio, http)")),
        };
        s.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": { "name": "stithy", "version": env!("CARGO_PKG_VERSION") }
            }),
        )
        .await?;
        s.notify("notifications/initialized").await?;
        Ok(s)
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = match self {
            Session::Stdio { next, .. } | Session::Http { next, .. } => {
                *next += 1;
                *next
            }
        };
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let reply = match self {
            Session::Stdio { stdin, lines, .. } => {
                write_line(stdin, &msg).await?;
                loop {
                    let line = lines
                        .next_line()
                        .await
                        .map_err(|e| e.to_string())?
                        .ok_or("the MCP server ended")?;
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if v.get("method").is_some() {
                        // A request of the server's (ping, roots): answered, so it doesn't wait.
                        if let Some(rid) = v.get("id") {
                            let answer = if v["method"] == "ping" {
                                json!({ "jsonrpc": "2.0", "id": rid, "result": {} })
                            } else {
                                json!({ "jsonrpc": "2.0", "id": rid, "error": { "code": -32601, "message": "not supported" } })
                            };
                            write_line(stdin, &answer).await?;
                        }
                        continue;
                    }
                    if v["id"].as_u64() == Some(id) {
                        break v;
                    }
                }
            }
            Session::Http {
                client,
                url,
                headers,
                session,
                ..
            } => {
                let res = post(client, url, headers, session.as_deref(), &msg).await?;
                if let Some(s) = res.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                    *session = Some(s.to_owned());
                }
                let sse = res
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|t| t.starts_with("text/event-stream"));
                let body = res.text().await.map_err(|e| e.to_string())?;
                if sse {
                    body.lines()
                        .filter_map(|l| l.strip_prefix("data:"))
                        .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
                        .find(|v| v["id"].as_u64() == Some(id))
                        .ok_or("the MCP server's answer had no result")?
                } else {
                    serde_json::from_str(&body).map_err(|e| format!("the MCP server's answer: {e}"))?
                }
            }
        };
        if let Some(e) = reply.get("error") {
            return Err(format!(
                "the MCP server said: {}",
                e["message"].as_str().unwrap_or("an error")
            ));
        }
        Ok(reply["result"].clone())
    }

    async fn notify(&mut self, method: &str) -> Result<(), String> {
        let msg = json!({ "jsonrpc": "2.0", "method": method });
        match self {
            Session::Stdio { stdin, .. } => write_line(stdin, &msg).await,
            Session::Http {
                client,
                url,
                headers,
                session,
                ..
            } => post(client, url, headers, session.as_deref(), &msg).await.map(drop),
        }
    }

    async fn close(self) {
        if let Session::Stdio { mut child, stdin, .. } = self {
            drop(stdin);
            if tokio::time::timeout(Duration::from_secs(2), child.wait())
                .await
                .is_err()
            {
                let _ = child.kill().await;
            }
        }
    }
}

async fn write_line(stdin: &mut tokio::process::ChildStdin, msg: &Value) -> Result<(), String> {
    let mut line = msg.to_string();
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("writing to the MCP server: {e}"))?;
    stdin.flush().await.map_err(|e| e.to_string())
}

async fn post(
    client: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
    session: Option<&str>,
    msg: &Value,
) -> Result<reqwest::Response, String> {
    let mut req = client
        .post(url)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", PROTOCOL)
        .json(msg);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    if let Some(s) = session {
        req = req.header("mcp-session-id", s);
    }
    let res = req.send().await.map_err(|e| format!("reaching {url}: {e}"))?;
    match res.status().as_u16() {
        401 | 403 => Err(format!(
            "{url} wants signing in ({}): Stithy calls servers that take a token in a header from .mcp.json, not ones that sign in with OAuth",
            res.status()
        )),
        s if !(200..300).contains(&s) => Err(format!("{url} answered {}", res.status())),
        _ => Ok(res),
    }
}

/// The servers of a project's `.mcp.json` (`mcpServers`), by name.
pub fn servers(mcp_json: &str) -> Result<HashMap<String, Value>, String> {
    let v: Value = serde_json::from_str(mcp_json).map_err(|e| format!(".mcp.json isn't JSON: {e}"))?;
    Ok(v["mcpServers"]
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_are_taken_from_the_environment() {
        let env = |n: &str| (n == "TOKEN").then(|| "s3cret".to_owned());
        assert_eq!(expand("Bearer ${TOKEN}", &env), "Bearer s3cret");
        assert_eq!(expand("${MISSING:-x}/${TOKEN}", &env), "x/s3cret");
        assert_eq!(expand("${OPEN", &env), "${OPEN");
    }

    #[test]
    fn a_result_as_text() {
        let r = json!({ "content": [
            { "type": "text", "text": "a" },
            { "type": "resource", "resource": { "uri": "x", "text": "b" } },
            { "type": "image", "data": "…" }
        ]});
        assert_eq!(content_text(&r), "a\nb\n[image]");
        assert_eq!(
            content_text(&json!({ "content": [], "structuredContent": { "n": 1 } })),
            "{\"n\":1}"
        );
    }

    /// A stdio server in a few lines of shell: initialize, tools/list, tools/call.
    #[tokio::test]
    async fn a_stdio_server_is_listed_and_called() {
        let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *initialize*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"serverInfo\":{\"name\":\"t\",\"version\":\"1\"}}}" ;;
    *tools/list*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"tools\":[{\"name\":\"get_page\",\"annotations\":{\"readOnlyHint\":true}},{\"name\":\"delete_page\"}]}}" ;;
    *tools/call*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"Margins are 40%\"}]}}" ;;
  esac
done"#;
        let server = json!({ "command": "sh", "args": ["-c", script] });
        let within = |r| tokio::time::timeout(Duration::from_secs(10), r);
        let list = Request {
            server: server.clone(),
            op: Op::List,
        };
        let listed = within(run(&list)).await.expect("an answer");
        assert_eq!(
            listed,
            Reply::Tools(vec![
                Tool {
                    name: "get_page".into(),
                    read_only: true
                },
                Tool {
                    name: "delete_page".into(),
                    read_only: false
                },
            ])
        );
        let call = Request {
            server,
            op: Op::Call {
                tool: "get_page".into(),
                args: json!({ "page": 7 }),
            },
        };
        let called = within(run(&call)).await.expect("an answer");
        assert_eq!(called, Reply::Text("Margins are 40%".into()));
    }

    #[tokio::test]
    async fn a_missing_command_says_so() {
        let r = run(&Request {
            server: json!({ "command": "/nonexistent/server" }),
            op: Op::List,
        })
        .await;
        assert!(matches!(r, Reply::Error(e) if e.contains("starting")));
    }
}
