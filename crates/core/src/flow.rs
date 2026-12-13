//! One flow model for workflows and automations: nodes of a kind, wired by
//! how each ended. A workflow's flow runs per task, on its board; a
//! project's flow (an automation) runs in the project. Which kinds exist,
//! where they may be used and how they end is the kind catalog's to say:
//! the core's kinds here, a plugin's from its manifest.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::workflow::{Edge, Node, Step};
use crate::{Outcome, UserId};

/// Where a flow runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FlowContext {
    /// On a task, in its workflow.
    Task,
    /// In a project, as an automation.
    Project,
}

/// What a kind of node is, as the add menu groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum KindGroup {
    /// Starts a chain.
    Trigger,
    /// Does something, and goes on by how it ended.
    Action,
    /// Moves the task: nothing follows.
    Move,
    /// Asked before a task enters its state; not wired.
    Gate,
}

/// A kind of node, as the editors offer it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct KindInfo {
    /// The node's `type`.
    pub id: String,
    pub group: KindGroup,
    /// Where it may be used.
    pub contexts: Vec<FlowContext>,
    pub label: String,
    /// What it does, for the add menu and the inspector.
    pub hint: String,
    /// The plugin that brings it; none: Stithy's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plugin: Option<String>,
    /// That plugin's name, for "from …" in the add menu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plugin_name: Option<String>,
    /// A plugin's kind: its settings as a JSON Schema object, for the form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Record<string, unknown>")]
    pub schema: Option<serde_json::Value>,
    /// A step that can fail, so it has "If it fails" beside "Then". Most
    /// steps only change Stithy's own things and hardly ever fail; when one
    /// does, the chain stops and says so, and a person or the assistant
    /// steps in.
    #[serde(default)]
    pub can_fail: bool,
}

/// Stithy's steps that can fail: they call git, a forge, a tracker or a
/// command, or wait for an agent that may say it couldn't.
const CAN_FAIL: &[&str] = &[
    "start_session",
    "ask_assistant",
    "decide",
    "decide_by_script",
    "run_command",
    "commit",
    "push",
    "open_pull_request",
    "post_replies",
    "set_ticket_status",
];

/// Whether a step of Stithy's own kind `kind` can fail.
pub fn can_fail(kind: &str) -> bool {
    CAN_FAIL.contains(&kind)
}

impl KindInfo {
    pub fn allowed_in(&self, context: FlowContext) -> bool {
        self.contexts.contains(&context)
    }
}

fn core(id: &str, group: KindGroup, contexts: &[FlowContext], label: &str, hint: &str) -> KindInfo {
    KindInfo {
        id: id.to_owned(),
        group,
        contexts: contexts.to_vec(),
        label: label.to_owned(),
        hint: hint.to_owned(),
        plugin: None,
        plugin_name: None,
        schema: None,
        can_fail: can_fail(id),
    }
}

