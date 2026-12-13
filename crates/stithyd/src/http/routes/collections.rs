//! Plugin collections: listing, making, connecting to a remote, removing.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{AgentSession, HarnessId, PluginCollectionId, ProjectId, UserGroupId};
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, AppState};
use crate::services::collections::CollectionView;

pub(super) async fn list(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<CollectionView>>, ApiError> {
    Ok(Json(state.collections().list(&current.user).await?))
}

pub(super) async fn get(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<PluginCollectionId>,
) -> Result<Json<CollectionView>, ApiError> {
    let c = state.collections().get(&current.user, id).await?;
    Ok(Json(state.collections().view(&current.user, c).await?))
}

/// A new collection: for the person alone, or shared with everyone, a group
/// or a project's members.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "NewPluginCollection")]
pub struct NewCollection {
    pub name: String,
    #[serde(default)]
    pub only_me: bool,
    #[serde(default)]
    #[ts(optional)]
    pub group: Option<UserGroupId>,
    #[serde(default)]
    #[ts(optional)]
    pub project: Option<ProjectId>,
}

pub(super) async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(body): Json<NewCollection>,
) -> Result<(StatusCode, Json<CollectionView>), ApiError> {
    let c = state
        .collections()
        .create(&current.user, &body.name, body.only_me, body.group, body.project)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(state.collections().view(&current.user, c).await?),
    ))
}

#[derive(Debug, Deserialize, TS)]
#[ts(rename = "CollectionRemote")]
pub struct Remote {
    pub url: String,
}

pub(super) async fn connect(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<PluginCollectionId>,
    Json(body): Json<Remote>,
) -> Result<Json<CollectionView>, ApiError> {
    let c = state.collections().connect(&current.user, id, &body.url).await?;
    // What it has released shows in the marketplace at once.
    state.collections().sync(state.sessions(), &c).await?;
    state.collections().publish_catalogs(state.plugins()).await;
    Ok(Json(state.collections().view(&current.user, c).await?))
}

pub(super) async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<PluginCollectionId>,
) -> Result<StatusCode, ApiError> {
    let c = state.collections().get_managed(&current.user, id).await?;
    if let Some(project) = state
        .store()
        .projects()
        .get(c.project_id)
        .await
        .map_err(crate::services::ServiceError::from)?
    {
        let (sessions, _) = state.sessions().list(&project).await?;
        state.sessions().delete_all(&current.user, &sessions).await?;
    }
    state.collections().remove(&c).await?;
    state.collections().publish_catalogs(state.plugins()).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, TS)]
#[ts(rename = "NewCollectionPlugin")]
pub struct NewPlugin {
    pub name: String,
    /// What it does, in a sentence (its manifest's description).
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
}

/// A plugin just made: its id, and the project its sessions belong to.
#[derive(Debug, Serialize, TS)]
pub struct MadePlugin {
    pub id: String,
    pub project_id: ProjectId,
}

pub(super) async fn new_plugin(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<PluginCollectionId>,
    Json(body): Json<NewPlugin>,
) -> Result<(StatusCode, Json<MadePlugin>), ApiError> {
    let c = state.collections().get(&current.user, id).await?;
    let (plugin, _) = state
        .collections()
        .new_plugin(&current.user, &c, &body.name, body.description.as_deref())
        .await?;
    let dev = state.collections().start_developing(&current.user, &c, &plugin).await?;
    state.collections().run_working_copy(state.plugins(), dev).await;
    Ok((
        StatusCode::CREATED,
        Json(MadePlugin {
            id: plugin,
            project_id: c.project_id,
        }),
    ))
}

/// A plugin's development sessions, everyone's, newest first; with the
/// project they belong to (the collection's).
#[derive(Debug, Serialize, TS)]
pub struct PluginSessions {
    pub project_id: ProjectId,
    pub sessions: Vec<AgentSession>,
}

