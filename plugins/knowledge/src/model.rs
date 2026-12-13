//! What knowledge is made of, in the JSON its views and tools speak.

use serde::{Deserialize, Serialize};

/// Where an entry is in its review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// An agent's, not reviewed yet: only its own task uses it.
    Proposed,
    /// Reviewed (or a person's own): every task of the project uses it.
    Accepted,
    /// Turned down: kept for the record, used nowhere.
    Rejected,
    /// An accepted entry another one replaced: kept, with when.
    Superseded,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Superseded => "superseded",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "proposed" => Self::Proposed,
            "accepted" => Self::Accepted,
            "rejected" => Self::Rejected,
            "superseded" => Self::Superseded,
            _ => return None,
        })
    }
}

/// What kind of place a fact came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Lines of a file in the repository, at a commit.
    Code,
    /// A web page or document by its address.
    Url,
    /// An issue in a tracker.
    Issue,
    /// A file given to the task.
    File,
    /// What a person answered.
    Answer,
    /// What an MCP tool returned, with the address it leads to if any.
    Mcp,
    /// A person's own word.
    Person,
    /// Another project's entry this one is a shared copy of.
    Entry,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Url => "url",
            Self::Issue => "issue",
            Self::File => "file",
            Self::Answer => "answer",
            Self::Mcp => "mcp",
            Self::Person => "person",
            Self::Entry => "entry",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.to_owned())).ok()
    }
}

/// Whether a source still says what it said when the fact was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// Not checked (yet), or a kind that doesn't change.
    #[default]
    Unchecked,
    Fresh,
    /// Different now: the fact may be out of date.
    Changed,
    /// Not there any more.
    Gone,
}

impl Check {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::Fresh => "fresh",
            Self::Changed => "changed",
            Self::Gone => "gone",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "fresh" => Self::Fresh,
            "changed" => Self::Changed,
            "gone" => Self::Gone,
            _ => Self::Unchecked,
        }
    }

    pub fn is_stale(self) -> bool {
        matches!(self, Self::Changed | Self::Gone)
    }
}

/// An MCP tool call as an agent made it, to make again for a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCall {
    pub server: String,
    pub tool: String,
    /// The arguments, as JSON.
    pub args: String,
}

/// Where a fact came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub kind: Kind,
    /// A path with its lines, an issue key, a page's title, the question answered, the MCP tool.
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The commit the code was read at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The words the fact rests on, short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(default)]
    pub check: Check,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<i64>,
    /// What it said when captured: an ETag, an issue's change time or a hash of the text.
    #[serde(skip)]
    pub fingerprint: Option<String>,
    /// The text it rested on when captured, to show what changed.
    #[serde(skip)]
    pub snapshot: Option<String>,
    /// The text now, once it changed.
    #[serde(skip)]
    pub current: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpCall>,
    /// Why the last check couldn't look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Source {
    pub fn new(kind: Kind, reference: impl Into<String>) -> Self {
        Self {
            kind,
            reference: reference.into(),
            url: None,
            commit: None,
            quote: None,
            check: Check::Unchecked,
            checked_at: None,
            fingerprint: None,
            snapshot: None,
            current: None,
            checked_commit: None,
            mcp: None,
            note: None,
        }
    }

    /// Whether Stithy can tell when it changes.
    pub fn checkable(&self) -> bool {
        match self.kind {
            Kind::Code | Kind::Url | Kind::Issue => true,
            Kind::Mcp => self.url.is_some() || self.mcp.is_some(),
            Kind::File | Kind::Answer | Kind::Person | Kind::Entry => false,
        }
    }

    /// The same place: what a person or agent names, not what Stithy found there.
    pub fn same_place(&self, other: &Self) -> bool {
        self.kind == other.kind && self.reference == other.reference && self.url == other.url
    }
}

/// Which models may read an entry, by where they run. Ordered from open to closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    Public,
    #[default]
    Internal,
    Confidential,
    Restricted,
}

impl Label {
    pub fn rank(self) -> i64 {
        self as i64
    }