/// Stithy's own kinds, in the order the add menu lists them.
pub fn core_kinds() -> Vec<KindInfo> {
    vec![
        core(
            "button",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Button",
            "A button on the task: on its page, and on its card when it is your turn.",
        ),
        core(
            "entered",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Task enters the state",
            "Runs when the task arrives in this state, from anywhere or only from the states you pick. Gets the input of the button that moved it.",
        ),
        core(
            "agent_finished",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Agent finished",
            "An agent of the task finished its turn.",
        ),
        core(
            "agent_failed",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Agent failed",
            "An agent of the task ended its turn saying it couldn't do it; why is the input.",
        ),
        core(
            "agent_waiting",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Agent needs you",
            "An agent asks a question or for permission.",
        ),
        core(
            "session_exited",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Session exited",
            "A session of the task exited.",
        ),
        core(
            "spawned_done",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Spawned sessions done",
            "All sessions an agent spawned have finished.",
        ),
        core(
            "issue_closed",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Issue closed upstream",
            "The issue the task was imported from was closed on its tracker (seen by a sync).",
        ),
        core(
            "issue_commented",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "New comment upstream",
            "Someone commented on the issue the task was imported from (seen by a sync). The comments are the input, for {{input}} in a prompt.",
        ),
        core(
            "pull_request",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Pull request activity",
            "Something happened on the task's pull request: new comments, an approval, a merge, other people's commits. Looked at every minute while the task is in this state.",
        ),
        core(
            "branch",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Branch activity",
            "The default branch got commits the task's branch lacks, or CI checks ended on its pushed branch while it has no pull request.",
        ),
        core(
            "waited",
            KindGroup::Trigger,
            &[FlowContext::Task],
            "Waiting longer than",
            "Runs once when a task has been in this state (or its stages) longer than you say, e.g. to remind its agent or move a stale task on.",
        ),
        core(
            "manual",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "By hand",
            "Runs when someone presses Run now; it may ask for a text, the run's input.",
        ),
        core(
            "schedule",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "On a schedule",
            "Runs at the times a cron expression gives, in the server's time zone.",
        ),
        core(
            "webhook",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "A webhook",
            "Runs when something posts to the automation's own address; the body is the input.",
        ),
        core(
            "branch_pushed",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "A push to a branch",
            "Runs when a branch of the project's remote gets new commits; the new head is the input.",
        ),
        core(
            "tag",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "A tag pushed",
            "Runs when the project's remote gets tags whose name matches, e.g. v*.",
        ),
        core(
            "checks",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "CI on a branch",
            "Runs when the checks on a branch's head go red, or green again after red.",
        ),
        core(
            "issue",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "An issue on the tracker",
            "Runs when a sync imports, closes or sees a comment on one of the project's issues.",
        ),
        core(
            "finished",
            KindGroup::Trigger,
            &[FlowContext::Project],
            "Another automation finished",
            "Runs when another automation of the project finishes a run; what it passed on is the input.",
        ),
        core(
            "ensure_worktree",
            KindGroup::Action,
            &[FlowContext::Task],
            "Set up a worktree",
            "Creates the task's worktree and branch if it has none.",
        ),
        core(
            "start_session",
            KindGroup::Action,
            &[FlowContext::Task, FlowContext::Project],
            "Start an agent",
            "Starts an agent with a prompt: in a task's worktree (made if it has none yet), or in the project. Then goes on as soon as it has started, or with “Go on when its turn ends” once it has finished.",
        ),
        core(
            "send_prompt",
            KindGroup::Action,
            &[FlowContext::Task],
            "Send a prompt",
            "Sends a prompt to the task's running agent.",
        ),
        core(
            "set_mode",
            KindGroup::Action,
            &[FlowContext::Task],
            "Change the mode",
            "Switches the task's running Claude agent to another mode, e.g. from Plan to Accept edits.",
        ),
        core(
            "capture_document",
            KindGroup::Action,
            &[FlowContext::Task],
            "Save the answer",
            "Stores the agent's last answer as a task document.",
        ),
        core(
            "stop_sessions",
            KindGroup::Action,
            &[FlowContext::Task],
            "Stop the agents",
            "Stops the task's running agents.",
        ),
        core(
            "set_stage",
            KindGroup::Move,
            &[FlowContext::Task],
            "Set the stage",
            "Moves the task to another stage of its state; that stage's arrivals run after.",
        ),
        core(
            "commit",
            KindGroup::Action,
            &[FlowContext::Task],
            "Commit everything",
            "Commits what the task's worktree has as one commit.",
        ),
        core(
            "push",
            KindGroup::Action,
            &[FlowContext::Task],
            "Push the branch",
            "Pushes the task's branch with the user's git credentials; uncommitted changes stop it.",
        ),
        core(
            "open_pull_request",
            KindGroup::Action,
            &[FlowContext::Task],
            "Open a pull request",
            "Opens a pull request for the task's branch on the project's forge source, GitHub or GitLab (or with your own command), unless one is open.",
        ),
        core(
            "run_command",
            KindGroup::Action,
            &[FlowContext::Task, FlowContext::Project],
            "Run a command",
            "Runs your own shell command in the task's worktree, or the project's checkout. Then goes on once it exited with 0, If it fails otherwise; what it passed on is {{output}}.",
        ),
        core(
            "if",
            KindGroup::Action,
            &[FlowContext::Task, FlowContext::Project],
            "If",
            "Goes on by Yes or No: whether a text (by default {{output}}, what the step before passed on) contains something, matches a pattern or is empty.",
        ),
        core(
            "decide",
            KindGroup::Action,
            &[FlowContext::Task],
            "Decide with an agent",
            "A short, read-only agent looks at the task (its changes, the input, its documents) and picks one of your ways, saying why. Put it where a task goes on by itself and some tasks should skip a step, e.g. before a review.",
        ),
        core(
            "decide_by_script",
            KindGroup::Action,
            &[FlowContext::Task],
            "Decide with a script",
            "Your own command picks one of your ways: the first line it prints (or writes to $STITHY_OUTPUT) is the way's name. For simple rules, e.g. how many lines changed, without a model.",
        ),
        core(
            "post_replies",
            KindGroup::Action,
            &[FlowContext::Task],
            "Post the replies",
            "Posts the replies to pull request comments the user approved; for code changes, once they are pushed.",
        ),
        core(
            "set_ticket_status",
            KindGroup::Action,
            &[FlowContext::Task],
            "Set the ticket's status",
            "Moves the issue the task was imported from to a status on its tracker, e.g. Jira's Open, or closes it on GitHub or GitLab.",
        ),
        core(
            "record_round",
            KindGroup::Action,
            &[FlowContext::Task],
            "Record a review round",
            "Saves a reviewer's verdict and comments as a round; at the round limit the task goes to a person instead.",
        ),
        core(
            "create_task",
            KindGroup::Action,
            &[FlowContext::Project],
            "Create a task",
            "Creates a task, in a workflow's state when you pick one (its arrivals run).",
        ),
        core(
            "ask_assistant",
            KindGroup::Action,
            &[FlowContext::Project],
            "Ask the board assistant",
            "Asks the board assistant: its conversation goes on, or starts.",
        ),
        core(
            "move_to",
            KindGroup::Move,
            &[FlowContext::Task],
            "Move the task",
            "Moves the task to another state.",
        ),
        core(
            "checks_passed",
            KindGroup::Gate,
            &[FlowContext::Task],
            "CI passed",
            "A task enters this state only when CI passed on its branch.",
        ),
        core(
            "require",
            KindGroup::Gate,
            &[FlowContext::Task],
            "Require",
            "A task enters this state only when a text passes a test, e.g. its summary isn't empty.",
        ),
    ]
}

