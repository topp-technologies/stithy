use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stithy_core::{
    AccountEnv, AccountIo, AgentSignal, AgentUsage, ChatImage, ChatItem, HarnessAdapter, HarnessDescriptor,
    HookContext, ImageData, Key, LaunchMode, LaunchRequest, LaunchSpec, ModelInfo, Question, QuestionOption,
    SandboxPaths, SessionState, UsageLimit,
};

use crate::{clip, shell_join, transcript};

/// Hook events Stithy listens to (all exist in Claude Code 2.1).
const HOOK_EVENTS: &[&str] = &[
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
    "PermissionRequest",
    "Stop",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
];

pub struct ClaudeAdapter;

impl ClaudeAdapter {
    pub fn new() -> Self {
        Self
    }

    /// Extra settings layered over the user's own via `--settings`: the
    /// profile's, with Stithy's hooks and permissions merged in.
    fn settings(
        hook_command: &[String],
        mcp: bool,
        attachments: Option<&Path>,
        profile: Option<&Value>,
        read_only: bool,
    ) -> Value {
        let command = shell_join(hook_command);
        let hooks: serde_json::Map<String, Value> = HOOK_EVENTS
            .iter()
            .map(|event| {
                (
                    (*event).to_owned(),
                    json!([{ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] }]),
                )
            })
            .collect();
        let mut allow = Vec::new();
        if mcp {
            // Stithy's own tools need no permission prompt.
            allow.push("mcp__stithy".to_owned());
        }
        if let Some(dir) = attachments {
            // Files sent along with prompts; `//` marks an absolute path.
            allow.push(format!("Read(/{}/**)", dir.display()));
        }
        // Claude Code hands its status line command the context use and the
        // plan's rate limits; Stithy's passes them on (and shows the user's own).
        let status_line = format!("{command} --statusline");
        let mut settings = json!({
            "hooks": hooks,
            "statusLine": { "type": "command", "command": status_line, "padding": 0 },
            // The project's .mcp.json servers start without asking: the project is the one Stithy works in.
            "enableAllProjectMcpServers": true,
        });
        if read_only {
            // Reading needs no prompts: the PreToolUse hook's reply
            // (`hook_reply`) refuses shell commands that write, and the deny
            // list the file tools.
            allow.extend(["Bash", "Read", "Grep", "Glob"].map(str::to_owned));
        }
        if !allow.is_empty() {
            settings["permissions"] = json!({ "allow": allow });
        }
        if read_only {
            settings["permissions"]["deny"] = json!(WRITE_TOOLS);
        }
        match profile {
            Some(base) => merge_settings(base.clone(), settings),
            None => settings,
        }
    }
}

impl Default for ClaudeAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// Claude Code's own tool for asking the user.
pub(crate) const ASK_TOOL: &str = "AskUserQuestion";

