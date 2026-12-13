use serde::Serialize;
use ts_rs::TS;

use crate::{AgentSession, ProjectId, SessionId, Subrun, Task, TaskEvent, TaskId, UserId, WorktreeId};

/// Live updates pushed to web clients.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(rename = "AppEvent")]
pub enum Event {
    ProjectsChanged,
    /// People's runners came, went or changed.
    RunnersChanged,
    /// A person was told something: their list in the app changed (sent to them alone).
    InboxChanged {
        user_id: UserId,
    },
    /// A project was deleted, with all of it.
    ProjectRemoved {
        project_id: ProjectId,
    },
    WorktreesChanged {
        project_id: ProjectId,
    },
    /// Files or commits in a worktree changed.
    WorktreeChanged {
        project_id: ProjectId,
        worktree_id: WorktreeId,
    },
    ReviewCommentsChanged {
        project_id: ProjectId,
        worktree_id: WorktreeId,
    },
    Session {
        session: AgentSession,
    },
    /// A session's context use or plan limits changed (kept in memory only).
    SessionUsage {
        project_id: ProjectId,
        session_id: SessionId,
        usage: crate::AgentUsage,
    },
    /// A session's tokens since the last reading were recorded.
    UsageRecorded {
        project_id: ProjectId,
        task_id: Option<TaskId>,
        session_id: SessionId,
    },
    /// What pauses agents changed (a plugin set or cleared a hold): in a
    /// project, or (none) a person's everywhere.
    HoldsChanged {
        project_id: Option<ProjectId>,
    },
    SessionRemoved {
        project_id: ProjectId,
        session_id: SessionId,
    },
    Subrun {
        project_id: ProjectId,
        subrun: Subrun,
    },
    Task {
        task: Task,
    },
    TaskRemoved {
        project_id: ProjectId,
        task_id: TaskId,
    },
    TaskActivity {
        project_id: ProjectId,
        event: TaskEvent,
    },
    TaskDocument {
        project_id: ProjectId,
        task_id: TaskId,
        name: String,
        version: i64,
    },
    WorkflowChanged {
        project_id: ProjectId,
    },
    /// An import source was changed or synced.
    ImportsChanged {
        project_id: ProjectId,
    },
    /// A task's review rounds changed: a round was recorded.
    TaskRounds {
        project_id: ProjectId,
        task_id: TaskId,
        /// The round reached the limit and the task went to a person.
        limit_reached: bool,
    },
    /// A task's pull request comments changed: new ones, assessed, decided, replied to.
    TaskPrComments {
        project_id: ProjectId,
        task_id: TaskId,
    },
    /// The project's board assistant changed: its settings or a workflow proposal.
    AssistantChanged {
        project_id: ProjectId,
    },
    /// The library changed: the global one (no project) or a project's.
    LibraryChanged {
        project_id: Option<ProjectId>,
    },
    /// A person answered an agent's question on a task (one event per
    /// question answered).
    QuestionAnswered {
        project_id: ProjectId,
        task_id: TaskId,
        question: String,
        answer: String,
        /// What the agent said about the question, if anything.
        #[ts(optional)]
        #[serde(skip_serializing_if = "Option::is_none")]
        context: Option<String>,
        /// `user:<name>`.
        actor: String,
    },
    /// A long-lived plugin tells its open views that something changed
    /// (`views.changed`); in a project, or everywhere.
    PluginChanged {
        plugin: String,
        #[ts(optional)]
        #[serde(skip_serializing_if = "Option::is_none")]
        project_id: Option<ProjectId>,
        /// What the plugin said (JSON).
        #[ts(type = "unknown")]
        payload: serde_json::Value,
    },
}

impl Event {
    /// Project the event belongs to, for per-project subscriptions.
    pub fn project_id(&self) -> Option<ProjectId> {
        match self {
            Self::ProjectsChanged | Self::RunnersChanged | Self::InboxChanged { .. } => None,
            Self::HoldsChanged { project_id } => *project_id,
            Self::ProjectRemoved { project_id }
            | Self::WorktreesChanged { project_id }
            | Self::WorktreeChanged { project_id, .. }
            | Self::ReviewCommentsChanged { project_id, .. }
            | Self::SessionRemoved { project_id, .. }
            | Self::SessionUsage { project_id, .. }
            | Self::UsageRecorded { project_id, .. }
            | Self::Subrun { project_id, .. }
            | Self::TaskRemoved { project_id, .. }
            | Self::TaskActivity { project_id, .. }
            | Self::TaskDocument { project_id, .. }
            | Self::WorkflowChanged { project_id }
            | Self::ImportsChanged { project_id }
            | Self::TaskRounds { project_id, .. }
            | Self::TaskPrComments { project_id, .. }
            | Self::AssistantChanged { project_id }
            | Self::QuestionAnswered { project_id, .. } => Some(*project_id),
            Self::LibraryChanged { project_id } | Self::PluginChanged { project_id, .. } => *project_id,
            Self::Session { session } => Some(session.project_id),
            Self::Task { task } => Some(task.project_id),
        }
    }
}
