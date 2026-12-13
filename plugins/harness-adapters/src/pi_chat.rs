//! pi as a chat: the translator between Stithy's ACP and pi's RPC
//! mode (`pi --mode rpc`, JSONL commands, responses by id and session
//! events). pi starts with its conversation already chosen on its command
//! line (new, `--session`, `--fork`), so opening one over ACP only asks pi
//! which it is. pi asks no permission itself: in a chat Stithy's extension
//! asks before tools that change things (`ctx.ui.select` with a title that
//! says so), which becomes a `session/request_permission`, so Stithy's modes
//! decide. pi's own plan mode is the extension's too, set through its
//! `/stithy-mode` command.

use std::collections::HashMap;

use serde_json::{Value, json};
use stithy_core::bridge::{ChatBridge, Said};

/// What the extension puts in a permission question's title, as JSON.
pub const PERMISSION_KEY: &str = "stithy_permission";
/// The extension's command that switches its mode.
pub const MODE_COMMAND: &str = "/stithy-mode";

const ALLOW: &str = "Allow";
const ALWAYS: &str = "Always allow";
const REJECT: &str = "Reject";

/// What a command sent to pi was for.
enum Waiting {
    /// Opening the conversation (`session/new`, `load` or `fork`): its
    /// state, then its models, then its thinking levels.
    State(Value),
    Models(Value),
    Levels(Value),
    Prompt(Value),
    /// A config option the client set: answered with them all.
    Set(Value),
    /// Nothing to answer (cancelling).
    Nothing,
}

#[derive(Default)]
pub struct PiChat {
    next: u64,
    waiting: HashMap<String, Waiting>,
    session: String,
    /// `provider/id`.
    model: Option<String>,
    models: Vec<(String, String)>,
    level: Option<String>,
    levels: Vec<String>,
    mode: String,
    /// The client's prompt, answered when pi settles.
    prompt: Option<Value>,
    /// What went wrong in the turn, for its answer.
    failed: Option<String>,
    /// Permission requests sent to the client, by their id: the extension's question.
    asked: HashMap<String, String>,
}

impl PiChat {
    pub fn new() -> Self {
        Self {
            mode: "default".into(),
            ..Self::default()
        }
    }

    fn command(&mut self, mut command: Value, waiting: Waiting) -> Said {
        self.next += 1;
        let id = format!("stithy-{}", self.next);
        command["id"] = json!(id);
        self.waiting.insert(id, waiting);
        Said::to_agent(command.to_string())
    }

    fn options(&self) -> Value {
        let mut options = vec![json!({
            "id": "mode", "name": "Mode", "category": "mode", "type": "select",
            "currentValue": self.mode,
            "options": [
                {"value": "default", "name": "Default"},
                {"value": "plan", "name": "Plan", "description": "Only reads and plans"},
            ],
        })];
        if !self.models.is_empty() {
            options.push(json!({
                "id": "model", "name": "Model", "category": "model", "type": "select",
                "currentValue": self.model,
                "options": self.models.iter().map(|(value, name)| json!({"value": value, "name": name})).collect::<Vec<_>>(),
            }));
        }
        if self.levels.len() > 1 {
            options.push(json!({
                "id": "thinking", "name": "Thinking", "category": "thought_level", "type": "select",
                "currentValue": self.level,
                "options": self.levels.iter().map(|l| json!({"value": l, "name": l})).collect::<Vec<_>>(),
            }));
        }
        Value::Array(options)
    }

    fn update(&self, update: Value) -> Said {
        Said::to_client(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": self.session, "update": update}})
                .to_string(),
        )
    }

