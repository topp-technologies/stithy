//! The assistant: its settings, its conversation on the board and on a
//! task, the workflow change it proposed, and the friction behind a review.
//! A conversation itself is the session's chat (`/sessions/{id}/chat`).

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{
    AgentSession, AssistantSettings, ProjectId, TaskId, UploadId, Workflow, WorkflowId, WorkflowProposal,
};
use ts_rs::TS;

use super::tasks::owned_task;
use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::TaskAssistantView;

#[derive(Serialize, TS)]
pub(super) struct AssistantView {
    settings: AssistantSettings,
    /// The latest conversation, running or not.
    session: Option<AgentSession>,
    proposal: Option<WorkflowProposal>,
    /// What it proposed from the marketplace.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    market_proposal: Option<stithy_core::MarketplaceProposal>,
    /// The user may change the settings and apply proposals.
    can_manage: bool,
}

pub(super) async fn get(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<AssistantView>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let assistant = state.assistant();
    Ok(Json(AssistantView {
        settings: assistant.settings(&project).await?,
        session: assistant.current(&project).await?,
        proposal: assistant.proposal(&project).await?,
        market_proposal: assistant.market_proposal(&project).await?,
        can_manage: state.projects().can_manage(&current.user, project.id).await?,
    }))
}

pub(super) async fn set_settings(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(settings): ApiJson<AssistantSettings>,
) -> Result<Json<AssistantSettings>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    Ok(Json(
        state
            .assistant()
            .set_settings(&current.user, &project, settings)
            .await?,
    ))
}

#[derive(Deserialize, TS)]
pub(super) struct StartAssistant {
    /// The first message; none to start without one.
    text: Option<String>,
    #[serde(default)]
    attachments: Vec<UploadId>,
}

/// Starts a new conversation (stopping the running one).
pub(super) async fn start(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<StartAssistant>,
) -> Result<(StatusCode, Json<AgentSession>), ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let attachments = state
        .uploads()
        .attachments(&current.user, project.id, &req.attachments)
        .await?;
    let session = state
        .assistant()
        .start(&current.user, &project, req.text, attachments)
        .await?;
    state.uploads().sent(&current.user, &req.attachments).await;
    Ok((StatusCode::CREATED, Json(session)))
}

/// What the user applies of a proposed workflow change: as proposed (no
/// body), or as they changed it in the editor first (`workflow`).
#[derive(Deserialize, TS)]
pub(super) struct ApplyProposal {
    #[ts(optional)]
    workflow: Option<Workflow>,
}

pub(super) async fn apply(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    body: axum::body::Bytes,
) -> Result<Json<Workflow>, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    let edited = if body.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        serde_json::from_slice::<ApplyProposal>(&body)
            .map_err(|e| ApiError::BadRequest(format!("not a workflow: {e}")))?
            .workflow
    };
    Ok(Json(state.assistant().apply(&current.user, &project, edited).await?))
}

pub(super) async fn discard(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    state.assistant().discard(&project).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, TS)]
pub(super) struct ProposalReply {
    text: String,
}

/// Answers the waiting workflow change: the assistant revises it.
pub(super) async fn reply(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<ProposalReply>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    state.assistant().reply(&project, &req.text).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct UsageQuery {
    /// What it is summed by.
    by: stithy_store::UsageBy,
    /// Which workflow's tasks (with what was used outside tasks); none: all.
    workflow: Option<WorkflowId>,
    /// One task's.
    task: Option<stithy_core::TaskId>,
    /// From when (seconds); none: the last 30 days.
    since: Option<i64>,
    /// Until when (seconds, not included); none: now.
    until: Option<i64>,
}

/// What a project's agents used, summed by one thing.
#[derive(Serialize, TS)]
pub(super) struct UsageGroup {
    /// The place (`state` or `state:stage`), task, session, person, model or
    /// workflow id, or the day's first second (UTC); null outside tasks or
    /// when unknown.
    pub key: Option<String>,
    pub usage: stithy_core::TokenUsage,
}

/// What agents used in a project, by place, task, session, person, model,
/// workflow or day (the Usage plugin and Workflow health read it).
pub(super) async fn usage(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    Query(q): Query<UsageQuery>,
) -> Result<Json<Vec<UsageGroup>>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let filter = stithy_store::UsageFilter {
        since: q.since.unwrap_or_else(|| stithy_core::now_unix() - 30 * 86_400),
        until: q.until,
        workflow: q.workflow,
        task: q.task,
    };
    let sums = state
        .store()
        .usage()
        .grouped(project.id, q.by, &filter)
        .await
        .map_err(crate::services::ServiceError::from)?;
    Ok(Json(
        sums.into_iter()
            .map(|s| UsageGroup {
                key: s.key,
                usage: s.usage,
            })
            .collect(),
    ))
}

