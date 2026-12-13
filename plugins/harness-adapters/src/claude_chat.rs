//! Claude Code as a chat: the translator between Stithy's ACP and
//! Claude Code's stream-json (`claude -p --input-format stream-json
//! --output-format stream-json`), whose control channel carries interrupts,
//! modes, models and its permission questions (`can_use_tool`, with
//! `--permission-prompt-tool stdio`). Claude starts in its default mode, so
//! it asks before what needs asking and Stithy's four modes decide; Plan is
//! Claude's own plan mode. Its conversation is chosen on its command line
//! (`--session-id`, `--resume`, `--fork-session`) with an id Stithy picked,
//! which the launch hands over in the translator's config.

use std::collections::HashMap;

use serde_json::{Value, json};
use stithy_core::bridge::{ChatBridge, Said};

/// What the launch tells the translator, as JSON: the session's id, and its
/// model and effort from the command line.
#[derive(Debug, Clone, Default)]
pub struct ClaudeChatConfig {
    pub session: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl ClaudeChatConfig {
    pub fn to_json(&self) -> String {
        json!({"session": self.session, "model": self.model, "effort": self.effort}).to_string()
    }

    fn parse(config: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(config).map_err(|e| format!("not Claude Code's chat config: {e}"))?;
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
        Ok(Self {
            session: text("session").ok_or("Claude Code's chat config names no session")?,
            model: text("model"),
            effort: text("effort"),
        })
    }
}

/// What a control request sent to Claude was for.
enum Waiting {
    /// Opening the conversation: Claude's models.
    Open(Value),
    /// A config option the client set.
    Set(Value),
    Nothing,
}

pub struct ClaudeChat {
    config: ClaudeChatConfig,
    next: u64,
    waiting: HashMap<String, Waiting>,
    /// (value, name, effort levels)
    models: Vec<(String, String, Vec<String>)>,
    model: String,
    effort: Option<String>,
    mode: String,
    prompt: Option<Value>,
    cancelling: bool,
    /// Permission requests sent to the client: Claude's request, the tool's
    /// input, and whether it asks the person questions (AskUserQuestion).
    asked: HashMap<String, (String, Value, bool)>,
}

impl ClaudeChat {
    pub fn new(config: &str) -> Result<Self, String> {
        let config = ClaudeChatConfig::parse(config)?;
        Ok(Self {
            model: config.model.clone().unwrap_or_else(|| "default".into()),
            effort: config.effort.clone(),
            config,
            next: 0,
            waiting: HashMap::new(),
            models: Vec::new(),
            mode: "default".into(),
            prompt: None,
            cancelling: false,
            asked: HashMap::new(),
        })
    }

    fn control(&mut self, request: Value, waiting: Waiting) -> Said {
        self.next += 1;
        let id = format!("stithy-{}", self.next);
        let line = json!({"type": "control_request", "request_id": id, "request": request}).to_string();
        self.waiting.insert(id, waiting);
        Said::to_agent(line)
    }

    fn levels(&self) -> Vec<String> {
        self.models
            .iter()
            .find(|(value, ..)| *value == self.model)
            .or_else(|| self.models.first())
            .map(|(.., levels)| levels.clone())
            .unwrap_or_default()
    }

    fn options(&self) -> Value {
        let mut options = vec![json!({
            "id": "mode", "name": "Mode", "category": "mode", "type": "select",
            "currentValue": self.mode,
            "options": [
                {"value": "default", "name": "Default"},
                {"value": "plan", "name": "Plan", "description": "Plans, then asks before carrying it out"},
            ],
        })];
        if !self.models.is_empty() {
            let mut values: Vec<Value> = self
                .models
                .iter()
                .map(|(value, name, _)| json!({"value": value, "name": name}))
                .collect();
            if !self.models.iter().any(|(value, ..)| *value == self.model) {
                values.push(json!({"value": self.model, "name": self.model}));
            }
            options.push(json!({
                "id": "model", "name": "Model", "category": "model", "type": "select",
                "currentValue": self.model, "options": values,
            }));
        }
        let levels = self.levels();
        if !levels.is_empty() {
            options.push(json!({
                "id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
                "currentValue": self.effort,
                "options": levels.iter().map(|l| json!({"value": l, "name": l})).collect::<Vec<_>>(),
            }));
        }
        Value::Array(options)
    }

