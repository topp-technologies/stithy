//! `stithyd acp-demo-agent`: a scripted agent that speaks the Agent Client
//! Protocol, for the tests and for trying a session without a
//! terminal without an account anywhere. Each turn it thinks, keeps a plan,
//! lists the working directory, and notes the prompt in `ACP-NOTES.md`,
//! asking permission first unless its mode lets it edit. A prompt that says
//! "slow" streams its answer for a minute (to cancel, or to restart the daemon
//! in). It keeps each conversation's messages so `session/load` works from a
//! new process too.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use stithy_core::acp::{self, Message, method};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

/// The file it notes prompts in, in its working directory.
pub const NOTES: &str = "ACP-NOTES.md";

const MODES: &[(&str, &str, &str)] = &[
    ("ask", "Ask before edits", "Asks permission before it changes a file"),
    ("edit", "Edit files", "Changes files without asking"),
    ("plan", "Plan only", "Describes what it would do, changes nothing"),
];

const MODELS: &[(&str, &str)] = &[("demo", "Demo"), ("demo-fast", "Demo (fast)")];

/// How hard it thinks: it says so in its thinking.
const THINKING: &[(&str, &str)] = &[("low", "Low"), ("medium", "Medium"), ("high", "High")];

#[derive(Clone)]
struct Out(mpsc::UnboundedSender<String>);

impl Out {
    fn send(&self, m: &Message) {
        let _ = self.0.send(m.to_line());
    }

    fn update(&self, session: &str, update: Value) {
        self.send(&Message::Notification {
            method: method::SESSION_UPDATE.into(),
            params: json!({"sessionId": session, "update": update}),
        });
    }

    fn reply(&self, id: Value, result: Result<Value, acp::RpcError>) {
        self.send(&Message::Response { id, result });
    }
}

struct Conversation {
    cwd: PathBuf,
    mode: String,
    model: String,
    thinking: String,
    cancel: watch::Sender<bool>,
}

/// Its settings as config options (with the older `modes` and `models` beside them).
fn config_options(c: &Conversation) -> Value {
    let select = |id: &str, name: &str, category: &str, current: &str, values: Vec<Value>| json!({"id": id, "name": name, "category": category, "type": "select", "currentValue": current, "options": values});
    json!([
        select(
            "mode",
            "Mode",
            "mode",
            &c.mode,
            MODES
                .iter()
                .map(|(v, n, d)| json!({"value": v, "name": n, "description": d}))
                .collect()
        ),
        select(
            "model",
            "Model",
            "model",
            &c.model,
            MODELS.iter().map(|(v, n)| json!({"value": v, "name": n})).collect()
        ),
        select(
            "thinking",
            "Thinking",
            "thought_level",
            &c.thinking,
            THINKING.iter().map(|(v, n)| json!({"value": v, "name": n})).collect()
        ),
    ])
}

struct Agent {
    out: Out,
    conversations: Mutex<HashMap<String, Conversation>>,
    /// The agent's own requests waiting for an answer.
    asked: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    next_ask: Mutex<u64>,
    history: Option<PathBuf>,
}

pub async fn run() -> i32 {
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(line) = rx.recv().await {
            if stdout.write_all(format!("{line}\n").as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });
    let agent = Arc::new(Agent {
        out: Out(tx),
        conversations: Mutex::new(HashMap::new()),
        asked: Mutex::new(HashMap::new()),
        next_ask: Mutex::new(1),
        history: stithy_core::paths::demo_dir(&crate::runner::paths::process_env()).map(|d| d.join("acp")),
    });
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Some(message) = Message::parse(&line) else {
            eprintln!("acp-demo-agent: not a message: {line}");
            continue;
        };
        let agent = agent.clone();
        agent.handle(message);
    }
    drop(agent);
    let _ = writer.await;
    0
}

impl Agent {
    fn handle(self: Arc<Self>, message: Message) {
        match message {
            Message::Request { id, method, params } => {
                tokio::spawn(async move {
                    let result = self.request(&method, params).await;
                    self.out.reply(id, result);
                });
            }
            Message::Notification { method, params } => {
                if method == method::SESSION_CANCEL
                    && let Some(session) = params.get("sessionId").and_then(Value::as_str)
                    && let Some(c) = self.conversations.lock().expect("lock").get(session)
                {
                    let _ = c.cancel.send_replace(true);
                }
            }
            Message::Response { id, result } => {
                let key = id.as_str().map(str::to_owned).unwrap_or_else(|| id.to_string());
                if let Some(tx) = self.asked.lock().expect("lock").remove(&key) {
                    let _ = tx.send(result.unwrap_or(Value::Null));
                }
            }
        }
    }

