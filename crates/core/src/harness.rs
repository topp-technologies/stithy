use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{AccountIo, ChatImage, ChatItem, HarnessId, ImageData, ModelInfo, ProfileSpec, SessionState};

/// How to start a harness process.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LaunchMode {
    /// A new conversation. `session_id` pre-assigns the harness's id where supported.
    New { session_id: Option<String> },
    /// Continue an existing conversation.
    Resume { harness_session_id: String },
    /// Branch an existing conversation into a new one.
    Fork {
        from: String,
        new_session_id: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaunchRequest {
    /// The harness's program as the account finds it (else its plain name).
    pub program: String,
    /// `stithyd` as the account runs it.
    pub stithy_exe: String,
    /// Where the harness's assets ([`HarnessAdapter::assets`]) are.
    pub asset_dir: PathBuf,
    pub mode: LaunchMode,
    pub cwd: PathBuf,
    pub prompt: Option<String>,
    pub model: Option<String>,
    /// Command (argv) the harness should run for each hook event; it receives
    /// the event JSON on stdin. The adapter wires it into the harness's config.
    pub hook_command: Vec<String>,
    /// Command (argv) of the Stithy MCP server (stdio), for harnesses that speak MCP.
    pub mcp_command: Option<Vec<String>>,
    /// Extra system prompt text, e.g. which task the agent works on.
    pub system_prompt: Option<String>,
    /// Launch options chosen for the session. Its model is already resolved
    /// into `model`.
    pub profile: Option<ProfileSpec>,
    /// Where files sent along with prompts are put for the agent to read.
    pub attachments_dir: Option<PathBuf>,
    /// The permission mode to start in, over the profile's.
    pub permission_mode: Option<String>,
    /// What the library gives the session besides instructions (those are in
    /// `system_prompt`).
    pub kit: LaunchKit,
    /// The session is a chat: the command line that speaks ACP, or
    /// the protocol the harness's bridge translates. Its prompt, MCP servers,
    /// mode and thinking level go through the conversation.
    #[serde(default)]
    pub chat: bool,
}

/// The library agent's access, ready for the command line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LaunchKit {
    /// The agent may not change files.
    pub read_only: bool,
}

/// The environment variable that marks a read-only session for a harness's
/// own instrumentation (pi's and omp's extensions).
pub const READ_ONLY_ENV: &str = "STITHY_READ_ONLY";

/// The process to run in the terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSpec {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The harness session id if it is known before the process starts.
    pub harness_session_id: Option<String>,
    /// A chat whose agent speaks a protocol of its own: what the harness's
    /// translator is opened with ([`HarnessAdapter::chat_bridge`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge: Option<String>,
}

/// Something a hook told us about the running agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "signal", rename_all = "snake_case")]
pub enum AgentSignal {
    /// The harness reported its conversation id (may differ after a fork).
    SessionStarted {
        harness_session_id: String,
    },
    State {
        state: SessionState,
        activity: Option<String>,
    },
    SubrunStarted {
        agent_id: String,
        agent_type: Option<String>,
        description: Option<String>,
    },
    SubrunEnded {
        agent_id: String,
    },
    /// The permission mode the harness reports it is in.
    PermissionMode {
        mode: String,
    },
    /// How full the context is, and the account's plan limits.
    Usage(AgentUsage),
    /// The agent's final message of a turn.
    LastMessage {
        text: String,
    },
    /// Where the harness writes the conversation.
    Transcript {
        path: PathBuf,
    },
    Ended,
    /// The agent asks the user with the harness's own question tool (Claude
    /// Code's `AskUserQuestion`); Stithy takes the questions over.
    Asks {
        questions: Vec<crate::Question>,
    },
    /// The harness waits on something of its own that a follow-up answers
    /// (omp's plan review, `plan-review`), or (`None`) no longer does. While
    /// it waits, what is sent to the agent goes as the harness says
    /// ([`HarnessAdapter::follow_up`]).
    Waits {
        on: Option<String>,
    },
    /// The turn failed on a usage or rate limit (follows the `State` that
    /// makes the session wait). `resets_at` (unix seconds) when the harness
    /// said when the limit lifts.
    LimitReached {
        resets_at: Option<i64>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct HarnessInfo {
    pub harness: HarnessId,
    pub installed: bool,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
}

/// How much of its context an agent uses, and how much of its account's plan
/// limits, as the harness last reported.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct AgentUsage {
    /// Tokens in the context now.
    pub context_tokens: Option<i64>,
    pub context_window: Option<i64>,
    /// Subscription limits (Claude Code: the 5-hour session and the weekly
    /// limits); empty when they don't apply, e.g. with an API key.
    pub limits: Vec<UsageLimit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct UsageLimit {
    /// `five_hour`, `seven_day`, `seven_day_opus`, ...
    pub kind: String,
    pub used_percent: f64,
    /// When it resets (unix seconds).
    pub resets_at: Option<i64>,
}

impl AgentUsage {
    /// Whether `other` shows something worth sending to browsers: whole
    /// percents of the context or the limits moved.
    pub fn differs_visibly(&self, other: &Self) -> bool {
        let context = |u: &Self| match (u.context_tokens, u.context_window) {
            // Rounded, as the browser shows it (23.5% is 24%).
            (Some(t), Some(w)) if w > 0 => Some((t * 200 + w) / (2 * w)),
            _ => None,
        };
        let limits = |u: &Self| {
            u.limits
                .iter()
                .map(|l| (l.kind.clone(), l.used_percent.round() as i64, l.resets_at))
                .collect::<Vec<_>>()
        };
        context(self) != context(other) || self.context_window != other.context_window || limits(self) != limits(other)
    }
}

/// How a running session switches between modes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ModeSwitch {
    /// It can't.
    #[default]
    None,
    /// Shift+Tab cycles through the switchable modes, in their order; the
    /// screen shows the current one ([`HarnessAdapter::permission_mode_on_screen`]).
    ShiftTab,
    /// Stithy's extension in the harness switches when the daemon asks, and
    /// reports the mode with a hook.
    Extension,
}

/// What an agent that speaks the Agent Client Protocol said it offers, in
/// its answer to `session/new`: kept per harness, it stands in for
/// the modes its descriptor names and the models its adapter lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedHarness {
    pub modes: Vec<ModeSpec>,
    pub models: Vec<crate::ModelInfo>,
    /// The levels of its `thought_level` option, lowest first.
    #[serde(default)]
    pub thinking: Vec<String>,
    /// Its config options' ids by category, to set one in a conversation
    /// the daemon picked up again (it doesn't hear them then).
    #[serde(default)]
    pub option_ids: std::collections::BTreeMap<String, String>,
}

