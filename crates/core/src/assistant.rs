//! The assistant: the agent that helps the user run a project's board. On
//! the board it answers questions, creates, moves and starts tasks and
//! proposes workflow changes that a person applies. On a task it is the
//! user's one place to talk about the task: it explains what happened, passes
//! changes on to the task's agents (it never writes code itself) and presses
//! the workflow's buttons on the user's word. It acts only when spoken to.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{AgentSession, HarnessId, SessionId, Workflow, WorkflowId};

/// The role an assistant's session has: with a task it is that task's
/// assistant, without one the board's.
pub const ASSISTANT_ROLE: &str = "assistant";

/// How a project's assistant runs, on the board and on its tasks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AssistantSettings {
    pub harness: HarnessId,
    /// Empty: the harness's (or profile's) default.
    #[serde(default)]
    pub model: Option<String>,
    /// A launch profile of the project's owner, by name.
    #[serde(default)]
    pub profile: Option<String>,
    /// The permission mode to start in.
    #[serde(default)]
    pub mode: Option<String>,
    /// More instructions, e.g. how the team names tasks or what settles
    /// agents' questions.
    #[serde(default)]
    pub instructions: String,
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            harness: HarnessId::DEFAULT,
            model: None,
            profile: None,
            mode: None,
            instructions: String::new(),
        }
    }
}

/// Something of the marketplace the assistant proposed, waiting for a person
/// to look at it there (the assistant never installs anything itself).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct MarketplaceProposal {
    /// The catalog's id.
    pub catalog: String,
    pub kind: crate::catalog::EntryKind,
    pub id: String,
    pub name: String,
    /// An item's category (`automations/automation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub category: Option<String>,
    /// Why, in the assistant's words.
    pub why: String,
    pub session_id: Option<SessionId>,
    pub created_at: i64,
}

/// A workflow change the assistant or a plugin's agent proposed, waiting
/// for a person to apply it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct WorkflowProposal {
    /// Which of the project's workflows it changes; none: the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workflow_id: Option<WorkflowId>,
    /// A workflow to add to the project, rather than a change to one it has.
    #[serde(default)]
    pub new: bool,
    pub workflow: Workflow,
    /// What changes and why, in the proposer's words.
    pub summary: String,
    /// The changes one by one, with the friction behind them (a review's).
    #[serde(default)]
    pub changes: Vec<ProposedChange>,
    /// The session that proposed it.
    pub session_id: Option<SessionId>,
    /// The plugin whose agent proposed it (`workflows.propose`); none: the assistant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plugin: Option<String>,
    pub created_at: i64,
}

/// One change of a proposal, with what led to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ProposedChange {
    pub what: String,
    pub why: String,
    /// Task numbers behind it.
    #[serde(default)]
    pub tasks: Vec<i64>,
}

impl AgentSession {
    /// A project's board assistant.
    pub fn is_board_assistant(&self) -> bool {
        self.task_id.is_none() && self.role.as_deref() == Some(ASSISTANT_ROLE)
    }

    /// An agent a Decide step started to choose a way, not one doing the work.
    pub fn is_decider(&self) -> bool {
        self.task_id.is_some() && self.role.as_deref() == Some(crate::workflow::DECIDER_ROLE)
    }

    /// A task's assistant rather than one of the agents doing its work.
    pub fn is_task_assistant(&self) -> bool {
        self.task_id.is_some() && self.role.as_deref() == Some(ASSISTANT_ROLE)
    }
}
