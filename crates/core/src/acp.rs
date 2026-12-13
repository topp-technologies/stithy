//! The part of the Agent Client Protocol (ACP, <https://agentclientprotocol.com>)
//! Stithy speaks with agents that aren't terminal programs: JSON-RPC
//! 2.0, one message per line on the agent's stdio.
//!
//! The types are lenient on purpose: agents add fields and update kinds of
//! their own, which Stithy passes over instead of failing on.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The protocol version Stithy speaks.
pub const PROTOCOL_VERSION: u32 = 1;

/// Sent by Stithy's holder (`stithyd acp-hold`) to a client that connected
/// after the client that sent a request went away: the agent's answer to it.
/// Params: [`Orphan`].
pub const ORPHAN: &str = "_stithy/orphan";

/// Sent by the holder to a newly connected client when it had to drop some
/// of the agent's messages while nobody was connected. Params: `{count}`.
pub const DROPPED: &str = "_stithy/dropped";

pub mod method {
    pub const INITIALIZE: &str = "initialize";
    pub const SESSION_NEW: &str = "session/new";
    pub const SESSION_LOAD: &str = "session/load";
    pub const SESSION_PROMPT: &str = "session/prompt";
    pub const SESSION_CANCEL: &str = "session/cancel";
    pub const SESSION_SET_MODE: &str = "session/set_mode";
    pub const SESSION_SET_MODEL: &str = "session/set_model";
    pub const SESSION_SET_CONFIG_OPTION: &str = "session/set_config_option";
    pub const SESSION_FORK: &str = "session/fork";
    pub const SESSION_UPDATE: &str = "session/update";
    pub const REQUEST_PERMISSION: &str = "session/request_permission";
}

/// One JSON-RPC message, told apart by its fields.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request { id: Value, method: String, params: Value },
    Notification { method: String, params: Value },
    Response { id: Value, result: Result<Value, RpcError> },
}

/// A JSON-RPC error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(-32601, format!("{method} isn't supported"))
    }
}

impl std::fmt::Display for RpcError {
    /// The message, with what `data` says (a text, or its `details` or
    /// `message`): "Internal error" alone tells nobody what to do.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let detail = match &self.data {
            Some(Value::String(detail)) => Some(detail.as_str()),
            Some(Value::Object(data)) => ["details", "message"]
                .iter()
                .find_map(|k| data.get(*k).and_then(Value::as_str)),
            _ => None,
        };
        match detail.map(str::trim).filter(|d| !d.is_empty()) {
            Some(detail) => write!(f, "{}: {detail}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl Message {
    /// Reads one message; `None` when it isn't JSON-RPC.
    pub fn parse(line: &str) -> Option<Self> {
        Self::from_value(serde_json::from_str(line).ok()?)
    }

    pub fn from_value(mut v: Value) -> Option<Self> {
        let obj = v.as_object_mut()?;
        let id = obj.remove("id").filter(|id| !id.is_null());
        let params = obj.remove("params").unwrap_or(Value::Null);
        match (obj.remove("method"), id) {
            (Some(Value::String(method)), Some(id)) => Some(Self::Request { id, method, params }),
            (Some(Value::String(method)), None) => Some(Self::Notification { method, params }),
            (None, Some(id)) => {
                let result = match obj.remove("error") {
                    Some(e) => {
                        Err(serde_json::from_value(e).unwrap_or_else(|_| RpcError::new(-32603, "unknown error")))
                    }
                    None => Ok(obj.remove("result").unwrap_or(Value::Null)),
                };
                Some(Self::Response { id, result })
            }
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Request { id, method, params } => {
                serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
            }
            Self::Notification { method, params } => {
                serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params})
            }
            Self::Response { id, result: Ok(result) } => {
                serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result})
            }
            Self::Response { id, result: Err(e) } => serde_json::json!({"jsonrpc": "2.0", "id": id, "error": e}),
        }
    }

    /// The message as one line, without the newline.
    pub fn to_line(&self) -> String {
        self.to_value().to_string()
    }
}

/// [`ORPHAN`]'s params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Orphan {
    pub method: String,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<RpcError>,
}

// --- initialize -----------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResponse {
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub agent_capabilities: AgentCapabilities,
    #[serde(default)]
    pub auth_methods: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_info: Option<Implementation>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    #[serde(default)]
    pub load_session: bool,
    #[serde(default)]
    pub prompt_capabilities: PromptCapabilities,
    #[serde(default)]
    pub session_capabilities: SessionCapabilities,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCapabilities {
    /// `session/fork`, without cursors (the agent picks where it forks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<Value>,
}