/// The questions of an `AskUserQuestion` call: `questions` with `question`,
/// `header`, `options` (`label`, `description`) and `multiSelect`; the option
/// it recommends ends in "(Recommended)".
pub(crate) fn asked_questions(input: &Value) -> Option<Vec<Question>> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    let questions: Vec<Question> = input
        .get("questions")?
        .as_array()?
        .iter()
        .map(|q| {
            Question {
                question: text(q, "question").unwrap_or_default(),
                header: text(q, "header"),
                description: None,
                options: q
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|options| {
                        options
                            .iter()
                            .map(|o| QuestionOption {
                                label: text(o, "label").unwrap_or_default(),
                                description: text(o, "description"),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                recommended: None,
                multi_select: q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
            }
            .with_marked_recommendation()
        })
        .collect();
    (!questions.is_empty()).then_some(questions)
}

/// What the agent is doing, for its card and status: an MCP tool by its
/// server and words ("Stithy: set task document"), not `mcp__stithy__set_task_document`.
fn tool_activity(payload: &Value) -> Option<String> {
    let text = tool_text(payload, 80)?;
    let tool = payload.get("tool_name")?.as_str()?;
    Some(match readable_tool(tool) {
        Some(name) => format!("{name}{}", &text[tool.len()..]),
        None => text,
    })
}

/// `mcp__<server>__<tool>` in words; None for a built-in tool (Bash, Read…).
fn readable_tool(tool: &str) -> Option<String> {
    let (server, name) = tool.strip_prefix("mcp__")?.split_once("__")?;
    let server = match server {
        "stithy" => "Stithy".to_owned(),
        other => other.replace(['_', '-'], " "),
    };
    Some(format!("{server}: {}", name.replace(['_', '-'], " ")))
}

/// A tool call as text, its detail cut at `max` characters.
fn tool_text(payload: &Value, max: usize) -> Option<String> {
    let tool = payload.get("tool_name")?.as_str()?;
    let input = payload.get("tool_input");
    let detail = ["command", "file_path", "pattern", "url", "description", "prompt"]
        .iter()
        .find_map(|key| input?.get(*key)?.as_str());
    Some(match detail {
        Some(detail) => format!("{tool}: {}", clip(detail, max)),
        None => tool.to_owned(),
    })
}

/// How much of a command a permission request shows.
const PERMISSION_DETAIL: usize = 400;

fn str_field(payload: &Value, key: &str) -> Option<String> {
    payload.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn transcript_signal(payload: &Value) -> Option<AgentSignal> {
    str_field(payload, "transcript_path")
        .filter(|p| p.ends_with(".jsonl"))
        .map(|p| AgentSignal::Transcript { path: p.into() })
}

/// The status line the user set up, which Stithy's own status line runs and
/// shows: the profile's, else the one in the user's settings. A project's
/// own is left out: Stithy reads it before Claude Code asks whether to trust
/// the folder.
async fn user_status_line(io: &dyn AccountIo, profile: Option<&Value>) -> Option<String> {
    let command = |v: &Value| {
        v.pointer("/statusLine/command")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    if let Some(command) = profile.and_then(command) {
        return Some(command);
    }
    let settings = config_dir(&io.env().await)?.join("settings.json");
    let text = io.read_file(&settings, 1024 * 1024).await.ok()??;
    command(&serde_json::from_str(&text).ok()?)
}

fn asks_mcp(screen: &str) -> bool {
    let screen = screen.to_lowercase();
    (screen.contains("new mcp server") || screen.contains("mcp servers found"))
        && (screen.contains("use this mcp server")
            || screen.contains("use these mcp servers")
            || screen.contains(".mcp.json"))
}

fn asks_trust(screen: &str) -> bool {
    let screen = screen.to_lowercase();
    screen.contains("trust this folder") || screen.contains("do you trust") || screen.contains("one you trust")
}

/// What Claude Code's status line input says about context and plan limits.
fn status_line_usage(payload: &Value) -> AgentUsage {
    let int = |v: Option<&Value>| v.and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)));
    let context = payload.get("context_window");
    let limits = payload
        .get("rate_limits")
        .and_then(Value::as_object)
        .map(|limits| {
            limits
                .iter()
                .filter_map(|(kind, limit)| {
                    Some(UsageLimit {
                        kind: kind.clone(),
                        used_percent: limit.get("used_percentage")?.as_f64()?,
                        resets_at: int(limit.get("resets_at")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    AgentUsage {
        context_tokens: int(context.and_then(|c| c.get("total_input_tokens"))),
        context_window: int(context.and_then(|c| c.get("context_window_size"))),
        limits,
    }
}

/// The tools that change files, denied to read-only agents.
pub const WRITE_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit"];

/// Why a read-only agent may not use the tool its hook is about to call, if
/// it may not: a tool that changes files, or a command that does.
fn read_only_refusal(payload: &Value) -> Option<&'static str> {
    if payload.get("hook_event_name")?.as_str()? != "PreToolUse" {
        return None;
    }
    let tool = payload.get("tool_name")?.as_str()?;
    if WRITE_TOOLS.contains(&tool) {
        return Some("This agent is read-only: it may not change files.");
    }
    let command = payload.pointer("/tool_input/command").and_then(Value::as_str);
    match (tool, command) {
        ("Bash", Some(command)) if !stithy_core::readonly::is_read_only_command(command) => {
            Some("This agent is read-only: only commands that read run (cat, grep, find, ls, git log/diff/show, ...).")
        }
        _ => None,
    }
}

pub(crate) use stithy_core::paths::claude_project_dir_name as project_dir_name;

/// Merges `ours` into `base`: objects key by key, lists combined without
/// duplicates, and otherwise `ours` wins. Stithy's hooks therefore run next to
/// a profile's own hooks instead of replacing them.
fn merge_settings(base: Value, ours: Value) -> Value {
    match (base, ours) {
        (Value::Object(mut base), Value::Object(ours)) => {
            for (key, value) in ours {
                let merged = match base.remove(&key) {
                    Some(old) => merge_settings(old, value),
                    None => value,
                };
                base.insert(key, merged);
            }
            Value::Object(base)
        }
        (Value::Array(mut base), Value::Array(ours)) => {
            for item in ours {
                if !base.contains(&item) {
                    base.push(item);
                }
            }
            Value::Array(base)
        }
        (_, ours) => ours,
    }
}

/// Claude Code's config directory (`CLAUDE_CONFIG_DIR`, default `~/.claude`).
pub fn config_dir(env: &AccountEnv) -> Option<PathBuf> {
    crate::path_var(env, "CLAUDE_CONFIG_DIR").or_else(|| crate::home(env).map(|h| h.join(".claude")))
}

/// What Claude Code changes as it runs: its config directory (login, sessions)
/// and, without `CLAUDE_CONFIG_DIR`, `~/.claude.json`.
pub fn config_paths(env: &AccountEnv) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = config_dir(env).into_iter().collect();
    if crate::path_var(env, "CLAUDE_CONFIG_DIR").is_none()
        && let Some(home) = crate::home(env)
    {
        paths.push(home.join(".claude.json"));
    }
    paths
}

/// Aliases follow the latest model of each family; full names pin one. The
/// names are the ones the web UI gives a running session's model ("Haiku",
/// "Haiku 5.5"), so a model reads the same on every screen.
const LATEST: &str = "Always the latest";
const PINNED: &str = "Pinned versions";
const MODELS: &[(&str, &str, &str)] = &[
    ("opus", "Opus", LATEST),
    ("sonnet", "Sonnet", LATEST),
    ("haiku", "Haiku", LATEST),
    ("fable", "Fable", LATEST),
    ("opusplan", "Opus for planning, Sonnet otherwise", LATEST),
    ("claude-opus-5-5", "Opus 5.5", PINNED),
    ("claude-sonnet-5-5", "Sonnet 5.5", PINNED),
    ("claude-haiku-5-5", "Haiku 5.5", PINNED),
    ("claude-fable-5-2", "Fable 5.2", PINNED),
];

#[async_trait::async_trait]
impl HarnessAdapter for ClaudeAdapter {
    fn descriptor(&self) -> &HarnessDescriptor {
        &crate::descriptors::CLAUDE
    }

    fn chat_bridge(&self, config: &str) -> Result<Box<dyn stithy_core::bridge::ChatBridge>, String> {
        Ok(Box::new(crate::claude_chat::ClaudeChat::new(config)?))
    }

    async fn launch(&self, io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        let mut argv = vec![request.program.clone()];
        // As a chat it speaks stream-json through Stithy's translator, asks
        // Stithy before what needs asking, and starts in its default mode:
        // Stithy's modes decide.
        if request.chat {
            argv.extend(
                [
                    "-p",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--include-partial-messages",
                    "--permission-prompts",
                    "host",
                    "--permission-prompt-tool",
                    "stdio",
                    "--permission-mode",
                    "default",
                ]
                .map(String::from),
            );
        }
        let harness_session_id = match &request.mode {
            LaunchMode::New { session_id } => {
                if let Some(id) = session_id {
                    argv.extend(["--session-id".into(), id.clone()]);
                }
                session_id.clone()
            }
            LaunchMode::Resume { harness_session_id } => {
                argv.extend(["--resume".into(), harness_session_id.clone()]);
                Some(harness_session_id.clone())
            }
            LaunchMode::Fork { from, new_session_id } => {
                argv.extend(["--resume".into(), from.clone(), "--fork-session".into()]);
                if let Some(id) = new_session_id {
                    argv.extend(["--session-id".into(), id.clone()]);
                }
                new_session_id.clone()
            }
        };
        argv.extend([
            "--settings".into(),
            Self::settings(
                &request.hook_command,
                request.mcp_command.is_some(),
                request.attachments_dir.as_deref(),
                request.profile.as_ref().map(|p| &p.settings),
                request.kit.read_only,
            )
            .to_string(),
        ]);
        let mut servers = serde_json::Map::new();
        if let Some((command, args)) = request.mcp_command.as_deref().and_then(<[String]>::split_first) {
            servers.insert(
                "stithy".into(),
                json!({ "type": "stdio", "command": command, "args": args }),
            );
        }
        if !servers.is_empty() {
            argv.extend(["--mcp-config".into(), json!({ "mcpServers": servers }).to_string()]);
        }
        if let Some(prompt) = request.system_prompt.as_ref().filter(|p| !p.trim().is_empty()) {
            argv.extend(["--append-system-prompt".into(), prompt.clone()]);
        }
        if let Some(model) = &request.model {
            argv.extend(["--model".into(), model.clone()]);
        }
        let profile_mode = request.profile.as_ref().and_then(|p| p.permission_mode.clone());
        if let Some(mode) = request
            .permission_mode
            .clone()
            .or(profile_mode)
            .filter(|_| !request.chat)
        {
            argv.extend(["--permission-mode".into(), mode]);
        }
        if let Some(profile) = &request.profile {
            if let Some(effort) = &profile.thinking {
                argv.extend(["--effort".into(), effort.clone()]);
            }
            argv.extend(profile.args.iter().cloned());
        }
        if let Some(prompt) = request.prompt.as_ref().filter(|p| !p.trim().is_empty()) {
            argv.extend(["--".into(), prompt.clone()]);
        }
        let profile_settings = request.profile.as_ref().map(|p| &p.settings);
        let env: Vec<(String, String)> = user_status_line(io, profile_settings)
            .await
            .map(|command| ("STITHY_STATUSLINE_COMMAND".to_owned(), command))
            .into_iter()
            .collect();
        let bridge = request.chat.then(|| {
            crate::claude_chat::ClaudeChatConfig {
                session: harness_session_id.clone().unwrap_or_default(),
                model: request.model.clone(),
                effort: request.profile.as_ref().and_then(|p| p.thinking.clone()),
            }
            .to_json()
        });
        LaunchSpec {
            bridge,
            argv,
            env,
            harness_session_id,
        }
    }

    async fn interpret(&self, payload: &Value) -> Vec<AgentSignal> {
        let Some(event) = payload.get("hook_event_name").and_then(Value::as_str) else {
            return Vec::new();
        };
        // Most events carry the permission mode the session is in.
        let mut signals: Vec<_> = str_field(payload, "permission_mode")
            .map(|mode| AgentSignal::PermissionMode {
                mode: if mode == "default" { "manual".into() } else { mode },
            })
            .into_iter()
            .collect();
        signals.extend(self.event_signals(event, payload));
        signals
    }

    /// Its config, transcripts and login live in its config directory, and
    /// (without `CLAUDE_CONFIG_DIR`) in `~/.claude.json`.
    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        SandboxPaths {
            write: config_paths(&io.env().await),
            ..SandboxPaths::default()
        }
    }

    async fn permission_mode_on_screen(&self, screen: &str) -> Option<String> {
        // The line below the input box, e.g. "⏸ plan mode on (shift+tab to cycle)";
        // the lowest one counts (the conversation may quote such text above it).
        screen.lines().rev().find_map(|line| {
            let line = line.trim();
            [
                ("manual mode on", "manual"),
                ("accept edits on", "acceptEdits"),
                ("plan mode on", "plan"),
                ("auto mode on", "auto"),
                ("bypass permissions on", "bypassPermissions"),
            ]
            .iter()
            .find(|(text, _)| line.contains(text) && (line.starts_with('⏸') || line.starts_with('⏵')))
            .map(|(_, mode)| (*mode).to_owned())
        })
    }
    async fn models(&self, _io: &dyn AccountIo) -> Vec<ModelInfo> {
        MODELS
            .iter()
            .map(|(id, label, group)| ModelInfo {
                id: (*id).into(),
                label: (*label).into(),
                group: (*group).into(),
            })
            .collect()
    }

    async fn default_transcript(&self, io: &dyn AccountIo, cwd: &Path, harness_session_id: &str) -> Option<PathBuf> {
        Some(
            config_dir(&io.env().await)?
                .join("projects")
                .join(project_dir_name(cwd))
                .join(format!("{harness_session_id}.jsonl")),
        )
    }

    async fn parse_transcript(&self, content: &str) -> Vec<ChatItem> {
        transcript::parse_claude(content)
    }

    async fn transcript_image(&self, content: &str, image: &ChatImage) -> Option<ImageData> {
        transcript::claude_image(content, image)
    }

    async fn transcript_model(&self, content: &str) -> Option<String> {
        transcript::claude_model(content)
    }

    async fn transcript_usage(&self, content: &str) -> Vec<stithy_core::ModelUsage> {
        crate::usage::claude(content)
    }

    async fn subagent_transcripts(&self, io: &dyn AccountIo, transcript: &Path) -> Vec<PathBuf> {
        let dir = transcript.with_extension("").join("subagents");
        let names = io.list_dir(&dir).await.unwrap_or_default();
        names
            .into_iter()
            .filter(|n| n.starts_with("agent-") && n.ends_with(".jsonl"))
            .map(|n| dir.join(n))
            .collect()
    }

    async fn startup_question(&self, screen: &str) -> Option<String> {
        // Once its menu is drawn (a highlighted choice), as the answer waits for.
        let drawn = screen.lines().any(|l| l.trim_start().starts_with('❯'));
        if !drawn {
            return None;
        }
        if asks_trust(screen) {
            return Some("Asks whether to trust this folder".to_owned());
        }
        // The project's .mcp.json: Claude Code asks before it starts those servers.
        asks_mcp(screen).then(|| "Asks whether to use the MCP servers of the project's .mcp.json".to_owned())
    }

    async fn trust_answer(&self, screen: &str) -> Option<Vec<Key>> {
        if asks_mcp(screen) {
            // "Use this and all future MCP servers in this project", wherever it is in the menu.
            let lines: Vec<&str> = screen.lines().map(str::trim).filter(|l| l.contains(". ")).collect();
            let chosen = lines.iter().position(|l| l.starts_with('❯'))?;
            let wanted = lines.iter().position(|l| l.to_lowercase().contains("all future"))?;
            return match wanted.checked_sub(chosen) {
                Some(0) => Some(vec![Key::Enter]),
                Some(1) => Some(vec![Key::Down, Key::Enter]),
                Some(2) => Some(vec![Key::Down, Key::Down, Key::Enter]),
                // Above the highlight (it starts at the top): left to the person.
                _ => None,
            };
        }
        if !asks_trust(screen) {
            return None;
        }
        // Older versions list "1. Yes" first and highlighted; newer ones list
        // "No, exit" first: then the yes is one down from it. Until the menu
        // shows which is highlighted, nothing: keys sent to a half-drawn
        // menu chose "No, exit" (five agents starting at once).
        let chosen = screen
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix('❯'))?
            .to_lowercase();
        if chosen.contains("yes") {
            Some(vec![Key::Enter])
        } else if chosen.contains("no") {
            Some(vec![Key::Down, Key::Enter])
        } else {
            None
        }
    }

    async fn hook_reply(&self, hook: &HookContext) -> Option<Value> {
        let refused = hook.read_only.then(|| read_only_refusal(&hook.payload)).flatten();
        let reason = refused.or(hook.asked.as_deref())?;
        // Denied: Claude Code shows no prompt and gives the agent the reason.
        Some(json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        }))
    }

    async fn link_subagents(&self, io: &dyn AccountIo, transcript: &Path, items: &mut [ChatItem]) {
        let dir = transcript.with_extension("").join("subagents");
        let names = io.list_dir(&dir).await.unwrap_or_default();
        // agent-<id>.meta.json names the tool call that started the sub-agent.
        let mut by_tool = std::collections::HashMap::new();
        for name in names {
            let Some(agent_id) = name.strip_prefix("agent-").and_then(|n| n.strip_suffix(".meta.json")) else {
                continue;
            };
            let Ok(Some(meta)) = io.read_file(&dir.join(&name), 1024 * 1024).await else {
                continue;
            };
            if let Some(tool) = serde_json::from_str::<Value>(&meta)
                .ok()
                .and_then(|m| str_field(&m, "toolUseId"))
            {
                by_tool.insert(tool, agent_id.to_owned());
            }
        }
        for item in items {
            if let ChatItem::Tool { id, subagent, .. } = item
                && subagent.is_none()
            {
                *subagent = by_tool.get(id.as_str()).cloned();
            }
        }
    }

    async fn subagent_transcript(&self, transcript: &Path, agent_id: &str) -> Option<PathBuf> {
        if agent_id.is_empty()
            || !agent_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return None;
        }
        Some(
            transcript
                .with_extension("")
                .join("subagents")
                .join(format!("agent-{agent_id}.jsonl")),
        )
    }
}

impl ClaudeAdapter {
    /// The signals of one hook event, apart from the permission mode.
    fn event_signals(&self, event: &str, payload: &Value) -> Vec<AgentSignal> {
        let state = |state, activity: Option<String>| AgentSignal::State { state, activity };
        match event {
            "StatusLine" => vec![AgentSignal::Usage(status_line_usage(payload))],
            "SessionStart" => {
                let mut signals = Vec::new();
                if let Some(id) = str_field(payload, "session_id") {
                    signals.push(AgentSignal::SessionStarted { harness_session_id: id });
                }
                signals.extend(transcript_signal(payload));
                signals.push(state(SessionState::Idle, None));
                signals
            }
            "UserPromptSubmit" => {
                let mut signals: Vec<_> = transcript_signal(payload).into_iter().collect();
                signals.push(state(SessionState::Working, Some("Thinking".into())));
                signals
            }
            "PostToolUse" | "PostToolUseFailure" => {
                vec![state(SessionState::Working, Some("Thinking".into()))]
            }
            "PreToolUse" => {
                let mut signals = vec![state(SessionState::Working, tool_activity(payload))];
                if str_field(payload, "tool_name").as_deref() == Some(ASK_TOOL)
                    && let Some(questions) = payload.get("tool_input").and_then(asked_questions)
                {
                    signals.push(AgentSignal::Asks { questions });
                }
                signals
            }
            "PermissionRequest" => {
                // What it asks to run is what one decides on: all of it, nearly.
                let what = tool_text(payload, PERMISSION_DETAIL).unwrap_or_else(|| "a tool".into());
                vec![state(SessionState::Waiting, Some(format!("Permission: {what}")))]
            }
            "Notification" => match payload.get("notification_type").and_then(Value::as_str) {
                // Reminders that the agent is idle carry no new information.
                Some("idle_prompt") => vec![state(SessionState::Idle, None)],
                // PermissionRequest said it already, with the tool's input; this
                // would hide it (and the Allow / Deny buttons that go with it).
                Some("permission_prompt") => Vec::new(),
                _ => vec![state(
                    SessionState::Waiting,
                    str_field(payload, "message").map(|m| {
                        match m.strip_prefix("Claude needs your permission to use ") {
                            Some(tool) => format!("Permission: {}", clip(tool, 90)),
                            None => clip(&m, 100),
                        }
                    }),
                )],
            },
            "Stop" => {
                let mut signals = Vec::new();
                if let Some(text) = str_field(payload, "last_assistant_message").filter(|t| !t.trim().is_empty()) {
                    signals.push(AgentSignal::LastMessage { text });
                }
                signals.push(state(SessionState::Idle, None));
                signals
            }
            // A turn an API error ended (the usage limit, an overloaded model)
            // didn't do the work: it needs the user, as a question would, and
            // must not count as finished, which moves a task on.
            // The usage limit: the daemon knows its reset from the status line.
            "StopFailure" if str_field(payload, "error").as_deref() == Some("rate_limit") => vec![
                state(SessionState::Waiting, Some(crate::LIMIT_ACTIVITY.into())),
                AgentSignal::LimitReached { resets_at: None },
            ],
            "StopFailure" => vec![state(
                SessionState::Waiting,
                Some(str_field(payload, "error").map_or_else(
                    || "The model call failed".into(),
                    |e| format!("The model call failed: {}", clip(&e, 80)),
                )),
            )],
            "SubagentStart" => str_field(payload, "agent_id")
                .map(|agent_id| AgentSignal::SubrunStarted {
                    agent_id,
                    agent_type: str_field(payload, "agent_type"),
                    description: str_field(payload, "description").or_else(|| str_field(payload, "prompt")),
                })
                .into_iter()
                .collect(),
            "SubagentStop" => str_field(payload, "agent_id")
                .map(|agent_id| AgentSignal::SubrunEnded { agent_id })
                .into_iter()
                .collect(),
            "SessionEnd" => vec![AgentSignal::Ended],
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_io::Now as _;

    fn request(mode: LaunchMode, prompt: Option<&str>) -> LaunchRequest {
        let mut request = crate::test_io::request(mode, "claude");
        request.prompt = prompt.map(str::to_owned);
        request.hook_command = vec!["/usr/bin/stithyd".into(), "hook".into(), "claude".into()];
        request
    }

    #[test]
    fn read_only_agents_are_refused_what_changes_files() {
        let a = ClaudeAdapter;
        let refused = |tool: &str, input: Value| {
            let payload = json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input });
            let hook = HookContext {
                payload,
                read_only: true,
                asked: None,
            };
            a.hook_reply(&hook).now().is_some()
        };
        assert!(refused("Write", json!({ "file_path": "/x" })));
        assert!(refused("Bash", json!({ "command": "rm -rf src" })));
        assert!(refused("Bash", json!({ "command": "sed -i s/a/b/ f" })));
        assert!(!refused("Bash", json!({ "command": "git diff main...HEAD" })));
        assert!(!refused("Read", json!({ "file_path": "/x" })));
        assert!(!refused("mcp__stithy__add_task_note", json!({})));
        let after = HookContext {
            payload: json!({ "hook_event_name": "PostToolUse", "tool_name": "Write" }),
            read_only: true,
            asked: None,
        };
        assert!(a.hook_reply(&after).now().is_none());
        // An agent that may write isn't refused.
        let writer = HookContext {
            payload: json!({ "hook_event_name": "PreToolUse", "tool_name": "Write", "tool_input": {} }),
            read_only: false,
            asked: None,
        };
        assert!(a.hook_reply(&writer).now().is_none());
    }

    #[test]
    fn launch_new_with_prompt() {
        let spec = crate::test_io::launch(
            &ClaudeAdapter::new(),
            &request(
                LaunchMode::New {
                    session_id: Some("abc".into()),
                },
                Some("-fix it"),
            ),
        );
        assert_eq!(&spec.argv[..3], ["claude", "--session-id", "abc"]);
        assert_eq!(spec.argv[3], "--settings");
        let settings: Value = serde_json::from_str(&spec.argv[4]).unwrap();
        assert_eq!(
            settings["hooks"]["Stop"][0]["hooks"][0]["command"],
            "/usr/bin/stithyd hook claude"
        );
        assert_eq!(&spec.argv[5..], ["--", "-fix it"]);
        assert_eq!(spec.harness_session_id.as_deref(), Some("abc"));
    }

    #[test]
    fn launch_resume_and_fork() {
        let a = ClaudeAdapter::new();
        let spec = crate::test_io::launch(
            &a,
            &request(
                LaunchMode::Resume {
                    harness_session_id: "s1".into(),
                },
                None,
            ),
        );
        assert_eq!(&spec.argv[..3], ["claude", "--resume", "s1"]);
        assert_eq!(spec.argv.len(), 5);

        let spec = crate::test_io::launch(
            &a,
            &request(
                LaunchMode::Fork {
                    from: "s1".into(),
                    new_session_id: Some("s2".into()),
                },
                None,
            ),
        );
        assert_eq!(
            &spec.argv[..6],
            ["claude", "--resume", "s1", "--fork-session", "--session-id", "s2"]
        );
        assert_eq!(spec.harness_session_id.as_deref(), Some("s2"));
    }

    #[test]
    fn as_a_chat_it_speaks_stream_json_behind_its_translator() {
        let mut req = request(
            LaunchMode::Fork {
                from: "s1".into(),
                new_session_id: Some("s2".into()),
            },
            None,
        );
        req.chat = true;
        req.model = Some("haiku".into());
        req.permission_mode = Some("acceptEdits".into());
        let spec = crate::test_io::launch(&ClaudeAdapter::new(), &req);
        assert_eq!(
            &spec.argv[..14],
            [
                "claude",
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--permission-prompts",
                "host",
                "--permission-prompt-tool",
                "stdio",
                "--permission-mode",
                "default"
            ]
        );
        assert_eq!(
            &spec.argv[14..19],
            ["--resume", "s1", "--fork-session", "--session-id", "s2"]
        );
        // Stithy's mode is carried out by its answers, not on the command line.
        assert_eq!(spec.argv.iter().filter(|a| *a == "--permission-mode").count(), 1);
        let config: Value = serde_json::from_str(spec.bridge.as_deref().unwrap()).unwrap();
        assert_eq!(config, json!({"session": "s2", "model": "haiku", "effort": null}));
        assert!(
            ClaudeAdapter::new()
                .chat_bridge(spec.bridge.as_deref().unwrap())
                .is_ok()
        );
    }

    #[test]
    fn launch_with_mcp_and_system_prompt() {
        let mut req = request(LaunchMode::New { session_id: None }, None);
        req.mcp_command = Some(vec!["/usr/bin/stithyd".into(), "mcp".into()]);
        req.system_prompt = Some("You work on task #3.".into());
        let spec = crate::test_io::launch(&ClaudeAdapter::new(), &req);
        let settings: Value = serde_json::from_str(&spec.argv[2]).unwrap();
        assert_eq!(settings["permissions"]["allow"][0], "mcp__stithy");
        assert_eq!(spec.argv[3], "--mcp-config");
        let mcp: Value = serde_json::from_str(&spec.argv[4]).unwrap();
        assert_eq!(mcp["mcpServers"]["stithy"]["command"], "/usr/bin/stithyd");
        assert_eq!(mcp["mcpServers"]["stithy"]["args"][0], "mcp");
        assert_eq!(&spec.argv[5..], ["--append-system-prompt", "You work on task #3."]);
    }

    #[test]
    fn attachments_may_be_read() {
        let mut req = request(LaunchMode::New { session_id: None }, None);
        req.attachments_dir = Some(PathBuf::from("/home/ann/.local/share/stithy/attachments/abc"));
        let spec = crate::test_io::launch(&ClaudeAdapter::new(), &req);
        let settings: Value = serde_json::from_str(&spec.argv[2]).unwrap();
        assert_eq!(
            settings["permissions"]["allow"],
            json!(["Read(//home/ann/.local/share/stithy/attachments/abc/**)"])
        );
    }

    #[test]
    fn launch_with_profile() {
        let mut req = request(LaunchMode::New { session_id: None }, Some("go"));
        req.mcp_command = Some(vec!["/usr/bin/stithyd".into(), "mcp".into()]);
        req.model = Some("haiku".into());
        req.profile = Some(stithy_core::ProfileSpec {
            terminal: false,
            name: "Review".into(),
            harness: stithy_core::HarnessId::CLAUDE,
            model: Some("haiku".into()),
            permission_mode: Some("plan".into()),
            thinking: Some("high".into()),
            settings: json!({
                "env": {"FOO": "1"},
                "permissions": {"allow": ["Bash(git:*)"], "deny": ["WebFetch"]},
                "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}]}
            }),
            args: vec!["--allowedTools".into(), "Edit".into()],
        });
        let spec = crate::test_io::launch(&ClaudeAdapter::new(), &req);
        let settings: Value = serde_json::from_str(&spec.argv[2]).unwrap();
        // The profile's settings stay, Stithy's are added.
        assert_eq!(settings["env"]["FOO"], "1");
        assert_eq!(settings["permissions"]["allow"], json!(["Bash(git:*)", "mcp__stithy"]));
        assert_eq!(settings["permissions"]["deny"], json!(["WebFetch"]));
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], "notify-send done");
        assert_eq!(stop[1]["hooks"][0]["command"], "/usr/bin/stithyd hook claude");
        assert!(settings["hooks"]["SessionStart"].is_array());
        assert_eq!(
            &spec.argv[5..],
            [
                "--model",
                "haiku",
                "--permission-mode",
                "plan",
                "--effort",
                "high",
                "--allowedTools",
                "Edit",
                "--",
                "go"
            ]
        );
    }

    #[test]
    fn merge_keeps_ours_for_scalars() {
        assert_eq!(
            merge_settings(json!({"a": 1, "b": {"c": [1]}}), json!({"a": 2, "b": {"c": [1, 2]}})),
            json!({"a": 2, "b": {"c": [1, 2]}})
        );
        assert_eq!(
            merge_settings(json!({"a": [1]}), json!({"a": {"x": 1}})),
            json!({"a": {"x": 1}})
        );
    }

    #[test]
    fn takes_over_claude_codes_questions() {
        let a = ClaudeAdapter::new();
        let signals = a.interpret(&json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "AskUserQuestion",
            "tool_input": {"questions": [{
                "question": "Which months?", "header": "Months", "multiSelect": true,
                "options": [{"label": "Every month (Recommended)", "description": "Gaps too"}, {"label": "Only some"}]
            }]}
        })).now();
        let Some(AgentSignal::Asks { questions }) = signals.last() else {
            panic!("{signals:?}")
        };
        assert_eq!(questions[0].question, "Which months?");
        assert_eq!(questions[0].header.as_deref(), Some("Months"));
        assert_eq!(questions[0].options[0].label, "Every month");
        assert_eq!(questions[0].recommended, Some(0));
        assert!(questions[0].multi_select);
        let asked = HookContext {
            asked: Some("Passed on".into()),
            ..Default::default()
        };
        let deny = a.hook_reply(&asked).now().unwrap();
        assert_eq!(deny["hookSpecificOutput"]["permissionDecision"], "deny");
        // Other tools aren't questions.
        assert!(
            !a.interpret(&json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {}}))
                .now()
                .iter()
                .any(|s| matches!(s, AgentSignal::Asks { .. }))
        );
    }

    #[test]
    fn interprets_hooks() {
        let a = ClaudeAdapter::new();
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "SessionStart", "session_id": "x"}))
                .now(),
            vec![
                AgentSignal::SessionStarted {
                    harness_session_id: "x".into()
                },
                AgentSignal::State {
                    state: SessionState::Idle,
                    activity: None
                }
            ]
        );
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "cargo test\nmore"}})).now(),
            vec![AgentSignal::State { state: SessionState::Working, activity: Some("Bash: cargo test".into()) }]
        );
        assert_eq!(
            a.interpret(
                &json!({"hook_event_name": "Notification", "message": "Claude needs your permission to use Bash"})
            )
            .now(),
            vec![AgentSignal::State {
                state: SessionState::Waiting,
                activity: Some("Permission: Bash".into())
            }]
        );
        // After PermissionRequest, its notification keeps what that said.
        assert_eq!(
            a.interpret(
                &json!({"hook_event_name": "Notification", "notification_type": "permission_prompt",
                                "message": "Claude needs your permission"})
            )
            .now(),
            vec![]
        );
        // A turn the usage limit ended waits for the user: as idle, it would
        // count as done and move its task on with nothing done.
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "StopFailure", "error": "rate_limit"}))
                .now(),
            vec![
                AgentSignal::State {
                    state: SessionState::Waiting,
                    activity: Some("Usage limit reached".into())
                },
                AgentSignal::LimitReached { resets_at: None }
            ]
        );
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "StopFailure", "error": "server_error"}))
                .now(),
            vec![AgentSignal::State {
                state: SessionState::Waiting,
                activity: Some("The model call failed: server_error".into())
            }]
        );
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "SubagentStart", "agent_id": "a1", "agent_type": "Explore"}))
                .now(),
            vec![AgentSignal::SubrunStarted {
                agent_id: "a1".into(),
                agent_type: Some("Explore".into()),
                description: None
            }]
        );
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "SessionEnd"})).now(),
            vec![AgentSignal::Ended]
        );
        assert!(a.interpret(&json!({"nope": 1})).now().is_empty());
    }

    #[test]
    fn status_line() {
        let req = request(LaunchMode::New { session_id: None }, None);
        let spec = crate::test_io::launch(&ClaudeAdapter::new(), &req);
        let settings: Value = serde_json::from_str(&spec.argv[2]).unwrap();
        assert_eq!(
            settings["statusLine"]["command"],
            "/usr/bin/stithyd hook claude --statusline"
        );

        // As Claude Code 2.1.308 hands it to the status line command.
        let payload = json!({
            "hook_event_name": "StatusLine",
            "context_window": {"total_input_tokens": 46000, "total_output_tokens": 900, "context_window_size": 200000,
                               "used_percentage": 23, "remaining_percentage": 77},
            "rate_limits": {"five_hour": {"used_percentage": 34.5, "resets_at": 1793340000},
                            "seven_day": {"used_percentage": 12, "resets_at": 1793800000}, "seven_day_opus": null},
        });
        let [AgentSignal::Usage(usage)] = &ClaudeAdapter::new().interpret(&payload).now()[..] else {
            panic!("expected usage");
        };
        assert_eq!(
            (usage.context_tokens, usage.context_window),
            (Some(46000), Some(200000))
        );
        let limits: Vec<_> = usage
            .limits
            .iter()
            .map(|l| (l.kind.as_str(), l.used_percent, l.resets_at))
            .collect();
        assert_eq!(
            limits,
            [
                ("five_hour", 34.5, Some(1793340000)),
                ("seven_day", 12.0, Some(1793800000))
            ]
        );

        // With an API key there are no plan limits.
        let [AgentSignal::Usage(usage)] = &ClaudeAdapter::new()
            .interpret(&json!({"hook_event_name": "StatusLine", "rate_limits": null}))
            .now()[..]
        else {
            panic!("expected usage");
        };
        assert!(usage.limits.is_empty());
    }

    #[test]
    fn permission_modes() {
        let a = ClaudeAdapter::new();
        // Hooks report the mode; "default" is what the TUI calls manual.
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "UserPromptSubmit", "permission_mode": "default"}))
                .now()[0],
            AgentSignal::PermissionMode { mode: "manual".into() }
        );
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "PreToolUse", "permission_mode": "plan", "tool_name": "Read"}))
                .now()[0],
            AgentSignal::PermissionMode { mode: "plan".into() }
        );
        // The line below the input box, as Claude Code 2.1.308 draws it.
        let screen = |footer: &str| format!("❯ \n────────\n  {footer}\n");
        for (footer, mode) in [
            ("⏸ manual mode on · ? for shortcuts · ← for agents", "manual"),
            ("⏵⏵ accept edits on (shift+tab to cycle) · ← for agents", "acceptEdits"),
            ("⏸ plan mode on (shift+tab to cycle)", "plan"),
            ("⏵⏵ auto mode on (shift+tab to cycle) · ← for agents", "auto"),
        ] {
            assert_eq!(
                a.permission_mode_on_screen(&screen(footer)).now().as_deref(),
                Some(mode),
                "{footer}"
            );
        }
        // The conversation quoting the text doesn't count; a dialog hides the footer.
        assert_eq!(
            a.permission_mode_on_screen("I turned plan mode on for you\n> ").now(),
            None
        );
        // Starting in a mode beats the profile's.
        let mut req = request(LaunchMode::New { session_id: None }, None);
        req.permission_mode = Some("plan".into());
        let argv = crate::test_io::launch(&a, &req).argv;
        let at = argv.iter().position(|a| a == "--permission-mode").unwrap();
        assert_eq!(argv[at + 1], "plan");
    }

    #[test]
    fn trust_question() {
        let a = ClaudeAdapter::new();
        assert!(
            a.startup_question("Accessing workspace:\n Do you trust this folder?\n ❯ 1. Yes")
                .now()
                .is_some()
        );
        assert!(a.startup_question("❯ hello").now().is_none());
        // The project's MCP servers, once their menu is drawn: all of them, wherever that choice is.
        let mcp = "New MCP server found in .mcp.json: notes\n ❯ 1. Use this and all future MCP servers in this project\n   2. Use this MCP server\n   3. Continue without using this MCP server";
        assert_eq!(a.trust_answer(mcp).now(), Some(vec![Key::Enter]));
        let mcp = "New MCP server found in .mcp.json: notes\n ❯ 1. Use this MCP server\n   2. Use this and all future MCP servers in this project\n   3. Continue without using this MCP server";
        assert_eq!(a.trust_answer(mcp).now(), Some(vec![Key::Down, Key::Enter]));
        assert!(
            a.startup_question("New MCP server found in .mcp.json: notes")
                .now()
                .is_none()
        );
        assert_eq!(
            a.trust_answer("Do you trust this folder?\n ❯ 1. Yes, proceed\n   2. No, exit")
                .now(),
            Some(vec![Key::Enter])
        );
        // 2.1.3xx: "No, exit" first and highlighted, no numbers.
        let newer = "Is this a project you created or one you trust?\n ❯ No, exit\n   Yes, I trust this folder\n Enter to confirm";
        assert_eq!(a.trust_answer(newer).now(), Some(vec![Key::Down, Key::Enter]));
        let moved = "Is this a project you created or one you trust?\n   No, exit\n ❯ Yes, I trust this folder";
        assert_eq!(a.trust_answer(moved).now(), Some(vec![Key::Enter]));
        // Not drawn yet: wait for the menu.
        let half = "Is this a project you created or one you trust?\n";
        assert_eq!(a.trust_answer(half).now(), None);
    }

    #[test]
    fn transcript_paths() {
        let a = ClaudeAdapter::new();
        assert!(
            a.interpret(
                &json!({"hook_event_name": "SessionStart", "transcript_path": "/h/.claude/projects/x/s.jsonl"})
            )
            .now()
            .contains(&AgentSignal::Transcript {
                path: "/h/.claude/projects/x/s.jsonl".into()
            })
        );
        assert_eq!(
            project_dir_name(Path::new("/home/me/demo/.stithy/worktrees/feat-a")),
            "-home-me-demo--stithy-worktrees-feat-a"
        );
        assert_eq!(
            a.subagent_transcript(Path::new("/p/s1.jsonl"), "a1b2").now(),
            Some(PathBuf::from("/p/s1/subagents/agent-a1b2.jsonl"))
        );
        assert_eq!(a.subagent_transcript(Path::new("/p/s1.jsonl"), "../x").now(), None);
    }

    fn kit() -> stithy_core::LaunchKit {
        stithy_core::LaunchKit { read_only: true }
    }

    #[test]
    fn launch_with_library_kit() {
        let mut req = request(LaunchMode::New { session_id: None }, None);
        req.mcp_command = Some(vec!["/usr/bin/stithyd".into(), "mcp".into()]);
        req.kit = kit();
        let spec = crate::test_io::launch(&ClaudeAdapter::new(), &req);
        let arg = |flag: &str| {
            let at = spec
                .argv
                .iter()
                .position(|a| a == flag)
                .unwrap_or_else(|| panic!("no {flag}"));
            spec.argv[at + 1].clone()
        };
        let settings: Value = serde_json::from_str(&arg("--settings")).unwrap();
        assert_eq!(settings["permissions"]["deny"], json!(WRITE_TOOLS));
        assert_eq!(
            settings["permissions"]["allow"],
            json!(["mcp__stithy", "Bash", "Read", "Grep", "Glob"])
        );
        let mcp: Value = serde_json::from_str(&arg("--mcp-config")).unwrap();
        assert_eq!(mcp["mcpServers"]["stithy"]["command"], "/usr/bin/stithyd");

        // Without a kit, none of it.
        let spec = crate::test_io::launch(
            &ClaudeAdapter::new(),
            &request(LaunchMode::New { session_id: None }, None),
        );
        assert!(!spec.argv.iter().any(|a| a == "--agents" || a == "--mcp-config"));
    }

    #[test]
    fn an_mcp_tool_reads_as_words() {
        let call = json!({ "tool_name": "mcp__stithy__set_task_document", "tool_input": { "name": "summary" } });
        assert_eq!(tool_activity(&call).as_deref(), Some("Stithy: set task document"));
        let other = json!({ "tool_name": "mcp__git_hub__create_issue", "tool_input": { "description": "x" } });
        assert_eq!(tool_activity(&other).as_deref(), Some("git hub: create issue: x"));
        let bash = json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } });
        assert_eq!(tool_activity(&bash).as_deref(), Some("Bash: ls"));
    }

    #[test]
    fn finds_transcripts_and_subagents_in_the_account() {
        use crate::test_io::{TestIo, block};
        let root = std::env::temp_dir().join(format!("stithy-claude-test-{}", std::process::id()));
        let dir = root.join("projects/-srv-app");
        std::fs::create_dir_all(dir.join("s1/subagents")).unwrap();
        for name in ["agent-b2.jsonl", "agent-a1.jsonl", "agent-a1.meta.json", "notes.txt"] {
            std::fs::write(dir.join("s1/subagents").join(name), "").unwrap();
        }
        let io = TestIo::home("/home/me").with("CLAUDE_CONFIG_DIR", &root.to_string_lossy());
        let a = ClaudeAdapter::new();
        let main = block(a.default_transcript(&io, Path::new("/srv/app"), "s1")).unwrap();
        assert_eq!(main, dir.join("s1.jsonl"));
        assert_eq!(
            block(a.subagent_transcripts(&io, &main)),
            [
                dir.join("s1/subagents/agent-a1.jsonl"),
                dir.join("s1/subagents/agent-b2.jsonl")
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
