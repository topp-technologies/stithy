//! User-definable task workflows as a node graph.
//!
//! The states are the board's columns. Every node belongs to one state (or to
//! all of them, `"*"`) and is either a trigger (a button, an agent event, the
//! task entering the state) or one step: an action, or moving the task to
//! another state. Edges chain nodes; when a trigger fires for a task in the
//! node's state, the nodes reachable from it run in order. An edge goes on
//! by how its node ended (its [`Outcome`]): a step that did its part
//! ("then"), one that failed ("if it fails"), or an `If`'s yes or no. A
//! command goes on once it has ended.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::condition::{Outcome, Test, check_test, output_value};
use crate::flow::{ChecksEvent, IssueAssignee, IssueEvent, RunEnd};
use crate::{HarnessId, ImportSourceId, PrEvent, UserId, WorkflowId};

mod blocks;
mod fragment;
mod merge;
mod places;
mod remove;
mod skip;

pub use blocks::{
    Block, BlockInfo, BlockIssue, BlockResult, Composition, FinishChoice, Placement, PlacementKind, PlanChoice,
    ReviewChoice,
};
pub use fragment::{BlockFragment, Origin, Placed};
pub use places::place_key;

/// Group of nodes that apply in every state.
pub const ANY_STATE: &str = "*";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(from = "WorkflowDef")]
pub struct Workflow {
    pub name: String,
    /// Board columns, left to right.
    pub states: Vec<WorkflowState>,
    /// State of newly created tasks.
    pub initial: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Allow moving a task to any state by hand (the task's "Move to"); such moves run no buttons.
    pub free_moves: bool,
    /// The team templates and blocks it was made from, for updates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<Origin>>", optional)]
    pub origins: Vec<Origin>,
}

/// One of a project's workflows, each with its own board.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ProjectWorkflow {
    pub id: WorkflowId,
    /// Tasks made without choosing go here; it can't be deleted.
    pub is_default: bool,
    pub workflow: Workflow,
}

/// What is stored and accepted, with defaults for what an older save left out.
#[derive(Deserialize)]
struct WorkflowDef {
    name: String,
    states: Vec<WorkflowState>,
    initial: String,
    #[serde(default)]
    nodes: Vec<Node>,
    #[serde(default)]
    edges: Vec<Edge>,
    #[serde(default = "yes")]
    free_moves: bool,
    #[serde(default)]
    origins: Vec<Origin>,
}

fn yes() -> bool {
    true
}