impl AgentCapabilities {
    pub fn can_fork(&self) -> bool {
        self.session_capabilities.fork.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptCapabilities {
    #[serde(default)]
    pub image: bool,
    #[serde(default)]
    pub embedded_context: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Implementation {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub version: String,
}

/// What Stithy says in `initialize`: it serves the agent neither files nor
/// terminals; the agent uses its own tools.
pub fn initialize_params() -> Value {
    serde_json::json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
        "clientInfo": {"name": "stithy", "title": "Stithy", "version": env!("CARGO_PKG_VERSION")},
    })
}

// --- sessions ---------------------------------------------------------------

/// An MCP server the agent should connect to (stdio).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<EnvVariable>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvVariable {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionRequest {
    pub cwd: String,
    pub mcp_servers: Vec<McpServer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadSessionRequest {
    pub session_id: String,
    pub cwd: String,
    pub mcp_servers: Vec<McpServer>,
}

/// `session/new`'s answer; `session/load`'s without the id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResponse {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modes: Option<SessionModes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<SessionModels>,
    /// What can be set for the session; preferred over `modes` and `models`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config_options: Vec<ConfigOption>,
}

// --- config options -----------------------------------------------------------

/// The categories Stithy sets: the agent's mode, its model and how hard it thinks.
pub mod category {
    pub const MODE: &str = "mode";
    pub const MODEL: &str = "model";
    pub const THOUGHT_LEVEL: &str = "thought_level";
}

/// A setting of the session the agent offers (`configOptions`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// "select" (Stithy doesn't advertise booleans, so the agent sends only these).
    #[serde(rename = "type", default = "select")]
    pub kind: String,
    #[serde(default)]
    pub current_value: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ConfigEntry>,
}

fn select() -> String {
    "select".into()
}

/// A value, or a group of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ConfigEntry {
    Group {
        group: String,
        name: String,
        options: Vec<ConfigValue>,
    },
    Value(ConfigValue),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigValue {
    pub value: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl ConfigOption {
    /// Its values, groups flattened, in the agent's order.
    pub fn values(&self) -> Vec<&ConfigValue> {
        self.options
            .iter()
            .flat_map(|e| match e {
                ConfigEntry::Group { options, .. } => options.iter().collect::<Vec<_>>(),
                ConfigEntry::Value(v) => vec![v],
            })
            .collect()
    }

    pub fn current(&self) -> Option<&str> {
        self.current_value.as_str()
    }

    pub fn has(&self, value: &str) -> bool {
        self.values().iter().any(|v| v.value == value)
    }
}

/// The first option of a category.
pub fn option_of<'a>(options: &'a [ConfigOption], category: &str) -> Option<&'a ConfigOption> {
    options
        .iter()
        .find(|o| o.category.as_deref() == Some(category) && o.kind == "select")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModes {
    pub current_mode_id: String,
    #[serde(default)]
    pub available_modes: Vec<SessionMode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMode {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModels {
    pub current_model_id: String,
    #[serde(default)]
    pub available_models: Vec<SessionModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModel {
    pub model_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptRequest {
    pub session_id: String,
    pub prompt: Vec<ContentBlock>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptResponse {
    pub stop_reason: StopReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
    #[serde(other)]
    Other,
}

// --- content ------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
    ResourceLink {
        uri: String,
        #[serde(default)]
        name: String,
    },
    Resource {
        resource: Value,
    },
    #[serde(other)]
    Other,
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// What the block says as text, if anything.
    pub fn as_text(&self) -> Option<String> {
        match self {
            Self::Text { text } => Some(text.clone()),
            Self::ResourceLink { uri, name } => Some(if name.is_empty() { uri.clone() } else { name.clone() }),
            Self::Resource { resource } => resource
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| resource.get("uri").and_then(Value::as_str))
                .map(str::to_owned),
            Self::Image { .. } | Self::Other => None,
        }
    }
}

/// What a tool call shows: content, a diff, or a terminal (which Stithy
/// doesn't host, so it shows none).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolCallContent {
    Content {
        content: ContentBlock,
    },
    Diff {
        path: String,
        #[serde(rename = "oldText", default)]
        old_text: Option<String>,
        #[serde(rename = "newText")]
        new_text: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
    #[serde(other)]
    Other,
}

/// A tool call as `tool_call` reports it, or the fields a
/// `tool_call_update` (and a permission request) changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub tool_call_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolCallStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ToolCallContent>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<ToolCallLocation>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCallLocation {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanEntry {
    pub content: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub status: String,
}

// --- session/update -------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNotification {
    pub session_id: String,
    pub update: SessionUpdate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "sessionUpdate", rename_all = "snake_case")]