impl LearnedHarness {
    /// From the agent's answer, its config options before the older
    /// `modes` and `models`; nothing when it offered none of them.
    pub fn from_answer(answer: &crate::acp::SessionResponse) -> Option<Self> {
        use crate::acp::{category, option_of};
        let options = &answer.config_options;
        let mode = |id: &str, name: &str, description: Option<&String>| ModeSpec {
            id: id.to_owned(),
            label: name.to_owned(),
            description: description.cloned().unwrap_or_default(),
            switchable: true,
            default: false,
        };
        let modes: Vec<ModeSpec> = match option_of(options, category::MODE) {
            Some(o) => o
                .values()
                .iter()
                .map(|v| mode(&v.value, &v.name, v.description.as_ref()))
                .collect(),
            None => answer
                .modes
                .iter()
                .flat_map(|m| &m.available_modes)
                .map(|m| mode(&m.id, &m.name, m.description.as_ref()))
                .collect(),
        };
        let model = |id: &str, name: &str| crate::ModelInfo {
            id: id.to_owned(),
            label: name.to_owned(),
            group: String::new(),
        };
        let models: Vec<crate::ModelInfo> = match option_of(options, category::MODEL) {
            Some(o) => o.values().iter().map(|v| model(&v.value, &v.name)).collect(),
            None => answer
                .models
                .iter()
                .flat_map(|m| &m.available_models)
                .map(|m| model(&m.model_id, &m.name))
                .collect(),
        };
        let thinking: Vec<String> = option_of(options, category::THOUGHT_LEVEL)
            .map(|o| o.values().iter().map(|v| v.value.clone()).collect())
            .unwrap_or_default();
        let option_ids = options
            .iter()
            .filter_map(|o| Some((o.category.clone()?, o.id.clone())))
            .collect();
        (!modes.is_empty() || !models.is_empty() || !thinking.is_empty()).then_some(Self {
            modes,
            models,
            thinking,
            option_ids,
        })
    }

    /// The agent's own plan mode, if it has one: Stithy's Plan puts it there.
    pub fn agent_plan_mode(&self) -> Option<&str> {
        self.modes
            .iter()
            .map(|m| m.id.as_str())
            .find(|id| *id == "plan" || id.ends_with("#plan") || id.ends_with("/plan"))
    }
}

/// The modes of every agent that speaks ACP, the names workflows
/// use: Stithy carries them out by how it answers the agent's permission
/// requests (and Plan by the agent's own plan mode where it has one), so
/// they mean the same whatever the agent calls its own.
pub fn acp_modes() -> Vec<ModeSpec> {
    let mode = |id: &str, label: &str, description: &str, default: bool| ModeSpec {
        id: id.into(),
        label: label.into(),
        description: description.into(),
        switchable: true,
        default,
    };
    vec![
        mode("manual", "Manual", "Asks you before making changes", true),
        mode(
            "acceptEdits",
            "Accept edits",
            "Edits files without asking; asks before anything else",
            false,
        ),
        mode(
            "plan",
            "Plan",
            "Plans without changing anything: Stithy turns down its edits",
            false,
        ),
        mode("auto", "Auto", "Allowed everything it asks for", false),
    ]
}