impl From<WorkflowDef> for Workflow {
    fn from(def: WorkflowDef) -> Self {
        Self {
            name: def.name,
            states: def.states,
            initial: def.initial,
            nodes: def.nodes,
            edges: def.edges,
            free_moves: def.free_moves,
            origins: def.origins,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct WorkflowState {
    pub id: String,
    pub name: String,
    /// Steps of the work inside this state, in order: one column on the
    /// board, its cards grouped by stage. A task entering the state starts
    /// in the first one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<Stage>,
}

/// A step of the work inside a state, e.g. "Check commits" in "Pull request".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(rename = "WorkflowStage")]
pub struct Stage {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(rename = "FlowNode")]
pub struct Node {
    pub id: String,
    /// The state (group) this node belongs to, or `"*"` for every state;
    /// empty in a project's flow, which has no states.
    #[serde(default)]
    pub state: String,
    /// Display name; buttons show it as their caption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Position inside its group, for the editor.
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    /// For a trigger: only while the task is in one of these stages of the
    /// node's state (a button shows only then). "Task entered" with stages
    /// fires when the task arrives in one of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<String>,
    #[serde(flatten)]
    pub step: Step,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(rename = "FlowEdge")]
pub struct Edge {
    pub from: String,
    pub to: String,
    /// How `from` has to end for this edge to go on; "then" when left out.
    #[serde(default)]
    pub on: Outcome,
}

impl Edge {
    /// A "then" edge.
    pub fn then(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            on: Outcome::Done,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// Trigger: a button on the task (or a move by hand to where it leads).
    Button {
        /// Ask the user for text (available to templates as `{{input}}`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<InputSpec>,
        /// Who presses it: people on the task page, agents through their
        /// Stithy tools, or both.
        #[serde(default)]
        by: PressedBy,
    },
    /// Trigger: the task entered the node's state (from one of `from`, if given).
    Entered {
        /// Only when the task came from one of these states, or stages of a
        /// state (`state:stage`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        from: Vec<String>,
    },
    /// Trigger: an agent of the task finished its turn (was working, now idle).
    AgentFinished {
        /// Only an agent with this role (see `StartSession::role`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Trigger: an agent of the task ended its turn saying it couldn't do
    /// what it was asked (its `report_failure` tool); why is the chain's
    /// input. Its "Agent finished" doesn't fire then.
    AgentFailed {
        /// Only an agent with this role (see `StartSession::role`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Trigger: an agent of the task needs the user (permission prompt, question).
    AgentWaiting {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Trigger: a session of the task exited.
    SessionExited {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Trigger: all sessions an agent of the task spawned have finished.
    SpawnedDone,
    /// Trigger: the issue the task was imported from was closed on its tracker
    /// (seen by a sync: its status moved to a done one).
    IssueClosed,
    /// Trigger: someone commented on the issue the task was imported from
    /// (seen by a sync); the comments are the chain's input.
    IssueCommented,
    /// Trigger: something happened on the task's pull request (one of `on`).
    PullRequest {
        #[serde(default = "pr_events")]
        on: Vec<PrEvent>,
    },
    /// Trigger: something happened to the task's branch (one of `on`): the
    /// default branch got commits it lacks, or checks (CI) on its pushed
    /// head ended while it has no open pull request.
    Branch {
        #[serde(default = "branch_events")]
        on: Vec<BranchEvent>,
    },
    /// Trigger: the task has been where it is (its state, and its stage when
    /// the node names stages) longer than `minutes`; once each time it comes.
    Waited { minutes: u32 },
    /// Give the task its own worktree unless it has one.
    EnsureWorktree {
        /// Template for the worktree/branch name; default `task-{{task.number}}-{{task.slug}}`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
    },
    /// Start an agent session for the task (in its worktree, else the project's first).
    StartSession {
        #[serde(default = "default_harness")]
        harness: HarnessId,
        /// Template of the first prompt.
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Name of the project owner's profile to start it with.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// The mode to start in, over the profile's (Claude Code's permission
        /// modes; pi's default or plan).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// A library agent to start: its instructions, skills, MCP servers and
        /// access, and its harness, model, profile and mode where the step
        /// leaves them open.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// Its part in the task, e.g. `builder` or `reviewer`: later steps and
        /// triggers can pick it by role.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        /// Template of a prompt for the task's running session with the role,
        /// if there is one: it gets this instead of a new session starting.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        follow_up: Option<String>,
        /// What follows goes on once the agent's turn ends (Then), or it
        /// fails or exits (If it fails), not as soon as it has started.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait: Option<bool>,
        /// Plugin tools its agent doesn't get, beside those its library agent
        /// leaves out: a tool's name or a plugin's id.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        leave_out: Vec<String>,
    },
    /// Send a prompt to the task's most recent running session (with the role, if given).
    SendPrompt {
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        /// Send to the same session at most this often, e.g. one reminder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_most: Option<u32>,
    },
    /// Switch the task's most recent running session (with the role, if
    /// given) to a mode (manual, acceptEdits, plan or auto; a pi agent plans
    /// in plan and works in default for the others).
    SetMode {
        mode: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Save the latest session's (with the role, if given) last answer as a
    /// task document, unless that document was written since the task entered
    /// its state.
    CaptureDocument {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Stop the task's running sessions (only those with the role, if given).
    StopSessions {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Record a review round: the verdict, `{{input}}` as the written review,
    /// and the reviewer's line comments since the last round. At `limit`
    /// rounds of changes in a row, the task goes to `then` instead and the
    /// chain stops.
    RecordRound {
        #[serde(rename = "loop", default = "review_loop")]
        loop_name: String,
        verdict: Verdict,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<String>,
        /// The stage of `then` to hand over to; default its first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then_stage: Option<String>,
    },
    /// Commit everything the task's worktree has as one commit (`message` is
    /// a template, default the task's title); nothing to commit is fine.
    Commit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// Push the task's branch as the task's user with their git credentials.
    /// Uncommitted changes stop it: commit them first.
    Push {
        /// Default `origin`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote: Option<String>,
    },
    /// Open a pull request for the task's branch, unless it has an open one:
    /// through the project's forge source, or with `command` (run in the
    /// worktree as the task's user; the pull request's URL in its output).
    OpenPullRequest {
        /// Templates; the title defaults to the task's, the body to its summary.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        /// The branch to merge into; default the repository's default branch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        #[serde(default)]
        draft: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
    },
    /// Run a command of your own (`sh -c`) in the task's worktree, in the
    /// background: what follows it goes on once it has ended, by "then" when
    /// it exited with 0 and by "if it fails" otherwise (or when it took too
    /// long). It gets the task and the chain's input in `STITHY_*` variables
    /// (the input on stdin, too) and passes on, as `{{output}}`, what it
    /// writes to `$STITHY_OUTPUT`, else its stdout (failed: its log's end).
    /// The node's label names it in the task's activity and its log.
    RunCommand {
        command: String,
        /// Default [`DEFAULT_COMMAND_MINUTES`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_minutes: Option<u32>,
        /// In a project's flow: who last wrote the command; set on saving,
        /// never taken from the request.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(skip)]
        author: Option<UserId>,
    },
    /// Move the issue the task was imported from to a status on its tracker
    /// (a Jira status reached by one of its transitions, e.g. Open; open or
    /// closed on GitHub and GitLab). Tasks not imported, and issues already
    /// there, are left as they are.
    SetTicketStatus { status: String },
    /// Post the replies the user approved on the task's pull request: those
    /// to comments handed to the builder once their change is pushed.
    PostReplies,
    /// Move the task to another stage of its state; what that stage's "task
    /// entered" triggers start runs after the chain.
    SetStage { stage: String },
    /// Move the task to another state (into `stage` of it, else its first).
    MoveTo {
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        stage: Option<String>,
    },
    /// Gate: a task enters the node's state only when its CI passed on the
    /// task's branch (the newest commit's checks, all green).
    ChecksPassed {
        /// What the refusal says; else the gate's own words.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        message: Option<String>,
        /// When it can't tell (no forge, unreachable, too slow): let the
        /// task through instead of refusing.
        #[serde(default)]
        let_through: bool,
    },
    /// Gate: a task enters the node's state only when the text (a template,
    /// like an If's) passes the test, or with `not` when it doesn't
    /// (`{{doc.summary}}` isn't empty).
    Require {
        value: String,
        test: Test,
        #[serde(default)]
        pattern: String,
        #[serde(default)]
        not: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        message: Option<String>,
    },
    /// An agent looks at the task (its changes, the input, its documents) and
    /// takes one of `choices`: a short read-only session with its own role
    /// (`decider`), stopped once it has chosen. Its reason is `{{output}}`.
    /// Not choosing, failing or exiting goes on by "if it fails".
    Decide {
        /// Template: what to judge.
        prompt: String,
        choices: Vec<Choice>,
        #[serde(default = "default_harness")]
        harness: HarnessId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// A library agent to judge with.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    /// A command of your own takes one of `choices`, run as "Run a command"
    /// is: the first line of what it writes to `$STITHY_OUTPUT`, else of its
    /// stdout, names the way. A failing exit, a timeout or a name it doesn't
    /// have go on by "if it fails".
    DecideByScript {
        command: String,
        choices: Vec<Choice>,
        /// Default [`DEFAULT_COMMAND_MINUTES`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_minutes: Option<u32>,
    },
    /// Goes on by "yes" when the text (a template, by default what the step
    /// before passed on) passes the test, else by "no".
    If {
        #[serde(default = "output_value")]
        value: String,
        test: Test,
        #[serde(default)]
        pattern: String,
    },
    /// Trigger (project): the times a 5-field cron gives, in the server's time zone.
    Schedule { cron: String },
    /// Trigger (project): something a tracker sync saw on one of the project's issues.
    Issue {
        on: Vec<IssueEvent>,
        /// Only issues of this import source; none: any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        source: Option<ImportSourceId>,
        /// Only issues with one of these labels (`*` matches any text, as in `area/*`); none: any.
        #[serde(default)]
        labels: Vec<String>,
        /// Not issues with any of these labels.
        #[serde(default)]
        not_labels: Vec<String>,
        /// Only issues whose title or description matches this regular expression (in any case).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        matches: Option<String>,
        /// Only issues assigned so; none: anyone's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        assignee: Option<IssueAssignee>,
    },
    /// Trigger (project): run by hand (Run now) only; it may ask for a text, the run's input.
    Manual {
        /// What it asks for, e.g. "The bug report"; none: it asks nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        ask: Option<String>,
    },
    /// Trigger (project): the checks (CI) on a branch's head of the
    /// project's forge went red, or green again after red.
    Checks {
        /// The branch; empty: the project's default branch.
        #[serde(default)]
        branch: String,
        on: Vec<ChecksEvent>,
    },
    /// Trigger (project): another automation of the project finished a run
    /// (by how it ended); what its last step passed on (or its error) is the input.
    Finished {
        /// None only while paused (e.g. added from the team library): it has to be picked to resume.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        automation: Option<String>,
        on: Vec<RunEnd>,
    },
    /// Trigger (project): new tags on the project's remote (`origin` unless
    /// given) whose name matches `pattern` (`*` matches any text, as in `v*`).
    Tag {
        pattern: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        remote: Option<String>,
    },
    /// Trigger (project): a `POST` to the automation's own address; its body is the input.
    Webhook,
    /// Trigger (project): new commits on a branch of the project's remote
    /// (`origin` unless given); the new head commit is the input.
    BranchPushed {
        branch: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        remote: Option<String>,
    },
    /// Creates a task, in a workflow's state when given (its "task entered"
    /// chains run). Title and description are templates.
    CreateTask {
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        labels: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workflow: Option<WorkflowId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
    },
    /// Asks the board assistant: its conversation goes on, or starts.
    AskAssistant { prompt: String },
    /// A kind a plugin brings: `type` is "<plugin>/<kind>", its settings the
    /// rest, as the kind's schema says. Any other type the core doesn't know
    /// lands here too and is refused by the kind check.
    // The web keeps the core's kinds as a union it can narrow; a plugin's
    // nodes are typed there on their own (web/src/plugins.ts).
    #[serde(untagged)]
    #[ts(skip)]
    Plugin(PluginStep),
}

/// A node of a plugin's kind: its type and its settings, kept as they came.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginStep {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub config: serde_json::Map<String, serde_json::Value>,
}

/// What starts a chain of nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Button,
    Entered,
    AgentFinished,
    AgentFailed,
    AgentWaiting,
    SessionExited,
    SpawnedDone,
    IssueClosed,
    IssueCommented,
    PullRequest,
    Branch,
    Waited,
    Schedule,
    Issue,
    Manual,
    Checks,
    Finished,
    Tag,
    Webhook,
    BranchPushed,
}

impl Step {
    pub fn trigger(&self) -> Option<Trigger> {
        Some(match self {
            Self::Button { .. } => Trigger::Button,
            Self::Entered { .. } => Trigger::Entered,
            Self::AgentFinished { .. } => Trigger::AgentFinished,
            Self::AgentFailed { .. } => Trigger::AgentFailed,
            Self::AgentWaiting { .. } => Trigger::AgentWaiting,
            Self::SessionExited { .. } => Trigger::SessionExited,
            Self::SpawnedDone => Trigger::SpawnedDone,
            Self::IssueClosed => Trigger::IssueClosed,
            Self::IssueCommented => Trigger::IssueCommented,
            Self::PullRequest { .. } => Trigger::PullRequest,
            Self::Branch { .. } => Trigger::Branch,
            Self::Waited { .. } => Trigger::Waited,
            Self::Schedule { .. } => Trigger::Schedule,
            Self::Issue { .. } => Trigger::Issue,
            Self::Manual { .. } => Trigger::Manual,
            Self::Checks { .. } => Trigger::Checks,
            Self::Finished { .. } => Trigger::Finished,
            Self::Tag { .. } => Trigger::Tag,
            Self::Webhook => Trigger::Webhook,
            Self::BranchPushed { .. } => Trigger::BranchPushed,
            _ => return None,
        })
    }

    /// The role a node is about: the agent a trigger listens to, the session a step acts on.
    pub fn role(&self) -> Option<&str> {
        match self {
            Self::AgentFinished { role }
            | Self::AgentFailed { role }
            | Self::AgentWaiting { role }
            | Self::SessionExited { role }
            | Self::StartSession { role, .. }
            | Self::SendPrompt { role, .. }
            | Self::SetMode { role, .. }
            | Self::CaptureDocument { role, .. }
            | Self::StopSessions { role } => role.as_deref(),
            _ => None,
        }
    }

    /// Short description, e.g. for logs.
    pub fn describe(&self) -> &'static str {
        match self {
            Self::Button { .. } => "Button",
            Self::Entered { .. } => "Task entered the state",
            Self::AgentFinished { .. } => "Agent finished",
            Self::AgentFailed { .. } => "Agent failed",
            Self::AgentWaiting { .. } => "Agent needs you",
            Self::SessionExited { .. } => "Session exited",
            Self::SpawnedDone => "Spawned sessions done",
            Self::IssueClosed => "Issue closed upstream",
            Self::IssueCommented => "New comment upstream",
            Self::RunCommand { .. } => "Run a command",
            Self::PullRequest { .. } => "Pull request activity",
            Self::Branch { .. } => "Branch activity",
            Self::Waited { .. } => "Waiting longer than",
            Self::Commit { .. } => "Commit everything",
            Self::Push { .. } => "Push the branch",
            Self::OpenPullRequest { .. } => "Open a pull request",
            Self::PostReplies => "Post the replies",
            Self::SetTicketStatus { .. } => "Set the ticket's status",
            Self::EnsureWorktree { .. } => "Set up a worktree",
            Self::StartSession { .. } => "Start an agent session",
            Self::SendPrompt { .. } => "Send a prompt",
            Self::SetMode { .. } => "Change the agent's mode",
            Self::CaptureDocument { .. } => "Save the answer as a document",
            Self::StopSessions { .. } => "Stop the sessions",
            Self::RecordRound { .. } => "Record a review round",
            Self::SetStage { .. } => "Set the stage",
            Self::MoveTo { .. } => "Move the task",
            Self::ChecksPassed { .. } => "CI passed",
            Self::Require { .. } => "Require",
            Self::If { .. } => "If",
            Self::Decide { .. } => "Decide with an agent",
            Self::DecideByScript { .. } => "Decide with a script",
            Self::Schedule { .. } => "On a schedule",
            Self::Issue { .. } => "An issue on the tracker",
            Self::Manual { .. } => "By hand",
            Self::Checks { .. } => "CI on a branch",
            Self::Finished { .. } => "Another automation finished",
            Self::Tag { .. } => "A tag pushed",
            Self::Webhook => "A webhook",
            Self::BranchPushed { .. } => "A push to a branch",
            Self::CreateTask { .. } => "Create a task",
            Self::AskAssistant { .. } => "Ask the assistant",
            Self::Plugin(_) => "A plugin's step",
        }
    }

    /// Its kind, as the node's `type` names it.
    pub fn kind(&self) -> &str {
        crate::flow::kind_of(self)
    }

    /// A gate: asked before a task enters its node's state; nothing
    /// leads into it or out of it.
    pub fn is_gate(&self) -> bool {
        matches!(self, Self::ChecksPassed { .. } | Self::Require { .. })
    }

    /// It starts an agent, which costs.
    pub fn starts_agent(&self) -> bool {
        matches!(
            self,
            Self::StartSession { .. } | Self::AskAssistant { .. } | Self::Decide { .. }
        )
    }

    /// How this node can end, so which edges may leave it: a trigger fires,
    /// an `If` says yes or no, a step does its part or fails, and nothing
    /// follows a move.
    pub fn outcomes(&self) -> Vec<Outcome> {
        match self {
            _ if self.trigger().is_some() => vec![Outcome::Done],
            Self::If { .. } => vec![Outcome::Yes, Outcome::No],
            // A move goes on only when the gates of where it goes refused.
            Self::MoveTo { .. } => vec![Outcome::Failed],
            _ if self.is_gate() => Vec::new(),
            Self::Decide { choices, .. } | Self::DecideByScript { choices, .. } => choices
                .iter()
                .map(|c| Outcome::Choice(c.name.clone()))
                .chain([Outcome::Failed])
                .collect(),
            // A plugin's kind says whether it can fail; that is checked with the kinds.
            Self::Plugin(_) => vec![Outcome::Done, Outcome::Failed],
            _ if crate::flow::can_fail(self.kind()) => vec![Outcome::Done, Outcome::Failed],
            // The rest hardly ever fail: when one does, the chain stops and says so.
            _ => vec![Outcome::Done],
        }
    }

    /// The ways a decision can take, by name.
    pub fn choices(&self) -> &[Choice] {
        match self {
            Self::Decide { choices, .. } | Self::DecideByScript { choices, .. } => choices,
            _ => &[],
        }
    }

    /// The ways it goes on when nothing fails: an If's yes and no, a
    /// decision's choices, else then.
    pub fn ways(&self) -> Vec<Outcome> {
        match self {
            Self::If { .. } | Self::Decide { .. } | Self::DecideByScript { .. } => {
                self.outcomes().into_iter().filter(|o| *o != Outcome::Failed).collect()
            }
            _ => vec![Outcome::Done],
        }
    }
}

/// Who presses a button. A person sees a button only when it is theirs to
/// press: an agents' button (the AI reviewer's Approve) isn't on the task page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PressedBy {
    #[default]
    People,
    Agents,
    Both,
}

impl PressedBy {
    pub fn people(self) -> bool {
        self != Self::Agents
    }

    pub fn agents(self) -> bool {
        self != Self::People
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct InputSpec {
    pub label: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// One way a decision can go: its edges go on by its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(rename = "DecisionChoice")]
pub struct Choice {
    /// a-z, 0-9, _ or -; not done, failed, yes or no.
    pub name: String,
    /// What the canvas and the activity call it; default the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
    /// When to take it, in words: what the agent is told.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub when: String,
}

impl Choice {
    pub fn named(name: &str, when: &str) -> Self {
        Self {
            name: name.into(),
            label: None,
            when: when.into(),
        }
    }

    /// Its label, else its name in words ("skip_review" as "Skip review"),
    /// as the editor shows it.
    pub fn title(&self) -> String {
        if let Some(l) = self.label.as_deref().filter(|l| !l.trim().is_empty()) {
            return l.to_owned();
        }
        let words = self.name.replace(['_', '-'], " ");
        let words = words.trim();
        let mut c = words.chars();
        c.next()
            .map(|f| f.to_uppercase().chain(c).collect())
            .unwrap_or_default()
    }
}

/// The role of the agent a Decide step starts: its turns don't advance the
/// task, and steps without a role leave it alone.
pub const DECIDER_ROLE: &str = "decider";

/// A decision has at least two ways, and at most this many.
pub const MAX_CHOICES: usize = 8;

/// A step that names no harness: whichever the server prefers.
fn default_harness() -> HarnessId {
    HarnessId::DEFAULT
}

/// How long a "Run a command" step may run unless it says.
pub const DEFAULT_COMMAND_MINUTES: u32 = 10;
/// The longest it may say.
pub const MAX_COMMAND_MINUTES: u32 = 120;

/// "Waiting longer than" waits at most this long (30 days).
pub const MAX_WAIT_MINUTES: u32 = 30 * 24 * 60;

fn review_loop() -> String {
    "review".into()
}

fn pr_events() -> Vec<PrEvent> {
    vec![PrEvent::Comments]
}

fn branch_events() -> Vec<BranchEvent> {
    vec![BranchEvent::Behind]
}

/// What happened to a task's branch, for the "Branch activity" trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BranchEvent {
    /// The default branch got commits the task's branch lacks (once per
    /// commit at its head).
    Behind,
    /// A check (CI) on the branch's pushed head failed, without a pull request.
    ChecksFailed,
    /// All checks on the branch's pushed head passed, without a pull request.
    ChecksPassed,
}

impl BranchEvent {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Behind => "behind the default branch",
            Self::ChecksFailed => "checks failed",
            Self::ChecksPassed => "checks passed",
        }
    }
}

/// What a reviewer decided in a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Changes needed: the work goes back to the builder.
    Changes,
    Approved,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Approved => "approved",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "changes" => Some(Self::Changes),
            "approved" => Some(Self::Approved),
            _ => None,
        }
    }
}

/// The modes a workflow can switch an agent to: Claude Code's, which other
/// harnesses map to their own (see [`crate::HarnessDescriptor::mode_for`]).
pub const SWITCHABLE_MODES: &[&str] = &["manual", "acceptEdits", "plan", "auto"];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("invalid workflow: {0}")]
pub struct WorkflowError(pub String);

impl Workflow {
    /// Its own commands, by node: "Run a command" and the command that opens
    /// a pull request. They run as their author's account.
    pub fn commands(&self) -> impl Iterator<Item = (&str, &str)> {
        self.nodes.iter().filter_map(|n| match &n.step {
            Step::RunCommand { command, .. } | Step::DecideByScript { command, .. } => {
                Some((n.id.as_str(), command.as_str()))
            }
            Step::OpenPullRequest {
                command: Some(command), ..
            } if !command.trim().is_empty() => Some((n.id.as_str(), command.as_str())),
            _ => None,
        })
    }

    /// Its agents' harnesses are this server's, and they start in modes
    /// their harness has. [`Self::validate`] checks the rest.
    pub fn check_harnesses(&self, harnesses: &crate::HarnessCatalog) -> Result<(), WorkflowError> {
        for n in &self.nodes {
            if let Step::StartSession { mode, harness, .. } = &n.step {
                let harness = harnesses.require(harness).map_err(WorkflowError)?;
                if let Some(mode) = mode
                    && !harness.accepts_mode(mode)
                {
                    return Err(WorkflowError(format!(
                        "node {:?} starts in unknown mode {mode:?}",
                        n.id
                    )));
                }
            }
        }
        Ok(())
    }

    /// Valid with the core's kinds only.
    pub fn validate(&self) -> Result<(), WorkflowError> {
        self.validate_with(&crate::flow::core_kinds())
    }

    /// Valid, taking its plugins' nodes as steps of kinds that exist: for a
    /// workflow that was checked with its plugins when it was saved.
    pub fn validate_saved(&self) -> Result<(), WorkflowError> {
        let mut kinds = crate::flow::core_kinds();
        for n in &self.nodes {
            if let Step::Plugin(p) = &n.step
                && !kinds.iter().any(|k| k.id == p.kind)
            {
                kinds.push(crate::flow::KindInfo {
                    id: p.kind.clone(),
                    group: crate::flow::KindGroup::Action,
                    contexts: vec![crate::flow::FlowContext::Task, crate::flow::FlowContext::Project],
                    label: p.kind.clone(),
                    hint: String::new(),
                    plugin: p.kind.split_once('/').map(|(id, _)| id.to_owned()),
                    plugin_name: None,
                    schema: None,
                    can_fail: true,
                });
            }
        }
        self.validate_with(&kinds)
    }

    /// Valid, its nodes of the kinds in `kinds` (the core's and the plugins').
    pub fn validate_with(&self, kinds: &[crate::flow::KindInfo]) -> Result<(), WorkflowError> {
        let err = |m: String| Err(WorkflowError(m));
        if self.name.trim().is_empty() {
            return err("name is empty".into());
        }
        if self.states.is_empty() {
            return err("needs at least one state".into());
        }
        crate::flow::check_kinds(&self.nodes, crate::flow::FlowContext::Task, kinds).map_err(WorkflowError)?;
        let by_kind = crate::flow::kinds_by_id(kinds);
        let is_gate = |step: &Step| {
            step.is_gate()
                || matches!(step, Step::Plugin(p) if by_kind.get(p.kind.as_str()).is_some_and(|k| k.group == crate::flow::KindGroup::Gate))
        };
        let mut ids = HashSet::new();
        for state in &self.states {
            if !valid_id(&state.id) {
                return err(format!(
                    "state id {:?} must be 1–40 chars of a-z, 0-9, _ or -",
                    state.id
                ));
            }
            if !ids.insert(state.id.as_str()) {
                return err(format!("duplicate state {:?}", state.id));
            }
            let mut stages = HashSet::new();
            for stage in &state.stages {
                if !valid_id(&stage.id) {
                    return err(format!(
                        "stage id {:?} of {:?} must be 1–40 chars of a-z, 0-9, _ or -",
                        stage.id, state.id
                    ));
                }
                if stage.name.trim().is_empty() {
                    return err(format!("stage {:?} of {:?} needs a name", stage.id, state.id));
                }
                if !stages.insert(stage.id.as_str()) {
                    return err(format!("duplicate stage {:?} in {:?}", stage.id, state.id));
                }
            }
        }
        let has_stage = |state: &str, stage: &str| {
            self.state(state)
                .is_some_and(|s| s.stages.iter().any(|x| x.id == stage))
        };
        if !ids.contains(self.initial.as_str()) {
            return err(format!("initial state {:?} does not exist", self.initial));
        }
        let mut node_ids = HashSet::new();
        for n in &self.nodes {
            if !valid_id(&n.id) {
                return err(format!("node id {:?} must be 1–40 chars of a-z, 0-9, _ or -", n.id));
            }
            if !node_ids.insert(n.id.as_str()) {
                return err(format!("duplicate node {:?}", n.id));
            }
            if n.state != ANY_STATE && !ids.contains(n.state.as_str()) {
                return err(format!("node {:?} is in unknown state {:?}", n.id, n.state));
            }
            if is_gate(&n.step) && n.state == ANY_STATE {
                return err(format!(
                    "gate {:?} guards no state: put it in the state it guards",
                    n.id
                ));
            }
            if !n.stages.is_empty() {
                if n.step.trigger().is_none() {
                    return err(format!("node {:?}: only triggers are limited to stages", n.id));
                }
                if let Some(stage) = n.stages.iter().find(|s| !has_stage(&n.state, s)) {
                    return err(format!("node {:?} waits for unknown stage {stage:?}", n.id));
                }
            }
            match &n.step {
                Step::Button { .. } if n.label.as_deref().is_none_or(|l| l.trim().is_empty()) => {
                    return err(format!("button {:?} needs a label", n.id));
                }
                Step::Entered { from }
                    if from.iter().any(|f| match f.split_once(':') {
                        Some((state, stage)) => !has_stage(state, stage),
                        None => !ids.contains(f.as_str()),
                    }) =>
                {
                    return err(format!("node {:?} waits for tasks from an unknown state", n.id));
                }
                Step::MoveTo { to, .. } if !ids.contains(to.as_str()) => {
                    return err(format!("node {:?} moves to unknown state {to:?}", n.id));
                }
                Step::MoveTo { to, stage: Some(stage) } if !has_stage(to, stage) => {
                    return err(format!("node {:?} moves to unknown stage {stage:?}", n.id));
                }
                Step::SetMode { mode, .. } if !SWITCHABLE_MODES.contains(&mode.as_str()) => {
                    return err(format!(
                        "node {:?} switches to {mode:?}; a running agent can switch to {}",
                        n.id,
                        SWITCHABLE_MODES.join(", ")
                    ));
                }
                Step::PullRequest { on } if on.is_empty() => {
                    return err(format!("node {:?} listens to no pull request activity", n.id));
                }
                Step::Branch { on } if on.is_empty() => {
                    return err(format!("node {:?} listens to no branch activity", n.id));
                }
                Step::Waited { minutes } if *minutes == 0 || *minutes > MAX_WAIT_MINUTES => {
                    return err(format!(
                        "node {:?}: waiting is 1 minute to {} days",
                        n.id,
                        MAX_WAIT_MINUTES / (24 * 60)
                    ));
                }
                Step::OpenPullRequest { command: Some(c), .. } if c.trim().is_empty() => {
                    return err(format!(
                        "node {:?}: the command to open the pull request is empty",
                        n.id
                    ));
                }
                Step::SetTicketStatus { status } if status.trim().is_empty() => {
                    return err(format!("node {:?}: name the status to set", n.id));
                }
                Step::RunCommand { command, .. } if command.trim().is_empty() => {
                    return err(format!("node {:?}: the command is empty", n.id));
                }
                Step::DecideByScript { command, .. } if command.trim().is_empty() => {
                    return err(format!("node {:?}: the command is empty", n.id));
                }
                Step::Decide { prompt, .. } if prompt.trim().is_empty() => {
                    return err(format!("node {:?}: say what the agent decides", n.id));
                }
                Step::RunCommand {
                    timeout_minutes: Some(m),
                    ..
                }
                | Step::DecideByScript {
                    timeout_minutes: Some(m),
                    ..
                } if *m == 0 || *m > MAX_COMMAND_MINUTES => {
                    return err(format!(
                        "node {:?}: a command may run 1 to {MAX_COMMAND_MINUTES} minutes",
                        n.id
                    ));
                }
                Step::RecordRound { then: Some(then), .. } if !ids.contains(then.as_str()) => {
                    return err(format!("node {:?} hands over to unknown state {then:?}", n.id));
                }
                Step::RecordRound {
                    then: Some(then),
                    then_stage: Some(stage),
                    ..
                } if !has_stage(then, stage) => {
                    return err(format!("node {:?} hands over to unknown stage {stage:?}", n.id));
                }
                Step::SetStage { stage } if !has_stage(&n.state, stage) => {
                    return err(format!("node {:?} sets unknown stage {stage:?}", n.id));
                }
                Step::If { test, pattern, .. } | Step::Require { test, pattern, .. } => {
                    if let Err(why) = check_test(*test, pattern) {
                        return err(format!("node {:?}: {why}", n.id));
                    }
                }
                Step::RecordRound { loop_name, limit, .. } => {
                    if !valid_id(loop_name) {
                        return err(format!(
                            "node {:?}: the round's name {loop_name:?} must be 1–40 chars of a-z, 0-9, _ or -",
                            n.id
                        ));
                    }
                    if *limit == Some(0) {
                        return err(format!("node {:?}: a round limit is at least 1", n.id));
                    }
                }
                _ => {}
            }
            if let Err(why) = check_choices_of(&n.step) {
                return err(format!("node {:?}: {why}", n.id));
            }
            if let Some(role) = n.step.role()
                && !valid_id(role)
            {
                return err(format!(
                    "node {:?}: the role {role:?} must be 1–40 chars of a-z, 0-9, _ or -",
                    n.id
                ));
            }
        }
        let mut seen = HashSet::new();
        for e in &self.edges {
            let (Some(from), Some(to)) = (self.node(&e.from), self.node(&e.to)) else {
                return err(format!("edge {} → {} connects unknown nodes", e.from, e.to));
            };
            if to.step.trigger().is_some() {
                return err(format!("edge {} → {} leads into a trigger", e.from, e.to));
            }
            if matches!(from.step, Step::MoveTo { .. }) && e.on != Outcome::Failed {
                return err(format!(
                    "edge {} → {}: only “If it fails” can follow a move (its gates refused)",
                    e.from, e.to
                ));
            }
            if is_gate(&from.step) || is_gate(&to.step) {
                return err(format!(
                    "edge {} → {}: a gate isn't wired, it guards its state",
                    e.from, e.to
                ));
            }
            let plugin_cant_fail =
                matches!(&from.step, Step::Plugin(p) if by_kind.get(p.kind.as_str()).is_some_and(|k| !k.can_fail));
            if !from.step.outcomes().contains(&e.on) || (plugin_cant_fail && e.on == Outcome::Failed) {
                return err(format!(
                    "edge {} → {}: {} doesn't go on by “{}”",
                    e.from,
                    e.to,
                    from.step.describe(),
                    e.on.words()
                ));
            }
            if from.state != to.state {
                return err(format!("edge {} → {} connects nodes of different states", e.from, e.to));
            }
            if from.id == to.id || !seen.insert((&e.from, &e.to)) {
                return err(format!("edge {} → {} is a duplicate or a loop", e.from, e.to));
            }
        }
        if self.topo_order().len() != self.nodes.len() {
            return err("the nodes form a cycle".into());
        }
        Ok(())
    }

    pub fn state(&self, id: &str) -> Option<&WorkflowState> {
        self.states.iter().find(|s| s.id == id)
    }

    /// The stage a task starts in when it enters `state`.
    pub fn first_stage(&self, state: &str) -> Option<&str> {
        self.state(state)?.stages.first().map(|s| s.id.as_str())
    }

    /// "Pull request", or "Pull request · Check commits" inside a stage.
    pub fn place_name(&self, state: &str, stage: Option<&str>) -> String {
        let Some(s) = self.state(state) else {
            // A state the workflow no longer has: its id, readable.
            let name = state.replace('_', " ");
            let mut chars = name.chars();
            return chars
                .next()
                .map_or(name.clone(), |c| c.to_uppercase().chain(chars).collect());
        };
        match stage.and_then(|id| s.stages.iter().find(|x| x.id == id)) {
            Some(stage) => format!("{} · {}", s.name, stage.name),
            None => s.name.clone(),
        }
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Trigger nodes that fire on `trigger` for a task in `state`, in run
    /// order. For agent events, `role` is the agent's: nodes for another role
    /// don't fire.
    /// The `trigger` nodes for a task in `state` without a stage.
    pub fn triggers(&self, state: &str, trigger: Trigger, role: Option<&str>) -> Vec<&Node> {
        self.triggers_at(state, None, trigger, role)
    }

    /// The `trigger` nodes for a task in `state` and `stage`: of the state
    /// (or every state), and, if limited to stages, to this one.
    pub fn triggers_at(&self, state: &str, stage: Option<&str>, trigger: Trigger, role: Option<&str>) -> Vec<&Node> {
        let mut nodes: Vec<_> = self
            .nodes
            .iter()
            .filter(|n| (n.state == state || n.state == ANY_STATE) && n.step.trigger() == Some(trigger))
            .filter(|n| n.stages.is_empty() || stage.is_some_and(|s| n.stages.iter().any(|x| x == s)))
            .filter(|n| n.step.role().is_none_or(|r| Some(r) == role))
            .collect();
        nodes.sort_by_key(|n| self.order_key(n));
        nodes
    }

    /// The "task entered" triggers that fire when a task moves from `from`
    /// (and `from_stage`) to `state` (and `stage`), in run order. Within a
    /// state only those limited to the stage it arrived in fire.
    pub fn entered(&self, state: &str, stage: Option<&str>, from: &str, from_stage: Option<&str>) -> Vec<&Node> {
        let new_state = state != from;
        let from_place = from_stage.map(|s| format!("{from}:{s}"));
        self.triggers_at(state, stage, Trigger::Entered, None)
            .into_iter()
            .filter(|n| new_state || !n.stages.is_empty())
            .filter(|n| match &n.step {
                Step::Entered { from: only } => {
                    only.is_empty() || only.iter().any(|f| f == from || Some(f) == from_place.as_ref())
                }
                _ => false,
            })
            .collect()
    }

    /// The nodes a trigger runs, in order: everything reachable from it,
    /// sorted topologically (ties broken by position, top to bottom).
    pub fn chain(&self, trigger: &str) -> Vec<&Node> {
        let mut reachable = HashSet::new();
        let mut stack = vec![trigger];
        while let Some(id) = stack.pop() {
            for e in self.edges.iter().filter(|e| e.from == id) {
                if reachable.insert(e.to.as_str()) {
                    stack.push(&e.to);
                }
            }
        }
        self.topo_order()
            .into_iter()
            .filter(|n| reachable.contains(n.id.as_str()))
            .collect()
    }

    /// What a trigger runs when nothing fails: [`Self::chain`] along every
    /// edge but "if it fails". What a button says it does, and where it moves.
    pub fn planned(&self, trigger: &str) -> Vec<&Node> {
        let mut reachable = HashSet::new();
        let mut stack = vec![trigger];
        while let Some(id) = stack.pop() {
            for e in self.edges.iter().filter(|e| e.from == id && e.on != Outcome::Failed) {
                if reachable.insert(e.to.as_str()) {
                    stack.push(&e.to);
                }
            }
        }
        self.topo_order()
            .into_iter()
            .filter(|n| reachable.contains(n.id.as_str()))
            .collect()
    }

    /// Whether a node, when nothing fails, always ends in a move: an If's Yes
    /// and No both lead to one, and every other step goes on to one by Then
    /// (lines from the same outcome run side by side, so one of them is enough).
    fn always_moves<'a>(&'a self, id: &'a str, seen: &mut HashSet<&'a str>) -> bool {
        let Some(n) = self.node(id) else {
            return false;
        };
        if matches!(n.step, Step::MoveTo { .. }) {
            return true;
        }
        // A loop back doesn't move by itself.
        if !seen.insert(id) {
            return false;
        }
        let moves = n.step.ways().iter().all(|on| {
            self.edges
                .iter()
                .filter(|e| e.from == id && e.on == *on)
                .any(|e| self.always_moves(&e.to, seen))
        });
        seen.remove(id);
        moves
    }

    /// All nodes in dependency order; shorter than `nodes` if there is a cycle.
    fn topo_order(&self) -> Vec<&Node> {
        let mut incoming: HashMap<&str, usize> = self.nodes.iter().map(|n| (n.id.as_str(), 0)).collect();
        for e in &self.edges {
            if let Some(c) = incoming.get_mut(e.to.as_str()) {
                *c += 1;
            }
        }
        // Ready nodes, ordered by position.
        let mut ready: BTreeMap<OrderKey, &Node> = self
            .nodes
            .iter()
            .filter(|n| incoming[n.id.as_str()] == 0)
            .map(|n| (self.order_key(n), n))
            .collect();
        let mut out = Vec::with_capacity(self.nodes.len());
        while let Some((_, node)) = ready.pop_first() {
            out.push(node);
            for e in self.edges.iter().filter(|e| e.from == node.id) {
                let Some(c) = incoming.get_mut(e.to.as_str()) else {
                    continue;
                };
                *c -= 1;
                if *c == 0
                    && let Some(next) = self.node(&e.to)
                {
                    ready.insert(self.order_key(next), next);
                }
            }
        }
        out
    }

    fn order_key(&self, n: &Node) -> OrderKey {
        let group = self
            .states
            .iter()
            .position(|s| s.id == n.state)
            .unwrap_or(self.states.len());
        OrderKey(group, sortable(n.y), sortable(n.x), n.id.clone())
    }

    /// The states a chain moves the task to, in order.
    pub fn moves_of(&self, trigger: &str) -> Vec<&str> {
        self.chain(trigger)
            .into_iter()
            .filter_map(|n| match &n.step {
                Step::MoveTo { to, .. } => Some(to.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The buttons a task in `state` shows, in order.
    pub fn buttons(&self, state: &str, stage: Option<&str>) -> Vec<TaskButton> {
        self.triggers_at(state, stage, Trigger::Button, None)
            .into_iter()
            .filter_map(|n| {
                let Step::Button { input, by } = &n.step else {
                    return None;
                };
                let chain = self.planned(&n.id);
                // Where it leads: only when every way that doesn't fail ends there (an If's
                // Yes and No may move to different columns, then no single one is named).
                let to = only_one(chain.iter().filter_map(|n| match &n.step {
                    Step::MoveTo { to, .. } => Some(to.as_str()),
                    _ => None,
                }))
                .filter(|_| self.always_moves(&n.id, &mut HashSet::new()))
                .map(str::to_owned);
                let to_stage = only_one(chain.iter().filter_map(|n| match &n.step {
                    Step::SetStage { stage } => Some(stage.as_str()),
                    _ => None,
                }));
                // The stage it moves into there, when its move names one.
                let into = only_one(chain.iter().filter_map(|n| match &n.step {
                    Step::MoveTo { stage, .. } => Some(stage.as_deref().unwrap_or("")),
                    _ => None,
                }))
                .filter(|s| !s.is_empty());
                // What the state or stage it leads to starts on arrival belongs to it too.
                let arrival: Vec<&Node> = match (&to, to_stage) {
                    (Some(to), _) if to != state => {
                        self.entered(to, into.or_else(|| self.first_stage(to)), state, stage)
                    }
                    (None, Some(next)) if Some(next) != stage => self.entered(state, Some(next), state, stage),
                    _ => Vec::new(),
                };
                let arrival = arrival.into_iter().flat_map(|t| self.planned(&t.id));
                Some(TaskButton {
                    id: n.id.clone(),
                    label: n.label.clone().unwrap_or_default(),
                    input: input.clone(),
                    by: *by,
                    steps: chain
                        .into_iter()
                        .chain(arrival)
                        .filter(|n| !matches!(n.step, Step::MoveTo { .. } | Step::SetStage { .. } | Step::If { .. }))
                        .cloned()
                        .collect(),
                    to,
                })
            })
            .collect()
    }

    /// Simple kanban: four columns, nothing automated.
    pub fn simple() -> Self {
        Self {
            name: "Simple kanban".into(),
            states: states(&[
                ("backlog", "Backlog"),
                ("in_progress", "In progress"),
                ("review", "Review"),
                ("done", "Done"),
            ]),
            initial: "backlog".into(),
            nodes: Vec::new(),
            edges: Vec::new(),
            free_moves: true,
            origins: Vec::new(),
        }
    }

    /// The agent investigates and plans, the user reviews the plan, the agent
    /// builds it, the user reviews the result.
    ///
    /// Each state holds its own work: buttons decide
    /// and move the task; what a state does starts there when the task enters.
    pub fn plan_build_review() -> Self {
        Self::compose(&Composition {
            plan: PlanChoice::Plan,
            ..Composition::default()
        })
    }

    /// A builder agent works; a read-only reviewer (the library's
    /// `code-reviewer`) hands its review back until it approves or the round
    /// limit is reached; then a person reviews. Review is one column in two
    /// stages: the AI's rounds, then yours.
    pub fn build_review() -> Self {
        Self::compose(&Composition {
            review: ReviewChoice::Ai,
            ..Composition::default()
        })
    }

    /// Build ⇄ Review, then a pull request, one column in stages: accepting
    /// has an agent commit the work, you check the commits, pushing opens the
    /// pull request. Reviewers' comments on it are assessed by an agent; you
    /// pick what to change and what to answer; the builder changes it and the
    /// work goes through both reviews and the commits again. The replies are
    /// posted with the next push; a merge finishes the task.
    pub fn pull_request_flow() -> Self {
        Self::compose(&Composition {
            review: ReviewChoice::Ai,
            finish: FinishChoice::PullRequest,
            ..Composition::default()
        })
    }

    /// An empty workflow with these states, the first one initial.
    fn preset(name: &str, list: &[(&str, &str)]) -> Self {
        Self {
            name: name.into(),
            states: states(list),
            initial: list[0].0.into(),
            nodes: Vec::new(),
            edges: Vec::new(),
            free_moves: true,
            origins: Vec::new(),
        }
    }

    /// Gives `state` these stages.
    fn stages(&mut self, state: &str, list: &[(&str, &str)]) {
        if let Some(s) = self.states.iter_mut().find(|s| s.id == state) {
            s.stages = list
                .iter()
                .map(|(id, name)| Stage {
                    id: (*id).into(),
                    name: (*name).into(),
                })
                .collect();
        }
    }

    /// A button that only moves the task on.
    fn button(
        &mut self,
        state: &str,
        id: &str,
        label: &str,
        input: Option<InputSpec>,
        by: PressedBy,
        to: &str,
    ) -> String {
        self.row(state, id, Some(label), Step::Button { input, by }, vec![move_to(to)])
    }

    /// Like [`Self::row`], with the trigger limited to `stages` of the state.
    fn row_in(
        &mut self,
        state: &str,
        stages: &[&str],
        id: &str,
        label: Option<&str>,
        trigger: Step,
        steps: Vec<Step>,
    ) -> String {
        let first = self.nodes.len();
        let id = self.row(state, id, label, trigger, steps);
        self.nodes[first].stages = stages.iter().map(|s| (*s).to_owned()).collect();
        id
    }

    /// What `state` runs when a task arrives from one of `from` (any state if empty).
    fn on_entry(&mut self, state: &str, id: &str, from: &[&str], steps: Vec<Step>) -> String {
        let from = from.iter().map(|s| (*s).to_owned()).collect();
        self.row(state, id, None, Step::Entered { from }, steps)
    }

    /// Adds a chain as the next row of `state`: the trigger (named `id`, so
    /// buttons keep their ids), then the steps in order.
    fn row(&mut self, state: &str, id: &str, label: Option<&str>, trigger: Step, steps: Vec<Step>) -> String {
        let y = self
            .nodes
            .iter()
            .filter(|n| n.state == state)
            .map(|n| n.y + ROW)
            .fold(0.0, f64::max);
        let trigger_id = self.unique_id(id);
        self.nodes.push(Node {
            id: trigger_id.clone(),
            state: state.to_owned(),
            label: label.map(str::to_owned),
            x: 0.0,
            y,
            stages: Vec::new(),
            step: trigger,
        });
        let mut prev = trigger_id.clone();
        for (k, step) in steps.into_iter().enumerate() {
            let id = self.unique_id(&format!("{trigger_id}_{}", k + 1));
            self.nodes.push(Node {
                id: id.clone(),
                state: state.to_owned(),
                label: None,
                x: (k + 1) as f64 * COLUMN,
                y,
                stages: Vec::new(),
                step,
            });
            self.edges.push(Edge::then(prev, id.clone()));
            prev = id;
        }
        trigger_id
    }

    /// The same workflow with every agent it starts run by `harness`; see
    /// [`Self::fit_harnesses`] for their modes.
    pub fn with_harness(mut self, harness: HarnessId) -> Self {
        for node in &mut self.nodes {
            set_harness(&mut node.step, &harness);
        }
        self
    }

    /// Fits a workflow made from templates and blocks to the harnesses
    /// here: an agent of a harness that doesn't run (`default`) runs in the
    /// preferred one, and starts in its harness's closest mode (pi has no
    /// `auto`, it works in `default`). A planner (the Plan block's) without
    /// a mode plans in its harness's own plan mode if it has one (omp's,
    /// whose review Stithy's Plan review answers).
    pub fn fit_harnesses(&mut self, harnesses: &crate::HarnessCatalog) {
        for node in &mut self.nodes {
            if let Step::StartSession { harness, .. } | Step::Decide { harness, .. } = &mut node.step
                && let Some(runs) = harnesses.resolve(harness)
            {
                *harness = runs;
            }
            if let Step::StartSession {
                harness, mode, prompt, ..
            } = &mut node.step
                && let Some(harness) = harnesses.get(harness)
            {
                *mode = mode.as_deref().and_then(|m| harness.mode_for(m)).map(str::to_owned);
                if mode.is_none() && prompt == PLAN_PROMPT {
                    mode.clone_from(&harness.plan_mode);
                }
            }
        }
    }

    fn unique_id(&self, base: &str) -> String {
        let base: String = base.chars().take(36).collect();
        let mut id = base.clone();
        let mut n = 2;
        while self.nodes.iter().any(|x| x.id == id) {
            id = format!("{base}_{n}");
            n += 1;
        }
        id
    }
}

/// A button as the task page shows it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct TaskButton {
    pub id: String,
    pub label: String,
    pub input: Option<InputSpec>,
    pub by: PressedBy,
    /// The actions it runs, in order, including those the state it moves the
    /// task to runs when the task arrives from here (with their names).
    pub steps: Vec<Node>,
    /// Where it moves the task in the end, if anywhere.
    pub to: Option<String>,
}

/// Layout of added chains: one row per chain.
const ROW: f64 = 110.0;
const COLUMN: f64 = 300.0;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct OrderKey(usize, i64, i64, String);

/// The one value all of `items` are, if they are one (and there is any).
fn only_one<'a>(mut items: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let first = items.next()?;
    items.all(|i| i == first).then_some(first)
}

/// Positions as sortable integers (tenths of a pixel are plenty).
fn sortable(v: f64) -> i64 {
    (v * 10.0).round() as i64
}

fn states(list: &[(&str, &str)]) -> Vec<WorkflowState> {
    list.iter()
        .map(|(id, name)| WorkflowState {
            id: (*id).into(),
            name: (*name).into(),
            stages: Vec::new(),
        })
        .collect()
}

/// A decision's ways: two to [`MAX_CHOICES`], each named once, none named
/// as another outcome.
fn check_choices_of(step: &Step) -> Result<(), String> {
    match step {
        Step::Decide { .. } | Step::DecideByScript { .. } => check_choices(step.choices()),
        _ => Ok(()),
    }
}

fn check_choices(choices: &[Choice]) -> Result<(), String> {
    if choices.len() < 2 {
        return Err("a decision needs at least two ways".into());
    }
    if choices.len() > MAX_CHOICES {
        return Err(format!("a decision has at most {MAX_CHOICES} ways"));
    }
    let mut seen = HashSet::new();
    for c in choices {
        if !valid_id(&c.name) {
            return Err(format!("the way {:?} must be 1–40 chars of a-z, 0-9, _ or -", c.name));
        }
        if crate::condition::RESERVED_OUTCOMES.contains(&c.name.as_str()) {
            return Err(format!("a way can't be called {:?}", c.name));
        }
        if !seen.insert(c.name.as_str()) {
            return Err(format!("two ways are called {:?}", c.name));
        }
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn start(role: Option<&str>, agent: Option<&str>, mode: Option<&str>, prompt: &str) -> Step {
    Step::StartSession {
        harness: HarnessId::DEFAULT,
        prompt: prompt.into(),
        model: None,
        profile: None,
        mode: mode.map(str::to_owned),
        agent: agent.map(str::to_owned),
        role: role.map(str::to_owned),
        follow_up: None,
        wait: None,
        leave_out: Vec::new(),
    }
}

/// Runs an agent step in `harness`. Its mode stays as it is until
/// [`Workflow::fit_harnesses`] fits it to the harness.
pub(crate) fn set_harness(step: &mut Step, harness: &HarnessId) {
    if let Step::StartSession { harness: h, .. } = step {
        h.clone_from(harness);
    }
}

/// A start step that sends `prompt` to a running session with its role instead.
fn with_follow_up(mut step: Step, prompt: &str) -> Step {
    if let Step::StartSession { follow_up, .. } = &mut step {
        *follow_up = Some(prompt.into());
    }
    step
}

fn send(role: Option<&str>, prompt: &str, at_most: Option<u32>) -> Step {
    Step::SendPrompt {
        prompt: prompt.into(),
        role: role.map(str::to_owned),
        at_most,
    }
}

fn capture(name: &str, role: Option<&str>) -> Step {
    Step::CaptureDocument {
        name: name.into(),
        role: role.map(str::to_owned),
    }
}

fn set_stage(stage: &str) -> Step {
    Step::SetStage { stage: stage.into() }
}

fn move_to(to: &str) -> Step {
    Step::MoveTo {
        to: to.into(),
        stage: None,
    }
}

fn feedback() -> Option<InputSpec> {
    Some(InputSpec {
        label: "Feedback for the agent".into(),
        required: true,
        placeholder: None,
    })
}

fn extra_instructions(hint: bool) -> Option<InputSpec> {
    Some(InputSpec {
        label: "Extra instructions (optional)".into(),
        required: false,
        placeholder: hint.then(|| "Constraints, hints, where to look…".into()),
    })
}

const PLAN_PROMPT: &str = "You are working on task #{{task.number}}: {{task.title}}

{{task.description}}

{{task.attachments}}

{{input}}

Investigate the codebase and write an implementation plan. Do not change any files yet.
Save the finished plan with the Stithy `set_task_document` tool (name \"plan\", Markdown),
then end your turn with a short summary.";

const REVISE_PLAN_PROMPT: &str = "Please revise the plan based on this feedback:

{{input}}

Save the updated plan with `set_task_document` (name \"plan\") and end your turn.";

pub(crate) const BUILD_PROMPT: &str = "The plan is approved. Implement it now:

{{doc.plan}}

When you are done, end your turn with a summary of what you changed and how you verified it.";

const BUILDER_PROMPT: &str = "You are working on task #{{task.number}}: {{task.title}}

{{task.description}}

{{task.attachments}}

{{input}}

Implement it. A separate reviewer will look at your changes. When you are done, end your turn with a short summary of what you changed and how you verified it.";

const REVIEWER_PROMPT: &str = "Review the changes for task #{{task.number}}: {{task.title}}

{{task.description}}

{{task.feedback}}

The builder's summary:
{{doc.summary}}

{{round.previous}}

Look at the changes on the task's branch (git diff against its base). Comment on specific lines with the add_review_comment tool. Then finish with press_task_button: \"approve\" when the work is ready and you left no line comments, or \"request_changes\" with your written review as input. Line comments go to the builder with \"request_changes\", and you can approve only once they are resolved: with any, request changes and say which are only suggestions.";

const REVIEWER_FOLLOW_UP_PROMPT: &str = "The builder worked on your review. Their summary:
{{doc.summary}}

{{task.feedback}}

{{round.previous}}

Look at what changed since your last review: check whether your comments were addressed and resolve each one that was (resolve_review_comment), and comment on new problems with the add_review_comment tool. Then finish with press_task_button: \"approve\" when the work is ready and your threads are resolved, or \"request_changes\" with your written review as input.";

const COMMIT_PROMPT: &str = "Commit the work on task #{{task.number}}: {{task.title}}

The changes in this worktree are reviewed and accepted. Commit them the way this project does: follow the message style of `git log` and any contributing guidelines, and use a commit skill if you have one. Split the work into separate commits where it holds separate changes; one change is one commit. The builder may have committed some of it already: you may reword, split or squash those commits too, as long as they aren't pushed (`git log --branches --not --remotes` lists the ones that aren't). Never change pushed commits; add new ones on top. Don't push: the user checks the commits first. Leave nothing uncommitted, unless it doesn't belong in the repository (build output, secrets); then say so. Then save the pull request's description with `set_task_document` (name \"pull_request\"): what changes and why, for reviewers who know nothing of how it was built (no review rounds, comment ids or talk with the reviewer), in the project's style for pull requests if it has one. End your turn with the list of commits.";

const COMMIT_FEEDBACK_PROMPT: &str = "The user checked the commits and asks for changes:

{{input}}

Change the commits that aren't pushed yet as asked (reword, split, squash, reorder); never change pushed ones. End your turn with the list of commits.";

const REVIEW_FEEDBACK_PROMPT: &str =
    "The reviewer asked for changes (review round {{round.number}} of {{round.limit}}):

{{round.review}}

{{round.comments}}

Address them, then end your turn with a short summary of what you changed.";

const REMIND_REVIEWER_PROMPT: &str =
    "Finish the review: press_task_button \"approve\", or \"request_changes\" with your review as input.";

const REWORK_START_PROMPT: &str = "Review feedback on task #{{task.number}}: {{task.title}}

{{input}}

The work so far is in this worktree. Address the feedback, commit, then end your turn with a summary of what you changed.";

const TRIAGE_PROMPT: &str = "Reviewers commented on the pull request of task #{{task.number}}: {{task.title}} ({{pr.url}}).

{{task.description}}

What was built:
{{doc.summary}}

The new comments:

{{pr.new_comments}}

Read each comment together with the code it is about (the task's branch is checked out here; don't change anything). Then call assess_pr_comments once with every comment: what it asks and whether the reviewer is right, your recommendation (\"change\" the code, only \"reply\", or \"skip\"), and a short reply to post in the user's voice (for a change, what will be done; it is posted after the fix is pushed). One reply per thread: a comment that only continues a thread you already answer gets \"skip\", unless it asks for something new. Name comments by what they say, never by their ids: the user reads your assessments. The user decides on the task. End your turn with one line saying how many comments need code changes.";

const PR_CHANGES_PROMPT: &str = "Reviewers commented on the pull request of task #{{task.number}}: {{task.title}} ({{pr.url}}).

{{task.description}}

The user chose these comments to address in the code:

{{pr.comments}}

{{input}}

Make the changes. A reviewer and then the user look at them before they are pushed. End your turn with a short summary of what you changed and how you verified it.";

const PR_CHANGES_FOLLOW_UP_PROMPT: &str = "Reviewers commented on the pull request ({{pr.url}}). The user chose these comments to address in the code:

{{pr.comments}}

{{input}}

Make the changes. A reviewer and then the user look at them before they are pushed. End your turn with a short summary of what you changed and how you verified it.";

const REWORK_PROMPT: &str = "Review feedback on your changes:

{{input}}

Address it, then end your turn with a summary of what you changed.";

/// Replaces `{{ key }}` placeholders using `lookup`; unknown keys become empty.
/// Runs of more than one blank line left by empty values are collapsed.
pub fn render_template(template: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                out.push_str(&lookup(after[..end].trim()).unwrap_or_default());
                rest = &after[end + 2..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let mut collapsed = String::with_capacity(out.len());
    let mut blank_run = 0;
    for line in out.trim().lines() {
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        collapsed.push_str(line.trim_end());
        collapsed.push('\n');
    }
    collapsed.trim_end().to_owned()
}

/// How the workflow JSON works, for an agent writing a proposal (the board
/// assistant's `get_workflow`, Workflow health's reviewer).
pub const WORKFLOW_GUIDE: &str = "\
A workflow has `name`, `states` (board columns, left to right: `{id, name}`), `initial` (the state id new tasks \
start in), `free_moves` (a person may move tasks to any state by hand, without a button), `nodes` and `edges` (`{from, to, on}`: \
node ids, and how `from` has to end for the edge to go on). Each node has `id`, `state` (a state id, or \"*\" for every state), an optional `label`, `x`/`y` \
(editor position; any numbers) and a `type`. A chain starts at a trigger node and runs the nodes its edges lead \
to, in order, for a task in the node's state. An edge's `on` is `done` (the default: the step did its part), \
`failed` (the step failed; without such an edge a failure stops the chain; only steps that can fail have it: \
`start_session`, `decide`, `decide_by_script`, `run_command`, `commit`, `push`, `open_pull_request`, `post_replies`, \
`set_ticket_status`, a plugin's step that says so, and `move_to`, whose gates may refuse), `yes` / `no` from an `if` node, or \
the name of one of a decision's ways. \
Triggers go on by `done` only; nothing follows `move_to`. No loops: repeat work by moving the task.

Triggers: `button` (a button on the task with the node's label; `input: {label, required}` asks for text, \
`{{input}}` in templates; `agent: true` lets agents press it), `entered` (the task entered the state; \
optional `from`: only from these state ids), `agent_finished` / `agent_waiting` / `session_exited` (optional \
`role`), `spawned_done`, `waited` (`minutes`: fires once when \
the task has been in the state, or in the node's `stages`, that long), `pull_request` (`on`: comments, \
approved, merged, closed, commits, checks_failed, checks_passed; the task's pull request), `branch` (`on`: \
behind, checks_failed, checks_passed; the default branch got commits the task's branch lacks, or CI on its \
pushed branch without a pull request; the commits or the failed checks are {{input}}).

Keep each state's work in that state: a button decides and moves the task on (`record_round` may come first); \
what the next state does (start or prompt an agent, stop agents) goes in an `entered` chain there, with \
`from` when it depends on where the task came from. That chain gets the button's {{input}} and round.

Actions: `ensure_worktree` (optional `name`, `base`), `start_session` (`harness` claude|pi, `prompt` template, \
optional `model`, `profile`, `mode`, library `agent` (one list_agents has; create_agent adds one it lacks, \
the AI review's `code-reviewer` comes along when the workflow is applied), `role` e.g. builder/reviewer), `send_prompt` (`prompt`, \
optional `role`, `at_most`), `set_mode` (`mode`, optional `role`), `capture_document` (`name`, optional `role`), \
`stop_sessions` (optional `role`), `record_round` \
(`verdict` changes|approved, optional `limit`, `then` state, `loop`), `run_command` (`command` run with sh -c in \
the task's worktree, optional `timeout_minutes`, named by the node's `label`; never put templates in the command: it \
gets $STITHY_INPUT (also on stdin), $STITHY_TASK_TITLE, $STITHY_TASK_NUMBER, $STITHY_BRANCH, $STITHY_DOC_<NAME>, \
and passes on what it writes to $STITHY_OUTPUT, else its stdout (failed: its log's end) as {{output}}; its `done` \
and `failed` edges go on once it has ended, exit 0 or not), `if` (`value` template, default {{output}}; `test` \
contains|matches|empty; `pattern`, a regular expression for matches; goes on by `yes` or `no`), `decide` (an \
agent picks a way: `prompt` template of what to judge, `choices` [{`name` a-z0-9_-, `when` in words, optional \
`label`}], 2 to 8, optional `harness`, `model`, `profile`, `agent`; a short read-only session that looks at the \
task's changes and documents; goes on by the chosen way's name with its reason as {{output}}, or `failed`), \
`decide_by_script` (`command` run like run_command, `choices` as for decide; the first line it writes to \
$STITHY_OUTPUT, else its stdout, names the way; a failing exit or another name goes on by `failed`): put one \
where the task would go somewhere on its own and some tasks should skip a step, e.g. before a review, \
`set_ticket_status` (`status`: moves the issue the task was imported from on its \
tracker, e.g. Jira's Open, or open/closed on GitHub and GitLab), `move_to` (`to`: a state id, optional `stage`: \
one of its stages, default its first; usually last).

A block in `origins` can have a skip button: a second button where people move tasks into it, that goes around \
it (`skip_workflow_block`).

Templates: {{task.number}}, {{task.title}}, {{task.description}}, {{task.slug}}, {{task.state}}, \
{{project.name}}, {{input}}, {{output}} (what the step before passed on: a command's result, a failed step's \
error; the input to begin with), {{doc.<name>}}, {{session.last_message}}, {{task.attachments}}; after a round \
{{round.number}}, {{round.limit}}, {{round.review}}, {{round.comments}}, {{round.previous}}.

Keep the ids of nodes and states you don't change. Tasks in a state that no longer exists move to `initial`.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_guard_a_state_and_are_never_wired() {
        let gate = |state: &str| Node {
            id: "gate".into(),
            state: state.into(),
            label: None,
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step: Step::ChecksPassed {
                message: None,
                let_through: false,
            },
        };
        let mut wf = Workflow::simple();
        wf.nodes.push(gate("review"));
        assert_eq!(wf.validate(), Ok(()));
        // As JSON: the kind, and whether it lets a task through when it can't tell.
        let json = serde_json::to_value(wf.nodes.last().unwrap()).unwrap();
        assert_eq!(json["type"], "checks_passed");
        assert_eq!(json["let_through"], false);

        let mut anywhere = Workflow::simple();
        anywhere.nodes.push(gate(ANY_STATE));
        assert!(anywhere.validate().unwrap_err().0.contains("guards no state"));

        let first = wf.nodes[0].id.clone();
        wf.edges.push(Edge::then(&first, "gate"));
        assert!(wf.validate().unwrap_err().0.contains("a gate isn't wired"));
    }

    #[test]
    fn the_usual_workflows_are_valid_and_roundtrip() {
        let demo = Workflow::plan_build_review().with_harness(HarnessId::DEMO);
        assert!(
            demo.nodes
                .iter()
                .all(|n| !matches!(&n.step, Step::StartSession { harness, .. } if *harness == HarnessId::CLAUDE))
        );
        for wf in [
            Workflow::simple(),
            Workflow::plan_build_review(),
            Workflow::build_review(),
            Workflow::pull_request_flow(),
        ] {
            wf.validate().unwrap();
            let json = serde_json::to_string(&wf).unwrap();
            let back: Workflow = serde_json::from_str(&json).unwrap();
            assert_eq!(back, wf);
        }
    }

    #[test]
    fn chain_runs_in_dependency_then_position_order() {
        let node = |id: &str, y: f64, step: Step| Node {
            id: id.into(),
            state: "a".into(),
            label: Some(id.into()),
            x: 0.0,
            y,
            stages: Vec::new(),
            step,
        };
        let edge = |from: &str, to: &str| Edge::then(from, to);
        let mut wf = Workflow::simple();
        wf.states[0].id = "a".into();
        wf.initial = "a".into();
        wf.nodes = vec![
            node("t", 0.0, Step::AgentFinished { role: None }),
            node("low", 200.0, Step::StopSessions { role: None }),
            node(
                "high",
                100.0,
                Step::CaptureDocument {
                    name: "x".into(),
                    role: None,
                },
            ),
            node(
                "join",
                0.0,
                Step::MoveTo {
                    to: "done".into(),
                    stage: None,
                },
            ),
        ];
        wf.edges = vec![
            edge("t", "low"),
            edge("t", "high"),
            edge("low", "join"),
            edge("high", "join"),
        ];
        wf.validate().unwrap();
        let ids: Vec<_> = wf.chain("t").into_iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["high", "low", "join"]);

        wf.edges.push(edge("low", "high"));
        wf.edges.push(edge("high", "low"));
        assert!(wf.validate().unwrap_err().0.contains("cycle"));
        wf.edges.truncate(wf.edges.len() - 2);
        wf.edges.push(edge("low", "t"));
        assert!(wf.validate().unwrap_err().0.contains("into a trigger"));
        wf.edges.pop();

        wf.nodes.push(node("after", 300.0, Step::StopSessions { role: None }));
        wf.edges.push(edge("join", "after"));
        assert!(wf.validate().unwrap_err().0.contains("follow a move"));
        wf.edges.pop();

        wf.nodes.last_mut().unwrap().state = "done".into();
        wf.edges.push(edge("low", "after"));
        assert!(wf.validate().unwrap_err().0.contains("different states"));
    }

    #[test]
    fn validation_catches_mistakes() {
        let mut wf = Workflow::simple();
        wf.initial = "nope".into();
        assert!(wf.validate().is_err());

        let mut wf = Workflow::plan_build_review();
        let mv = wf
            .nodes
            .iter_mut()
            .find(|n| matches!(n.step, Step::MoveTo { .. }))
            .unwrap();
        mv.step = Step::MoveTo {
            to: "missing".into(),
            stage: None,
        };
        assert!(wf.validate().unwrap_err().0.contains("unknown state"));

        let mut wf = Workflow::plan_build_review();
        wf.nodes[0].label = Some(" ".into());
        assert!(wf.validate().unwrap_err().0.contains("needs a label"));

        let mut wf = Workflow::simple();
        wf.states[1].id = "Bad Id".into();
        assert!(wf.validate().is_err());
    }

    #[test]
    fn commands_and_their_triggers() {
        let with = |step: Step| {
            let mut wf = Workflow::simple();
            wf.nodes.push(Node {
                id: "n".into(),
                state: ANY_STATE.into(),
                label: None,
                x: 0.0,
                y: 0.0,
                stages: Vec::new(),
                step,
            });
            wf
        };
        let run = |command: &str, timeout_minutes| Step::RunCommand {
            command: command.into(),
            timeout_minutes,
            author: None,
        };
        assert!(with(run("make test", Some(30))).validate().is_ok());
        assert!(
            with(run(" ", None))
                .validate()
                .unwrap_err()
                .0
                .contains("command is empty")
        );
        assert!(with(run("make", Some(0))).validate().is_err());
        assert!(with(run("make", Some(MAX_COMMAND_MINUTES + 1))).validate().is_err());

        // A command goes on by then or if it fails; an If by yes or no; a trigger only by then.
        let mut wf = with(run("make", None));
        wf.nodes[0].state = "backlog".into();
        let at = |id: &str, step: Step| Node {
            id: id.into(),
            state: "backlog".into(),
            label: None,
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        wf.nodes.push(at(
            "go",
            Step::Button {
                input: None,
                by: PressedBy::default(),
            },
        ));
        wf.nodes.push(at(
            "check",
            Step::If {
                value: output_value(),
                test: Test::Contains,
                pattern: "FAIL".into(),
            },
        ));
        wf.nodes.push(at(
            "done",
            Step::MoveTo {
                to: "done".into(),
                stage: None,
            },
        ));
        wf.nodes.push(at(
            "back",
            Step::MoveTo {
                to: "backlog".into(),
                stage: None,
            },
        ));
        if let Some(go) = wf.nodes.iter_mut().find(|n| n.id == "go") {
            go.label = Some("Go".into());
        }
        let edge = |from: &str, to: &str, on| Edge {
            from: from.into(),
            to: to.into(),
            on,
        };
        wf.edges = vec![
            edge("go", "n", Outcome::Done),
            edge("n", "check", Outcome::Done),
            edge("n", "back", Outcome::Failed),
            edge("check", "back", Outcome::Yes),
            edge("check", "done", Outcome::No),
        ];
        wf.validate().unwrap();
        // Yes and No move to different columns: the button names neither, nor its way out on failure.
        assert_eq!(wf.buttons("backlog", None)[0].to, None);
        let mut same = wf.clone();
        same.edges[4].to = "back".into();
        assert_eq!(same.buttons("backlog", None)[0].to.as_deref(), Some("backlog"));
        // No leads nowhere: then the task may stay, and the button names no column.
        let mut open = wf.clone();
        open.edges.remove(4);
        assert_eq!(open.buttons("backlog", None)[0].to, None);
        // A line from the same outcome to a step that leads nowhere runs beside the move: still named.
        let mut beside = same.clone();
        beside.nodes.push(at("note", Step::StopSessions { role: None }));
        beside.edges.push(edge("go", "note", Outcome::Done));
        assert_eq!(beside.buttons("backlog", None)[0].to.as_deref(), Some("backlog"));
        // The command's then and if it fails, the If's yes and no.
        let mut bad = wf.clone();
        bad.edges[0].on = Outcome::Failed;
        assert!(bad.validate().unwrap_err().0.contains("doesn't go on by “if it fails”"));
        let mut bad = wf.clone();
        bad.edges[3].on = Outcome::Done;
        assert!(bad.validate().unwrap_err().0.contains("If doesn't go on by “then”"));
        let mut bad = wf.clone();
        bad.edges[1].on = Outcome::Yes;
        assert!(bad.validate().is_err());
        // An If needs something to look for.
        let mut bad = wf.clone();
        if let Some(Step::If { pattern, .. }) = bad.nodes.iter_mut().find(|n| n.id == "check").map(|n| &mut n.step) {
            pattern.clear();
        }
        assert!(bad.validate().unwrap_err().0.contains("enter what to look for"));
        // Every edge says how it goes on; left out, it is "then".
        let json = serde_json::to_value(&wf.edges).unwrap();
        assert_eq!(json[0]["on"], "done");
        assert_eq!(json[2]["on"], "failed");
        let edge: Edge = serde_json::from_value(serde_json::json!({ "from": "a", "to": "b" })).unwrap();
        assert_eq!(edge.on, Outcome::Done);
    }

    #[test]
    fn build_review_loop() {
        let wf = Workflow::build_review();
        // Only the builder finishing starts a review; the reviewer finishing only gets a reminder.
        assert_eq!(
            wf.triggers("building", Trigger::AgentFinished, Some("builder")).len(),
            1
        );
        assert!(
            wf.triggers("building", Trigger::AgentFinished, Some("reviewer"))
                .is_empty()
        );
        // Reminders, and the reviewer's buttons, only during the AI's rounds.
        let remind = wf.triggers_at("review", Some("ai"), Trigger::AgentFinished, Some("reviewer"));
        assert_eq!(remind.len(), 1);
        assert!(matches!(
            wf.chain(&remind[0].id)[0].step,
            Step::SendPrompt { at_most: Some(1), .. }
        ));
        assert!(
            wf.triggers_at("review", Some("yours"), Trigger::AgentFinished, Some("reviewer"))
                .is_empty()
        );
        let buttons = wf.buttons("review", Some("ai"));
        assert!(buttons.iter().all(|b| b.by == PressedBy::Agents));
        let yours: Vec<_> = wf.buttons("review", Some("yours")).into_iter().map(|b| b.id).collect();
        assert_eq!(yours, ["rework", "accept"]);
        // Entering Review lands in its first stage; only "Your review" stops the reviewer.
        assert_eq!(wf.first_stage("review"), Some("ai"));
        let arrive = |stage, from, from_stage| -> Vec<String> {
            wf.entered("review", stage, from, from_stage)
                .iter()
                .map(|n| n.id.clone())
                .collect()
        };
        assert_eq!(arrive(Some("ai"), "building", None), ["review"]);
        assert_eq!(arrive(Some("yours"), "review", Some("ai")), ["reviewed"]);
        assert!(
            arrive(Some("ai"), "review", Some("yours")).is_empty(),
            "a stage change isn't an arrival in the state"
        );
        // Building tells the builder whose review it is.
        let back = |from_stage| -> Vec<String> {
            wf.entered("building", None, "review", Some(from_stage))
                .iter()
                .map(|n| n.id.clone())
                .collect()
        };
        assert_eq!(back("ai"), ["address_review"]);
        assert_eq!(back("yours"), ["rebuild"]);
        let changes = buttons.iter().find(|b| b.id == "request_changes").unwrap();
        assert!(matches!(
            changes.steps[0].step,
            Step::RecordRound {
                verdict: Verdict::Changes,
                limit: Some(3),
                ..
            }
        ));

        let mut bad = wf.clone();
        let round = bad
            .nodes
            .iter_mut()
            .find(|n| matches!(n.step, Step::RecordRound { .. }))
            .unwrap();
        round.step = Step::RecordRound {
            loop_name: "review".into(),
            verdict: Verdict::Changes,
            limit: Some(0),
            then: None,
            then_stage: None,
        };
        assert!(bad.validate().unwrap_err().0.contains("at least 1"));
        let mut bad = wf;
        bad.nodes[0].step = Step::AgentFinished {
            role: Some("Not A Role".into()),
        };
        assert!(bad.validate().unwrap_err().0.contains("role"));

        let mut bad = Workflow::build_review();
        bad.nodes.iter_mut().find(|n| n.id == "accept").unwrap().stages = vec!["nope".into()];
        assert!(bad.validate().unwrap_err().0.contains("unknown stage"));
        let mut bad = Workflow::build_review();
        let set = bad
            .nodes
            .iter_mut()
            .find(|n| matches!(n.step, Step::SetStage { .. }))
            .unwrap();
        set.step = Step::SetStage { stage: "nope".into() };
        assert!(bad.validate().unwrap_err().0.contains("unknown stage"));
    }

    #[test]
    fn pull_request_flow_has_five_columns() {
        let wf = Workflow::pull_request_flow();
        wf.validate().unwrap();
        let columns: Vec<_> = wf.states.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(columns, ["backlog", "building", "review", "pull_request", "done"]);
        let stages: Vec<_> = wf
            .state("pull_request")
            .unwrap()
            .stages
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(stages, ["committing", "commits", "open", "comments"]);
        let at = |stage| -> Vec<String> {
            wf.buttons("pull_request", Some(stage))
                .into_iter()
                .map(|b| b.id)
                .collect()
        };
        assert!(at("committing").is_empty());
        assert_eq!(at("commits"), ["push", "revise_commits"]);
        assert!(at("open").is_empty());
        assert_eq!(at("comments"), ["address", "reply_only"]);
        // A merge finishes the task whatever stage it's in.
        for stage in ["committing", "open", "comments"] {
            assert!(
                !wf.triggers_at("pull_request", Some(stage), Trigger::PullRequest, None)
                    .is_empty()
            );
        }
    }

    #[test]
    fn states_hold_their_own_work() {
        for wf in [
            Workflow::plan_build_review(),
            Workflow::build_review(),
            Workflow::pull_request_flow(),
        ] {
            // A button decides and moves on: no agent work on it.
            for node in wf.nodes.iter().filter(|n| matches!(n.step, Step::Button { .. })) {
                for step in wf.chain(&node.id) {
                    assert!(
                        matches!(
                            step.step,
                            Step::MoveTo { .. } | Step::SetStage { .. } | Step::RecordRound { .. }
                        ),
                        "{}: {} runs {}",
                        wf.name,
                        node.id,
                        step.step.describe()
                    );
                }
            }
        }
        let wf = Workflow::plan_build_review();
        // Building starts differently after the plan and after a person's review.
        let ids = |from: &str| -> Vec<&str> {
            wf.entered("building", None, from, None)
                .iter()
                .map(|n| n.id.as_str())
                .collect()
        };
        assert_eq!(ids("plan_review"), ["build"]);
        assert_eq!(ids("code_review"), ["rebuild"]);
        assert!(ids("backlog").is_empty());
        // Done stops the agents however the task gets there.
        assert_eq!(wf.entered("done", None, "backlog", None).len(), 1);

        let mut bad = wf;
        bad.nodes.iter_mut().find(|n| n.id == "build").unwrap().step = Step::Entered {
            from: vec!["nowhere".into()],
        };
        assert!(bad.validate().unwrap_err().0.contains("unknown state"));
    }

    #[test]
    fn renders_templates() {
        let lookup = |k: &str| match k {
            "task.title" => Some("Fix it".to_owned()),
            "input" => Some(String::new()),
            _ => None,
        };
        assert_eq!(render_template("Task: {{ task.title }}!", lookup), "Task: Fix it!");
        assert_eq!(render_template("a\n\n{{input}}\n\nb {{unknown}}", lookup), "a\n\nb");
        assert_eq!(render_template("open {{ brace", lookup), "open {{ brace");
    }

    #[test]
    fn steps_that_cant_fail_have_no_failure_outcome() {
        let stage = Step::SetStage { stage: "s".into() };
        assert_eq!(stage.outcomes(), &[Outcome::Done]);
        assert_eq!(Step::StopSessions { role: None }.outcomes(), &[Outcome::Done]);
        // Nor do those that change Stithy's own things: a failure there stops the chain.
        let worktree = Step::EnsureWorktree { name: None, base: None };
        assert_eq!(worktree.outcomes(), &[Outcome::Done]);
        let commit = Step::Commit { message: None };
        assert_eq!(commit.outcomes(), &[Outcome::Done, Outcome::Failed]);
    }

    #[test]
    fn a_decision_goes_on_by_the_names_of_its_ways() {
        let decide = |choices: Vec<Choice>| Step::DecideByScript {
            command: "echo review".into(),
            choices,
            timeout_minutes: None,
        };
        let ways = || vec![Choice::named("review", ""), Choice::named("skip_review", "a typo")];
        assert_eq!(
            decide(ways()).outcomes(),
            [
                Outcome::Choice("review".into()),
                Outcome::Choice("skip_review".into()),
                Outcome::Failed
            ]
        );
        let mut wf = Workflow::simple();
        let at = |id: &str, step: Step| Node {
            id: id.into(),
            state: "in_progress".into(),
            label: None,
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        wf.nodes = vec![
            at("go", Step::Entered { from: Vec::new() }),
            at("pick", decide(ways())),
            at(
                "on",
                Step::MoveTo {
                    to: "review".into(),
                    stage: None,
                },
            ),
        ];
        let by = |on: &str| Edge {
            from: "pick".into(),
            to: "on".into(),
            on: Outcome::parse(on),
        };
        wf.edges = vec![Edge::then("go", "pick"), by("skip_review")];
        wf.validate().unwrap();
        // Saved and read back, the edge keeps its way.
        let json = serde_json::to_string(&wf).unwrap();
        assert!(json.contains(r#""on":"skip_review""#), "{json}");
        assert_eq!(serde_json::from_str::<Workflow>(&json).unwrap(), wf);
        // By a way it doesn't have, or by "then": refused.
        for on in ["later", "done"] {
            wf.edges[1] = by(on);
            assert!(wf.validate().is_err(), "{on}");
        }
        wf.edges[1] = by("failed");
        wf.validate().unwrap();
        // Two to eight ways, each named once, none named like another outcome.
        for bad in [
            vec![Choice::named("review", "")],
            vec![Choice::named("a", ""), Choice::named("a", "")],
            vec![Choice::named("a", ""), Choice::named("yes", "")],
            vec![Choice::named("a", ""), Choice::named("Not Ok", "")],
            (0..9).map(|k| Choice::named(&format!("w{k}"), "")).collect(),
        ] {
            wf.nodes[1].step = decide(bad.clone());
            assert!(wf.validate().is_err(), "{bad:?}");
        }
        wf.nodes[1].step = Step::Decide {
            prompt: " ".into(),
            choices: ways(),
            harness: HarnessId::CLAUDE,
            model: None,
            profile: None,
            agent: None,
        };
        assert!(wf.validate().unwrap_err().0.contains("say what the agent decides"));
    }

    #[test]
    fn a_move_into_a_stage_names_one_the_column_has() {
        let mut wf = Workflow::build_review();
        let mv = wf
            .nodes
            .iter_mut()
            .find(|n| n.state == "backlog" && matches!(n.step, Step::MoveTo { .. }))
            .unwrap();
        mv.step = Step::MoveTo {
            to: "review".into(),
            stage: Some("yours".into()),
        };
        wf.validate().unwrap();
        let mv = wf
            .nodes
            .iter_mut()
            .find(|n| n.state == "backlog" && matches!(n.step, Step::MoveTo { .. }))
            .unwrap();
        mv.step = Step::MoveTo {
            to: "review".into(),
            stage: Some("nope".into()),
        };
        assert!(wf.validate().unwrap_err().0.contains("unknown stage"));
        // Saved before stages could be named, a move reads as before.
        let old: Step = serde_json::from_str(r#"{"type":"move_to","to":"done"}"#).unwrap();
        assert_eq!(
            old,
            Step::MoveTo {
                to: "done".into(),
                stage: None
            }
        );
    }
}