    fn update(&self, update: Value) -> Said {
        Said::to_client(
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": self.config.session, "update": update}})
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
                    "agentInfo": {"name": "claude-code", "title": "Claude Code (through Stithy)"},
                }),
            ),
            // Claude is in the conversation its command line chose.
            "session/new" | "session/load" | "session/fork" => {
                self.control(json!({"subtype": "initialize"}), Waiting::Open(id))
            }
            "session/prompt" => {
                self.prompt = Some(id);
                self.cancelling = false;
                Said::to_agent(
                    json!({
                        "type": "user",
                        "message": {"role": "user", "content": content_of(params.get("prompt"))},
                        "parent_tool_use_id": null,
                        "session_id": self.config.session,
                    })
                    .to_string(),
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
                        self.control(
                            json!({"subtype": "set_permission_mode", "mode": value}),
                            Waiting::Set(id),
                        )
                    }
                    Some("model") => {
                        self.model.clone_from(&value);
                        self.control(json!({"subtype": "set_model", "model": value}), Waiting::Set(id))
                    }
                    Some("effort") => {
                        self.effort = Some(value.clone());
                        self.control(
                            json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": value}}),
                            Waiting::Set(id),
                        )
                    }
                    _ => error(&id, "Claude Code has no such option"),
                }
            }
            _ => error(&id, &format!("Claude Code can't {method}")),
        }
    }

    /// Claude answered one of the control requests.
    fn control_response(&mut self, response: &Value) -> Said {
        let Some(waiting) = response
            .get("request_id")
            .and_then(Value::as_str)
            .and_then(|id| self.waiting.remove(id))
        else {
            return Said::default();
        };
        let ok = response.get("subtype").and_then(Value::as_str) == Some("success");
        let failure = || {
            response
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Claude Code said no")
                .to_owned()
        };
        match waiting {
            Waiting::Open(id) => {
                if let Some(models) = response["response"].get("models").and_then(Value::as_array) {
                    self.models = models
                        .iter()
                        .filter_map(|m| {
                            let value = m.get("value")?.as_str()?.to_owned();
                            let name = m
                                .get("displayName")
                                .and_then(Value::as_str)
                                .unwrap_or(&value)
                                .to_owned();
                            let levels = m
                                .get("supportedEffortLevels")
                                .and_then(Value::as_array)
                                .map(|l| l.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                                .unwrap_or_default();
                            Some((value, name, levels))
                        })
                        .collect();
                    // Nothing asked for, and no "default" among them (the demo
                    // agent's): it runs with the first.
                    if self.config.model.is_none()
                        && !self.models.iter().any(|(value, ..)| *value == self.model)
                        && let Some((first, ..)) = self.models.first()
                    {
                        self.model = first.clone();
                    }
                }
                answer(
                    &id,
                    json!({"sessionId": self.config.session, "configOptions": self.options()}),
                )
            }
            Waiting::Set(id) if ok => answer(&id, json!({"configOptions": self.options()})),
            Waiting::Set(id) => error(&id, &failure()),
            Waiting::Nothing => Said::default(),
        }
    }

    /// Claude asks: a permission question goes to the client; anything
    /// else it may ask a host of (hooks, MCP servers of the SDK's) isn't
    /// Stithy's, so it hears no.
    fn control_request(&mut self, record: &Value) -> Said {
        let request_id = record
            .get("request_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let request = &record["request"];
        if request.get("subtype").and_then(Value::as_str) != Some("can_use_tool") {
            return Said::to_agent(
                json!({"type": "control_response", "response": {"subtype": "error", "request_id": request_id, "error": "Stithy doesn't answer this"}})
                    .to_string(),
            );
        }
        let tool = request.get("tool_name").and_then(Value::as_str).unwrap_or_default();
        let input = request.get("input").cloned().unwrap_or(Value::Null);
        let mut call = tool_call(request.get("tool_use_id").cloned().unwrap_or(Value::Null), tool, &input);
        call["status"] = json!("pending");
        let ask = format!("cc-ask-{request_id}");
        // Its own questions go to the person as Stithy's questions
        // (`acp::QUESTIONS`); the answers come back as the tool's input.
        if tool == crate::claude::ASK_TOOL
            && let Some(questions) = crate::claude::asked_questions(&input)
        {
            self.asked.insert(ask.clone(), (request_id, input, true));
            return Said::to_client(
                json!({
                    "jsonrpc": "2.0", "id": ask, "method": "session/request_permission",
                    "params": {
                        "sessionId": self.config.session,
                        "toolCall": call,
                        "options": [
                            {"optionId": "answer", "name": "Answer", "kind": "allow_once"},
                            {"optionId": "dismiss", "name": "Don't answer", "kind": "reject_once"},
                        ],
                        "_meta": {stithy_core::acp::QUESTIONS: questions},
                    },
                })
                .to_string(),
            );
        }
        self.asked.insert(ask.clone(), (request_id, input, false));
        Said::to_client(
            json!({
                "jsonrpc": "2.0", "id": ask, "method": "session/request_permission",
                "params": {
                    "sessionId": self.config.session,
                    "toolCall": call,
                    "options": [
                        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "always", "name": "Always allow", "kind": "allow_always"},
                        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                    ],
                },
            })
            .to_string(),
        )
    }

    /// The client answered a permission request.
    fn answered(&mut self, id: &str, record: &Value) -> Said {
        let Some((request_id, input, questions)) = self.asked.remove(id) else {
            return Said::default();
        };
        let outcome = &record["result"]["outcome"];
        let allowed = outcome.get("outcome").and_then(Value::as_str) == Some("selected")
            && matches!(
                outcome.get("optionId").and_then(Value::as_str),
                Some("allow" | "always" | "answer")
            );
        let decision = match (allowed, questions) {
            // Claude takes the answers by the question's text.
            (true, true) => {
                let replies = stithy_core::acp::answers(&record["result"]).unwrap_or_default();
                let answers: serde_json::Map<String, Value> = input["questions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .zip(replies)
                    .filter_map(|(q, reply)| Some((q.get("question")?.as_str()?.to_owned(), json!(reply?))))
                    .collect();
                let mut input = input;
                input["answers"] = Value::Object(answers);
                json!({"behavior": "allow", "updatedInput": input})
            }
            (true, false) => json!({"behavior": "allow", "updatedInput": input}),
            (false, true) => {
                json!({"behavior": "deny", "message": "The user didn't answer. Go on as you see fit, or ask in your reply."})
            }
            (false, false) => {
                json!({"behavior": "deny", "message": "The user turned this down. Ask them what to do instead."})
            }
        };
        Said::to_agent(
            json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": decision}})
                .to_string(),
        )
    }

    fn message(&mut self, record: &Value) -> Said {
        // A sub-agent's messages are its own, not the conversation's.
        if record.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
            return Said::default();
        }
        match record.get("type").and_then(Value::as_str).unwrap_or_default() {
            "stream_event" => {
                let event = &record["event"];
                if event.get("type").and_then(Value::as_str) != Some("content_block_delta") {
                    return Said::default();
                }
                let delta = &event["delta"];
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => chunk(self, "agent_message_chunk", delta.get("text")),
                    Some("thinking_delta") => chunk(self, "agent_thought_chunk", delta.get("thinking")),
                    _ => Said::default(),
                }
            }
            // Its text came streaming; its tool calls come complete here.
            "assistant" => {
                let mut said = Said::default();
                for block in record["message"]["content"].as_array().into_iter().flatten() {
                    if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                        let tool = block.get("name").and_then(Value::as_str).unwrap_or_default();
                        let input = block.get("input").cloned().unwrap_or(Value::Null);
                        let mut call = tool_call(block.get("id").cloned().unwrap_or(Value::Null), tool, &input);
                        call["sessionUpdate"] = json!("tool_call");
                        call["status"] = json!("in_progress");
                        said = said.and(self.update(call));
                    }
                }
                said
            }
            "user" => {
                let mut said = Said::default();
                for block in record["message"]["content"].as_array().into_iter().flatten() {
                    if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                        let failed = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        said = said.and(self.update(json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": block.get("tool_use_id"),
                            "status": if failed { "failed" } else { "completed" },
                            "content": [{"type": "content", "content": {"type": "text", "text": result_text(block.get("content"))}}],
                        })));
                    }
                }
                said
            }
            "result" => {
                let Some(id) = self.prompt.take() else {
                    return Said::default();
                };
                let failed = record.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                    || record
                        .get("subtype")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s != "success");
                if self.cancelling {
                    self.cancelling = false;
                    return answer(&id, json!({"stopReason": "cancelled"}));
                }
                if failed {
                    let why = record
                        .get("result")
                        .and_then(Value::as_str)
                        .filter(|r| !r.is_empty())
                        .or_else(|| record.get("subtype").and_then(Value::as_str))
                        .unwrap_or("Claude Code failed");
                    return error(&id, why);
                }
                let reason = match record.get("stop_reason").and_then(Value::as_str) {
                    Some("max_tokens") => "max_tokens",
                    Some("refusal") => "refusal",
                    _ => "end_turn",
                };
                answer(&id, json!({"stopReason": reason}))
            }
            _ => Said::default(),
        }
    }
}

