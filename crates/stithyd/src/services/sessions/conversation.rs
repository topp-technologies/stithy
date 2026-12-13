//! Sessions without a terminal: the daemon as the client of an agent
//! that speaks the Agent Client Protocol. The agent runs under its holder
//! (`stithyd acp-hold`) in the session's terminal, which keeps it alive
//! across restarts; the daemon connects to the holder through the session's
//! runner, turns what the agent says into Stithy's signals and chat items,
//! and keeps the conversation (there is no transcript file to read).

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use stithy_core::acp::{
    self, AgentCapabilities, ContentBlock, Message, PermissionOption, PermissionRequest, RpcError, SessionResponse,
    SessionUpdate, StopReason, ToolCall, ToolCallContent, ToolCallStatus, method,
};
use stithy_core::{AgentSignal, ChatItem, SessionId, SessionState, now_unix};
use tokio::sync::{mpsc, oneshot};

use super::{Attachment, SessionManager};
use crate::services::{ServiceError, ServiceResult};

/// How long a holder may take to listen after its terminal started: it
/// starts once the project's environment is loaded (an `.envrc`, devenv),
/// which can take minutes the first time in a worktree. An agent that ends
/// before is seen sooner (its exit).
const CONNECT_FOR: Duration = Duration::from_secs(15 * 60);

/// How long the agent may take to answer anything but a prompt.
const ANSWER_WITHIN: Duration = Duration::from_secs(120);

/// How often streamed text is written to the store while it streams.
const FLUSH_EVERY: Duration = Duration::from_millis(400);

/// A permission request the agent waits on, as the web UI shows it.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
pub struct PermissionPrompt {
    /// What the agent wants to do: "Write ACP-NOTES.md".
    pub title: String,
    pub options: Vec<PermissionOption>,
    /// What it asks the person instead, with its own question tool
    /// (`acp::QUESTIONS`): answered with `answer_questions`, not an option.
    pub questions: Vec<stithy_core::Question>,
}

/// How a conversation begins once its holder runs.
pub(super) enum Opening {
    /// A new holder: a new conversation, or the agent's earlier one.
    Start(Box<Beginning>),
    /// The holder was running before (the daemon restarted, the runner came
    /// back): the conversation goes on.
    Reattach,
}

/// How a new holder's conversation begins.
pub(super) struct Beginning {
    pub(super) cwd: String,
    pub(super) mcp: Vec<acp::McpServer>,
    /// The agent's earlier conversation, to load.
    pub(super) load: Option<String>,
    /// The agent's conversation this one forks; the parent's chat comes along.
    pub(super) fork: Option<String>,
    /// The first prompt, and the instructions that go before it.
    pub(super) prompt: Option<String>,
    pub(super) preamble: Option<String>,
    pub(super) mode: Option<String>,
    pub(super) model: Option<String>,
    pub(super) thinking: Option<String>,
}

/// The conversations the daemon is connected to.
#[derive(Default)]
pub(super) struct Conversations {
    live: Mutex<HashMap<SessionId, Arc<Live>>>,
    /// Being connected right now, so a second attempt waits its turn.
    opening: Mutex<BTreeSet<SessionId>>,
}

impl Conversations {
    fn get(&self, id: SessionId) -> Option<Arc<Live>> {
        self.live.lock().expect("lock").get(&id).cloned()
    }

    pub(super) fn is_open(&self, id: SessionId) -> bool {
        self.live.lock().expect("lock").contains_key(&id) || self.opening.lock().expect("lock").contains(&id)
    }
}

/// One connected conversation.
struct Live {
    id: SessionId,
    out: mpsc::UnboundedSender<String>,
    next_id: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The agent's id of the conversation.
    acp_session: String,
    caps: AgentCapabilities,
    items: Vec<ChatItem>,
    /// Chat items not yet written to the store.
    dirty: BTreeSet<usize>,
    /// Tool calls by the agent's id, as indexes into `items`.
    tools: HashMap<String, usize>,
    /// The current turn's plan, as an index into `items`.
    plan: Option<usize>,
    /// The permission request the agent waits on: its JSON-RPC id and what it asks.
    permission: Option<(Value, PermissionRequest)>,
    prompting: bool,
    /// Prompts sent while a turn was going on, sent when it ends.
    queued: VecDeque<Vec<ContentBlock>>,
    /// Instructions that go before the first prompt (ACP has no system prompt).
    preamble: Option<String>,
    /// `session/load` replays the conversation, which Stithy already keeps.
    replaying: bool,
    /// What the agent offers to set (`configOptions`), as it last said.
    config: Vec<acp::ConfigOption>,
    /// Stithy's mode of the session (manual, acceptEdits, plan, auto): how
    /// it answers the agent's permission requests.
    mode: String,
    /// The agent's own mode when the conversation began, to go back to after Plan.
    agent_mode: Option<String>,
    /// The kind of each tool call (ACP's `kind`), by the agent's id.
    kinds: HashMap<String, String>,
    /// A read-only library agent's: Stithy turns down what would change files.
    read_only: bool,
}

impl Live {
    fn send(&self, message: &Message) -> ServiceResult<()> {
        self.out
            .send(message.to_line())
            .map_err(|_| ServiceError::Conflict("the agent isn't connected".into()))
    }

    async fn request(&self, name: &str, params: Value, within: Option<Duration>) -> ServiceResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().expect("lock").insert(id, tx);
        self.send(&Message::Request {
            id: id.into(),
            method: name.into(),
            params,
        })?;
        let answer = match within {
            Some(limit) => tokio::time::timeout(limit, rx)
                .await
                .map_err(|_| ServiceError::Conflict(format!("the agent didn't answer {name} in time")))?,
            None => rx.await,
        };
        match answer {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(ServiceError::Invalid(format!("the agent: {e}"))),
            Err(_) => Err(ServiceError::Conflict("the agent's connection ended".into())),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("lock")
    }
}

fn timestamp() -> Option<String> {
    Some(jiff::Timestamp::now().to_string())
}

impl State {
    fn push(&mut self, item: ChatItem) -> usize {
        self.items.push(item);
        let at = self.items.len() - 1;
        self.dirty.insert(at);
        at
    }

    fn touch(&mut self, at: usize) {
        self.dirty.insert(at);
    }

    /// Streamed text goes onto the last item if it is of the same kind.
    fn stream(&mut self, kind: Streamed, text: &str) {
        if text.is_empty() {
            return;
        }
        let at = self.items.len().checked_sub(1);
        let last = at.and_then(|at| self.items.get_mut(at));
        match (kind, last) {
            (Streamed::Agent, Some(ChatItem::Assistant { text: t, .. }))
            | (Streamed::Thought, Some(ChatItem::Thinking { text: t }))
            | (Streamed::User, Some(ChatItem::User { text: t, .. })) => {
                t.push_str(text);
                let at = at.expect("an item");
                self.touch(at);
            }
            _ => {
                let item = match kind {
                    Streamed::Agent => ChatItem::Assistant {
                        text: text.to_owned(),
                        ts: timestamp(),
                    },
                    Streamed::Thought => ChatItem::Thinking { text: text.to_owned() },
                    Streamed::User => ChatItem::User {
                        text: text.to_owned(),
                        ts: timestamp(),
                        images: Vec::new(),
                    },
                };
                self.push(item);
            }
        }
    }