/// A step's kind: its `type`.
pub(crate) fn kind_of(step: &Step) -> &str {
    match step {
        Step::Plugin(p) => &p.kind,
        Step::Button { .. } => "button",
        Step::Entered { .. } => "entered",
        Step::AgentFinished { .. } => "agent_finished",
        Step::AgentFailed { .. } => "agent_failed",
        Step::AgentWaiting { .. } => "agent_waiting",
        Step::SessionExited { .. } => "session_exited",
        Step::SpawnedDone => "spawned_done",
        Step::IssueClosed => "issue_closed",
        Step::IssueCommented => "issue_commented",
        Step::PullRequest { .. } => "pull_request",
        Step::Branch { .. } => "branch",
        Step::Waited { .. } => "waited",
        Step::Manual { .. } => "manual",
        Step::Schedule { .. } => "schedule",
        Step::Webhook => "webhook",
        Step::BranchPushed { .. } => "branch_pushed",
        Step::Tag { .. } => "tag",
        Step::Checks { .. } => "checks",
        Step::Issue { .. } => "issue",
        Step::Finished { .. } => "finished",
        Step::EnsureWorktree { .. } => "ensure_worktree",
        Step::StartSession { .. } => "start_session",
        Step::SendPrompt { .. } => "send_prompt",
        Step::SetMode { .. } => "set_mode",
        Step::CaptureDocument { .. } => "capture_document",
        Step::StopSessions { .. } => "stop_sessions",
        Step::SetStage { .. } => "set_stage",
        Step::Commit { .. } => "commit",
        Step::Push { .. } => "push",
        Step::OpenPullRequest { .. } => "open_pull_request",
        Step::RunCommand { .. } => "run_command",
        Step::If { .. } => "if",
        Step::Decide { .. } => "decide",
        Step::DecideByScript { .. } => "decide_by_script",
        Step::PostReplies => "post_replies",
        Step::SetTicketStatus { .. } => "set_ticket_status",
        Step::RecordRound { .. } => "record_round",
        Step::CreateTask { .. } => "create_task",
        Step::AskAssistant { .. } => "ask_assistant",
        Step::MoveTo { .. } => "move_to",
        Step::ChecksPassed { .. } => "checks_passed",
        Step::Require { .. } => "require",
    }
}