    fn request(&mut self, id: Value, method: &str, params: &Value) -> Said {
        match method {
            "initialize" => answer(
                &id,
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {
                        "loadSession": true,
                        "promptCapabilities": {"image": true, "embeddedContext": true},
                        "sessionCapabilities": {"fork": {}},
                    },
                    "authMethods": [],
                    "agentInfo": {"name": "pi", "title": "pi (through Stithy)"},
                }),
            ),
            // pi is in the conversation its command line chose: which is it?
            "session/new" | "session/load" | "session/fork" => {
                self.command(json!({"type": "get_state"}), Waiting::State(id))
            }
            "session/prompt" => {
                let (message, images) = prompt_of(params.get("prompt"));
                self.prompt = Some(id.clone());
                self.failed = None;
                self.command(
                    json!({"type": "prompt", "message": message, "images": images, "streamingBehavior": "followUp"}),
                    Waiting::Prompt(id),
                )
            }
            "session/set_config_option" => {
                let value = params
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                match params.get("configId").and_then(Value::as_str) {
                    Some("mode") if value == "default" || value == "plan" => {
                        self.mode.clone_from(&value);
                        self.command(
                            json!({"type": "prompt", "message": format!("{MODE_COMMAND} {value}")}),
                            Waiting::Set(id),
                        )
                    }
                    Some("model") => match value.split_once('/') {
                        Some((provider, model)) => {
                            self.model = Some(value.clone());
                            self.command(
                                json!({"type": "set_model", "provider": provider, "modelId": model}),
                                Waiting::Set(id),
                            )
                        }
                        None => error(&id, &format!("{value} isn't provider/model")),
                    },
                    Some("thinking") => {
                        self.level = Some(value.clone());
                        self.command(json!({"type": "set_thinking_level", "level": value}), Waiting::Set(id))
                    }
                    _ => error(&id, "pi has no such option"),
                }
            }
            _ => error(&id, &format!("pi can't {method}")),
        }
    }

    /// pi answered one of the commands.
    fn response(&mut self, record: &Value) -> Said {
        let Some(waiting) = record
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| self.waiting.remove(id))
        else {
            return Said::default();
        };
        let ok = record.get("success").and_then(Value::as_bool).unwrap_or(false);
        let data = record.get("data").cloned().unwrap_or(Value::Null);
        let failure = || {
            record
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("pi said no")
                .to_owned()
        };
        match waiting {
            Waiting::State(id) if ok => {
                self.session = data
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                self.model = data.get("model").and_then(model_id);
                self.level = data.get("thinkingLevel").and_then(Value::as_str).map(str::to_owned);
                self.command(json!({"type": "get_available_models"}), Waiting::Models(id))
            }
            Waiting::Models(id) => {
                self.models = data
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|models| {
                        models
                            .iter()
                            .filter_map(|m| {
                                let id = model_id(m)?;
                                let name = m.get("name").and_then(Value::as_str).unwrap_or(&id).to_owned();
                                Some((id, name))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.command(json!({"type": "get_available_thinking_levels"}), Waiting::Levels(id))
            }
            Waiting::Levels(id) => {
                self.levels = data
                    .get("levels")
                    .and_then(Value::as_array)
                    .map(|l| l.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                    .unwrap_or_default();
                answer(&id, json!({"sessionId": self.session, "configOptions": self.options()}))
            }
            Waiting::State(id) => error(&id, &failure()),
            Waiting::Prompt(id) if !ok => {
                self.prompt = None;
                error(&id, &failure())
            }
            // An extension's command took it: no turn follows.
            Waiting::Prompt(id) if data.get("disposition").and_then(Value::as_str) == Some("handled") => {
                self.prompt = None;
                answer(&id, json!({"stopReason": "end_turn"}))
            }
            Waiting::Prompt(_) | Waiting::Nothing => Said::default(),
            Waiting::Set(id) if ok => answer(&id, json!({"configOptions": self.options()})),
            Waiting::Set(id) => error(&id, &failure()),
        }
    }

    fn event(&mut self, record: &Value) -> Said {
        let kind = record.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "message_update" => {
                let event = &record["assistantMessageEvent"];
                let text = event.get("delta").and_then(Value::as_str).unwrap_or_default();
                match event.get("type").and_then(Value::as_str) {
                    Some("text_delta") if !text.is_empty() => self.update(
                        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
                    ),
                    Some("thinking_delta") if !text.is_empty() => self.update(
                        json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}}),
                    ),
                    _ => Said::default(),
                }
            }
            "message_end" => {
                let message = &record["message"];
                if message.get("role").and_then(Value::as_str) == Some("assistant")
                    && message.get("stopReason").and_then(Value::as_str) == Some("error")
                {
                    self.failed = Some(
                        message
                            .get("errorMessage")
                            .and_then(Value::as_str)
                            .unwrap_or("the model failed")
                            .to_owned(),
                    );
                }
                Said::default()
            }
            "tool_execution_start" => {
                let tool = record.get("toolName").and_then(Value::as_str).unwrap_or_default();
                let args = record.get("args").cloned().unwrap_or(Value::Null);
                let mut call = tool_call(record, tool, &args);
                call["sessionUpdate"] = json!("tool_call");
                call["status"] = json!("in_progress");
                self.update(call)
            }
            "tool_execution_end" => {
                let failed = record.get("isError").and_then(Value::as_bool).unwrap_or(false);
                let text = result_text(&record["result"]);
                self.update(json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": record.get("toolCallId"),
                    "status": if failed { "failed" } else { "completed" },
                    "content": [{"type": "content", "content": {"type": "text", "text": text}}],
                }))
            }
            "thinking_level_changed" => {
                self.level = record.get("level").and_then(Value::as_str).map(str::to_owned);
                self.update(json!({"sessionUpdate": "config_option_update", "configOptions": self.options()}))
            }
            "agent_settled" => {
                let Some(id) = self.prompt.take() else {
                    return Said::default();
                };
                let aborted = record.get("aborted").and_then(Value::as_bool).unwrap_or(false);
                match self.failed.take() {
                    Some(why) if !aborted => error(&id, &why),
                    _ => answer(
                        &id,
                        json!({"stopReason": if aborted { "cancelled" } else { "end_turn" }}),
                    ),
                }
            }
            "extension_ui_request" => self.asks(record),
            _ => Said::default(),
        }
    }

    /// The extension asks something: a permission question goes to the
    /// client; any other dialog is dismissed (there is nobody at a TUI).
    fn asks(&mut self, record: &Value) -> Said {
        let id = record.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let method = record.get("method").and_then(Value::as_str).unwrap_or_default();
        if !matches!(method, "select" | "confirm" | "input" | "editor") {
            return Said::default();
        }
        let question = record
            .get("title")
            .and_then(Value::as_str)
            .and_then(|t| serde_json::from_str::<Value>(t).ok())
            .and_then(|t| t.get(PERMISSION_KEY).cloned());
        let Some(question) = question.filter(|_| method == "select") else {
            return Said::to_agent(json!({"type": "extension_ui_response", "id": id, "cancelled": true}).to_string());
        };
        let tool = question.get("toolName").and_then(Value::as_str).unwrap_or_default();
        let args = question.get("input").cloned().unwrap_or(Value::Null);
        let mut call = tool_call(&question, tool, &args);
        call["status"] = json!("pending");
        let request = format!("pi-ask-{id}");
        self.asked.insert(request.clone(), id);
        Said::to_client(
            json!({
                "jsonrpc": "2.0", "id": request, "method": "session/request_permission",
                "params": {
                    "sessionId": self.session,
                    "toolCall": call,
                    "options": [
                        {"optionId": "allow", "name": ALLOW, "kind": "allow_once"},
                        {"optionId": "always", "name": ALWAYS, "kind": "allow_always"},
                        {"optionId": "reject", "name": REJECT, "kind": "reject_once"},
                    ],
                },
            })
            .to_string(),
        )
    }

    /// The client answered a permission request.
    fn answered(&mut self, id: &str, record: &Value) -> Said {
        let Some(ui) = self.asked.remove(id) else {
            return Said::default();
        };
        let outcome = &record["result"]["outcome"];
        let chosen = match (
            outcome.get("outcome").and_then(Value::as_str),
            outcome.get("optionId").and_then(Value::as_str),
        ) {
            (Some("selected"), Some("allow")) => Some(ALLOW),
            (Some("selected"), Some("always")) => Some(ALWAYS),
            (Some("selected"), _) => Some(REJECT),
            _ => None,
        };
        Said::to_agent(
            match chosen {
                Some(value) => json!({"type": "extension_ui_response", "id": ui, "value": value}),
                None => json!({"type": "extension_ui_response", "id": ui, "cancelled": true}),
            }
            .to_string(),
        )
    }
}