fn chunk(chat: &ClaudeChat, kind: &str, text: Option<&Value>) -> Said {
    match text.and_then(Value::as_str).filter(|t| !t.is_empty()) {
        Some(text) => chat.update(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}})),
        None => Said::default(),
    }
}

impl ChatBridge for ClaudeChat {
    fn client_said(&mut self, line: &str) -> Said {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return Said::default();
        };
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        match (message.get("id").cloned(), method) {
            (Some(id), Some(method)) => self.request(id, method, &params),
            (None, Some("session/cancel")) => {
                self.cancelling = self.prompt.is_some();
                self.control(json!({"subtype": "interrupt"}), Waiting::Nothing)
            }
            (Some(id), None) => match id.as_str() {
                Some(id) => self.answered(id, &message),
                None => Said::default(),
            },
            _ => Said::default(),
        }
    }

    fn agent_said(&mut self, line: &str) -> Said {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            return Said::default();
        };
        match record.get("type").and_then(Value::as_str) {
            Some("control_response") => self.control_response(&record["response"]),
            Some("control_request") => self.control_request(&record),
            _ => self.message(&record),
        }
    }
}

fn answer(id: &Value, result: Value) -> Said {
    Said::to_client(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
}

fn error(id: &Value, message: &str) -> Said {
    Said::to_client(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": message}}).to_string())
}

/// An ACP prompt as Claude takes a user message's content.
fn content_of(blocks: Option<&Value>) -> Vec<Value> {
    let mut content = Vec::new();
    for block in blocks.and_then(Value::as_array).into_iter().flatten() {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => content.push(json!({"type": "text", "text": block.get("text")})),
            Some("image") => content.push(json!({
                "type": "image",
                "source": {"type": "base64", "media_type": block.get("mimeType"), "data": block.get("data")},
            })),
            Some("resource_link") => {
                let uri = block.get("uri").and_then(Value::as_str).unwrap_or_default();
                content
                    .push(json!({"type": "text", "text": format!("- {}", uri.strip_prefix("file://").unwrap_or(uri))}));
            }
            Some("resource") => {
                if let Some(text) = block["resource"].get("text") {
                    content.push(json!({"type": "text", "text": text}));
                }
            }
            _ => {}
        }
    }
    content
}

/// An ACP tool call for one of Claude Code's.
fn tool_call(id: Value, tool: &str, input: &Value) -> Value {
    let field = |key: &str| input.get(key).and_then(Value::as_str);
    let path = field("file_path")
        .or_else(|| field("notebook_path"))
        .or_else(|| field("path"));
    let (kind, title) = match tool {
        "Read" => ("read", format!("Read {}", path.unwrap_or_default())),
        "Grep" | "Glob" => ("search", format!("{tool} {}", field("pattern").unwrap_or_default())),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => ("edit", format!("{tool} {}", path.unwrap_or_default())),
        "Bash" => ("execute", field("command").unwrap_or_default().to_owned()),
        "WebFetch" => ("fetch", field("url").unwrap_or_default().to_owned()),
        "WebSearch" => ("fetch", format!("Search: {}", field("query").unwrap_or_default())),
        "ExitPlanMode" => ("switch_mode", "Carry out the plan".to_owned()),
        "Task" | "Agent" => ("other", field("description").unwrap_or(tool).to_owned()),
        "AskUserQuestion" => (
            "other",
            match input["questions"].as_array().map(Vec::as_slice) {
                Some([one]) => format!("Ask: {}", one["question"].as_str().unwrap_or_default()),
                Some(all) => format!("Ask {} questions", all.len()),
                None => "Ask".to_owned(),
            },
        ),
        other => (
            "other",
            other
                .strip_prefix("mcp__stithy__")
                .map_or_else(|| other.to_owned(), |t| format!("Stithy: {t}")),
        ),
    };
    let mut call = json!({"toolCallId": id, "title": title.trim(), "kind": kind, "rawInput": input});
    if let Some(path) = path {
        call["locations"] = json!([{"path": path}]);
        match tool {
            "Edit" => {
                call["content"] = json!([{"type": "diff", "path": path, "oldText": input.get("old_string"), "newText": input.get("new_string")}]);
            }
            "Write" => call["content"] = json!([{"type": "diff", "path": path, "newText": input.get("content")}]),
            _ => {}
        }
    }
    if tool == "ExitPlanMode"
        && let Some(plan) = field("plan")
    {
        call["content"] = json!([{"type": "content", "content": {"type": "text", "text": plan}}]);
    }
    call
}

/// The text of a tool's result: a string, or text blocks.
fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