/// What an ACP harness is: Stithy's modes, and the agent's thinking levels
/// once it said them.
pub fn fit_acp(descriptor: &mut HarnessDescriptor, learned: Option<&LearnedHarness>) {
    if descriptor.runs_as_chat(false) {
        descriptor.chat_modes = acp_modes();
    }
    if descriptor.transport != Transport::Acp {
        return;
    }
    descriptor.modes = acp_modes();
    descriptor.mode_switch = ModeSwitch::Extension;
    descriptor.mode_aliases = [("default".to_owned(), "manual".to_owned())].into();
    descriptor.plan_mode = Some("plan".into());
    if let Some(l) = learned.filter(|l| !l.thinking.is_empty()) {
        descriptor.thinking_levels = l.thinking.clone();
        if descriptor.thinking_label.is_empty() {
            descriptor.thinking_label = "Thinking".into();
        }
    }
}

/// The mode a chat runs in (one of [`acp_modes`]) for a mode a session or
/// workflow named, perhaps one of the harness's terminal modes:
/// itself if it is one of the four, else the first of the four the
/// harness's aliases take to it, its plan mode as Plan, a mode that never
/// asks as Auto; else Manual.
pub fn chat_mode(descriptor: Option<&HarnessDescriptor>, mode: Option<&str>) -> String {
    let four = acp_modes();
    let Some(mode) = mode.filter(|m| !m.is_empty()) else {
        return "manual".into();
    };
    if four.iter().any(|m| m.id == mode) {
        return mode.to_owned();
    }
    if let Some(d) = descriptor {
        if d.plan_mode.as_deref() == Some(mode) {
            return "plan".into();
        }
        if let Some(m) = four
            .iter()
            .find(|m| d.mode_aliases.get(&m.id).is_some_and(|a| a == mode))
        {
            return m.id.clone();
        }
    }
    match mode {
        "bypassPermissions" | "yolo" => "auto".into(),
        _ => "manual".into(),
    }
}

/// How Stithy answers an ACP agent's permission request in a mode: by the
/// kind of tool it asks for (ACP's `kind`: read, edit, delete, move,
/// search, execute, think, fetch, other).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAnswer {
    Allow,
    Reject,
    Ask,
}

/// Whether a read-only session's agent may not do what it asks: change files,
/// or run a command that isn't one that only reads (or that it doesn't name).
pub fn acp_read_only_refuses(kind: Option<&str>, raw_input: Option<&serde_json::Value>) -> bool {
    match kind {
        Some("edit" | "delete" | "move") => true,
        Some("execute") => !raw_input
            .and_then(|i| i.get("command"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(crate::readonly::is_read_only_command),
        _ => false,
    }
}

pub fn acp_permission(mode: &str, kind: Option<&str>) -> PermissionAnswer {
    let reads = matches!(kind, Some("read" | "search" | "think" | "fetch"));
    let changes = matches!(kind, Some("edit" | "delete" | "move"));
    match mode {
        "auto" => PermissionAnswer::Allow,
        "acceptEdits" if reads || matches!(kind, Some("edit")) => PermissionAnswer::Allow,
        "plan" if changes => PermissionAnswer::Reject,
        "plan" if reads => PermissionAnswer::Allow,
        _ => PermissionAnswer::Ask,
    }
}

/// A mode an agent can be in: Claude Code's permission modes, pi's plan mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ModeSpec {
    pub id: String,
    pub label: String,
    pub description: String,
    /// A running session can switch to it; Shift+Tab cycles in this order.
    pub switchable: bool,
    /// What the harness does when no mode is chosen (pi's `default`), so
    /// not offered beside "the default".
    pub default: bool,
}

/// A command-line flag a profile may add.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FlagSpec {
    pub flag: String,
    /// Takes one value.
    pub value: bool,
    pub help: String,
}