#[derive(Deserialize, TS)]
pub(super) struct ProposeWorkflow {
    /// The workflow it changes; none: the default (ignored with `new`).
    workflow_id: Option<WorkflowId>,
    /// A workflow to add instead.
    #[serde(default)]
    new: bool,
    workflow: stithy_core::Workflow,
    summary: String,
    #[serde(default)]
    changes: Vec<stithy_core::ProposedChange>,
    /// The plugin's agent that proposes it: replies go to it.
    session_id: Option<stithy_core::SessionId>,
}

/// A plugin's agent proposes a workflow change (`workflows.propose`): kept
/// as the project's proposal, for a person who may change the workflow.
pub(super) async fn propose_workflow(
    State(state): State<AppState>,
    current: CurrentUser,
    by: Option<axum::Extension<crate::http::session::ByPlugin>>,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<ProposeWorkflow>,
) -> Result<StatusCode, ApiError> {
    let Some(axum::Extension(crate::http::session::ByPlugin(plugin))) = by else {
        return Err(ApiError::Forbidden("only a plugin proposes workflow changes here"));
    };
    let project = state.projects().get_owned(&current.user, id).await?;
    let session = match req.session_id {
        Some(sid) => {
            let session = state.sessions().get(sid).await?;
            if session.project_id != project.id {
                return Err(crate::services::ServiceError::Invalid("that agent isn't in this project".into()).into());
            }
            Some(session.id)
        }
        None => None,
    };
    state
        .assistant()
        .propose_for(
            &project,
            session,
            Some(plugin),
            req.workflow_id,
            req.new,
            req.workflow,
            &req.summary,
            req.changes,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn on_task(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<TaskAssistantView>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.assistant().task_view(&task).await?))
}

#[derive(Deserialize, TS)]
pub(super) struct TaskAssistantMessage {
    text: String,
    #[serde(default)]
    attachments: Vec<UploadId>,
}

/// Writes to the assistant on a task, starting or resuming it as needed.
pub(super) async fn task_message(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<TaskAssistantMessage>,
) -> Result<Json<TaskAssistantView>, ApiError> {
    let (task, project) = owned_task(&state, &current, id).await?;
    let attachments = state
        .uploads()
        .attachments(&current.user, project.id, &req.attachments)
        .await?;
    let view = state.assistant().task_message(&task, &req.text, attachments).await?;
    state.uploads().sent(&current.user, &req.attachments).await;
    Ok(Json(view))
}

/// Ends the assistant's conversation on a task and starts a new one.
pub(super) async fn task_restart(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<TaskAssistantView>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.assistant().new_task_conversation(&task).await?))
}

#[derive(Deserialize, TS)]
pub struct MarketProposalClose {
    /// The person took it (installed or added it); else dismissed.
    #[serde(default)]
    pub taken: bool,
}

/// The person is done with what the assistant proposed from the marketplace.
pub(super) async fn close_market_proposal(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<MarketProposalClose>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    state.assistant().close_market_proposal(&project, req.taken).await?;
    Ok(StatusCode::NO_CONTENT)
}