/// What one gate said about a move into its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GateVerdict {
    /// The gate's node.
    pub node: String,
    pub name: String,
    pub passed: bool,
    /// It couldn't tell (no forge, unreachable, too slow), and refused or,
    /// set so, let the task through.
    pub unsure: bool,
    /// Why it said no (or couldn't tell); what passing ones saw, if anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}

/// A move the target state's gates refused: the task stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MoveRefusal {
    /// The state it stays in, and the one it didn't enter, by name.
    pub from: String,
    pub to: String,
    /// The state it didn't enter, by id.
    pub to_state: String,
    /// Every gate of that state, the ones that passed too.
    pub gates: Vec<GateVerdict>,
    /// Whoever asked may move it anyway (a project owner).
    pub can_force: bool,
}

impl MoveRefusal {
    /// "It stays in Building: Code review's gates said no (CI passed: …)".
    pub fn message(&self) -> String {
        let said: Vec<String> = self
            .gates
            .iter()
            .filter(|g| !g.passed)
            .map(|g| match &g.reason {
                Some(why) => format!("{}: {why}", g.name),
                None => g.name.clone(),
            })
            .collect();
        format!(
            "It stays in {}: {}'s gates said no ({})",
            self.from,
            self.to,
            said.join("; ")
        )
    }
}

/// Something a tracker sync saw on an imported issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IssueEvent {
    /// A new issue was imported as a task.
    Imported,
    /// An imported issue was closed upstream.
    Closed,
    /// Someone commented on an imported issue.
    Commented,
}

/// Whom an issue trigger's issues are assigned to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(rename = "AutomationIssueAssignee")]
pub enum IssueAssignee {
    Unassigned,
    /// The task's assignee (an issue's assignee maps to a person as the import says).
    User {
        id: UserId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "AutomationChecksEvent")]
pub enum ChecksEvent {
    /// A new head's checks failed.
    Failed,
    /// Checks passed again after a red head.
    Recovered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "AutomationRunEnd")]
pub enum RunEnd {
    Succeeded,
    Failed,
}

/// How many nodes a project's flow may have.
pub const MAX_NODES: usize = 50;
/// How often one node may run in one run (a loop's guard).
pub const MAX_VISITS: usize = 5;

/// A project's flow (an automation's): its triggers and steps, wired.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Flow {
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
}

/// The node ids of a one-trigger, one-step flow.
pub const FIRST_TRIGGER: &str = "trigger";
pub const FIRST_STEP: &str = "step";