    fn notice(&mut self, text: impl Into<String>, error: bool) {
        self.push(ChatItem::Notice {
            text: text.into(),
            error,
        });
    }

    /// The agent's answer in the turn that just ended: its last message.
    fn last_answer(&self) -> Option<String> {
        self.items
            .iter()
            .rev()
            .take_while(|i| !matches!(i, ChatItem::User { .. }))
            .find_map(|i| match i {
                ChatItem::Assistant { text, .. } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })
    }

    fn tool_call(&mut self, call: &ToolCall) -> Option<String> {
        let item = tool_item(None, call);
        let activity = match &item {
            // A command says which, as a terminal session's activity does.
            ChatItem::Tool { name, input, .. }
                if name == "bash"
                    && let Some(command) = input.get("command").and_then(Value::as_str) =>
            {
                let line = command.lines().next().unwrap_or_default();
                let cut: String = line.chars().take(80).collect();
                let more = if cut.len() < command.len() { "…" } else { "" };
                Some(format!("Bash: {cut}{more}"))
            }
            ChatItem::Tool { name, summary, .. } => Some(match summary {
                Some(s) => format!("{} {s}", name_label(name)),
                None => name_label(name),
            }),
            _ => None,
        };
        match self.tools.get(&call.tool_call_id).copied() {
            Some(at) => {
                self.items[at] = item;
                self.touch(at);
            }
            None => {
                let at = self.push(item);
                self.tools.insert(call.tool_call_id.clone(), at);
            }
        }
        activity
    }

    fn tool_update(&mut self, update: &ToolCall) {
        let Some(at) = self.tools.get(&update.tool_call_id).copied() else {
            // An update for a call it never announced: shown as a call.
            self.tool_call(update);
            return;
        };
        let updated = tool_item(Some(&self.items[at]), update);
        self.items[at] = updated;
        self.touch(at);
    }

    fn plan(&mut self, entries: &[acp::PlanEntry]) {
        let todos: Vec<Value> = entries
            .iter()
            .map(|e| json!({"content": e.content, "status": e.status}))
            .collect();
        let item = ChatItem::Tool {
            id: "plan".into(),
            name: "TodoWrite".into(),
            summary: None,
            input: json!({ "todos": todos }),
            output: Some(String::new()),
            is_error: false,
            subagent: None,
            ts: timestamp(),
        };
        match self.plan {
            Some(at) => {
                self.items[at] = item;
                self.touch(at);
            }
            None => self.plan = Some(self.push(item)),
        }
    }
}

#[derive(Clone, Copy)]
enum Streamed {
    Agent,
    Thought,
    User,
}

