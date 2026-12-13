//! Domain types shared by all Stithy crates.

pub mod acp;
pub mod acp_agent;
pub mod assistant;
pub mod bridge;
pub mod catalog;
pub mod chat;
pub mod collection;
pub mod command;
pub mod condition;
pub mod event;
pub mod fence;
pub mod flow;
pub mod harness;
pub mod id;
pub mod import;
pub mod labels;
pub mod library;
pub mod notify;
pub mod paths;
pub mod plugin;
pub mod prices;
pub mod profile;
pub mod project;
#[cfg(feature = "pty")]
pub mod pty;
pub mod pull_request;
pub mod readonly;
pub mod review;
pub mod round;
pub mod runner;
pub mod sandbox;
pub mod schedule;
pub mod session;
pub mod story;
pub mod task;
pub mod terminal;
pub mod usage;
pub mod user;
pub mod workflow;

pub use assistant::{ASSISTANT_ROLE, AssistantSettings, MarketplaceProposal, ProposedChange, WorkflowProposal};
pub use chat::{ChatImage, ChatItem, ImageData, ModelInfo};
pub use collection::{PluginCollection, PluginDev, PluginTrial};
pub use command::{CommandRun, CommandRunState, TaskTerminal};
pub use condition::{Outcome, Test};
pub use event::Event;
pub use harness::{
    AgentSignal, AgentUsage, Capability, FlagSpec, HarnessAdapter, HarnessAsset, HarnessCatalog, HarnessDescriptor,
    HarnessInfo, HookContext, LaunchKit, LaunchMode, LaunchRequest, LaunchSpec, LearnedHarness, ModeSpec, ModeSwitch,
    PermissionAnswer, READ_ONLY_ENV, Transport, UsageLimit, acp_modes, acp_permission, acp_read_only_refuses,
    chat_mode, fit_acp, program_version,
};
pub use id::{
    CommandRunId, DocumentId, FlowRunId, FlowStepId, ImportSourceId, LibraryItemId, OutputId, PageSiteId,
    PluginCollectionId, PrCommentId, ProfileId, ProjectId, ReviewCommentId, ReviewReplyId, RoundId, RunnerId,
    SessionId, SnapshotId, SubrunId, TaskEventId, TaskId, TaskLinkId, TaskTerminalId, TemplateId, UploadId,
    UserGroupId, WorkflowId, WorktreeId,
};
pub use import::{
    Credentials, ExternalComment, ExternalItem, ExternalLink, ExternalPerson, FilterChoice, FilterField, FormField,
    ImportOptions, ImportPerson, ImportSource, Importer, IssueImport, LabelRename, LinkKind, MatchedBy, PagesInfo,
    RuleField, SitePage, SyncedField, TaskComment, TaskLink, TrackerInfo, WebhookDelivery, WebhookOutcome,
    WorkflowRule, bitbucket_repo, map_labels, repo_path, workflow_for_item,
};
pub use labels::{Label, ModelLocation};
pub use library::{Access, AgentSpec, LibraryItem, SessionKit, SubagentDef};
pub use notify::{ChannelPrefs, NeedKind, NeedKinds, NotificationPrefs, ProjectNotify, clean_email};
pub use profile::{Profile, ProfileSpec};
pub use project::{Project, ProjectRole, Worktree};
pub use pull_request::{
    CheckState, Checks, CommentAction, FailedCheck, ForgeComment, NewPullRequest, OwnedReplyTo, PrComment, PrEvent,
    PullRequestActivity, ReplyTo, ReviewVerdict, pull_request_number,
};
pub use review::{Anchor, DiffSide, ReplyKind, ReviewComment, ReviewReply, anchor};
pub use round::TaskRound;
pub use runner::{
    AccountEnv, AccountIo, CommandJob, CommandOutput, ConversationPipe, GitOp, Identity, JobOutput, Launch,
    LaunchAsset, MAX_ATTACHMENT_BYTES, MAX_READ_BYTES, ProgramOutput, ProgramRun, Runner, RunnerError, RunnerResult,
    RunnerSetup, ShellLaunch, Transcript, TranscriptQuery, check_attachment_name, shared_env_var,
};
pub use sandbox::{ProjectSandbox, SandboxPaths, SandboxPolicy, SandboxSpec, SandboxStatus, Unsandboxed, sandbox_args};
pub use schedule::Schedule;
pub use session::{
    AgentSession, HarnessId, Relation, SHELL_EXIT_LINE, SessionExit, SessionState, Subrun, exit_wrapper, parse_exit,
    shell_exit_wrapper, shell_exited,
};
pub use story::{OutputKind, SnapshotReason, Story, StoryEntry, StoryKind, StoryRefs, TaskOutput, TaskSnapshot};
pub use task::{
    MAX_QUESTION_OPTIONS, MAX_QUESTIONS, Question, QuestionOption, Task, TaskDocument, TaskEvent, TaskEventKind,
    TaskQuestion,
};
pub use terminal::{Key, TerminalAttachment, TerminalHost, shell_join};
pub use usage::{ModelUsage, TokenUsage};
pub use user::{User, UserId, Username, UsernameError, clean_display_name};
pub use workflow::{
    ANY_STATE, Block, BlockFragment, BlockInfo, BlockIssue, BlockResult, BranchEvent, Choice, Composition,
    DECIDER_ROLE, Edge, FinishChoice, InputSpec, Node, Origin, Placed, Placement, PlacementKind, PlanChoice, PressedBy,
    ProjectWorkflow, ReviewChoice, Step, TaskButton, Trigger, Verdict, Workflow, WorkflowError, WorkflowState,
    place_key,
};

/// Current unix time in seconds, the timestamp format used throughout the store.
pub fn now_unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}