/// What Stithy knows about a harness without running it: its name, its
/// program, its modes and what it can do. A harness's adapter brings it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct HarnessDescriptor {
    pub id: HarnessId,
    /// "Claude Code".
    pub name: String,
    /// Where space is short: "Claude".
    pub short_name: String,
    /// The program it runs, found on the account's PATH.
    pub program: String,
    /// The modes an agent can start in, in the order to offer them.
    pub modes: Vec<ModeSpec>,
    pub mode_switch: ModeSwitch,
    /// Other harnesses' mode names and the mode they mean here, for
    /// workflows that name one mode for whichever agent runs.
    pub mode_aliases: std::collections::BTreeMap<String, String>,
    /// The mode a planner starts in when the workflow names none: its own
    /// plan mode, if it has one (omp's).
    pub plan_mode: Option<String>,
    /// What its thinking option is called: "Effort" (Claude Code), "Thinking".
    pub thinking_label: String,
    /// Values of its thinking option, if it has one.
    pub thinking_levels: Vec<String>,
    /// The flags a profile may add.
    pub flags: Vec<FlagSpec>,
    /// A profile may add settings to its `--settings` JSON (Claude Code).
    pub settings: bool,
    /// Its agents have their own tool for asking the user, which Stithy takes
    /// over (Claude Code's `AskUserQuestion`); the others get Stithy's `ask_user`.
    pub asks_natively: bool,
    /// It asks permission on screen, answered with Enter or Escape.
    pub permission_prompts: bool,
    /// Images sent with a prompt are pasted into it rather than listed.
    pub pastes_images: bool,
    /// Only offered in the tutorial's example project (the demo agent).
    pub tutorial_only: bool,
    /// How Stithy talks to its agents: a terminal program, or a conversation
    /// over the Agent Client Protocol.
    #[serde(default)]
    pub transport: Transport,
    /// A terminal harness that can run as a chat too; its sessions
    /// are chats unless one picks the terminal.
    #[serde(default)]
    pub chat: bool,
    /// The modes of its chats: Stithy's four, filled by Stithy.
    #[serde(default)]
    pub chat_modes: Vec<ModeSpec>,
    /// What Settings should say about it, e.g. that the agent approves its
    /// own tools and the sandbox is what holds it.
    #[serde(default)]
    pub caveat: Option<String>,
    /// What it offers beyond the core calls (launch, hooks, models): each
    /// is a set of operations (`ops`) Stithy asks it through `call`.
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    /// Where it comes in lists when the server prefers none: lower first;
    /// those without one after them, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub order: Option<u32>,
}

/// A set of operations a harness may offer beyond the core calls (see `ops`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Reads its terminal's screen: the permission mode shown, questions it
    /// asks before its hooks run, trusting a folder.
    Screen,
    /// Keeps transcripts Stithy reads: where, their items, images, model, usage.
    Transcripts,
    /// Its conversations start sub-agents with transcripts of their own.
    Subagents,
    /// Answers its own hooks (`hooks.reply`): refusing what a read-only
    /// agent may not do, skipping a question Stithy took over.
    Hooks,
    /// Its agents wait on something of its own (`AgentSignal::Waits`), which
    /// a follow-up answers (`waits.follow_up`).
    Waits,
    /// One a newer Stithy knows: never asked.
    #[serde(other)]
    Other,
}

/// A hook a harness's instrumentation sent, for the harness to answer
/// (`hooks.reply`). Stithy asks only when it has something to say about it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HookContext {
    /// The payload, as `interpret` saw it.
    pub payload: serde_json::Value,
    /// The session's agent may only read.
    #[serde(default)]
    pub read_only: bool,
    /// Stithy took over the questions the agent asks with the harness's own
    /// tool ([`AgentSignal::Asks`]): what the agent should read instead.
    #[serde(default)]
    pub asked: Option<String>,
}

/// The operations a harness offers through `call`, by capability, with their
/// requests. Answers are JSON: `null` for none.
pub mod ops {
    use std::path::PathBuf;

    use serde::{Deserialize, Serialize};

    use super::Capability;

    /// `screen.permission_mode` → an optional mode, `screen.startup_question`
    /// → an optional description, `screen.trust_answer` → optional keys.
    pub const SCREEN_PERMISSION_MODE: &str = "screen.permission_mode";
    pub const SCREEN_STARTUP_QUESTION: &str = "screen.startup_question";
    pub const SCREEN_TRUST_ANSWER: &str = "screen.trust_answer";
    /// `{cwd, conversation}` → an optional path.
    pub const TRANSCRIPTS_DEFAULT: &str = "transcripts.default";
    /// `{content}` → ChatItems.
    pub const TRANSCRIPTS_PARSE: &str = "transcripts.parse";
    /// `{content, image}` → an optional ImageData.
    pub const TRANSCRIPTS_IMAGE: &str = "transcripts.image";
    /// `{content}` → an optional model.
    pub const TRANSCRIPTS_MODEL: &str = "transcripts.model";
    /// `{content}` → ModelUsages.
    pub const TRANSCRIPTS_USAGE: &str = "transcripts.usage";
    /// `{transcript}` → paths.
    pub const SUBAGENTS_LIST: &str = "subagents.list";
    /// `{transcript, agent_id}` → an optional path.
    pub const SUBAGENTS_FIND: &str = "subagents.find";
    /// `{transcript, items}` → the same ChatItems, sub-agents filled in.
    pub const SUBAGENTS_LINK: &str = "subagents.link";
    /// A HookContext → optional JSON the hook answers with.
    pub const HOOKS_REPLY: &str = "hooks.reply";
    /// `{waits_on, text}` → optional JSON its extension takes.
    pub const WAITS_FOLLOW_UP: &str = "waits.follow_up";