fn name_label(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A tool call as a chat item, so the chat shows it as it shows Claude
/// Code's and pi's: a command as a command, a diff as an edit, a read as a
/// read; anything else by its title. `before`: the item as it was, for an
/// update that changes only some fields.
fn tool_item(before: Option<&ChatItem>, call: &ToolCall) -> ChatItem {
    let (mut name, mut summary, mut input, mut output, mut is_error, ts) = match before {
        Some(ChatItem::Tool {
            name,
            summary,
            input,
            output,
            is_error,
            ts,
            ..
        }) => (
            name.clone(),
            summary.clone(),
            input.clone(),
            output.clone(),
            *is_error,
            ts.clone(),
        ),
        _ => (String::new(), None, json!({}), None, false, timestamp()),
    };
    if let Some(title) = &call.title {
        name = title.clone();
    }
    let path = call.locations.as_ref().and_then(|l| l.first()).map(|l| l.path.clone());
    if path.is_some() {
        summary = path.clone();
    }
    if let Some(raw) = &call.raw_input {
        input = raw.clone();
    }
    let mut texts = Vec::new();
    if let Some(content) = &call.content {
        for c in content {
            match c {
                ToolCallContent::Content { content } => texts.extend(content.as_text()),
                ToolCallContent::Diff {
                    path,
                    old_text,
                    new_text,
                } => {
                    // Shown as an edit (or, for a new file, a write) of the file.
                    match old_text.as_deref().filter(|t| !t.is_empty()) {
                        Some(old) => {
                            name = "edit".into();
                            input = json!({"path": path, "edits": [{"oldText": old, "newText": new_text}]});
                        }
                        None => {
                            name = "write".into();
                            input = json!({"path": path, "content": new_text});
                        }
                    }
                    summary = Some(path.clone());
                }
                ToolCallContent::Other => {}
            }
        }
    }
    let kind = call.kind.as_deref();
    if kind == Some("execute")
        && let Some(command) = input.get("command").and_then(Value::as_str)
    {
        name = "bash".into();
        input = json!({"command": command});
    }
    // A read of a file as a read (its name and folder), not its title with
    // the whole path; other reads ("List files") keep their title.
    if kind == Some("read") && name.to_lowercase().starts_with("read") {
        let file = ["file_path", "path"]
            .iter()
            .find_map(|k| input.get(*k).and_then(Value::as_str).map(str::to_owned))
            .or_else(|| summary.clone());
        if let Some(file) = file {
            name = "read".into();
            if input.get("file_path").is_none() && input.get("path").is_none() {
                input = json!({"path": file});
            }
        }
    }
    match call.status {
        Some(ToolCallStatus::Completed) => {
            output = Some(texts.join("\n"));
            is_error = false;
        }
        Some(ToolCallStatus::Failed) => {
            output = Some(texts.join("\n"));
            is_error = true;
        }
        Some(ToolCallStatus::Pending | ToolCallStatus::InProgress) => {
            output = None;
        }
        Some(ToolCallStatus::Other) | None => {
            if !texts.is_empty() {
                output = Some(texts.join("\n"));
            }
        }
    }
    if name.is_empty() {
        name = kind.unwrap_or("tool").to_owned();
    }
    ChatItem::Tool {
        id: call.tool_call_id.clone(),
        name,
        summary,
        input,
        output,
        is_error,
        subagent: None,
        ts,
    }
}

/// The option to answer with when the mode decides: once, else always.
fn ruled_option(options: &[acp::PermissionOption], allow: bool) -> Option<&acp::PermissionOption> {
    let once = if allow {
        acp::PermissionOptionKind::AllowOnce
    } else {
        acp::PermissionOptionKind::RejectOnce
    };
    options
        .iter()
        .find(|o| o.kind == once)
        .or_else(|| options.iter().find(|o| o.kind.allows() == allow))
}

/// The conversation so far as text, for an agent that starts a fork afresh:
/// what was said, the latest last, at most about 24 000 characters.
fn conversation_text(items: &[ChatItem]) -> String {
    const MOST: usize = 24_000;
    let mut lines: Vec<String> = Vec::new();
    let mut size = 0;
    for item in items.iter().rev() {
        let line = match item {
            ChatItem::User { text, .. } => format!("User: {text}"),
            ChatItem::Assistant { text, .. } => format!("You: {text}"),
            _ => continue,
        };
        size += line.len();
        if size > MOST {
            break;
        }
        lines.push(line);
    }
    lines.reverse();
    format!(
        "This conversation continues an earlier one, which you don't have. What was said in it:\n\n{}",
        lines.join("\n\n")
    )
}

impl SessionManager {
    /// Whether the harness only speaks ACP: its agent says what it offers.
    pub(crate) fn acp_only(&self, harness: &stithy_core::HarnessId) -> bool {
        self.catalog()
            .get(harness)
            .is_some_and(|h| h.transport == stithy_core::Transport::Acp)
    }

    /// Connects to a session's holder and begins (or picks up) its
    /// conversation. Runs in the background; what goes wrong is shown in the
    /// conversation.
    pub(super) fn open_conversation(&self, id: SessionId, opening: Opening) {
        if !self.inner.conversations.opening.lock().expect("lock").insert(id) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let result = this.connect(id, opening).await;
            this.inner.conversations.opening.lock().expect("lock").remove(&id);
            if let Err(e) = result {
                tracing::warn!(session = %id, error = %e, "the conversation couldn't begin");
            }
        });
    }

    async fn connect(&self, id: SessionId, opening: Opening) -> ServiceResult<()> {
        let session = self.get(id).await?;
        let runner = self.runner(&session);
        let reattach = matches!(opening, Opening::Reattach);
        // A new holder takes a moment to listen.
        let deadline = tokio::time::Instant::now() + if reattach { Duration::ZERO } else { CONNECT_FOR };
        let mut tries = 0u32;
        let pipe = loop {
            match runner.converse(id).await {
                Ok(pipe) => break pipe,
                // Ended (seen by its terminal's exit) before it listened.
                Err(e) if !reattach && tries % 8 == 7 && self.get(id).await.is_ok_and(|s| s.exit.is_some()) => {
                    self.conversation_failed(id, &format!("The agent didn't start: {e}"))
                        .await;
                    return Err(e.into());
                }
                Err(e) if tokio::time::Instant::now() >= deadline => {
                    if !reattach {
                        self.conversation_failed(id, &format!("The agent didn't start: {e}"))
                            .await;
                    }
                    return Err(e.into());
                }
                Err(_) => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        };
        // What was said before (a resumed session, a restarted daemon) is the store's.
        let mut state = State {
            items: self
                .inner
                .store
                .sessions()
                .items(id)
                .await?
                .iter()
                .filter_map(|i| serde_json::from_str(i).ok())
                .collect(),
            read_only: self.kit(&session).await.is_ok_and(|k| k.read_only),
            ..State::default()
        };
        if reattach {
            state.acp_session = session.harness_session_id.clone().unwrap_or_default();
        }
        state.mode = stithy_core::chat_mode(
            self.catalog().get(&session.harness).as_ref(),
            session.permission_mode.as_deref(),
        );
        let live = Arc::new(Live {
            id,
            out: pipe.outgoing,
            next_id: AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
            state: Mutex::new(state),
        });
        self.inner
            .conversations
            .live
            .lock()
            .expect("lock")
            .insert(id, live.clone());
        let reader = self.clone();
        let reading = live.clone();
        tokio::spawn(async move { reader.read(reading, pipe.incoming).await });

        let init = live
            .request(method::INITIALIZE, acp::initialize_params(), Some(ANSWER_WITHIN))
            .await;
        let init: acp::InitializeResponse = match init {
            Ok(v) => serde_json::from_value(v).unwrap_or_default(),
            Err(e) => {
                self.conversation_failed(id, &format!("The agent didn't start: {e}"))
                    .await;
                return Err(e);
            }
        };
        live.state().caps = init.agent_capabilities.clone();
        let Opening::Start(beginning) = opening else {
            tracing::info!(session = %id, "picked up the conversation");
            return Ok(());
        };
        let Beginning {
            cwd,
            mcp,
            load,
            fork,
            prompt,
            mut preamble,
            mode,
            model,
            thinking,
        } = *beginning;
        let mut answer = None;
        // A fork starts with its parent's chat, and goes on from the agent's
        // copy of the conversation where it can make one; else the agent
        // reads the conversation so far before the first prompt.
        if let Some(from) = &fork {
            if let Some(parent) = session.parent_id {
                let items: Vec<ChatItem> = self
                    .inner
                    .store
                    .sessions()
                    .items(parent)
                    .await?
                    .iter()
                    .filter_map(|i| serde_json::from_str(i).ok())
                    .collect();
                let mut state = live.state();
                state.dirty = (0..items.len()).collect();
                state.items = items;
            }
            if init.agent_capabilities.can_fork() {
                match live
                    .request(
                        method::SESSION_FORK,
                        json!({"sessionId": from, "cwd": cwd, "mcpServers": mcp}),
                        Some(ANSWER_WITHIN),
                    )
                    .await
                    .map(serde_json::from_value::<SessionResponse>)
                {
                    Ok(Ok(a)) if !a.session_id.is_empty() => answer = Some(a),
                    other => {
                        tracing::info!(session = %id, answer = ?other.err(), "the agent didn't fork its conversation")
                    }
                }
            }
            if answer.is_none() {
                let earlier = conversation_text(&live.state().items);
                preamble = Some(match preamble {
                    Some(p) => format!("{p}\n\n{earlier}"),
                    None => earlier,
                });
            }
        }
        // The agent's earlier conversation where it can load it; else a new one.
        let mut forgot = load.is_some() && !init.agent_capabilities.load_session;
        if let Some(acp_session) = load.filter(|_| init.agent_capabilities.load_session) {
            live.state().replaying = true;
            let loaded = live
                .request(
                    method::SESSION_LOAD,
                    json!({"sessionId": acp_session, "cwd": cwd, "mcpServers": mcp}),
                    Some(ANSWER_WITHIN),
                )
                .await;
            live.state().replaying = false;
            match loaded {
                Ok(v) => {
                    let mut r: SessionResponse = serde_json::from_value(v).unwrap_or_default();
                    r.session_id = acp_session;
                    answer = Some(r);
                }
                Err(e) => {
                    tracing::info!(session = %id, error = %e, "the agent couldn't load its conversation");
                    forgot = true;
                }
            }
        }
        let answer = match answer {
            Some(a) => a,
            None => match live
                .request(
                    method::SESSION_NEW,
                    json!({"cwd": cwd, "mcpServers": mcp}),
                    Some(ANSWER_WITHIN),
                )
                .await
            {
                Ok(v) => match serde_json::from_value::<SessionResponse>(v) {
                    Ok(a) if !a.session_id.is_empty() => a,
                    _ => {
                        self.conversation_failed(id, "The agent didn't start a conversation.")
                            .await;
                        return Err(ServiceError::Invalid("the agent named no conversation".into()));
                    }
                },
                Err(e) => {
                    self.conversation_failed(id, &format!("The agent didn't start: {e}"))
                        .await;
                    return Err(e);
                }
            },
        };
        {
            let mut state = live.state();
            state.acp_session = answer.session_id.clone();
            state.preamble = preamble;
            if forgot {
                state.notice(
                    "A new conversation: the agent couldn't load the one before, so it doesn't remember what was said above.",
                    false,
                );
            }
        }
        if let Some(learned) = stithy_core::LearnedHarness::from_answer(&answer) {
            self.learn_harness(id, learned).await;
        }
        let mut signals = vec![AgentSignal::SessionStarted {
            harness_session_id: answer.session_id.clone(),
        }];
        live.state().config = answer.config_options.clone();
        let current = |category: &str| -> Option<String> {
            match acp::option_of(&answer.config_options, category) {
                Some(o) => o.current().map(str::to_owned),
                None if category == acp::category::MODE => answer.modes.as_ref().map(|m| m.current_mode_id.clone()),
                None if category == acp::category::MODEL => answer.models.as_ref().map(|m| m.current_model_id.clone()),
                None => None,
            }
        };
        // Stithy's mode; Plan also puts the agent in its own plan mode.
        let mode = stithy_core::chat_mode(self.catalog().get(&session.harness).as_ref(), mode.as_deref());
        {
            let mut state = live.state();
            state.mode = mode.clone();
            state.agent_mode = current(acp::category::MODE);
        }
        let agent_plan =
            stithy_core::LearnedHarness::from_answer(&answer).and_then(|l| l.agent_plan_mode().map(str::to_owned));
        if mode == "plan"
            && let Some(plan) = agent_plan.filter(|p| current(acp::category::MODE).as_ref() != Some(p))
            && let Err(e) = self.choose(&live, &session.harness, acp::category::MODE, &plan).await
        {
            live.state()
                .notice(format!("The agent didn't go into its plan mode: {e}"), true);
        }
        signals.push(AgentSignal::PermissionMode { mode });
        let current_model = current(acp::category::MODEL);
        // The model the agent runs with, unless another was asked for.
        if let Some(current) = current_model.clone().filter(|_| model.is_none()) {
            self.note_model(id, &current).await?;
        }
        if let Some(model) = model.filter(|m| current_model.as_ref().is_some_and(|c| c != m)) {
            match self.choose(&live, &session.harness, acp::category::MODEL, &model).await {
                Ok(()) => self.note_model(id, &model).await?,
                Err(e) => live
                    .state()
                    .notice(format!("The agent didn't switch to the model {model}: {e}"), true),
            }
        }
        if let Some(level) = thinking.filter(|t| current(acp::category::THOUGHT_LEVEL).as_ref() != Some(t))
            && let Err(e) = self
                .choose(&live, &session.harness, acp::category::THOUGHT_LEVEL, &level)
                .await
        {
            live.state()
                .notice(format!("The agent didn't think at the level {level}: {e}"), true);
        }
        signals.push(AgentSignal::State {
            state: SessionState::Idle,
            activity: None,
        });
        self.apply_signals(id, signals).await?;
        self.flush(&live).await;
        if let Some(text) = prompt.filter(|p| !p.trim().is_empty()) {
            self.prompt_live(&live, &text, Vec::new()).await?;
        }
        Ok(())
    }

    /// The conversation couldn't begin: said in it, and the agent stopped.
    async fn conversation_failed(&self, id: SessionId, why: &str) {
        let item = ChatItem::Notice {
            text: why.to_owned(),
            error: true,
        };
        let store = self.inner.store.sessions();
        let seq = store.items(id).await.map(|i| i.len()).unwrap_or(0);
        if let Ok(json) = serde_json::to_string(&item) {
            let _ = store.put_item(id, seq as i64, &json).await;
        }
        let _ = store.set_failure(id, Some(why)).await;
        if let Ok(session) = self.get(id).await {
            if let Err(e) = self.runner(&session).host().kill(&session.terminal).await {
                tracing::warn!(session = %id, error = %e, "stopping the agent that didn't start");
            }
            let _ = self.mark_exited(&session).await;
        }
    }

    /// Reads what the holder sends until the connection ends.
    async fn read(&self, live: Arc<Live>, mut incoming: mpsc::UnboundedReceiver<String>) {
        let mut tick = tokio::time::interval(FLUSH_EVERY);
        loop {
            tokio::select! {
                line = incoming.recv() => {
                    let Some(line) = line else { break };
                    let Some(message) = Message::parse(&line) else { continue };
                    self.inner.progress.lock().expect("lock").insert(live.id, now_unix());
                    if let Err(e) = self.receive(&live, message).await {
                        tracing::warn!(session = %live.id, error = %e, "handling the agent's message");
                    }
                }
                _ = tick.tick() => self.flush(&live).await,
            }
        }
        self.flush(&live).await;
        // Whoever waits on an answer gets none.
        live.waiting.lock().expect("lock").clear();
        let mut map = self.inner.conversations.live.lock().expect("lock");
        if map.get(&live.id).is_some_and(|l| Arc::ptr_eq(l, &live)) {
            map.remove(&live.id);
        }
        tracing::info!(session = %live.id, "the conversation's connection ended");
    }

    async fn receive(&self, live: &Arc<Live>, message: Message) -> ServiceResult<()> {
        match message {
            Message::Response { id, result } => {
                if let Some(tx) = id.as_u64().and_then(|n| live.waiting.lock().expect("lock").remove(&n)) {
                    let _ = tx.send(result);
                }
            }
            Message::Notification { method: name, params } => match name.as_str() {
                method::SESSION_UPDATE => {
                    if let Ok(n) = serde_json::from_value::<acp::SessionNotification>(params) {
                        self.update(live, n.update).await?;
                    }
                }
                acp::ORPHAN => {
                    // A turn that ended while the daemon was away.
                    if let Ok(orphan) = serde_json::from_value::<acp::Orphan>(params)
                        && orphan.method == method::SESSION_PROMPT
                    {
                        let result = match (orphan.result, orphan.error) {
                            (_, Some(e)) => Err(e),
                            (r, None) => Ok(r.unwrap_or(Value::Null)),
                        };
                        self.end_turn(live, result).await?;
                    }
                }
                acp::DROPPED => {
                    let count = params.get("count").and_then(Value::as_u64).unwrap_or(0);
                    live.state().notice(
                        format!("{count} of the agent's messages were lost while Stithy was away."),
                        true,
                    );
                }
                _ => {}
            },
            Message::Request {
                id,
                method: name,
                params,
            } => {
                let asked = (name == method::REQUEST_PERMISSION)
                    .then(|| serde_json::from_value::<PermissionRequest>(params.clone()));
                if let Some(Err(e)) = &asked {
                    tracing::warn!(session = %live.id, error = %e, %params, "a permission request Stithy can't read");
                }
                if let Some(Ok(request)) = asked {
                    self.asked_permission(live, id, request).await?;
                } else {
                    tracing::info!(session = %live.id, method = %name, "the agent asked for something Stithy doesn't serve");
                    // Stithy serves the agent no files or terminals.
                    live.send(&Message::Response {
                        id,
                        result: Err(RpcError::method_not_found(&name)),
                    })?;
                }
            }
        }
        Ok(())
    }

    async fn update(&self, live: &Arc<Live>, update: SessionUpdate) -> ServiceResult<()> {
        let mut signals = Vec::new();
        let mut new_model = None;
        {
            let mut state = live.state();
            if state.replaying {
                return Ok(());
            }
            match update {
                SessionUpdate::AgentMessageChunk { content } => {
                    state.stream(Streamed::Agent, &content.as_text().unwrap_or_default());
                }
                SessionUpdate::AgentThoughtChunk { content } => {
                    state.stream(Streamed::Thought, &content.as_text().unwrap_or_default());
                }
                SessionUpdate::UserMessageChunk { content } => {
                    // Stithy shows what it sent itself; this is the agent's own echo.
                    if !state.prompting {
                        state.stream(Streamed::User, &content.as_text().unwrap_or_default());
                    }
                }
                SessionUpdate::ToolCall(call) => {
                    if let Some(kind) = &call.kind {
                        state.kinds.insert(call.tool_call_id.clone(), kind.clone());
                    }
                    let activity = state.tool_call(&call);
                    if let Some(step) = &activity {
                        self.note_step(live.id, step);
                    }
                    // Some agents (omp) ask before they announce the call: it still waits on you.
                    if state.permission.is_none() {
                        signals.push(AgentSignal::State {
                            state: SessionState::Working,
                            activity,
                        });
                    }
                }
                SessionUpdate::ToolCallUpdate(update) => state.tool_update(&update),
                SessionUpdate::Plan { entries } => state.plan(&entries),
                // The agent's own mode; the session's is Stithy's.
                SessionUpdate::CurrentModeUpdate { .. } => {}
                SessionUpdate::ConfigOptionUpdate { config_options } => {
                    let now = |c: &[acp::ConfigOption], category| {
                        acp::option_of(c, category).and_then(|o| o.current()).map(str::to_owned)
                    };
                    let model = now(&config_options, acp::category::MODEL);
                    if model.is_some() && model != now(&state.config, acp::category::MODEL) {
                        new_model = model;
                    }
                    state.config = config_options;
                }
                SessionUpdate::AvailableCommandsUpdate { .. } | SessionUpdate::Other => {}
            }
        }
        if let Some(model) = new_model {
            self.note_model(live.id, &model).await?;
        }
        if !signals.is_empty() {
            self.flush(live).await;
            self.apply_signals(live.id, signals).await?;
        }
        Ok(())
    }

    /// Sets what the agent offers in a category: by its config option where
    /// it has one, else (mode, model) by the older methods.
    async fn choose(
        &self,
        live: &Arc<Live>,
        harness: &stithy_core::HarnessId,
        category: &str,
        value: &str,
    ) -> ServiceResult<()> {
        let (acp_session, config_id) = {
            let state = live.state();
            let id = acp::option_of(&state.config, category).map(|o| o.id.clone());
            (state.acp_session.clone(), id)
        };
        let config_id = config_id.or_else(|| self.inner.harness_plugins.learned_option_id(harness, category));
        if let Some(config_id) = config_id {
            let answer = live
                .request(
                    method::SESSION_SET_CONFIG_OPTION,
                    json!({"sessionId": acp_session, "configId": config_id, "value": value}),
                    Some(ANSWER_WITHIN),
                )
                .await?;
            if let Some(options) = answer
                .get("configOptions")
                .and_then(|o| serde_json::from_value::<Vec<acp::ConfigOption>>(o.clone()).ok())
            {
                live.state().config = options;
            }
            return Ok(());
        }
        let (name, params) = match category {
            acp::category::MODE => (
                method::SESSION_SET_MODE,
                json!({"sessionId": acp_session, "modeId": value}),
            ),
            acp::category::MODEL => (
                method::SESSION_SET_MODEL,
                json!({"sessionId": acp_session, "modelId": value}),
            ),
            _ => return Err(ServiceError::Invalid(format!("the agent offers no {category}"))),
        };
        live.request(name, params, Some(ANSWER_WITHIN)).await?;
        Ok(())
    }

    async fn asked_permission(&self, live: &Arc<Live>, rpc_id: Value, request: PermissionRequest) -> ServiceResult<()> {
        if let Some(questions) = request.questions() {
            return self.asked_questions(live, rpc_id, request, &questions).await;
        }
        // The session's mode may answer it.
        let ruled = {
            let mut state = live.state();
            state.tool_update(&request.tool_call);
            let kind = request
                .tool_call
                .kind
                .clone()
                .or_else(|| state.kinds.get(&request.tool_call.tool_call_id).cloned());
            if state.read_only
                && stithy_core::acp_read_only_refuses(kind.as_deref(), request.tool_call.raw_input.as_ref())
            {
                stithy_core::PermissionAnswer::Reject
            } else {
                stithy_core::acp_permission(&state.mode, kind.as_deref())
            }
        };
        if ruled != stithy_core::PermissionAnswer::Ask {
            let allow = ruled == stithy_core::PermissionAnswer::Allow;
            if let Some(chosen) = ruled_option(&request.options, allow) {
                live.send(&Message::Response {
                    id: rpc_id,
                    result: Ok(acp::permission_outcome(Some(&chosen.option_id))),
                })?;
                return Ok(());
            }
        }
        let title = {
            let mut state = live.state();
            let title = request
                .tool_call
                .title
                .clone()
                .or_else(|| {
                    state
                        .tools
                        .get(&request.tool_call.tool_call_id)
                        .and_then(|&at| match &state.items[at] {
                            ChatItem::Tool { name, summary, .. } => Some(match summary {
                                Some(s) => format!("{name} {s}"),
                                None => name.clone(),
                            }),
                            _ => None,
                        })
                })
                .unwrap_or_else(|| "use a tool".into());
            state.permission = Some((rpc_id, request));
            title
        };
        self.flush(live).await;
        self.apply_signals(
            live.id,
            vec![AgentSignal::State {
                state: SessionState::Waiting,
                activity: Some(format!("Permission: {title}")),
            }],
        )
        .await?;
        Ok(())
    }

    /// The agent asks the person with its own question tool: no mode
    /// answers that, the person does (`conversation_answer_questions`).
    async fn asked_questions(
        &self,
        live: &Arc<Live>,
        rpc_id: Value,
        request: PermissionRequest,
        questions: &[stithy_core::Question],
    ) -> ServiceResult<()> {
        {
            let mut state = live.state();
            state.tool_update(&request.tool_call);
            state.permission = Some((rpc_id, request));
        }
        let title = match questions {
            [one] => one.question.clone(),
            all => format!("{} questions", all.len()),
        };
        self.flush(live).await;
        self.apply_signals(
            live.id,
            vec![AgentSignal::State {
                state: SessionState::Waiting,
                activity: Some(format!("Asks: {title}")),
            }],
        )
        .await?;
        Ok(())
    }

    /// The person's answers to what the agent asks with its own question
    /// tool, one per question; none answered (or none at all) turns the
    /// questions down.
    pub(super) async fn conversation_answer_questions(
        &self,
        id: SessionId,
        answers: &[crate::services::QuestionAnswer],
    ) -> ServiceResult<()> {
        let live = self.live(id)?;
        let (rpc_id, result) = {
            let mut state = live.state();
            let Some((rpc_id, request)) = state.permission.as_ref() else {
                return Err(ServiceError::Conflict("the agent is not asking anything".into()));
            };
            let questions = request
                .questions()
                .ok_or_else(|| ServiceError::Conflict("the agent asks for permission, not questions".into()))?;
            if !answers.is_empty() && answers.len() != questions.len() {
                return Err(ServiceError::Invalid(format!(
                    "{} answers to {} questions",
                    answers.len(),
                    questions.len()
                )));
            }
            let replies = questions
                .iter()
                .zip(answers)
                .map(|(q, a)| crate::services::assistant::reply_to(q, a))
                .collect::<ServiceResult<Vec<_>>>()?;
            let allow = replies.iter().any(Option::is_some);
            let chosen = ruled_option(&request.options, allow)
                .ok_or_else(|| ServiceError::Invalid("the agent offered no such option".into()))?
                .option_id
                .clone();
            let result = if allow {
                acp::answered_outcome(&chosen, &replies)
            } else {
                acp::permission_outcome(Some(&chosen))
            };
            let rpc_id = rpc_id.clone();
            state.permission = None;
            (rpc_id, result)
        };
        live.send(&Message::Response {
            id: rpc_id,
            result: Ok(result),
        })?;
        self.apply_signals(
            id,
            vec![AgentSignal::State {
                state: SessionState::Working,
                activity: None,
            }],
        )
        .await?;
        Ok(())
    }

    /// Writes the chat items that changed since the last time.
    async fn flush(&self, live: &Arc<Live>) {
        let changed: Vec<(usize, String)> = {
            let mut state = live.state();
            let dirty = std::mem::take(&mut state.dirty);
            dirty
                .into_iter()
                .filter_map(|at| Some((at, serde_json::to_string(state.items.get(at)?).ok()?)))
                .collect()
        };
        let store = self.inner.store.sessions();
        for (at, json) in changed {
            if let Err(e) = store.put_item(live.id, at as i64, &json).await {
                tracing::warn!(session = %live.id, error = %e, "keeping the conversation");
            }
        }
    }

    /// Sends a prompt; while a turn goes on it waits for the turn to end.
    async fn prompt_live(&self, live: &Arc<Live>, text: &str, mut blocks: Vec<ContentBlock>) -> ServiceResult<()> {
        let busy = {
            let mut state = live.state();
            state.push(ChatItem::User {
                text: text.to_owned(),
                ts: timestamp(),
                images: Vec::new(),
            });
            blocks.insert(0, ContentBlock::text(text));
            // The instructions go first, in a block of their own.
            if let Some(preamble) = state.preamble.take() {
                blocks.insert(0, ContentBlock::text(preamble));
            }
            if state.prompting {
                state.queued.push_back(blocks.clone());
            }
            state.prompting
        };
        self.flush(live).await;
        if busy {
            return Ok(());
        }
        self.start_turn(live, blocks).await
    }

    /// Boxed: a turn's end may start the next turn, which ends in turn.
    fn start_turn<'a>(
        &'a self,
        live: &'a Arc<Live>,
        blocks: Vec<ContentBlock>,
    ) -> futures::future::BoxFuture<'a, ServiceResult<()>> {
        Box::pin(self.start_turn_now(live, blocks))
    }

    async fn start_turn_now(&self, live: &Arc<Live>, blocks: Vec<ContentBlock>) -> ServiceResult<()> {
        let acp_session = {
            let mut state = live.state();
            state.prompting = true;
            // A turn's tool calls and plan are its own: an agent may use the same ids again.
            state.plan = None;
            state.tools.clear();
            state.acp_session.clone()
        };
        self.apply_signals(
            live.id,
            vec![AgentSignal::State {
                state: SessionState::Working,
                activity: None,
            }],
        )
        .await?;
        let this = self.clone();
        let live = live.clone();
        tokio::spawn(async move {
            let result = live
                .request(
                    method::SESSION_PROMPT,
                    json!({"sessionId": acp_session, "prompt": blocks}),
                    None,
                )
                .await;
            let result = match result {
                Ok(v) => Ok(v),
                // The connection went: the turn's end comes to the next one.
                Err(ServiceError::Conflict(_)) => return,
                // Said as the agent's own: the turn's end says whose it is.
                Err(e) => {
                    let text = e.to_string();
                    Err(RpcError::new(-32603, text.strip_prefix("the agent: ").unwrap_or(&text)))
                }
            };
            if let Err(e) = this.end_turn(&live, result).await {
                tracing::warn!(session = %live.id, error = %e, "ending the turn");
            }
        });
        Ok(())
    }

    async fn end_turn(&self, live: &Arc<Live>, result: Result<Value, RpcError>) -> ServiceResult<()> {
        let (answer, next) = {
            let mut state = live.state();
            state.prompting = false;
            state.permission = None;
            match &result {
                Ok(v) => match serde_json::from_value::<acp::PromptResponse>(v.clone()).map(|r| r.stop_reason) {
                    Ok(StopReason::Cancelled) => state.notice("Stopped.", false),
                    Ok(StopReason::Refusal) => state.notice("The agent refused to go on.", true),
                    Ok(StopReason::MaxTokens) => state.notice("The agent's answer reached its length limit.", true),
                    Ok(StopReason::MaxTurnRequests) => {
                        state.notice("The agent reached its limit of steps in a turn.", true)
                    }
                    _ => {}
                },
                Err(e) => state.notice(format!("The agent: {e}"), true),
            }
            // Tools still shown running ran into the turn's end.
            let open: Vec<usize> = state
                .items
                .iter()
                .enumerate()
                .filter(|(_, i)| matches!(i, ChatItem::Tool { output: None, .. }))
                .map(|(at, _)| at)
                .collect();
            for at in open {
                if let ChatItem::Tool { output, .. } = &mut state.items[at] {
                    *output = Some(String::new());
                }
                state.touch(at);
            }
            (state.last_answer(), state.queued.pop_front())
        };
        self.flush(live).await;
        // What the agent did is in the daemon's worktree before anyone looks at the turn's end.
        if let Ok(session) = self.get(live.id).await
            && let Ok(Some(worktree)) = self.inner.store.worktrees().get(session.worktree_id).await
        {
            self.runner(&session).bring_back(&worktree.path).await;
        }
        let mut signals = Vec::new();
        if let Some(text) = answer {
            signals.push(AgentSignal::LastMessage { text });
        }
        let limited = result.as_ref().err().is_some_and(|e| {
            let m = e.to_string().to_lowercase();
            ["rate limit", "usage limit", "quota"].iter().any(|w| m.contains(w))
        });
        signals.push(AgentSignal::State {
            state: SessionState::Idle,
            activity: None,
        });
        if limited {
            signals.push(AgentSignal::LimitReached { resets_at: None });
        }
        self.apply_signals(live.id, signals).await?;
        if let Some(blocks) = next {
            self.start_turn(live, blocks).await?;
        }
        Ok(())
    }

    fn live(&self, id: SessionId) -> ServiceResult<Arc<Live>> {
        self.inner.conversations.get(id).ok_or_else(|| {
            ServiceError::Conflict("Stithy isn't connected to the agent right now; try again in a moment".into())
        })
    }

    /// The conversation, once Stithy is connected: a prompt sent while a
    /// chat starts (or reconnects) waits for it, as typing into a starting
    /// terminal does, a minute at most.
    async fn live_soon(&self, session: &stithy_core::AgentSession) -> ServiceResult<Arc<Live>> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some(live) = self.inner.conversations.get(session.id) {
                return Ok(live);
            }
            let coming = self.inner.conversations.is_open(session.id)
                || self
                    .get(session.id)
                    .await
                    .is_ok_and(|s| s.state == SessionState::Starting);
            if !coming || tokio::time::Instant::now() >= deadline {
                return self.live(session.id);
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// A prompt for a session without a terminal: text, and files as the
    /// agent takes them (images as images when it can see them, the rest
    /// listed by path).
    pub(super) async fn conversation_prompt(
        &self,
        session: &stithy_core::AgentSession,
        text: &str,
        attachments: &[Attachment],
    ) -> ServiceResult<()> {
        let live = self.live_soon(session).await?;
        let images = live.state().caps.prompt_capabilities.image;
        let mut blocks = Vec::new();
        let mut listed = Vec::new();
        let mut files = Vec::new();
        for a in attachments {
            match image_type(&a.name).filter(|_| images) {
                Some(mime_type) => {
                    use base64::Engine as _;
                    blocks.push(ContentBlock::Image {
                        data: base64::engine::general_purpose::STANDARD.encode(&a.data),
                        mime_type: mime_type.into(),
                        uri: None,
                    });
                }
                None => files.push(a.clone()),
            }
        }
        for path in self.put_attachments(session, &files).await? {
            listed.push(path);
        }
        let text = super::with_attachment_list(text, &listed);
        if text.trim().is_empty() && blocks.is_empty() {
            return Ok(());
        }
        self.prompt_live(&live, &text, blocks).await
    }

    /// Stops the agent's turn; the agent stays.
    pub(super) async fn conversation_cancel(&self, id: SessionId) -> ServiceResult<()> {
        let live = self.live(id)?;
        let (acp_session, asked) = {
            let mut state = live.state();
            state.queued.clear();
            (state.acp_session.clone(), state.permission.take())
        };
        // A permission request still open is answered as cancelled.
        if let Some((rpc_id, _)) = asked {
            live.send(&Message::Response {
                id: rpc_id,
                result: Ok(acp::permission_outcome(None)),
            })?;
        }
        live.send(&Message::Notification {
            method: method::SESSION_CANCEL.into(),
            params: json!({ "sessionId": acp_session }),
        })
    }

    /// Switches Stithy's mode of the session; into and out of Plan, the agent
    /// goes into its own plan mode and back where it has one. A permission
    /// request the new mode answers is answered.
    pub(super) async fn conversation_set_mode(&self, id: SessionId, mode: &str) -> ServiceResult<()> {
        if !stithy_core::acp_modes().iter().any(|m| m.id == mode) {
            return Err(ServiceError::Invalid(format!("no mode {mode}")));
        }
        let live = self.live(id)?;
        let harness = self.get(id).await?.harness;
        let (before, agent_mode) = {
            let mut state = live.state();
            let before = std::mem::replace(&mut state.mode, mode.to_owned());
            (before, state.agent_mode.clone())
        };
        if let Some(plan) = self.inner.harness_plugins.agent_plan_mode(&harness) {
            let back = agent_mode.filter(|m| *m != plan);
            let to = match (before == "plan", mode == "plan") {
                (false, true) => Some(plan),
                (true, false) => back,
                _ => None,
            };
            if let Some(to) = to
                && let Err(e) = self.choose(&live, &harness, acp::category::MODE, &to).await
            {
                live.state()
                    .notice(format!("The agent didn't switch its own mode: {e}"), true);
            }
        }
        let waiting = {
            let state = live.state();
            state
                .permission
                .as_ref()
                .filter(|(_, r)| r.questions().is_none())
                .map(|(_, r)| {
                    let kind = r
                        .tool_call
                        .kind
                        .clone()
                        .or_else(|| state.kinds.get(&r.tool_call.tool_call_id).cloned());
                    stithy_core::acp_permission(mode, kind.as_deref())
                })
        };
        match waiting {
            Some(stithy_core::PermissionAnswer::Allow) => self.conversation_answer(id, None, true).await?,
            Some(stithy_core::PermissionAnswer::Reject) => self.conversation_answer(id, None, false).await?,
            _ => {}
        }
        self.apply_signals(id, vec![AgentSignal::PermissionMode { mode: mode.to_owned() }])
            .await?;
        Ok(())
    }

    /// Answers the agent's permission request with one of its options; with
    /// `allow` alone, the first option that allows (or rejects) once.
    pub(super) async fn conversation_answer(
        &self,
        id: SessionId,
        option: Option<&str>,
        allow: bool,
    ) -> ServiceResult<()> {
        let live = self.live(id)?;
        let mut accepts_edits = false;
        let (rpc_id, chosen) = {
            let mut state = live.state();
            let Some((rpc_id, request)) = state.permission.as_ref() else {
                return Err(ServiceError::Conflict("the agent is not asking for permission".into()));
            };
            let chosen = match option {
                Some(o) => request
                    .options
                    .iter()
                    .find(|p| p.option_id == o)
                    .ok_or_else(|| ServiceError::Invalid(format!("the agent offered no option {o:?}")))?,
                None => ruled_option(&request.options, allow)
                    .ok_or_else(|| ServiceError::Invalid("the agent offered no such option".into()))?,
            }
            .clone();
            if request.questions().is_some()
                && matches!(
                    chosen.kind,
                    acp::PermissionOptionKind::AllowOnce | acp::PermissionOptionKind::AllowAlways
                )
            {
                return Err(ServiceError::Conflict("the agent asks questions: answer them".into()));
            }
            let kind = request
                .tool_call
                .kind
                .clone()
                .or_else(|| state.kinds.get(&request.tool_call.tool_call_id).cloned());
            let rpc_id = rpc_id.clone();
            // "Always allow" an edit: the session accepts edits from now on.
            if chosen.kind == acp::PermissionOptionKind::AllowAlways
                && kind.as_deref() == Some("edit")
                && state.mode == "manual"
            {
                state.mode = "acceptEdits".into();
                accepts_edits = true;
            }
            state.permission = None;
            (rpc_id, chosen.option_id)
        };
        live.send(&Message::Response {
            id: rpc_id,
            result: Ok(acp::permission_outcome(Some(&chosen))),
        })?;
        let mut signals = vec![AgentSignal::State {
            state: SessionState::Working,
            activity: None,
        }];
        if accepts_edits {
            signals.push(AgentSignal::PermissionMode {
                mode: "acceptEdits".into(),
            });
        }
        self.apply_signals(id, signals).await?;
        Ok(())
    }

    /// The conversation as the store keeps it, with what the agent waits on.
    pub(super) async fn conversation_chat(
        &self,
        id: SessionId,
    ) -> ServiceResult<(Vec<ChatItem>, Option<PermissionPrompt>)> {
        if let Some(live) = self.inner.conversations.get(id) {
            let state = live.state();
            let permission = state.permission.as_ref().map(|(_, r)| PermissionPrompt {
                title: r
                    .tool_call
                    .title
                    .clone()
                    .or_else(|| {
                        state
                            .tools
                            .get(&r.tool_call.tool_call_id)
                            .and_then(|&at| match &state.items[at] {
                                ChatItem::Tool { name, summary, .. } => {
                                    Some(summary.as_ref().map_or_else(|| name.clone(), |s| format!("{name} {s}")))
                                }
                                _ => None,
                            })
                    })
                    .unwrap_or_else(|| "Use a tool".into()),
                options: r.options.clone(),
                questions: r.questions().unwrap_or_default(),
            });
            return Ok((state.items.clone(), permission));
        }
        let items = self
            .inner
            .store
            .sessions()
            .items(id)
            .await?
            .iter()
            .filter_map(|i| serde_json::from_str(i).ok())
            .collect();
        Ok((items, None))
    }

    /// Picks up conversations whose holder runs but that the daemon isn't
    /// connected to: after a restart, or when a runner came back.
    pub(super) fn reattach(&self, session: &stithy_core::AgentSession) {
        if session.chat && session.state != SessionState::Starting && !self.inner.conversations.is_open(session.id) {
            self.open_conversation(session.id, Opening::Reattach);
        }
    }
}