impl Flow {
    /// One trigger wired to one step.
    pub fn single(trigger: Step, action: Step) -> Self {
        let node = |id: &str, x, step| Node {
            id: id.into(),
            state: String::new(),
            label: None,
            x,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        Self {
            nodes: vec![node(FIRST_TRIGGER, 0.0, trigger), node(FIRST_STEP, 280.0, action)],
            edges: vec![Edge::then(FIRST_TRIGGER, FIRST_STEP)],
        }
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn triggers(&self) -> impl Iterator<Item = (&Node, &Step)> {
        self.nodes
            .iter()
            .filter(|n| n.step.trigger().is_some())
            .map(|n| (n, &n.step))
    }

    pub fn actions(&self) -> impl Iterator<Item = (&Node, &Step)> {
        self.nodes
            .iter()
            .filter(|n| n.step.trigger().is_none())
            .map(|n| (n, &n.step))
    }

    /// Where `from` goes on when it ended with `outcome`.
    pub fn next(&self, from: &str, outcome: &Outcome) -> Vec<&Node> {
        self.edges
            .iter()
            .filter(|e| e.from == from && e.on == *outcome)
            .filter_map(|e| self.node(&e.to))
            .collect()
    }

    /// Whether a failure of `node` goes on somewhere.
    pub fn handles_failure(&self, node: &str) -> bool {
        self.edges.iter().any(|e| e.from == node && e.on == Outcome::Failed)
    }

    /// Some step starts an agent, which costs.
    pub fn starts_agent(&self) -> bool {
        self.actions().any(|(_, a)| a.starts_agent())
    }

    /// The steps in the order they're reached from the triggers (breadth
    /// first), then any left over.
    pub fn in_order(&self) -> Vec<&Node> {
        let mut seen = HashSet::new();
        let mut queue: VecDeque<&str> = self.triggers().map(|(n, _)| n.id.as_str()).collect();
        let mut out = Vec::new();
        while let Some(id) = queue.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(node) = self.node(id) {
                if node.step.trigger().is_none() {
                    out.push(node);
                }
                for e in self.edges.iter().filter(|e| e.from == id) {
                    queue.push_back(&e.to);
                }
            }
        }
        out.extend(self.actions().map(|(n, _)| n).filter(|n| !seen.contains(n.id.as_str())));
        out
    }

    /// Checks the wiring; each node's own fields are checked elsewhere.
    pub fn check(&self) -> Result<(), String> {
        if self.nodes.len() > MAX_NODES {
            return Err(format!("a flow has at most {MAX_NODES} nodes"));
        }
        let mut ids = HashSet::new();
        for n in &self.nodes {
            if n.id.trim().is_empty() || n.id.len() > 64 {
                return Err("each node needs an id of 1 to 64 characters".into());
            }
            if !ids.insert(n.id.as_str()) {
                return Err(format!("two nodes have the id “{}”", n.id));
            }
            if n.label.as_ref().is_some_and(|l| l.chars().count() > 80) {
                return Err("a node's name is at most 80 characters".into());
            }
        }
        if self.triggers().next().is_none() {
            return Err("add a trigger: what starts it".into());
        }
        if self.actions().next().is_none() {
            return Err("add a step: what it does".into());
        }
        if self.triggers().filter(|(_, t)| matches!(t, Step::Webhook)).count() > 1 {
            return Err("an automation has one webhook address: use one webhook trigger".into());
        }
        let mut pairs = HashSet::new();
        for e in &self.edges {
            let (Some(from), Some(to)) = (self.node(&e.from), self.node(&e.to)) else {
                return Err("a connection leads to a node that isn't there".into());
            };
            if to.step.trigger().is_some() {
                return Err(format!("nothing leads into the trigger “{}”", name(to)));
            }
            if !from.step.outcomes().contains(&e.on) {
                return Err(format!("“{}” has no “{}” outcome", name(from), e.on.words()));
            }
            // With the same input it decides the same way again: only the visit limit would end it.
            if e.from == e.to && matches!(from.step, Step::If { .. }) {
                return Err(format!(
                    "“{}” leads to itself: it would decide the same way again",
                    name(from)
                ));
            }
            if !pairs.insert((&e.from, &e.to, &e.on)) {
                return Err(format!("“{}” is connected to “{}” twice", name(from), name(to)));
            }
        }
        // Every step is reached from a trigger.
        let mut reached = HashSet::new();
        let mut queue: VecDeque<&str> = self.triggers().map(|(n, _)| n.id.as_str()).collect();
        while let Some(id) = queue.pop_front() {
            if reached.insert(id) {
                queue.extend(self.edges.iter().filter(|e| e.from == id).map(|e| e.to.as_str()));
            }
        }
        if let Some((n, _)) = self.actions().find(|(n, _)| !reached.contains(n.id.as_str())) {
            return Err(format!("“{}” isn't connected to a trigger", name(n)));
        }
        // And every trigger starts something: one added and left alone would do nothing.
        if let Some((n, _)) = self
            .triggers()
            .find(|(n, _)| !self.edges.iter().any(|e| e.from == n.id))
        {
            return Err(format!("“{}” starts nothing: connect it to a step", name(n)));
        }
        Ok(())
    }

    /// Each node's text with its placeholders filled in as of now.
    pub fn examples(&self, fill: impl Fn(&Step) -> String) -> HashMap<String, String> {
        self.actions()
            .map(|(n, a)| (n.id.clone(), fill(a)))
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }
}

/// What a node is called: its name, else what its kind is called.
pub fn name(node: &Node) -> String {
    if let Some(label) = node.label.as_deref().filter(|l| !l.trim().is_empty()) {
        return label.to_owned();
    }
    let kind = node.step.kind();
    core_kinds()
        .into_iter()
        .find(|k| k.id == kind)
        .map_or_else(|| node.step.describe().to_owned(), |k| k.label)
}

/// Every node is of a kind the catalog has, and may be used in `context`.
pub fn check_kinds<'a>(
    nodes: impl IntoIterator<Item = &'a Node>,
    context: FlowContext,
    kinds: &[KindInfo],
) -> Result<(), String> {
    let by_id = kinds_by_id(kinds);
    for node in nodes {
        let kind = node.step.kind();
        let Some(info) = by_id.get(kind) else {
            return Err(format!("there is no kind of node “{kind}”"));
        };
        if !info.allowed_in(context) {
            let where_ = match context {
                FlowContext::Task => "a workflow",
                FlowContext::Project => "an automation",
            };
            return Err(format!("“{}” can't be used in {where_}", info.label));
        }
    }
    Ok(())
}

