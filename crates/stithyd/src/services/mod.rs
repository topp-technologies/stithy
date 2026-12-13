//! Application logic between the HTTP layer and the store/terminal/git crates.

pub mod acp_agents;
pub mod agent_tools;
mod assistant;
pub mod avatars;
pub mod catalog_items;
pub mod catalogs;
pub mod channels;
pub mod collections;
pub mod email;
mod events;
pub mod flows;
pub mod harnesses;
pub mod holds;
mod imports;
pub mod labels;
mod library;
mod notify;
pub mod places;
pub mod plugins;
mod presence;
mod profiles;
mod projects;
mod pull_requests;
mod push;
pub mod reach;
pub mod review;
pub mod sealed;
mod secrets;
mod sessions;
pub mod snapshots;
pub mod steps;
pub mod story;
mod tasks;
pub mod templates;
mod terminals;
pub mod trackers;
mod transcripts;
pub mod tutorial;
mod uploads;
pub mod watcher;
pub mod workflow;

pub use agent_tools::AgentTools;
pub(crate) use assistant::COULD_NOT_START;
pub use assistant::{Answer, AssistantService, QuestionAnswer, TaskAssistantView, board_worktree};
pub use events::EventBus;
pub use imports::{
    HeldValue, ImportService, PageSiteInput, PageSiteView, PageSites, PagesProvider, PersonMapping, SourceInput,
    Suggestion, Unserved, Upstream, WebhookSeen,
};
pub use library::{LibraryInput, LibraryItemView, LibraryService};
pub use notify::{ChannelSent, Need, Notice, NotifyService};
pub use presence::{Page, Presence};
pub use profiles::ProfileService;
pub use projects::{DirListing, ProjectService, ProjectView, WorktreeView, slugify};
pub use pull_requests::{Assessment, CommentDecision, OpenRequest, PullRequestService};
pub use push::{NewSubscription, PushService};
pub use review::{AgentComment, NewComment, ReviewService, Scope, ThreadActor};
pub use secrets::SecretBox;
pub use sessions::{Attachment, Chat, NewSession, SandboxSettings, SessionManager, SessionTransition};
pub use snapshots::SnapshotService;
pub use tasks::{PlaceChange, PlaceUsage, SessionUsage, TaskService, TaskSignal, TaskUsage, task_slug};
pub use terminals::TerminalService;
pub use uploads::{TaskFileView, UploadService, UploadView};
pub use workflow::{AgentChoice, AgentOverride, Origin, RoundView, WorkflowEngine, WorktreeChoice};

/// Errors the HTTP layer maps to responses.
#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("not allowed")]
    Forbidden,
    /// Not allowed, with the reason.
    #[error("{0}")]
    Denied(String),
    /// The target state's gates refused a move: the task stays.
    #[error("{}", .0.message())]
    Refused(Box<stithy_core::flow::MoveRefusal>),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<stithy_store::StoreError> for ServiceError {
    fn from(e: stithy_store::StoreError) -> Self {
        match e {
            stithy_store::StoreError::Conflict => Self::Conflict("already exists".into()),
            other => Self::Internal(other.into()),
        }
    }
}

impl From<stithy_git::GitError> for ServiceError {
    fn from(e: stithy_git::GitError) -> Self {
        match e {
            stithy_git::GitError::NotARepository(p) => {
                Self::Invalid(format!("{} is not a git repository", p.display()))
            }
            stithy_git::GitError::Failed { stderr, .. } => Self::Invalid(stderr),
            other => Self::Internal(other.into()),
        }
    }
}

impl From<stithy_core::RunnerError> for ServiceError {
    fn from(e: stithy_core::RunnerError) -> Self {
        match e {
            stithy_core::RunnerError::Invalid(m) => Self::Invalid(m),
            stithy_core::RunnerError::Conflict(m) => Self::Conflict(m),
            stithy_core::RunnerError::Failed(e) => Self::Internal(e),
        }
    }
}

pub type ServiceResult<T> = Result<T, ServiceError>;