    pub fn of_rank(n: i64) -> Self {
        match n {
            0 => Self::Public,
            2 => Self::Confidential,
            3 => Self::Restricted,
            _ => Self::Internal,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.to_owned())).ok()
    }
}

/// Someone says an entry is wrong: against another entry, or a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dispute {
    pub id: String,
    /// The entry said to be wrong.
    pub knowledge_id: String,
    pub number: i64,
    pub against_id: Option<String>,
    pub against_number: Option<i64>,
    pub source: Option<Source>,
    pub reason: String,
    /// `user:<name>` or `agent:#<number>`.
    pub raised_by: String,
    pub created_at: i64,
    pub resolved: bool,
    pub resolution: Option<String>,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<i64>,
}

/// How a person settles a dispute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Settle {
    /// The disputed entry holds; the one against it (if any) is replaced by it.
    KeepDisputed,
    /// The entry against it holds; the disputed one is replaced by it.
    KeepOther,
    /// Both hold, each where it applies.
    KeepBoth,
    /// The disputed entry no longer holds.
    EndDisputed,
}

/// One fact a project knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub project_id: String,
    /// K12: how agents and people refer to it.
    pub number: i64,
    pub title: String,
    pub body: String,
    pub category: String,
    pub tags: Vec<String>,
    pub topic: Option<String>,
    pub label: Label,
    pub state: State,
    pub sources: Vec<Source>,
    /// Open disputes about it (either side).
    pub disputes: Vec<Dispute>,
    pub task_id: Option<String>,
    /// `user:<name>` or `agent:#<number>`.
    pub author: String,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub replaces: Option<String>,
    pub superseded_by: Option<String>,
    pub reviewed_by: Option<String>,
    pub reviewed_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub uses: i64,
    pub last_used_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// Whose agent proposed it, or who wrote it: the account its MCP sources are called again as.
    #[serde(skip)]
    pub person: Option<String>,
}

impl Entry {
    pub fn is_disputed(&self) -> bool {
        self.disputes.iter().any(|d| !d.resolved)
    }

    pub fn is_stale(&self) -> bool {
        self.sources.iter().any(|s| s.check.is_stale())
    }

    /// Whether an agent of the project (on `task`, if any) may read it.
    pub fn visible_to(&self, task: Option<&str>) -> bool {
        self.state == State::Accepted
            || (self.state == State::Proposed && task.is_some() && self.task_id.as_deref() == task)
    }
}

/// How a project's knowledge is written and handed to agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub guidelines: String,
    pub categories: Vec<String>,
    /// The longest body an agent may propose, in characters.
    pub max_chars: u32,
    /// What the list at an agent's start may take, in tokens.
    pub index_tokens: u32,
    #[serde(default)]
    pub default_label: Label,
    /// MCP tools Stithy may call again to check a source, as `server/tool`.
    #[serde(default)]
    pub mcp_safe: Vec<String>,
}

/// The category answers to agents' questions get.
pub const DECISION: &str = "Decision";

impl Default for Settings {
    fn default() -> Self {
        Self {
            guidelines: "One fact per entry, at most three sentences. State what is true, not how you found it. Name \
                         the file, ticket or page."
                .into(),
            categories: [
                "Requirement",
                DECISION,
                "Architecture",
                "Convention",
                "Gotcha",
                "Glossary",
            ]
            .map(String::from)
            .to_vec(),
            max_chars: 600,
            index_tokens: 1500,
            default_label: Label::Internal,
            mcp_safe: Vec::new(),
        }
    }
}

/// An entry as people write or change it.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub title: String,
    pub body: String,
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub label: Option<Label>,
    #[serde(default)]
    pub sources: Vec<Source>,
}

/// One line of a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "op", content = "text", rename_all = "snake_case")]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
    Gap(String),
}

/// Something an agent read, as a source it could cite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Seen {
    pub kind: Kind,
    pub reference: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub times: u32,
}

/// An entry whose cited code a task changed.
#[derive(Debug, Clone, Serialize)]
pub struct BranchChange {
    pub number: i64,
    pub title: String,
    pub reference: String,
    pub gone: bool,
    pub diff: Vec<DiffLine>,
}