/// The kinds by id, for looking them up.
pub fn kinds_by_id(kinds: &[KindInfo]) -> BTreeMap<&str, &KindInfo> {
    kinds.iter().map(|k| (k.id.as_str(), k)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_in_the_catalog_once_and_named_as_it_serializes() {
        let kinds = core_kinds();
        let by_id = kinds_by_id(&kinds);
        assert_eq!(by_id.len(), kinds.len(), "a kind is listed twice");
        let samples = [
            Step::Webhook,
            Step::SpawnedDone,
            Step::Schedule {
                cron: "0 9 * * *".into(),
            },
            Step::BranchPushed {
                branch: "main".into(),
                remote: None,
            },
            Step::AskAssistant { prompt: "hi".into() },
        ];
        for step in samples {
            let json = serde_json::to_value(&step).unwrap();
            assert_eq!(json["type"], step.kind());
            assert!(by_id.contains_key(step.kind()), "{} is not in the catalog", step.kind());
        }
    }

    #[test]
    fn each_context_takes_only_its_kinds() {
        let kinds = core_kinds();
        let flow = Flow::single(
            Step::Webhook,
            Step::RunCommand {
                command: "make".into(),
                timeout_minutes: None,
                author: None,
            },
        );
        assert_eq!(check_kinds(&flow.nodes, FlowContext::Project, &kinds), Ok(()));
        let err = check_kinds(&flow.nodes, FlowContext::Task, &kinds).unwrap_err();
        assert_eq!(err, "“A webhook” can't be used in a workflow");
        let flow = Flow::single(Step::Webhook, Step::Commit { message: None });
        let err = check_kinds(&flow.nodes, FlowContext::Project, &kinds).unwrap_err();
        assert_eq!(err, "“Commit everything” can't be used in an automation");
    }

    #[test]
    fn a_plugins_kind_keeps_its_type_and_settings() {
        let json = r#"{"id":"n","state":"review","type":"github/pr_approved","x":1,"y":2,"approvals":2}"#;
        let node: Node = serde_json::from_str(json).unwrap();
        let Step::Plugin(step) = &node.step else {
            panic!("not a plugin's: {node:?}")
        };
        assert_eq!(step.kind, "github/pr_approved");
        assert_eq!(step.config["approvals"], 2);
        assert_eq!(node.step.kind(), "github/pr_approved");
        let back = serde_json::to_value(&node).unwrap();
        assert_eq!(back["type"], "github/pr_approved");
        assert_eq!(back["approvals"], 2);
        // The core's own kinds still parse as themselves.
        let node: Node = serde_json::from_str(r#"{"id":"w","type":"webhook"}"#).unwrap();
        assert_eq!(node.step, Step::Webhook);
        // Unknown to the catalog: refused by the kind check.
        let node: Node = serde_json::from_str(r#"{"id":"x","type":"nope"}"#).unwrap();
        assert!(check_kinds([&node], FlowContext::Project, &core_kinds()).is_err());
    }

    #[test]
    fn a_project_flow_has_no_states() {
        let flow = Flow::single(
            Step::Manual { ask: None },
            Step::AskAssistant {
                prompt: "Summarize".into(),
            },
        );
        let json = serde_json::to_string(&flow).unwrap();
        let back: Flow = serde_json::from_str(&json).unwrap();
        assert_eq!(back, flow);
        assert_eq!(flow.check(), Ok(()));
        assert_eq!(name(&flow.nodes[0]), "By hand");
    }
}