pub enum SessionUpdate {
    UserMessageChunk {
        content: ContentBlock,
    },
    AgentMessageChunk {
        content: ContentBlock,
    },
    AgentThoughtChunk {
        content: ContentBlock,
    },
    ToolCall(ToolCall),
    ToolCallUpdate(ToolCall),
    Plan {
        entries: Vec<PlanEntry>,
    },
    #[serde(rename_all = "camelCase")]
    ConfigOptionUpdate {
        #[serde(default)]
        config_options: Vec<ConfigOption>,
    },
    #[serde(rename_all = "camelCase")]
    CurrentModeUpdate {
        current_mode_id: String,
    },
    #[serde(rename_all = "camelCase")]
    AvailableCommandsUpdate {
        #[serde(default)]
        available_commands: Vec<Value>,
    },
    #[serde(other)]
    Other,
}

// --- permission -------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub session_id: String,
    pub tool_call: ToolCall,
    pub options: Vec<PermissionOption>,
    /// Extensions: Stithy's questions ([`QUESTIONS`]).
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Stithy's extension of ACP for an agent's own questions: a
/// permission request whose `_meta` has this key, the questions
/// ([`crate::Question`]s), asks the person them instead of allowing a tool.
/// The answer picks its option that allows and has the answers under
/// [`ANSWERS`] in its `_meta`: one per question, in words, `null` for one
/// skipped. A translator (Claude Code's) gives them to its agent.
pub const QUESTIONS: &str = "stithy/questions";
/// See [`QUESTIONS`].
pub const ANSWERS: &str = "stithy/answers";

impl PermissionRequest {
    /// The questions it asks, if it is one of Stithy's ([`QUESTIONS`]).
    pub fn questions(&self) -> Option<Vec<crate::Question>> {
        let questions: Vec<crate::Question> =
            serde_json::from_value(self.meta.as_ref()?.get(QUESTIONS)?.clone()).ok()?;
        (!questions.is_empty()).then_some(questions)
    }
}

/// The answer to a permission request that asks questions ([`QUESTIONS`]):
/// `option` chosen, with the answers.
pub fn answered_outcome(option: &str, answers: &[Option<String>]) -> Value {
    serde_json::json!({
        "outcome": {"outcome": "selected", "optionId": option},
        "_meta": {ANSWERS: answers},
    })
}

/// The answers in a permission request's answer ([`ANSWERS`]), if it has them.
pub fn answers(result: &Value) -> Option<Vec<Option<String>>> {
    serde_json::from_value(result.get("_meta")?.get(ANSWERS)?.clone()).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: PermissionOptionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum PermissionOptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
    #[serde(other)]
    Other,
}

impl PermissionOptionKind {
    pub fn allows(self) -> bool {
        matches!(self, Self::AllowOnce | Self::AllowAlways)
    }
}