    async fn request(&self, name: &str, params: Value) -> Result<Value, acp::RpcError> {
        let session = params.get("sessionId").and_then(Value::as_str).unwrap_or("").to_owned();
        match name {
            method::INITIALIZE => Ok(json!({
                "protocolVersion": acp::PROTOCOL_VERSION,
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": true, "embeddedContext": true},
                    "sessionCapabilities": {"fork": {}},
                },
                "authMethods": [],
                "agentInfo": {"name": "stithy-acp-demo", "title": "Stithy's ACP demo agent", "version": env!("CARGO_PKG_VERSION")},
            })),
            method::SESSION_NEW => {
                let id = uuid::Uuid::new_v4().to_string();
                self.open(&id, &params);
                self.session_answer(&id)
            }
            // A copy of the conversation under a new id, its history and settings too.
            method::SESSION_FORK => {
                let id = uuid::Uuid::new_v4().to_string();
                let from = self.with(&session, |c| (c.mode.clone(), c.model.clone(), c.thinking.clone()));
                self.open(&id, &params);
                if let Some(dir) = &self.history {
                    let _ = std::fs::copy(history_file(dir, &session), history_file(dir, &id));
                }
                if let Ok((mode, model, thinking)) = from {
                    self.with(&id, |c| {
                        (c.mode, c.model, c.thinking) = (mode, model, thinking);
                    })?;
                }
                self.session_answer(&id)
            }
            method::SESSION_SET_CONFIG_OPTION => {
                let config = params.get("configId").and_then(Value::as_str).unwrap_or("");
                let value = params.get("value").and_then(Value::as_str).unwrap_or("").to_owned();
                let known = |list: &[&str]| list.contains(&value.as_str());
                let options = self.with(&session, |c| {
                    match config {
                        "mode" if known(&MODES.iter().map(|m| m.0).collect::<Vec<_>>()) => c.mode = value.clone(),
                        "model" if known(&MODELS.iter().map(|m| m.0).collect::<Vec<_>>()) => c.model = value.clone(),
                        "thinking" if known(&THINKING.iter().map(|m| m.0).collect::<Vec<_>>()) => {
                            c.thinking = value.clone()
                        }
                        _ => return Err(acp::RpcError::new(-32602, format!("no value {value:?} for {config:?}"))),
                    }
                    Ok(config_options(c))
                })??;
                Ok(json!({"configOptions": options}))
            }
            method::SESSION_LOAD => {
                self.open(&session, &params);
                for (role, text) in self.read_history(&session) {
                    let kind = if role == "user" {
                        "user_message_chunk"
                    } else {
                        "agent_message_chunk"
                    };
                    self.out.update(
                        &session,
                        json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}),
                    );
                }
                self.session_answer(&session)
            }
            method::SESSION_SET_MODE => {
                let mode = params.get("modeId").and_then(Value::as_str).unwrap_or("");
                if !MODES.iter().any(|(id, ..)| *id == mode) {
                    return Err(acp::RpcError::new(-32602, format!("no mode {mode:?}")));
                }
                self.with(&session, |c| c.mode = mode.to_owned())?;
                self.out.update(
                    &session,
                    json!({"sessionUpdate": "current_mode_update", "currentModeId": mode}),
                );
                Ok(json!({}))
            }
            method::SESSION_SET_MODEL => {
                let model = params.get("modelId").and_then(Value::as_str).unwrap_or("").to_owned();
                self.with(&session, |c| c.model = model)?;
                Ok(json!({}))
            }
            method::SESSION_PROMPT => {
                // The request is the last text: instructions may come before it.
                let text: String = params
                    .get("prompt")
                    .and_then(Value::as_array)
                    .and_then(|blocks| {
                        blocks
                            .iter()
                            .filter_map(|b| serde_json::from_value::<acp::ContentBlock>(b.clone()).ok())
                            .filter_map(|b| b.as_text())
                            .next_back()
                    })
                    .unwrap_or_default();
                let images = params
                    .get("prompt")
                    .and_then(Value::as_array)
                    .map_or(0, |b| b.iter().filter(|b| b["type"] == "image").count());
                let reason = self.turn(&session, &text, images).await?;
                Ok(json!({"stopReason": reason}))
            }
            other => Err(acp::RpcError::method_not_found(other)),
        }
    }

    fn open(&self, id: &str, params: &Value) {
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        self.conversations.lock().expect("lock").insert(
            id.to_owned(),
            Conversation {
                cwd,
                mode: "ask".into(),
                model: "demo".into(),
                thinking: "medium".into(),
                cancel: watch::channel(false).0,
            },
        );
    }

    /// What `session/new`, `session/load` and `session/fork` answer: the
    /// settings as config options, and in the older shape for older clients.
    fn session_answer(&self, session: &str) -> Result<Value, acp::RpcError> {
        let (mode, model, options) = self.with(session, |c| (c.mode.clone(), c.model.clone(), config_options(c)))?;
        let mut answer = json!({
            "modes": {
                "currentModeId": mode,
                "availableModes": MODES.iter().map(|(id, name, d)| json!({"id": id, "name": name, "description": d})).collect::<Vec<_>>(),
            },
            "models": {
                "currentModelId": model,
                "availableModels": MODELS.iter().map(|(id, name)| json!({"modelId": id, "name": name})).collect::<Vec<_>>(),
            },
        });
        answer["configOptions"] = options;
        answer["sessionId"] = json!(session);
        Ok(answer)
    }

    fn with<T>(&self, session: &str, f: impl FnOnce(&mut Conversation) -> T) -> Result<T, acp::RpcError> {
        let mut all = self.conversations.lock().expect("lock");
        let c = all
            .get_mut(session)
            .ok_or_else(|| acp::RpcError::new(-32602, format!("no session {session:?}")))?;
        Ok(f(c))
    }

    /// Asks the client and waits for its answer.
    async fn ask(&self, method: &str, params: Value) -> Value {
        let id = {
            let mut n = self.next_ask.lock().expect("lock");
            *n += 1;
            format!("ask-{n}")
        };
        let (tx, rx) = oneshot::channel();
        self.asked.lock().expect("lock").insert(id.clone(), tx);
        self.out.send(&Message::Request {
            id: json!(id),
            method: method.into(),
            params,
        });
        rx.await.unwrap_or(Value::Null)
    }

    async fn turn(&self, session: &str, text: &str, images: usize) -> Result<&'static str, acp::RpcError> {
        let turn = {
            let mut n = self.next_ask.lock().expect("lock");
            *n += 1;
            *n
        };
        let (list_id, write_id) = (format!("list-{turn}"), format!("write-{turn}"));
        let (cwd, mode, thinking, mut cancel) = self.with(session, |c| {
            c.cancel.send_replace(false);
            (c.cwd.clone(), c.mode.clone(), c.thinking.clone(), c.cancel.subscribe())
        })?;
        self.remember(session, "user", text);
        let say = |update: Value| self.out.update(session, update);
        let pause = |ms: u64| tokio::time::sleep(Duration::from_millis(ms));
        let thought = if images > 0 {
            format!("The request comes with {images} image(s).")
        } else {
            format!("Reading the request, thinking {thinking}.")
        };
        say(json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": thought}}));
        pause(150).await;
        if text.to_lowercase().contains("slow") {
            return Ok(self.slow(session, &mut cancel).await);
        }
        let plan = |first: &str, second: &str| {
            json!({"sessionUpdate": "plan", "entries": [
                {"content": "Look at the project", "priority": "medium", "status": first},
                {"content": format!("Note the request in {NOTES}"), "priority": "medium", "status": second},
            ]})
        };
        say(plan("in_progress", "pending"));
        say(
            json!({"sessionUpdate": "tool_call", "toolCallId": list_id, "title": "List files", "kind": "read", "status": "in_progress",
                   "rawInput": {"path": cwd.display().to_string()}}),
        );
        pause(150).await;
        say(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": list_id, "status": "completed",
                   "content": [{"type": "content", "content": {"type": "text", "text": list_files(&cwd)}}]}),
        );
        say(plan("completed", "in_progress"));
        if *cancel.borrow() {
            return Ok("cancelled");
        }
        let notes = cwd.join(NOTES);
        let before = std::fs::read_to_string(&notes).unwrap_or_default();
        let after = format!("{before}- {}\n", text.lines().next().unwrap_or("").trim());
        let write = json!({"toolCallId": write_id, "title": format!("Write {NOTES}"), "kind": "edit", "status": "pending",
                           "locations": [{"path": notes.display().to_string()}],
                           "content": [{"type": "diff", "path": notes.display().to_string(), "oldText": before, "newText": after}]});
        let mut call = write.clone();
        call["sessionUpdate"] = json!("tool_call");
        say(call);
        if mode == "plan" {
            say(
                json!({"sessionUpdate": "tool_call_update", "toolCallId": write_id, "status": "failed",
                       "content": [{"type": "content", "content": {"type": "text", "text": "Plan mode: nothing written."}}]}),
            );
            return Ok(self
                .answer(session, &format!("In plan mode I'd only add your request to {NOTES}."))
                .await);
        }
        if mode == "ask" {
            let answer = tokio::select! {
                a = self.ask(method::REQUEST_PERMISSION, json!({
                    "sessionId": session,
                    "toolCall": write,
                    "options": [
                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                    ],
                })) => a,
                _ = cancel.wait_for(|c| *c) => return Ok("cancelled"),
            };
            match acp::chosen_option(&answer).as_deref() {
                Some("allow") => {}
                Some("always") => {
                    let options = self.with(session, |c| {
                        c.mode = "edit".into();
                        config_options(c)
                    })?;
                    say(json!({"sessionUpdate": "current_mode_update", "currentModeId": "edit"}));
                    say(json!({"sessionUpdate": "config_option_update", "configOptions": options}));
                }
                Some(_) => {
                    say(json!({"sessionUpdate": "tool_call_update", "toolCallId": write_id, "status": "failed"}));
                    return Ok(self.answer(session, &format!("Okay, I left {NOTES} alone.")).await);
                }
                None => return Ok("cancelled"),
            }
        }
        say(json!({"sessionUpdate": "tool_call_update", "toolCallId": write_id, "status": "in_progress"}));
        if let Err(e) = std::fs::write(&notes, &after) {
            say(
                json!({"sessionUpdate": "tool_call_update", "toolCallId": write_id, "status": "failed",
                       "content": [{"type": "content", "content": {"type": "text", "text": e.to_string()}}]}),
            );
            return Ok(self.answer(session, &format!("I couldn't write {NOTES}: {e}")).await);
        }
        say(json!({"sessionUpdate": "tool_call_update", "toolCallId": write_id, "status": "completed"}));
        say(plan("completed", "completed"));
        Ok(self.answer(session, &format!("I noted your request in {NOTES}.")).await)
    }

    /// Streams an answer word by word.
    async fn answer(&self, session: &str, text: &str) -> &'static str {
        for (i, word) in text.split(' ').enumerate() {
            let chunk = if i == 0 { word.to_owned() } else { format!(" {word}") };
            self.out.update(
                session,
                json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": chunk}}),
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        self.remember(session, "agent", text);
        "end_turn"
    }

    async fn slow(&self, session: &str, cancel: &mut watch::Receiver<bool>) -> &'static str {
        let mut said = String::new();
        for i in 1..=60 {
            let chunk = format!("Step {i} of 60. ");
            said.push_str(&chunk);
            self.out.update(
                session,
                json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": chunk}}),
            );
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = cancel.wait_for(|c| *c) => {
                    self.remember(session, "agent", &said);
                    return "cancelled";
                }
            }
        }
        self.remember(session, "agent", &said);
        "end_turn"
    }

    fn remember(&self, session: &str, role: &str, text: &str) {
        let Some(dir) = &self.history else { return };
        let _ = std::fs::create_dir_all(dir);
        let line = json!({"role": role, "text": text}).to_string();
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(history_file(dir, session))
        {
            let _ = writeln!(f, "{line}");
        }
    }

    fn read_history(&self, session: &str) -> Vec<(String, String)> {
        let Some(dir) = &self.history else { return Vec::new() };
        std::fs::read_to_string(history_file(dir, session))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .map(|v| {
                (
                    v["role"].as_str().unwrap_or("").to_owned(),
                    v["text"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect()
    }
}

fn history_file(dir: &Path, session: &str) -> PathBuf {
    let safe: String = session
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    dir.join(format!("{safe}.jsonl"))
}

fn list_files(dir: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    if names.is_empty() {
        "(empty)".into()
    } else {
        names.join("\n")
    }
}
