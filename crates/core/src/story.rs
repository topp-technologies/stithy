//! A task's story: everything that happened to it, in one ordered list, so
//! a user who wasn't watching can see what went on and when.

use serde::Serialize;
use ts_rs::TS;

use crate::{
    CommandRunState, OutputId, ReviewCommentId, RoundId, SessionId, SnapshotId, TaskId, UserId, Verdict, WorktreeId,
};

/// The task's story, oldest first.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Story {
    pub entries: Vec<StoryEntry>,
    /// When the user last looked at the task before now, if ever.
    pub last_seen: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StoryKind {
    Created,
    /// The task moved to another state, by a button or by hand.
    Moved,
    /// The workflow did something (or couldn't).
    Workflow,
    Failed,
    Note,
    Edited,
    /// An agent asked the user something, or the user answered.
    Question,
    /// A version of a document, e.g. the plan.
    Document,
    /// A reviewer agent's round: its verdict and line comments.
    Round,
    /// Line comments a person sent to an agent.
    Comments,
    Commit,
    SessionStarted,
    /// A version of an agent's output: a log, a picture, a file.
    Output,
    /// A comment on the issue the task was imported from.
    TrackerComment,
    /// A workflow's own command: running, or how it ended, with its log.
    Command,
    /// A state's gates refused a move, or an owner moved the task past them.
    Gate,
}

/// What an entry is about, to open it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct StoryRefs {
    pub document: Option<String>,
    pub version: Option<i64>,
    pub round: Option<RoundId>,
    pub verdict: Option<Verdict>,
    pub session: Option<SessionId>,
    pub commit: Option<String>,
    pub comments: Vec<ReviewCommentId>,
    pub output: Option<OutputId>,
    pub output_kind: Option<OutputKind>,
    /// Tracker comments: where it is, the user its author is here, and
    /// whether it was edited since.
    pub url: Option<String>,
    pub user: Option<UserId>,
    pub edited: bool,
    /// A command's state.
    pub command: Option<CommandRunState>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct StoryEntry {
    /// Unique within the story, stable across reloads.
    pub id: String,
    pub at: i64,
    pub kind: StoryKind,
    /// "user:<name>", "agent:#<n>", "workflow", ...
    pub actor: String,
    pub title: String,
    pub detail: Option<String>,
    /// The state the task was in then (a workflow state id), if known.
    pub state: Option<String>,
    /// The state's stage then, if it has stages.
    pub stage: Option<String>,
    /// Done by a person: a decision of theirs.
    pub decision: bool,
    pub refs: StoryRefs,
}

/// Why a snapshot was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotReason {
    /// An agent finished a turn.
    TurnEnd,
    /// The task moved to another state or stage.
    Moved,
}

impl SnapshotReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TurnEnd => "turn_end",
            Self::Moved => "moved",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "turn_end" => Some(Self::TurnEnd),
            "moved" => Some(Self::Moved),
            _ => None,
        }
    }
}

/// A task worktree's files at one moment, kept as a git commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct TaskSnapshot {
    pub id: SnapshotId,
    pub task_id: TaskId,
    pub worktree_id: WorktreeId,
    /// The commit holding the files.
    pub commit: String,
    pub tree: String,
    /// What the task's changes were compared against then.
    pub base_commit: String,
    pub reason: SnapshotReason,
    pub session_id: Option<SessionId>,
    pub created_at: i64,
}

/// What an agent's output is, for how it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    /// Text such as a test run's output, shown as it is.
    Log,
    /// A picture: png, jpeg, gif or webp.
    Image,
    /// Anything else, to download.
    File,
}

impl OutputKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Image => "image",
            Self::File => "file",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "log" => Some(Self::Log),
            "image" => Some(Self::Image),
            "file" => Some(Self::File),
            _ => None,
        }
    }
}

/// A version of an agent's output on a task, e.g. a test log or a screenshot.
/// Its content is fetched on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct TaskOutput {
    pub id: OutputId,
    pub task_id: TaskId,
    /// Outputs of the same name are versions of one another.
    pub name: String,
    pub version: i64,
    pub kind: OutputKind,
    pub media_type: String,
    /// The name to save it as, e.g. `test-log.txt`.
    pub file_name: String,
    pub size: i64,
    /// "agent:#<n>" or "user:<name>".
    pub author: String,
    pub session_id: Option<SessionId>,
    pub created_at: i64,
}