/// The answer to a permission request: the chosen option, or none (the turn
/// was cancelled).
pub fn permission_outcome(option: Option<&str>) -> Value {
    match option {
        Some(id) => serde_json::json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => serde_json::json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// The option a permission request's answer chose; `None` when it was cancelled.
pub fn chosen_option(result: &Value) -> Option<String> {
    let outcome = result.get("outcome")?;
    (outcome.get("outcome")?.as_str()? == "selected")
        .then(|| outcome.get("optionId")?.as_str().map(str::to_owned))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_ride_on_a_permission_request_and_answers_on_its_answer() {
        let request: PermissionRequest = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "toolCall": {"toolCallId": "t1", "title": "Ask: Which database?"},
            "options": [{"optionId": "answer", "name": "Answer", "kind": "allow_once"}],
            "_meta": {QUESTIONS: [{"question": "Which database?", "options": [{"label": "Postgres"}]}]},
        }))
        .unwrap();
        let questions = request.questions().unwrap();
        assert_eq!(
            (questions[0].question.as_str(), questions[0].options.len()),
            ("Which database?", 1)
        );
        // A plain permission request asks none.
        let plain = PermissionRequest { meta: None, ..request };
        assert!(plain.questions().is_none());

        let result = answered_outcome("answer", &[Some("Postgres".into()), None]);
        assert_eq!(chosen_option(&result).as_deref(), Some("answer"));
        assert_eq!(answers(&result), Some(vec![Some("Postgres".to_owned()), None]));
        assert_eq!(answers(&permission_outcome(Some("answer"))), None);
    }

    #[test]
    fn config_options_read_flat_and_grouped() {
        let answer: SessionResponse = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "configOptions": [
                {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "ask",
                 "options": [{"value": "ask", "name": "Ask"}, {"value": "code", "name": "Code"}]},
                {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "a",
                 "options": [{"group": "recommended", "name": "Recommended", "options": [{"value": "a", "name": "A"}]},
                             {"group": "other", "name": "Other", "options": [{"value": "b", "name": "B"}]}]},
                {"id": "x", "name": "X", "category": "_ours", "type": "select", "currentValue": "1", "options": []},
            ],
        }))
        .unwrap();
        let model = option_of(&answer.config_options, category::MODEL).unwrap();
        assert_eq!(
            model.values().iter().map(|v| v.value.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            option_of(&answer.config_options, category::MODE).unwrap().current(),
            Some("ask")
        );
        assert!(option_of(&answer.config_options, category::THOUGHT_LEVEL).is_none());
        let caps: AgentCapabilities =
            serde_json::from_value(serde_json::json!({"sessionCapabilities": {"fork": {}}})).unwrap();
        assert!(caps.can_fork());
    }
    use serde_json::json;

    #[test]
    fn messages_are_told_apart() {
        let req = Message::parse(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).unwrap();
        assert!(matches!(req, Message::Request { ref method, .. } if method == "initialize"));
        let note = Message::parse(r#"{"jsonrpc":"2.0","method":"session/update","params":{"a":1}}"#).unwrap();
        assert!(matches!(note, Message::Notification { .. }));
        let ok = Message::parse(r#"{"jsonrpc":"2.0","id":"x","result":{"b":2}}"#).unwrap();
        assert_eq!(
            ok,
            Message::Response {
                id: json!("x"),
                result: Ok(json!({"b": 2}))
            }
        );
        let err = Message::parse(r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32601,"message":"no"}}"#).unwrap();
        assert!(matches!(err, Message::Response { result: Err(ref e), .. } if e.code == -32601));
        assert_eq!(Message::parse("not json"), None);
        assert_eq!(Message::parse("[1,2]"), None);
    }

    #[test]
    fn an_errors_details_are_said() {
        let said = |data| {
            RpcError {
                code: -32603,
                message: "Internal error".into(),
                data,
            }
            .to_string()
        };
        assert_eq!(
            said(Some(json!({"details": "No model selected.\n"}))),
            "Internal error: No model selected."
        );
        assert_eq!(said(Some(json!("gone"))), "Internal error: gone");
        assert_eq!(said(Some(json!({"uri": "x"}))), "Internal error");
        assert_eq!(said(None), "Internal error");
    }

    #[test]
    fn a_message_survives_a_round_trip() {
        let m = Message::Request {
            id: json!(7),
            method: "session/prompt".into(),
            params: json!({"sessionId": "s"}),
        };
        assert_eq!(Message::parse(&m.to_line()), Some(m));
    }

    #[test]
    fn updates_of_unknown_kinds_are_passed_over() {
        let n: SessionNotification = serde_json::from_value(json!({
            "sessionId": "s",
            "update": {"sessionUpdate": "something_new", "x": 1}
        }))
        .unwrap();
        assert_eq!(n.update, SessionUpdate::Other);
        let n: SessionNotification = serde_json::from_value(json!({
            "sessionId": "s",
            "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Read a.rs", "kind": "read",
                       "status": "pending", "extra": true, "content": [{"type": "terminal", "terminalId": "x"}]}
        }))
        .unwrap();
        let SessionUpdate::ToolCall(call) = n.update else {
            panic!()
        };
        assert_eq!(call.title.as_deref(), Some("Read a.rs"));
        assert_eq!(call.content, Some(vec![ToolCallContent::Other]));
    }

    #[test]
    fn the_permission_answer_names_the_option() {
        let v = permission_outcome(Some("allow"));
        assert_eq!(chosen_option(&v).as_deref(), Some("allow"));
        assert_eq!(chosen_option(&permission_outcome(None)), None);
    }
}
