use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{Project, ProjectId, ReviewComment, ReviewCommentId, ReviewReply, SessionId, Worktree, WorktreeId};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::{NewComment, Scope, ThreadActor};

type WorktreePath = Path<(ProjectId, WorktreeId)>;

async fn owned(
    state: &AppState,
    current: &CurrentUser,
    (project, worktree): (ProjectId, WorktreeId),
) -> Result<(Project, Worktree), ApiError> {
    let project = state.projects().get_owned(&current.user, project).await?;
    let wt = state.projects().get_worktree(&project, worktree).await?;
    Ok((project, wt))
}

#[derive(Deserialize)]
pub(super) struct ScopeQuery {
    #[serde(default)]
    scope: Scope,
}

pub(super) async fn changes(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
    Query(q): Query<ScopeQuery>,
) -> Result<Json<crate::services::review::Changes>, ApiError> {
    let (project, wt) = owned(&state, &current, ids).await?;
    Ok(Json(state.reviews().changes(&project, &wt, q.scope).await?))
}

#[derive(Deserialize)]
pub(super) struct DiffQuery {
    #[serde(default)]
    scope: Scope,
    path: String,
    old_path: Option<String>,
    /// One commit's diff instead of the scope's.
    commit: Option<String>,
}

pub(super) async fn diff(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
    Query(q): Query<DiffQuery>,
) -> Result<Json<crate::services::review::FileDiff>, ApiError> {
    let (project, wt) = owned(&state, &current, ids).await?;
    let reviews = state.reviews();
    Ok(Json(match q.commit.as_deref() {
        Some(commit) => reviews.commit_diff(&wt, commit, &q.path, q.old_path.as_deref()).await?,
        None => {
            reviews
                .diff(&project, &wt, q.scope, &q.path, q.old_path.as_deref())
                .await?
        }
    }))
}

pub(super) async fn commit_changes(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((project, worktree, commit)): Path<(ProjectId, WorktreeId, String)>,
) -> Result<Json<Vec<stithy_git::review::FileChange>>, ApiError> {
    let (_, wt) = owned(&state, &current, (project, worktree)).await?;
    Ok(Json(state.reviews().commit_changes(&wt, &commit).await?))
}

pub(super) async fn comment_diff(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((project, worktree, comment)): Path<(ProjectId, WorktreeId, ReviewCommentId)>,
) -> Result<Json<crate::services::review::KeptDiff>, ApiError> {
    let (_, wt) = owned(&state, &current, (project, worktree)).await?;
    Ok(Json(state.reviews().comment_diff(&wt, comment).await?))
}

#[derive(Deserialize)]
pub(super) struct PathQuery {
    #[serde(default)]
    path: String,
}

pub(super) async fn files(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
    Query(q): Query<PathQuery>,
) -> Result<Json<Vec<crate::services::review::DirEntry>>, ApiError> {
    let (_, wt) = owned(&state, &current, ids).await?;
    Ok(Json(state.reviews().list_dir(&wt, &q.path).await?))
}

/// All file paths of the worktree, for the file finder.
pub(super) async fn paths(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
) -> Result<Json<crate::services::review::PathList>, ApiError> {
    let (_, wt) = owned(&state, &current, ids).await?;
    Ok(Json(state.reviews().all_paths(&wt).await?))
}

pub(super) async fn file(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
    Query(q): Query<PathQuery>,
) -> Result<Json<crate::services::review::FileContent>, ApiError> {
    let (_, wt) = owned(&state, &current, ids).await?;
    Ok(Json(state.reviews().read_file(&wt, &q.path).await?))
}

pub(super) async fn comments(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
) -> Result<Json<Vec<ReviewComment>>, ApiError> {
    let (_, wt) = owned(&state, &current, ids).await?;
    Ok(Json(state.reviews().comments_seen_by(&current.user, &wt).await?))
}