    /// The capability an operation belongs to: the part before the dot.
    pub fn capability(op: &str) -> Option<Capability> {
        Some(match op.split_once('.')?.0 {
            "screen" => Capability::Screen,
            "transcripts" => Capability::Transcripts,
            "subagents" => Capability::Subagents,
            "hooks" => Capability::Hooks,
            "waits" => Capability::Waits,
            _ => return None,
        })
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct Screen {
        pub screen: String,
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct DefaultTranscript {
        pub cwd: PathBuf,
        pub conversation: String,
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct Content {
        pub content: String,
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct Image {
        pub content: String,
        pub image: crate::ChatImage,
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct Transcript {
        pub transcript: PathBuf,
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct Subagent {
        pub transcript: PathBuf,
        pub agent_id: String,
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct Link {
        pub transcript: PathBuf,
        pub items: Vec<crate::ChatItem>,
    }

    #[derive(Debug, Serialize, Deserialize)]
    pub struct FollowUp {
        pub waits_on: String,
        pub text: Option<String>,
    }
}

/// How a harness's agents run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    /// A program in a terminal, read through hooks, transcripts and its screen.
    #[default]
    Terminal,
    /// An agent Stithy talks to over the Agent Client Protocol: no terminal.
    Acp,
}

impl HarnessDescriptor {
    /// Whether a session runs as a chat: always for an ACP harness, by
    /// default for one that can, unless the terminal is asked for.
    pub fn runs_as_chat(&self, terminal: bool) -> bool {
        self.transport == Transport::Acp || (self.chat && !terminal)
    }

    /// A mode a session of it may be given: its own, or for one that runs as
    /// a chat, one of Stithy's four.
    pub fn accepts_mode(&self, mode: &str) -> bool {
        self.has_mode(mode) || (self.runs_as_chat(false) && acp_modes().iter().any(|m| m.id == mode))
    }

    pub fn has_mode(&self, mode: &str) -> bool {
        self.modes.iter().any(|m| m.id == mode)
    }

    /// The modes a running session can switch to, in order.
    pub fn switch_modes(&self) -> Vec<&str> {
        self.modes
            .iter()
            .filter(|m| m.switchable)
            .map(|m| m.id.as_str())
            .collect()
    }

    /// The mode closest to `mode`, which may be another harness's.
    pub fn mode_for(&self, mode: &str) -> Option<&str> {
        if self.has_mode(mode) {
            return self.modes.iter().find(|m| m.id == mode).map(|m| m.id.as_str());
        }
        self.mode_aliases
            .get(mode)
            .map(String::as_str)
            .filter(|m| self.has_mode(m))
    }

    pub fn has_thinking_level(&self, level: &str) -> bool {
        self.thinking_levels.iter().any(|l| l == level)
    }

    /// Accepts only its flags, each followed by a value if it takes one.
    pub fn check_args(&self, args: &[String]) -> Result<(), String> {
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            let Some(spec) = self.flags.iter().find(|f| &f.flag == arg) else {
                return Err(format!("the flag {arg:?} is not allowed in a profile"));
            };
            if spec.value {
                match rest.next() {
                    Some(value) if crate::profile::valid_value(value) => {}
                    _ => return Err(format!("{arg} needs a value")),
                }
            }
        }
        Ok(())
    }
}

/// The harnesses this server has.
/// The harnesses this server has: shared by everything that asks, and
/// changed while it runs as harness plugins come and go.
#[derive(Debug, Clone, Default)]
pub struct HarnessCatalog {
    list: std::sync::Arc<std::sync::RwLock<Vec<HarnessDescriptor>>>,
}

impl HarnessCatalog {
    pub fn new(list: Vec<HarnessDescriptor>) -> Self {
        let catalog = Self::default();
        catalog.set(list);
        catalog
    }

    /// Replaces the harnesses, for everything that shares the catalog.
    pub fn set(&self, list: Vec<HarnessDescriptor>) {
        if let Ok(mut l) = self.list.write() {
            *l = list;
        }
    }

    pub fn get(&self, id: &HarnessId) -> Option<HarnessDescriptor> {
        self.list.read().ok()?.iter().find(|d| &d.id == id).cloned()
    }

    /// The harness, or an error naming it.
    pub fn require(&self, id: &HarnessId) -> Result<HarnessDescriptor, String> {
        self.get(id).ok_or_else(|| format!("there is no harness {id}"))
    }

    pub fn all(&self) -> Vec<HarnessDescriptor> {
        self.list.read().map(|l| l.clone()).unwrap_or_default()
    }

    /// The harness agents run in when nothing names one: the first in the
    /// server's order (its setting first) that isn't only for the tutorial.
    pub fn preferred(&self) -> Option<HarnessId> {
        let list = self.list.read().ok()?;
        list.iter().find(|d| !d.tutorial_only).map(|d| d.id.clone())
    }

    /// `harness` if it runs here; else (`default`, or one gone) the preferred one.
    pub fn resolve(&self, harness: &HarnessId) -> Option<HarnessId> {
        if self.get(harness).is_some() {
            return Some(harness.clone());
        }
        self.preferred()
    }
}

/// A file of Stithy's a harness loads, e.g. pi's extension that reports its events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessAsset {
    pub name: String,
    pub content: String,
}

/// Knowledge of one coding harness: how to launch it and how to read its
/// hooks. It runs in the daemon and reaches the agents' account only through
/// [`AccountIo`].
#[async_trait::async_trait]
pub trait HarnessAdapter: Send + Sync {
    fn descriptor(&self) -> &HarnessDescriptor;

    /// What it may reach in its agents' accounts; none: anything (an adapter
    /// compiled into the daemon). The daemon reads the files it names only
    /// within this.
    fn fence(&self) -> Option<&crate::fence::Fence> {
        None
    }

    /// Files of Stithy's the harness loads, written next to each other into
    /// [`LaunchRequest::asset_dir`] before it starts.
    /// Its WebAssembly component, which `stithyd acp-bridge` runs for a chat
    /// whose launch asks for a bridge (a plugin's; none for built-in ones).
    fn bridge_component(&self) -> Option<std::sync::Arc<[u8]>> {
        None
    }

    /// Its chat's translator, opened with what its launch put in
    /// [`LaunchSpec::bridge`]; an error when it has none.
    fn chat_bridge(&self, _config: &str) -> Result<Box<dyn crate::bridge::ChatBridge>, String> {
        Err(format!("{} has no chat bridge", self.descriptor().name))
    }

    fn assets(&self) -> Vec<HarnessAsset> {
        Vec::new()
    }

    /// Builds the command line for a new, resumed or forked session. May read
    /// the account's settings of the harness.
    async fn launch(&self, io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec;

    /// Interprets one hook payload sent by the instrumentation installed in `launch`.
    async fn interpret(&self, payload: &serde_json::Value) -> Vec<AgentSignal>;

    /// Locates the harness binary and its version.
    async fn info(&self, io: &dyn AccountIo) -> HarnessInfo {
        let program = &self.descriptor().program;
        let path = io.find_program(program).await;
        let version = match &path {
            Some(path) => program_version(io, path).await,
            None => None,
        };
        HarnessInfo {
            harness: self.descriptor().id.clone(),
            installed: path.is_some(),
            version,
            path,
        }
    }

    /// Models offered in the model picker. May run the harness.
    async fn models(&self, io: &dyn AccountIo) -> Vec<ModelInfo>;

    /// Files the harness needs inside a sandbox: its config (to write) and
    /// its own files (to read). Its assets are added by the daemon.
    async fn sandbox_paths(&self, _io: &dyn AccountIo) -> crate::SandboxPaths {
        crate::SandboxPaths::default()
    }

    /// The permission mode the harness's screen shows, if any.
    async fn permission_mode_on_screen(&self, _screen: &str) -> Option<String> {
        None
    }

    /// Where the transcript of a conversation is expected when no hook
    /// reported it. None for a harness that keeps none Stithy reads (an ACP
    /// agent's conversation is Stithy's to keep).
    async fn default_transcript(&self, _io: &dyn AccountIo, _cwd: &Path, _harness_session_id: &str) -> Option<PathBuf> {
        None
    }

    /// Turns a transcript file's content into chat items.
    async fn parse_transcript(&self, _content: &str) -> Vec<ChatItem> {
        Vec::new()
    }

    /// An image of the transcript, as [`ChatItem::User`] refers to it.
    async fn transcript_image(&self, _content: &str, _image: &ChatImage) -> Option<ImageData> {
        None
    }

    /// The model the conversation last used, as the transcript records it.
    async fn transcript_model(&self, _content: &str) -> Option<String> {
        None
    }

    /// The tokens the conversation used so far, per model, with their cost.
    async fn transcript_usage(&self, _content: &str) -> Vec<crate::ModelUsage> {
        Vec::new()
    }

    /// Transcripts of the conversation's sub-agents, whose usage counts toward it.
    async fn subagent_transcripts(&self, _io: &dyn AccountIo, _transcript: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    /// The transcript of a sub-agent that ran inside a conversation.
    async fn subagent_transcript(&self, _transcript: &Path, _agent_id: &str) -> Option<PathBuf> {
        None
    }

    /// Recognizes a question the harness asks on screen before its hooks run
    /// (e.g. whether to trust the folder), as a short description.
    async fn startup_question(&self, _screen: &str) -> Option<String> {
        None
    }

    /// The keys that answer "yes, trust this folder" when `screen` asks it,
    /// for folders Stithy made itself (its worktrees).
    async fn trust_answer(&self, _screen: &str) -> Option<Vec<crate::Key>> {
        None
    }

    /// Fills in which sub-agent each tool call started, where the transcript
    /// itself does not say. May read files next to the transcript.
    async fn link_subagents(&self, _io: &dyn AccountIo, _transcript: &Path, _items: &mut [ChatItem]) {}

    /// What a hook answers, when Stithy has something to say about it
    /// ([`HookContext`]): a refusal of what a read-only agent may not do; when
    /// Stithy took over the agent's questions, that the harness's own tool
    /// doesn't run and the agent reads why. None: the hook goes on as ever.
    async fn hook_reply(&self, _hook: &HookContext) -> Option<serde_json::Value> {
        None
    }

    /// How a follow-up reaches an agent that waits on something of the
    /// harness's own ([`AgentSignal::Waits`], `waits_on`): the answer its
    /// extension takes (from `/api/agent/<session>/answer`), or none to type
    /// it as ever. `text` is what a person or a workflow sends; none when a
    /// workflow carries on (its step's prompt is then typed if this answers
    /// none).
    async fn follow_up(&self, _waits_on: &str, _text: Option<&str>) -> Option<serde_json::Value> {
        None
    }
}

/// The first line of `<program> --version`, giving up after a few seconds.
pub async fn program_version(io: &dyn AccountIo, program: &Path) -> Option<String> {
    let run = crate::ProgramRun {
        program: program.to_owned(),
        args: vec!["--version".into()],
        env: Vec::new(),
        timeout_secs: 5,
        ..Default::default()
    };
    let out = io.run_program(&run).await.ok()?;
    out.stdout
        .lines()
        .next()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
}

/// A harness for core's own tests, with these modes.
#[cfg(test)]
pub(crate) fn test_harness(id: HarnessId, modes: &[&str]) -> HarnessDescriptor {
    HarnessDescriptor {
        chat_modes: Default::default(),
        chat: false,
        name: id.to_string(),
        short_name: id.to_string(),
        program: id.to_string(),
        id,
        modes: modes
            .iter()
            .map(|&m| ModeSpec {
                id: m.into(),
                label: m.into(),
                description: String::new(),
                switchable: true,
                default: false,
            })
            .collect(),
        mode_switch: ModeSwitch::None,
        mode_aliases: std::collections::BTreeMap::new(),
        plan_mode: None,
        thinking_label: "Thinking".into(),
        thinking_levels: Vec::new(),
        flags: Vec::new(),
        settings: false,
        asks_natively: false,
        permission_prompts: false,
        pastes_images: false,
        tutorial_only: false,
        transport: Default::default(),
        caveat: None,
        capabilities: Vec::new(),
        order: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_runs_in_the_nearest_of_the_four_modes() {
        let mut omp = test_harness(HarnessId::OMP, &["always-ask", "write", "plan", "omp-plan", "yolo"]);
        omp.mode_aliases = [("manual", "always-ask"), ("acceptEdits", "write"), ("auto", "yolo")]
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect();
        omp.plan_mode = Some("omp-plan".into());
        let mode = |m: &str| chat_mode(Some(&omp), Some(m));
        assert_eq!(
            [
                mode("write"),
                mode("omp-plan"),
                mode("yolo"),
                mode("always-ask"),
                mode("plan")
            ],
            ["acceptEdits", "plan", "auto", "manual", "plan"]
        );
        assert_eq!(chat_mode(None, Some("bypassPermissions")), "auto");
        assert_eq!(chat_mode(None, Some("dontAsk")), "manual");
        assert_eq!(chat_mode(None, None), "manual");
    }

    #[test]
    fn stithy_answers_an_acp_agent_as_its_mode_says() {
        use PermissionAnswer::*;
        assert_eq!(acp_permission("manual", Some("edit")), Ask);
        assert_eq!(acp_permission("acceptEdits", Some("edit")), Allow);
        assert_eq!(acp_permission("acceptEdits", Some("read")), Allow);
        assert_eq!(acp_permission("acceptEdits", Some("execute")), Ask);
        assert_eq!(acp_permission("acceptEdits", None), Ask);
        assert_eq!(acp_permission("plan", Some("delete")), Reject);
        assert_eq!(acp_permission("plan", Some("search")), Allow);
        assert_eq!(acp_permission("plan", Some("execute")), Ask);
        assert_eq!(acp_permission("auto", Some("execute")), Allow);
        let run = |c: &str| serde_json::json!({ "command": c });
        assert!(acp_read_only_refuses(Some("execute"), Some(&run("touch x"))));
        assert!(!acp_read_only_refuses(Some("execute"), Some(&run("git log"))));
        assert!(acp_read_only_refuses(Some("execute"), None));
        assert!(acp_read_only_refuses(Some("edit"), None));
        assert!(!acp_read_only_refuses(Some("read"), None));
    }

    #[test]
    fn an_acp_agents_own_modes_and_models_stand_in_for_its_harnesses() {
        let answer: crate::acp::SessionResponse = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "modes": {"currentModeId": "agent", "availableModes": [
                {"id": "https://agentclientprotocol.com/protocol/session-modes#agent", "name": "Agent"},
                {"id": "https://agentclientprotocol.com/protocol/session-modes#plan", "name": "Plan", "description": "Plans"},
            ]},
            "models": {"currentModelId": "m", "availableModels": [{"modelId": "m", "name": "M"}]},
        }))
        .unwrap();
        let learned = LearnedHarness::from_answer(&answer).unwrap();
        assert_eq!(learned.models[0].id, "m");
        let mut d = test_harness(HarnessId::new("copilot").unwrap(), &["ask"]);
        // A terminal harness keeps its own.
        fit_acp(&mut d, Some(&learned));
        assert_eq!(d.modes[0].id, "ask");
        // An ACP one has Stithy's, whatever the agent calls its own.
        d.transport = Transport::Acp;
        fit_acp(&mut d, Some(&learned));
        assert_eq!(
            d.modes.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["manual", "acceptEdits", "plan", "auto"]
        );
        assert_eq!(d.plan_mode.as_deref(), Some("plan"));
        assert_eq!(d.mode_switch, ModeSwitch::Extension);
        assert_eq!(
            learned.agent_plan_mode(),
            Some("https://agentclientprotocol.com/protocol/session-modes#plan")
        );
        assert!(LearnedHarness::from_answer(&crate::acp::SessionResponse::default()).is_none());
        // Config options come first, with the reasoning levels.
        let answer: crate::acp::SessionResponse = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "modes": {"currentModeId": "old", "availableModes": [{"id": "old", "name": "Old"}]},
            "configOptions": [
                {"id": "m", "name": "Mode", "category": "mode", "currentValue": "code",
                 "options": [{"value": "code", "name": "Code"}]},
                {"id": "t", "name": "Thinking", "category": "thought_level", "currentValue": "low",
                 "options": [{"value": "low", "name": "Low"}, {"value": "high", "name": "High"}]},
            ],
        }))
        .unwrap();
        let learned = LearnedHarness::from_answer(&answer).unwrap();
        assert_eq!(learned.modes[0].id, "code");
        fit_acp(&mut d, Some(&learned));
        assert_eq!(d.thinking_levels, ["low", "high"]);
        assert_eq!(learned.agent_plan_mode(), None);
    }

    #[test]
    fn signals_cross_as_json() {
        // What a harness plugin answers is JSON of these.
        let signals = vec![
            AgentSignal::State {
                state: SessionState::Waiting,
                activity: Some("Asks".into()),
            },
            AgentSignal::Usage(AgentUsage {
                context_tokens: Some(10),
                context_window: Some(100),
                limits: vec![],
            }),
            AgentSignal::Transcript {
                path: "/t.jsonl".into(),
            },
            AgentSignal::Ended,
        ];
        let json = serde_json::to_string(&signals).unwrap();
        assert!(json.contains(r#"{"signal":"ended"}"#), "{json}");
        assert_eq!(serde_json::from_str::<Vec<AgentSignal>>(&json).unwrap(), signals);
    }

    #[test]
    fn usage_changes_worth_sending() {
        let usage = |tokens, used: f64| AgentUsage {
            context_tokens: Some(tokens),
            context_window: Some(200_000),
            limits: vec![UsageLimit {
                kind: "five_hour".into(),
                used_percent: used,
                resets_at: Some(1),
            }],
        };
        assert!(!usage(46_000, 34.2).differs_visibly(&usage(46_500, 34.4)));
        assert!(usage(46_000, 34.2).differs_visibly(&usage(48_000, 34.2)));
        // 23% to 23.5%, which the browser rounds to 24%.
        assert!(usage(46_000, 34.2).differs_visibly(&usage(47_000, 34.2)));
        assert!(usage(46_000, 34.2).differs_visibly(&usage(46_000, 35.0)));
    }
}