pub(super) async fn sessions(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, plugin)): Path<(PluginCollectionId, String)>,
) -> Result<Json<PluginSessions>, ApiError> {
    let c = state.collections().get(&current.user, id).await?;
    let project = state.projects().get_owned(&current.user, c.project_id).await?;
    let (all, _) = state.sessions().list(&project).await?;
    let mut sessions: Vec<AgentSession> = all
        .into_iter()
        .filter(|s| s.plugin_id.as_deref() == Some(plugin.as_str()))
        .collect();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.created_at));
    Ok(Json(PluginSessions {
        project_id: c.project_id,
        sessions,
    }))
}

#[derive(Debug, Deserialize, TS)]
#[ts(rename = "StartPluginSession")]
pub struct StartSession {
    pub harness: HarnessId,
    #[serde(default)]
    #[ts(optional)]
    pub prompt: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub model: Option<String>,
}

/// Starts a session that develops `plugin`, in the person's worktree for it.
pub(super) async fn start_session(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, plugin)): Path<(PluginCollectionId, String)>,
    Json(req): Json<StartSession>,
) -> Result<(StatusCode, Json<AgentSession>), ApiError> {
    let c = state.collections().get(&current.user, id).await?;
    let session = state
        .collections()
        .start_session(
            state.sessions(),
            state.plugins(),
            &current.user,
            &c,
            &plugin,
            req.harness,
            req.prompt,
            req.model,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(session)))
}

/// Shows the person their working copy of the plugin instead of the
/// installed version, or (`DELETE`) the installed version again.
pub(super) async fn develop(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, plugin)): Path<(PluginCollectionId, String)>,
) -> Result<StatusCode, ApiError> {
    let c = state.collections().get(&current.user, id).await?;
    let repo_dir = state.collections().dev_worktree(&current.user, &c, &plugin).await?.path;
    if !repo_dir.join(&plugin).join("stithy-plugin.toml").is_file() {
        return Err(ApiError::NotFound);
    }
    let dev = state.collections().start_developing(&current.user, &c, &plugin).await?;
    state.collections().run_working_copy(state.plugins(), dev).await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn stop_developing(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, plugin)): Path<(PluginCollectionId, String)>,
) -> Result<StatusCode, ApiError> {
    state.collections().get(&current.user, id).await?;
    state.collections().stop_developing(current.user.id, &plugin).await?;
    state.plugins().stop_dev(current.user.id, &plugin);
    Ok(StatusCode::NO_CONTENT)
}

/// Installs the person's working copy for everyone, again whenever it
/// changes: for plugins only the server can run. Plugin managers only.
pub(super) async fn try_on_server(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, plugin)): Path<(PluginCollectionId, String)>,
) -> Result<Json<stithy_core::plugin::PluginInfo>, ApiError> {
    super::plugins::manager(&state, &current).await?;
    let c = state.collections().get(&current.user, id).await?;
    let info = state
        .collections()
        .try_on_server(state.plugins(), &current.user, &c, &plugin)
        .await?;
    Ok(Json(info))
}

pub(super) async fn stop_trying(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, plugin)): Path<(PluginCollectionId, String)>,
) -> Result<StatusCode, ApiError> {
    super::plugins::manager(&state, &current).await?;
    state.collections().get(&current.user, id).await?;
    state.collections().stop_trying(&plugin).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Releases the person's working copy of the plugin: main, a tag and the
/// collection's catalog, pushed; what is installed of it here is updated.
pub(super) async fn release(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, plugin)): Path<(PluginCollectionId, String)>,
    Json(body): Json<crate::services::collections::release::Release>,
) -> Result<Json<crate::services::collections::release::Released>, ApiError> {
    let c = state.collections().get(&current.user, id).await?;
    let manager = super::own_plugins::may_manage(&state, &current.user).await;
    let released = state
        .collections()
        .release(
            state.sessions(),
            state.plugins(),
            &current.user,
            manager,
            &c,
            &plugin,
            &body,
        )
        .await?;
    state.collections().publish_catalogs(state.plugins()).await;
    Ok(Json(released))
}