pub(super) async fn add_comment(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
    ApiJson(req): ApiJson<NewComment>,
) -> Result<(StatusCode, Json<ReviewComment>), ApiError> {
    let (_, wt) = owned(&state, &current, ids).await?;
    let comment = state.reviews().add_comment(&current.user, &wt, req).await?;
    Ok((StatusCode::CREATED, Json(comment)))
}

#[derive(Deserialize)]
pub(super) struct EditComment {
    body: String,
}

pub(super) async fn edit_comment(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((project, worktree, id)): Path<(ProjectId, WorktreeId, ReviewCommentId)>,
    ApiJson(req): ApiJson<EditComment>,
) -> Result<StatusCode, ApiError> {
    let (_, wt) = owned(&state, &current, (project, worktree)).await?;
    let comment = state.reviews().get_comment(&wt, id).await?;
    if comment.author_id != current.user.id {
        return Err(ApiError::Forbidden("only the author can edit a comment"));
    }
    state.reviews().edit_comment(&wt, &comment, &req.body).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn delete_comment(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((project, worktree, id)): Path<(ProjectId, WorktreeId, ReviewCommentId)>,
) -> Result<StatusCode, ApiError> {
    let (_, wt) = owned(&state, &current, (project, worktree)).await?;
    let comment = state.reviews().get_comment(&wt, id).await?;
    if comment.author_id != current.user.id {
        state.projects().get_managed(&current.user, project).await?;
    }
    state.reviews().delete_comment(&wt, &comment).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct NewReply {
    body: String,
}

/// A person's reply on a comment's thread.
pub(super) async fn reply(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((project, worktree, id)): Path<(ProjectId, WorktreeId, ReviewCommentId)>,
    ApiJson(req): ApiJson<NewReply>,
) -> Result<Json<ReviewReply>, ApiError> {
    let (_, wt) = owned(&state, &current, (project, worktree)).await?;
    let comment = state.reviews().get_comment(&wt, id).await?;
    let reply = state
        .reviews()
        .reply(&wt, &comment, ThreadActor::Person(&current.user), &req.body, None)
        .await?;
    Ok(Json(reply))
}

/// People resolve any thread.
pub(super) async fn resolve(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((project, worktree, id)): Path<(ProjectId, WorktreeId, ReviewCommentId)>,
) -> Result<StatusCode, ApiError> {
    let (_, wt) = owned(&state, &current, (project, worktree)).await?;
    let comment = state.reviews().get_comment(&wt, id).await?;
    state
        .reviews()
        .resolve(&wt, &comment, ThreadActor::Person(&current.user))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn reopen(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((project, worktree, id)): Path<(ProjectId, WorktreeId, ReviewCommentId)>,
) -> Result<StatusCode, ApiError> {
    let (_, wt) = owned(&state, &current, (project, worktree)).await?;
    let comment = state.reviews().get_comment(&wt, id).await?;
    state.reviews().reopen(&wt, &comment).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct Send {
    session_id: SessionId,
}

#[derive(Serialize)]
pub(super) struct Sent {
    sent: usize,
}

pub(super) async fn send(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(ids): WorktreePath,
    ApiJson(req): ApiJson<Send>,
) -> Result<Json<Sent>, ApiError> {
    let (_, wt) = owned(&state, &current, ids).await?;
    let session = state.sessions().get(req.session_id).await?;
    state.sessions().may_type(&current.user, &session)?;
    let sent = state.reviews().send(&current.user, &wt, &session).await?;
    Ok(Json(Sent { sent }))
}

/// Unsent comments per worktree, for the Reviews overview.
pub(super) async fn drafts(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(project): Path<ProjectId>,
) -> Result<Json<HashMap<WorktreeId, i64>>, ApiError> {
    let project = state.projects().get_owned(&current.user, project).await?;
    Ok(Json(
        state
            .reviews()
            .draft_counts(&current.user, &project)
            .await?
            .into_iter()
            .collect(),
    ))
}