impl ChatBridge for PiChat {
    fn client_said(&mut self, line: &str) -> Said {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return Said::default();
        };
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        match (message.get("id").cloned(), method) {
            (Some(id), Some(method)) => self.request(id, method, &params),
            (None, Some("session/cancel")) => self.command(json!({"type": "abort"}), Waiting::Nothing),
            (Some(id), None) => match id.as_str() {
                Some(id) => self.answered(id, &message),
                None => Said::default(),
            },
            _ => Said::default(),
        }
    }

    fn agent_said(&mut self, line: &str) -> Said {
        let Ok(record) = serde_json::from_str::<Value>(line.trim_end_matches('\r')) else {
            return Said::default();
        };
        if record.get("type").and_then(Value::as_str) == Some("response") {
            self.response(&record)
        } else {
            self.event(&record)
        }
    }
}

fn answer(id: &Value, result: Value) -> Said {
    Said::to_client(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
}

fn error(id: &Value, message: &str) -> Said {
    Said::to_client(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": message}}).to_string())
}

/// `provider/id` of one of pi's models.
fn model_id(model: &Value) -> Option<String> {
    let provider = model.get("provider")?.as_str()?;
    let id = model.get("id")?.as_str()?;
    Some(format!("{provider}/{id}"))
}

/// An ACP prompt as pi takes it: its text, and its images.
fn prompt_of(blocks: Option<&Value>) -> (String, Vec<Value>) {
    let mut text = Vec::new();
    let mut images = Vec::new();
    for block in blocks.and_then(Value::as_array).into_iter().flatten() {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => text.push(block.get("text").and_then(Value::as_str).unwrap_or_default().to_owned()),
            Some("image") => images.push(json!({
                "type": "image",
                "data": block.get("data"),
                "mimeType": block.get("mimeType"),
            })),
            Some("resource_link") => {
                let uri = block.get("uri").and_then(Value::as_str).unwrap_or_default();
                text.push(format!("- {}", uri.strip_prefix("file://").unwrap_or(uri)));
            }
            Some("resource") => {
                if let Some(t) = block["resource"].get("text").and_then(Value::as_str) {
                    text.push(t.to_owned());
                }
            }
            _ => {}
        }
    }
    (text.join("\n\n"), images)
}

/// An ACP tool call for one of pi's: its title and kind.
fn tool_call(record: &Value, tool: &str, args: &Value) -> Value {
    let field = |key: &str| args.get(key).and_then(Value::as_str);
    let path = field("path").or_else(|| field("file_path"));
    let (kind, title) = match tool {
        "read" => ("read", format!("Read {}", path.unwrap_or_default())),
        "grep" | "find" | "ls" => (
            "search",
            format!("{tool} {}", field("pattern").or(path).unwrap_or_default()),
        ),
        "edit" => ("edit", format!("Edit {}", path.unwrap_or_default())),
        "write" => ("edit", format!("Write {}", path.unwrap_or_default())),
        "bash" => ("execute", field("command").unwrap_or_default().to_owned()),
        other => ("other", other.to_owned()),
    };
    let mut call = json!({
        "toolCallId": record.get("toolCallId"),
        "title": title.trim(),
        "kind": kind,
        "rawInput": args,
    });
    if let Some(path) = path {
        call["locations"] = json!([{"path": path}]);
    }
    call
}

/// The text of a tool's result.
fn result_text(result: &Value) -> String {
    match result.get("content") {
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
