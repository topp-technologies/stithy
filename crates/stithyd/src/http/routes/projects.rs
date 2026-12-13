use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{Project, ProjectId, ProjectSandbox, Worktree, WorktreeId};
use stithy_store::ProjectEvent;
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::{DirListing, ProjectView, WorktreeView};

pub(super) async fn sandbox(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<ProjectSandbox>, ApiError> {
    Ok(Json(state.projects().sandbox(&current.user, id).await?))
}

pub(super) async fn set_sandbox(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(sandbox): ApiJson<ProjectSandbox>,
) -> Result<Json<ProjectSandbox>, ApiError> {
    Ok(Json(state.projects().set_sandbox(&current.user, id, sandbox).await?))
}

pub(super) async fn list(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<ProjectView>>, ApiError> {
    Ok(Json(state.projects().list_with_roles(&current.user).await?))
}

#[derive(Serialize, TS)]
#[ts(rename = "ProjectOverview")]
pub(super) struct Overview {
    projects: Vec<ProjectStats>,
    /// The newest task activity across the projects, newest first: more than the
    /// page shows, which leaves out the steps that say little.
    activity: Vec<ProjectEvent>,
}

#[derive(Serialize, TS)]
pub(super) struct ProjectStats {
    project_id: ProjectId,
    /// The tasks of all its workflows by where they are: Backlog (a workflow's first column),
    /// In progress, Done (its last), as the board shows them across workflows.
    states: Vec<StateCount>,
    tasks: usize,
    worktrees: usize,
}

#[derive(Serialize, TS)]
pub(super) struct StateCount {
    id: String,
    name: String,
    count: usize,
}

/// Task counts per state, worktrees and recent activity of the user's
/// projects, for the projects page.
pub(super) async fn overview(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Overview>, ApiError> {
    let projects = state.projects().list(&current.user).await?;
    let mut stats = Vec::with_capacity(projects.len());
    for p in &projects {
        let workflows = state.tasks().workflows(p.id).await?;
        let default = workflows.iter().find(|w| w.is_default).or(workflows.first());
        let tasks = state.store().tasks().list_for_project(p.id).await?;
        // 0 backlog, 1 in progress, 2 done, by the task's own workflow.
        let mut counts = [0usize; 3];
        for t in &tasks {
            let flow = t
                .workflow_id
                .and_then(|id| workflows.iter().find(|w| w.id == id))
                .or(default)
                .map(|w| &w.workflow);
            let Some(flow) = flow else { continue };
            let at = if t.state == flow.initial {
                0
            } else if flow.states.last().is_some_and(|s| s.id == t.state) {
                2
            } else {
                1
            };
            counts[at] += 1;
        }
        let states = [("backlog", "Backlog"), ("active", "In progress"), ("done", "Done")]
            .iter()
            .zip(counts)
            .map(|((id, name), count)| StateCount {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                count,
            })
            .collect();
        stats.push(ProjectStats {
            project_id: p.id,
            states,
            tasks: tasks.len(),
            worktrees: state.store().worktrees().list_for_project(p.id).await?.len(),
        });
    }
    let ids: Vec<ProjectId> = projects.iter().map(|p| p.id).collect();
    let activity = state.store().tasks().recent_events(&ids, 40).await?;
    Ok(Json(Overview {
        projects: stats,
        activity,
    }))
}

#[derive(Deserialize)]
pub(super) struct AddProject {
    path: PathBuf,
}

pub(super) async fn add(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<AddProject>,
) -> Result<(StatusCode, Json<Project>), ApiError> {
    // Like browsing for one: projects are folders on the server.
    if !current.user.is_admin {
        return Err(ApiError::Forbidden("only admins can add projects"));
    }
    Ok((
        StatusCode::CREATED,
        Json(state.projects().add(&current.user, &req.path).await?),
    ))
}

pub(super) async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<StatusCode, ApiError> {
    // Its tasks and sessions go with it; running agents are stopped first.
    // Files and worktrees on disk stay.
    let project = state.projects().get_managed(&current.user, id).await?;
    let (sessions, _) = state.sessions().list(&project).await?;
    state.sessions().delete_all(&current.user, &sessions).await?;
    state.projects().remove(&project).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct DirQuery {
    path: Option<PathBuf>,
}

pub(super) async fn list_dirs(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(q): Query<DirQuery>,
) -> Result<Json<DirListing>, ApiError> {
    // Browsing the server's filesystem is an admin capability.
    if !current.user.is_admin {
        return Err(ApiError::Forbidden("only admins can browse the filesystem"));
    }
    let taken: Vec<PathBuf> = state
        .projects()
        .list(&current.user)
        .await?
        .into_iter()
        .map(|p| p.path)
        .collect();
    Ok(Json(state.projects().list_dirs(q.path.as_deref(), &taken).await?))
}

pub(super) async fn worktrees(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<Vec<WorktreeView>>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    Ok(Json(state.projects().worktrees(&project).await?))
}

pub(super) async fn sync_worktrees(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<Vec<WorktreeView>>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    state.projects().sync_worktrees(&project).await?;
    Ok(Json(state.projects().worktrees(&project).await?))
}

#[derive(Deserialize)]
pub(super) struct CreateWorktree {
    name: String,
    branch: Option<String>,
    base: Option<String>,
}

pub(super) async fn create_worktree(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<CreateWorktree>,
) -> Result<(StatusCode, Json<Worktree>), ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let wt = state
        .projects()
        .create_worktree(&project, &req.name, req.branch.as_deref(), req.base.as_deref())
        .await?;
    Ok((StatusCode::CREATED, Json(wt)))
}

#[derive(Deserialize)]
pub(super) struct RemoveQuery {
    #[serde(default)]
    force: bool,
    /// Deletes its branch too (asked for in the dialog; never by default).
    #[serde(default)]
    delete_branch: bool,
}

pub(super) async fn remove_worktree(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, wt)): Path<(ProjectId, WorktreeId)>,
    Query(q): Query<RemoveQuery>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let wt = state.projects().get_worktree(&project, wt).await?;
    state.projects().remove_worktree(&project, &wt, q.force).await?;
    if q.delete_branch {
        state.projects().delete_worktree_branch(&project, &wt).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