/// The image type of a file Stithy sends as an image, by its name.
fn image_type(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    [
        (".png", "image/png"),
        (".jpg", "image/jpeg"),
        (".jpeg", "image/jpeg"),
        (".gif", "image/gif"),
        (".webp", "image/webp"),
    ]
    .iter()
    .find(|(ext, _)| lower.ends_with(ext))
    .map(|(_, t)| *t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_that_cant_fork_reads_the_conversation_so_far() {
        let say = |user: bool, text: &str| {
            if user {
                ChatItem::User {
                    text: text.into(),
                    ts: None,
                    images: Vec::new(),
                }
            } else {
                ChatItem::Assistant {
                    text: text.into(),
                    ts: None,
                }
            }
        };
        let items = vec![
            say(true, "Note the build"),
            ChatItem::Thinking { text: "hm".into() },
            say(false, "I noted it."),
        ];
        let text = conversation_text(&items);
        assert!(text.ends_with("User: Note the build\n\nYou: I noted it."), "{text}");
        assert!(!text.contains("hm"));
        // The latest is kept when it is long.
        let long: Vec<ChatItem> = (0..100)
            .map(|i| say(true, &format!("{i} {}", "x".repeat(1_000))))
            .collect();
        let text = conversation_text(&long);
        assert!(text.contains("User: 99 ") && !text.contains("User: 0 "));
    }

    fn call(v: Value) -> ToolCall {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn tool_calls_show_as_stithy_shows_tools() {
        let diff = tool_item(
            None,
            &call(
                json!({"toolCallId": "t", "title": "Write a.md", "kind": "edit", "status": "completed",
                         "content": [{"type": "diff", "path": "/w/a.md", "oldText": "x", "newText": "y"}]}),
            ),
        );
        let ChatItem::Tool {
            name, input, output, ..
        } = diff
        else {
            panic!()
        };
        assert_eq!(name, "edit");
        assert_eq!(input["edits"][0]["newText"], "y");
        assert_eq!(output.as_deref(), Some(""));

        let new_file = tool_item(
            None,
            &call(json!({"toolCallId": "t", "content": [{"type": "diff", "path": "/w/b.md", "newText": "hi"}]})),
        );
        assert!(matches!(new_file, ChatItem::Tool { ref name, .. } if name == "write"));

        let command = tool_item(
            None,
            &call(
                json!({"toolCallId": "c", "title": "Run tests", "kind": "execute", "status": "in_progress",
                         "rawInput": {"command": "cargo test"}}),
            ),
        );
        let ChatItem::Tool {
            name, input, output, ..
        } = command
        else {
            panic!()
        };
        assert_eq!(
            (name.as_str(), input["command"].as_str(), output),
            ("bash", Some("cargo test"), None)
        );
    }

    #[test]
    fn a_running_command_is_the_activity_as_in_a_terminal() {
        let mut state = State::default();
        let running = call(
            json!({"toolCallId": "c", "title": "cargo", "kind": "execute", "status": "in_progress",
                     "rawInput": {"command": "cargo test --workspace\necho done"}}),
        );
        assert_eq!(
            state.tool_call(&running).as_deref(),
            Some("Bash: cargo test --workspace…")
        );
        let read =
            call(json!({"toolCallId": "r", "title": "Read", "kind": "read", "locations": [{"path": "/w/lib.rs"}]}));
        assert_eq!(state.tool_call(&read).as_deref(), Some("Read /w/lib.rs"));
    }

    #[test]
    fn an_update_changes_only_what_it_names() {
        let first = tool_item(
            None,
            &call(
                json!({"toolCallId": "r", "title": "Read lib.rs", "kind": "read", "status": "pending",
                         "locations": [{"path": "/w/lib.rs"}]}),
            ),
        );
        let done = tool_item(
            Some(&first),
            &call(json!({"toolCallId": "r", "status": "failed",
                         "content": [{"type": "content", "content": {"type": "text", "text": "no such file"}}]})),
        );
        let ChatItem::Tool {
            name,
            summary,
            output,
            is_error,
            ..
        } = done
        else {
            panic!()
        };
        assert_eq!(name, "read");
        assert_eq!(summary.as_deref(), Some("/w/lib.rs"));
        assert_eq!(output.as_deref(), Some("no such file"));
        assert!(is_error);
    }

    #[test]
    fn streamed_text_joins_the_item_before() {
        let mut state = State::default();
        state.stream(Streamed::Thought, "Hm");
        state.stream(Streamed::Agent, "Hel");
        state.stream(Streamed::Agent, "lo");
        assert_eq!(state.items.len(), 2);
        assert!(matches!(&state.items[1], ChatItem::Assistant { text, .. } if text == "Hello"));
        assert_eq!(state.last_answer().as_deref(), Some("Hello"));
        state.plan(&[acp::PlanEntry {
            content: "a".into(),
            priority: String::new(),
            status: "pending".into(),
        }]);
        state.plan(&[acp::PlanEntry {
            content: "a".into(),
            priority: String::new(),
            status: "completed".into(),
        }]);
        assert_eq!(state.items.len(), 3, "a plan replaces the turn's plan");
    }
}
