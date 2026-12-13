//! Installed plugins (the marketplace's Installed and a plugin's page): installing a package, granting what it asks, turning it on or off and for which
//! projects, its log, removing it: the plugin managers (the admins, and
//! whom the plugin policy names).
//! Views and their bridge: anyone they show to.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse as _;
use serde::{Deserialize, Serialize};
use stithy_core::ProjectId;
use stithy_core::plugin::{Permissions, PluginInfo, PluginLogLine};
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};

/// The largest package that can be uploaded.
pub(crate) const MAX_PACKAGE: usize = 32 << 20;

/// Only the plugin managers.
pub async fn manager(state: &AppState, current: &CurrentUser) -> Result<(), ApiError> {
    if super::own_plugins::may_manage(state, &current.user).await {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "only the plugin managers manage plugins for everyone",
        ))
    }
}

/// What the person may do with plugins.
#[derive(Serialize, TS)]
pub struct PluginAccess {
    /// Install plugins for everyone, allow what they ask, choose where they're used.
    pub manage: bool,
}

pub(super) async fn access(State(state): State<AppState>, current: CurrentUser) -> Json<PluginAccess> {
    Json(PluginAccess {
        manage: super::own_plugins::may_manage(&state, &current.user).await,
    })
}

pub(super) async fn list(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<PluginInfo>>, ApiError> {
    manager(&state, &current).await?;
    Ok(Json(state.plugins().list().await?))
}

/// The body is the `.stithy` package itself.
pub(super) async fn install(
    State(state): State<AppState>,
    current: CurrentUser,
    body: Bytes,
) -> Result<(StatusCode, Json<PluginInfo>), ApiError> {
    manager(&state, &current).await?;
    let info = state
        .plugins()
        .install(&body, &format!("user:{}", current.user.username))
        .await?;
    state
        .plugins()
        .record_grant(
            &info.manifest.id,
            Some(current.user.id),
            format!("Added {} {} for everyone", info.manifest.name, info.manifest.version),
        )
        .await;
    Ok((StatusCode::CREATED, Json(info)))
}

/// What a grant allows, in short: "tasks.read, reach deploy.internal, keep 64 KiB".
pub fn grant_words(p: &Permissions) -> String {
    let mut parts: Vec<String> = p.api.iter().map(|s| s.as_str().to_owned()).collect();
    parts.extend(p.http.iter().map(|h| format!("reach {h}")));
    if p.private_network {
        parts.push("private networks".into());
    }
    if p.storage_kib > 0 {
        parts.push(format!("keep {} KiB", p.storage_kib));
    }
    parts.extend(p.programs.iter().map(|x| format!("run {x}")));
    parts.extend(p.files.iter().map(|f| format!("files {f}")));
    if parts.is_empty() {
        "nothing outside itself".into()
    } else {
        parts.join(", ")
    }
}

pub(super) async fn grant(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(granted): ApiJson<Permissions>,
) -> Result<Json<PluginInfo>, ApiError> {
    manager(&state, &current).await?;
    let info = state.plugins().grant(&id, &granted).await?;
    state
        .plugins()
        .record_grant(
            &id,
            Some(current.user.id),
            format!("Allowed it: {}", grant_words(&info.granted)),
        )
        .await;
    Ok(Json(info))
}

#[derive(Deserialize)]
pub(super) struct Enabled {
    enabled: bool,
}

/// Turns it on (a stopped one restarts) or off.
pub(super) async fn enable(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(req): ApiJson<Enabled>,
) -> Result<Json<PluginInfo>, ApiError> {
    manager(&state, &current).await?;
    let info = state.plugins().set_enabled(&id, req.enabled).await?;
    let what = if req.enabled { "Turned it on" } else { "Turned it off" };
    state
        .plugins()
        .record_grant(&id, Some(current.user.id), what.into())
        .await;
    Ok(Json(info))
}

#[derive(Deserialize)]
pub(super) struct Projects {
    /// None: every project.
    projects: Option<Vec<ProjectId>>,
}

pub(super) async fn projects(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(req): ApiJson<Projects>,
) -> Result<Json<PluginInfo>, ApiError> {
    manager(&state, &current).await?;
    let what = match &req.projects {
        None => "Used it in every project".to_owned(),
        Some(p) => format!("Used it in {} project(s)", p.len()),
    };
    let info = state.plugins().set_projects(&id, req.projects).await?;
    state.plugins().record_grant(&id, Some(current.user.id), what).await;
    Ok(Json(info))
}

pub(super) async fn log(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<PluginLogLine>>, ApiError> {
    manager(&state, &current).await?;
    Ok(Json(state.plugins().log(&id, 200).await?))
}

#[derive(Deserialize, TS)]
pub struct RemoveQuery {
    /// What it kept goes too; else it has it back when installed again.
    #[serde(default)]
    pub delete_data: bool,
}

/// What removing it breaks, before it is removed.
pub(super) async fn removal(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<stithy_core::plugin::RemovalReport>, ApiError> {
    manager(&state, &current).await?;
    Ok(Json(state.plugins().removal_report(&id).await?))
}

pub(super) async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Query(q): Query<RemoveQuery>,
) -> Result<StatusCode, ApiError> {
    manager(&state, &current).await?;
    state.plugins().remove_with(&id, q.delete_data).await?;
    if !q.delete_data {
        state
            .plugins()
            .record_grant(&id, Some(current.user.id), "Removed it, keeping its data".into())
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// How many of the projects' connections to a tracker fail to sync.
#[derive(Serialize, TS)]
pub struct TrackerFailing {
    /// The tracker (`github`, `jira`…): the plugin's `tracker`.
    pub tracker: String,
    pub connections: u32,
}

/// A call a plugin's view makes through the page's bridge: a request to
/// Stithy's API, made as the person viewing it.
#[derive(Deserialize, TS)]
pub(super) struct BridgeCall {
    /// The project the view shows; what the call reaches must be its. None:
    /// a page outside projects (`home`, `settings`), which reaches what the
    /// person may see.
    #[serde(default)]
    #[ts(optional)]
    project: Option<ProjectId>,
    /// `GET`, `POST`, `PUT`, `PATCH` or `DELETE`.
    method: String,
    /// The API's path without `/api`, with its query: `/tasks/<id>`,
    /// `/projects/<id>/board?workflow=<id>`.
    path: String,
    #[serde(default)]
    #[ts(optional, type = "unknown")]
    body: Option<serde_json::Value>,
}

/// What a path of the API belongs to, to check it is the view's project's.
enum Owner {
    Project(ProjectId),
    Task(stithy_core::TaskId),
    Session(stithy_core::SessionId),
    /// Not one project's (the people, the harnesses).
    None,
}

/// The scope a view needs for a request to the API, and what it belongs
/// to; none: views can't make it (settings, plugins, accounts, terminals,
/// the assistant).
fn bridge_scope(method: &axum::http::Method, path: &str) -> Option<(stithy_core::plugin::ApiScope, Owner)> {
    use stithy_core::plugin::ApiScope::*;

    let read = method == axum::http::Method::GET;
    let seg: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match seg.as_slice() {
        ["projects", project, rest @ ..] => {
            let owner = Owner::Project(project.parse().ok()?);
            let scope = match rest {
                ["board"] | ["tasks"] | ["workflow"] | ["workflows"] if read => TasksRead,
                ["tasks"] | ["labels", "remove"] => TasksWrite,
                ["workflow"]
                | ["workflows"]
                | ["workflows", "order"]
                | ["workflows", _]
                | ["workflows", _, "default"] => TasksWrite,
                ["people"] | ["members"] if read => PeopleRead,
                // Its trackers, to pick one (no tokens: only whether there is one).
                ["imports"] if read => TasksRead,
                ["sessions"] if read => AgentsRead,
                // An agent in the project, on no task (Workflow health's reviewer).
                ["sessions"] => AgentsStart,
                // What agents used (the Usage plugin, Workflow health).
                ["usage"] if read => AgentsRead,
                ["workflow-proposal"] if !read => WorkflowsPropose,
                ["review-drafts"] if read => CodeRead,
                ["worktrees", ..] if read => CodeRead,
                ["worktrees", ..] => CodeWrite,
                _ => return None,
            };
            Some((scope, owner))
        }
        ["tasks", task, rest @ ..] => {
            let owner = Owner::Task(task.parse().ok()?);
            let scope = match rest {
                ["terminals", ..] | ["assistant", ..] => return None,
                ["budget"] if !read => return None,
                ["usage"] if read => AgentsRead,
                _ if read => TasksRead,
                ["sessions"] => AgentsStart,
                ["answer"] | ["commands", _, "stop"] => AgentsDrive,
                _ => TasksWrite,
            };
            Some((scope, owner))
        }
        ["sessions", session, rest @ ..] => {
            let owner = Owner::Session(session.parse().ok()?);
            let scope = match rest {
                ["terminal"] => return None,
                _ if read => AgentsRead,
                _ => AgentsDrive,
            };
            Some((scope, owner))
        }
        ["users"] | ["avatars"] | ["users", _, "avatar"] | ["groups"] if read => Some((PeopleRead, Owner::None)),
        // The projects the person may see: their names, to pick one.
        ["projects"] if read => Some((TasksRead, Owner::None)),
        ["harnesses"] | ["harness-catalog"] | ["harnesses", _, "models"] | ["library"] if read => {
            Some((AgentsRead, Owner::None))
        }
        ["flow-kinds"] if read => Some((TasksRead, Owner::None)),
        // The plugins' views a project shows: to link to one (Whose turn's "Backlog →").
        ["plugin-views"] if read => Some((TasksRead, Owner::None)),
        // The agents running in the projects the person sees, and their agent profiles.
        ["agents"] | ["profiles"] if read => Some((AgentsRead, Owner::None)),
        // The server and whether several people sign in.
        ["system"] if read => Some((TasksRead, Owner::None)),
        // A schedule in words, with its next times: nothing of anyone's.
        ["schedule", "preview"] if read => Some((TasksRead, Owner::None)),
        _ => None,
    }
}

/// In words, for a refusal: "read tasks".
fn scope_words(scope: stithy_core::plugin::ApiScope) -> &'static str {
    use stithy_core::plugin::ApiScope::*;
    match scope {
        TasksRead => "read tasks",
        TasksWrite => "change tasks",
        AgentsRead => "see agents",
        AgentsStart => "start agents",
        AgentsDrive => "prompt and stop agents",
        CodeRead => "read code",
        CodeWrite => "change worktrees and review comments",
        PeopleRead => "see people",
        WorkflowsPropose => "propose workflow changes",
    }
}

/// Makes a view's request to the API as the person viewing it, when the
/// plugin runs, is used in the project, was allowed the request's scope
/// and what the request reaches is the project's. The API's own checks
/// apply as for any request of that person; a move never goes past the
/// gates.
pub(super) async fn bridge(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(call): ApiJson<BridgeCall>,
) -> Result<axum::response::Response, ApiError> {
    use crate::services::ServiceError;

    let info = as_used(&state, &current, &id).await?;
    if info.manifest.views.is_empty() || info.state != stithy_core::plugin::PluginState::Running {
        return Err(ServiceError::NotFound.into());
    }
    // Without a project only for a plugin with a page outside projects; an
    // everyone's plugin's settings page is its managers'.
    if call.project.is_none() {
        let home = info
            .manifest
            .views
            .iter()
            .any(|v| v.place == stithy_core::plugin::ViewPlace::Home);
        let settings = info
            .manifest
            .views
            .iter()
            .any(|v| v.place == stithy_core::plugin::ViewPlace::Settings);
        if !home && !settings {
            return Err(ServiceError::NotFound.into());
        }
        if !home && info.owner.is_none() {
            manager(&state, &current).await?;
        }
    }
    let allowed = info.granted.api.clone();
    as_viewer(
        &state,
        &current,
        &info,
        &allowed,
        call.project,
        &call.method,
        &call.path,
        call.body,
    )
    .await
}

/// A plugin's request to the API (from its view or its WebAssembly) as
/// `current`, in `project`: when the plugin is used there, was allowed
/// the request's part of the API and what it reaches is the project's.
/// What it changed, and what was refused, goes into the audit (when a
/// build records it); reads are counted per day.
#[allow(clippy::too_many_arguments)]
async fn as_viewer(
    state: &AppState,
    current: &CurrentUser,
    info: &stithy_core::plugin::PluginInfo,
    allowed: &[stithy_core::plugin::ApiScope],
    project: Option<ProjectId>,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<axum::response::Response, ApiError> {
    use stithy_core::plugin::{ApiScope, AuditKind, PluginAuditLine};

    let answer = as_viewer_unrecorded(state, current, info, allowed, project, method, path, body).await;
    let plugins = state.plugins();
    if !plugins.rules().audits() {
        return answer;
    }
    let upper = method.to_ascii_uppercase();
    let bare = path.split_once('?').map_or(path, |(p, _)| p);
    let scope = upper.parse().ok().and_then(|m| bridge_scope(&m, bare)).map(|(s, _)| s);
    let outcome = match &answer {
        Ok(res) => Ok(res.status()),
        Err(e) => Err(e.to_string()),
    };
    let (kind, result) = match outcome {
        Ok(status) if upper == "GET" && status.is_success() => {
            plugins
                .record_read(&info.manifest.id, Some(current.user.id), project)
                .await;
            return answer;
        }
        Ok(status) if status.is_success() => (
            if matches!(scope, Some(ApiScope::AgentsStart | ApiScope::AgentsDrive)) {
                AuditKind::Start
            } else {
                AuditKind::Change
            },
            "done".to_owned(),
        ),
        Ok(status) => (AuditKind::Change, format!("failed: {status}")),
        Err(e) => (AuditKind::Refused, format!("refused: {e}")),
    };
    plugins
        .record(PluginAuditLine {
            at: stithy_core::now_unix(),
            plugin: Some(info.manifest.id.clone()),
            actor: Some(current.user.id),
            kind,
            what: format!("{upper} {bare}").chars().take(500).collect(),
            project,
            result: result.chars().take(500).collect(),
        })
        .await;
    answer
}

#[allow(clippy::too_many_arguments)]
async fn as_viewer_unrecorded(
    state: &AppState,
    current: &CurrentUser,
    info: &stithy_core::plugin::PluginInfo,
    allowed: &[stithy_core::plugin::ApiScope],
    project: Option<ProjectId>,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<axum::response::Response, ApiError> {
    use crate::services::ServiceError;

    if let Some(project) = project
        && info.projects.as_ref().is_some_and(|p| !p.contains(&project))
    {
        return Err(ServiceError::Denied(format!("{} isn't used in this project", info.manifest.name)).into());
    }
    let method: axum::http::Method = match method.to_ascii_uppercase().as_str() {
        m @ ("GET" | "POST" | "PUT" | "PATCH" | "DELETE") => m.parse().expect("a method"),
        other => return Err(ServiceError::Invalid(format!("“{other}” isn't a method the bridge makes")).into()),
    };
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    if !path.starts_with('/') || path.split('/').any(|s| s == ".." || s == ".") || path.contains("//") {
        return Err(ServiceError::Invalid(format!("“{path}” isn't a path of the API")).into());
    }
    let Some((scope, owner)) = bridge_scope(&method, path) else {
        return Err(ServiceError::Denied(format!("a plugin can't use {method} {path}")).into());
    };
    if !allowed.iter().any(|s| s.covers(scope)) {
        return Err(ServiceError::Denied(format!(
            "{} wasn't allowed to {}",
            info.manifest.name,
            scope_words(scope)
        ))
        .into());
    }
    // What the call reaches, and its project: the view's when it has one.
    let reached = match owner {
        Owner::Project(p) => Some(p),
        Owner::Task(t) => Some(state.tasks().get(t).await?.project_id),
        Owner::Session(s) => Some(state.sessions().get(s).await?.project_id),
        Owner::None => None,
    };
    match (project, reached) {
        (Some(project), Some(reached)) if reached != project => return Err(ServiceError::NotFound.into()),
        _ => {}
    }
    // The project must be the person's to see and one the plugin is used in.
    if let Some(reached) = project.or(reached) {
        state.projects().get_owned(&current.user, reached).await?;
        if info.projects.as_ref().is_some_and(|p| !p.contains(&reached)) {
            return Err(ServiceError::Denied(format!("{} isn't used in this project", info.manifest.name)).into());
        }
    }

    // A plugin's moves pass the gates, whoever views it.
    let mut body = body;
    if let Some(serde_json::Value::Object(fields)) = body.as_mut() {
        fields.remove("past_gates");
    }
    let uri = if query.is_empty() {
        format!("/api{path}")
    } else {
        format!("/api{path}?{query}")
    };
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .extension(crate::http::session::ActingAs(current.clone()))
        .extension(crate::http::session::ByPlugin(info.manifest.id.clone()));
    let request = match body {
        Some(body) => request
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.to_string())),
        None => request.body(axum::body::Body::empty()),
    }
    .map_err(|e| ServiceError::Internal(e.into()))?;
    Ok(state.call_api(request).await)
}

/// A settings page's WebAssembly: no project, so no project's API.
struct NoProject;

#[async_trait::async_trait]
impl stithy_plugin_host::view::Api for NoProject {
    async fn request(&self, _: String, _: String, _: Option<String>) -> Result<(u16, String), String> {
        Err("a settings page has no project to reach".into())
    }
}

/// The API for a plugin's WebAssembly answering a view's call: as the
/// person looking, in the view's project.
struct ViewApi {
    state: AppState,
    current: CurrentUser,
    info: stithy_core::plugin::PluginInfo,
    project: ProjectId,
}

#[async_trait::async_trait]
impl stithy_plugin_host::view::Api for ViewApi {
    async fn request(&self, method: String, path: String, body: Option<String>) -> Result<(u16, String), String> {
        use axum::response::IntoResponse as _;

        let body = match body.as_deref().map(serde_json::from_str::<serde_json::Value>) {
            None => None,
            Some(Ok(body)) => Some(body),
            Some(Err(e)) => return Err(format!("the body isn't JSON: {e}")),
        };
        let allowed = self.info.granted.api.clone();
        let response = match as_viewer(
            &self.state,
            &self.current,
            &self.info,
            &allowed,
            Some(self.project),
            &method,
            &path,
            body,
        )
        .await
        {
            Ok(response) => response,
            Err(refused) => refused.into_response(),
        };
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), 16 << 20)
            .await
            .map_err(|e| format!("the answer couldn't be read: {e}"))?;
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    }
}

/// A path inside a repository, as a plugin names one: relative, without `..`.
fn repo_path(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    let inside = !path.is_empty()
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir));
    if inside {
        Ok(path.to_owned())
    } else {
        Err(format!("“{path}” isn't a path inside the repository"))
    }
}

impl AppApi {
    /// The project and one of its working copies, by the copy's id.
    async fn working_copy(
        &self,
        project: ProjectId,
        worktree: &str,
    ) -> Result<(stithy_core::Project, stithy_core::Worktree), String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let id = stithy_core::WorktreeId(
            worktree
                .parse()
                .map_err(|_| format!("“{worktree}” isn't a working copy's id"))?,
        );
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        let wt = state
            .projects()
            .get_worktree(&found, id)
            .await
            .map_err(|_| "that working copy isn't the project's".to_owned())?;
        Ok((found, wt))
    }
}

/// The project's MCP servers (its `.mcp.json`), by name.
fn mcp_servers(project: &stithy_core::Project) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
    match std::fs::read_to_string(project.path.join(".mcp.json")) {
        Ok(text) => crate::mcp_client::servers(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(format!("reading .mcp.json: {e}")),
    }
}

/// A call a plugin's view makes to its plugin's WebAssembly.
#[derive(Deserialize, TS)]
pub(super) struct ViewCall {
    /// None: the plugin's settings page.
    #[serde(default)]
    #[ts(optional)]
    project: Option<ProjectId>,
    /// On a task's tab: the task.
    #[serde(default)]
    #[ts(optional)]
    task: Option<stithy_core::TaskId>,
    /// The view making it.
    view: String,
    /// What the plugin answers (its `handle`'s `name`).
    name: String,
    #[serde(default)]
    #[ts(type = "unknown")]
    args: serde_json::Value,
}

/// Answers a view's call with what its plugin's WebAssembly answers: JSON
/// as it is, other text as a string. The plugin's own refusal is a 422.
pub(super) async fn call_view(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(call): ApiJson<ViewCall>,
) -> Result<axum::response::Response, ApiError> {
    use crate::services::ServiceError;
    use axum::response::IntoResponse as _;
    use stithy_core::plugin::ViewPlace;

    let info = as_used(&state, &current, &id).await?;
    let Some(spec) = info.manifest.views.iter().find(|v| v.id == call.view) else {
        return Err(ServiceError::NotFound.into());
    };
    if info.state != stithy_core::plugin::PluginState::Running {
        return Err(ServiceError::NotFound.into());
    }
    // A settings page is of no project, and an everyone's plugin's is its
    // managers'; the others are a project's.
    let api: Box<dyn stithy_plugin_host::view::Api> = match (spec.place, call.project) {
        (ViewPlace::Settings, None) => {
            if info.owner.is_none() {
                manager(&state, &current).await?;
            }
            Box::new(NoProject)
        }
        (ViewPlace::Home, None) => Box::new(NoProject),
        (ViewPlace::Settings | ViewPlace::Home, Some(_)) | (_, None) => return Err(ServiceError::NotFound.into()),
        (_, Some(project)) => {
            state.projects().get_owned(&current.user, project).await?;
            if let Some(task) = call.task
                && state.tasks().get(task).await?.project_id != project
            {
                return Err(ServiceError::NotFound.into());
            }
            Box::new(ViewApi {
                state: state.clone(),
                current: current.clone(),
                info: info.clone(),
                project,
            })
        }
    };
    // Whether the person may change the project's settings (an owner, an admin).
    let manages = match call.project {
        Some(project) => state.projects().can_manage(&current.user, project).await?,
        None => current.user.is_admin,
    };
    let context = serde_json::json!({
        "project": call.project,
        "task": call.task,
        "view": call.view,
        "viewer": {
            "id": current.user.id,
            "username": current.user.username,
            "name": current.user.display_name.clone().unwrap_or_else(|| current.user.username.to_string()),
            "manages": manages,
        },
    });
    match state
        .plugins()
        .call_view(
            &id,
            crate::services::plugins::Viewer {
                project: call.project,
                user: current.user.id,
            },
            &call.name,
            &call.args,
            &context,
            api,
        )
        .await
    {
        Ok(answer) => {
            let value = serde_json::from_str(&answer).unwrap_or(serde_json::Value::String(answer));
            Ok(Json(value).into_response())
        }
        Err(why) => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": "plugin", "message": why })),
        )
            .into_response()),
    }
}

/// What a plugin's view may load and do: only its own files, no requests
/// (it reaches Stithy through the page's bridge), framed only by Stithy.
const VIEW_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
                        img-src 'self' data: blob:; font-src 'self' data:; connect-src 'none'; form-action 'none'; \
                        frame-ancestors 'self'; base-uri 'none'; sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox";

/// The plugin as `current` uses it: their working copy while they develop
/// it, else the version installed.
async fn as_used(
    state: &AppState,
    current: &CurrentUser,
    id: &str,
) -> Result<stithy_core::plugin::PluginInfo, ApiError> {
    let developed = state
        .collections()
        .developed(current.user.id)
        .await?
        .into_iter()
        .find(|d| d.manifest.id == id);
    Ok(match developed {
        Some(d) => developed_info(state, d),
        None => state.plugins().used_by(id, current.user.id).await?,
    })
}

/// A working copy as a person's own plugin, allowed what it asks (within
/// the server's rules), for the bridge of its views.
fn developed_info(
    state: &AppState,
    d: crate::services::collections::dev::Developed,
) -> stithy_core::plugin::PluginInfo {
    stithy_core::plugin::PluginInfo {
        granted: state.plugins().rules().cut(&d.manifest.permissions, true),
        manifest: d.manifest,
        state: stithy_core::plugin::PluginState::Running,
        problem: None,
        catalog: None,
        previous: None,
        skipped: None,
        projects: None,
        harness: None,
        sha256: String::new(),
        owner: Some(d.dev.user_id),
        groups: None,
        installed_at: d.dev.created_at,
        updated_at: d.dev.created_at,
    }
}

/// A file of a working copy's views, named by its token: like
/// [`view_file`], from the worktree of the person who develops it.
pub(crate) async fn dev_view_file(
    State(state): State<AppState>,
    Path((id, token, path)): Path<(String, String, String)>,
) -> Result<axum::response::Response, ApiError> {
    use crate::services::ServiceError;

    let d = state
        .collections()
        .developed_by_token(&token)
        .await?
        .filter(|d| d.manifest.id == id && !d.manifest.views.is_empty())
        .ok_or(ServiceError::NotFound)?;
    let rel = stithy_core::plugin::view_path(&path).ok_or(ServiceError::NotFound)?;
    let root = tokio::fs::canonicalize(d.dir.join("view"))
        .await
        .map_err(|_| ServiceError::NotFound)?;
    // Nothing outside its folder, through a link either.
    let file = tokio::fs::canonicalize(root.join(rel))
        .await
        .map_err(|_| ServiceError::NotFound)?;
    if !file.starts_with(&root) {
        return Err(ServiceError::NotFound.into());
    }
    let bytes = tokio::fs::read(&file).await.map_err(|_| ServiceError::NotFound)?;
    Ok(view_response(&path, bytes))
}

/// A file of a plugin's views, for its sandboxed frame. No session: the
/// frame's origin is opaque, so no cookie comes with it, and the files are
/// the package's, which an admin installed.
pub(crate) async fn view_file(
    State(state): State<AppState>,
    Path((id, path)): Path<(String, String)>,
) -> Result<axum::response::Response, ApiError> {
    let bytes = state.plugins().view_file(&id, &path).await?;
    Ok(view_response(&path, bytes))
}

fn view_response(path: &str, mut bytes: Vec<u8>) -> axum::response::Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    if mime.essence_str() == "text/html" {
        bytes = with_theme(bytes);
    }
    (
        [
            (axum::http::header::CONTENT_TYPE, mime.essence_str().to_owned()),
            (axum::http::header::CONTENT_SECURITY_POLICY, VIEW_CSP.to_owned()),
            (axum::http::header::X_FRAME_OPTIONS, "SAMEORIGIN".to_owned()),
            (axum::http::header::CACHE_CONTROL, "no-cache".to_owned()),
        ],
        bytes,
    )
        .into_response()
}

/// What every page of a view starts with, before its own: Stithy's look
/// and SDK, so a view looks like the page around it whether it asks or not
/// (its own styles come after, and win).
const THEMED: &str =
    "<link rel=\"stylesheet\" href=\"/plugin-sdk/stithy.css\"><script src=\"/plugin-sdk/stithy.js\"></script>";

/// A view's HTML with [`THEMED`] at the start of its `<head>` (or of the
/// document, after its doctype, when it has none), unless it links the
/// stylesheet itself.
fn with_theme(html: Vec<u8>) -> Vec<u8> {
    let text = match String::from_utf8(html) {
        Ok(text) => text,
        Err(not_text) => return not_text.into_bytes(),
    };
    if text.contains("/plugin-sdk/stithy.css") {
        return text.into_bytes();
    }
    let lower = text.to_ascii_lowercase();
    let at = lower
        .find("<head")
        .and_then(|h| lower[h..].find('>').map(|e| h + e + 1))
        .or_else(|| {
            lower
                .trim_start()
                .starts_with("<!doctype")
                .then(|| lower.find('>').map(|e| e + 1))
                .flatten()
        })
        .unwrap_or(0);
    let mut out = String::with_capacity(text.len() + THEMED.len());
    out.push_str(&text[..at]);
    out.push_str(THEMED);
    out.push_str(&text[at..]);
    out.into_bytes()
}

/// A file of the SDK, and its type.
fn sdk(file: &str) -> Option<(&'static str, &'static str)> {
    Some(match file {
        "stithy.js" => ("text/javascript", include_str!("plugin_sdk/stithy.js")),
        "stithy.css" => ("text/css", include_str!("plugin_sdk/stithy.css")),
        "components.js" => ("text/javascript", include_str!("plugin_sdk/components.js")),
        "stithy.d.ts" => ("text/plain", include_str!("plugin_sdk/stithy.d.ts")),
        "api.d.ts" => ("text/plain", include_str!("plugin_sdk/api.d.ts")),
        "guide.md" => ("text/markdown", crate::services::plugins::guide::text()),
        "plugin.wit" => ("text/plain", crate::services::plugins::guide::WIT),
        _ => return None,
    })
}

/// A file of the SDK as text, for the agents that build plugins.
pub(crate) fn sdk_text(file: &str) -> &'static str {
    sdk(file).map_or("", |(_, body)| body)
}

/// Stithy's SDK for plugin views (`/plugin-sdk/stithy.js`, `.css`, `.d.ts`):
/// the same for every view, which loads it as one of its own scripts; and
/// for those who write plugins, the guide (`guide.md`) and `plugin.wit`.
pub(crate) async fn sdk_file(Path(file): Path<String>) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse as _;

    let Some((mime, body)) = sdk(&file) else {
        return Err(crate::services::ServiceError::NotFound.into());
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, format!("{mime}; charset=utf-8")),
            (axum::http::header::CACHE_CONTROL, "no-cache".to_owned()),
        ],
        body,
    )
        .into_response())
}

/// The tools plugins give agents, for choosing which a library agent or a
/// step leaves out: anyone who sets those up may see them.
pub(super) async fn agent_tools(
    State(state): State<AppState>,
    _: CurrentUser,
) -> Json<Vec<stithy_core::plugin::AgentToolGroup>> {
    Json(state.plugins().tool_groups())
}

#[derive(Deserialize)]
pub(super) struct ViewsQuery {
    /// None: the pages outside projects (`home`).
    project: Option<ProjectId>,
}

/// The views a project shows: anyone who may see the project.
pub(super) async fn plugin_views(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(q): Query<ViewsQuery>,
) -> Result<Json<Vec<stithy_core::plugin::PluginView>>, ApiError> {
    let who = state.plugins().who(Some(current.user.id)).await?;
    let mut views = match q.project {
        None => state.plugins().home_views(&who),
        Some(project) => {
            state.projects().get_owned(&current.user, project).await?;
            state.plugins().views_for(project, &who)
        }
    };
    // The plugins the viewer develops show as their working copy.
    for d in state.collections().developed(current.user.id).await? {
        views.retain(|v| v.plugin != d.manifest.id);
        let api = state.plugins().rules().cut(&d.manifest.permissions, true).api;
        let dev = stithy_core::plugin::DevVersion {
            token: d.dev.token.clone(),
            worktree_id: d.dev.worktree_id,
            collection_id: d.dev.collection_id,
            problem: state.plugins().dev_problem(current.user.id, &d.manifest.id),
        };
        views.extend(
            d.manifest
                .views
                .iter()
                .filter(|v| match q.project {
                    Some(_) => v.place.in_project(),
                    None => v.place == stithy_core::plugin::ViewPlace::Home,
                })
                .map(|v| stithy_core::plugin::PluginView {
                    plugin: d.manifest.id.clone(),
                    plugin_name: d.manifest.name.clone(),
                    version: d.manifest.version.clone(),
                    author: d.manifest.author.clone(),
                    view: v.clone(),
                    official: false,
                    api: api.clone(),
                    dev: Some(dev.clone()),
                }),
        );
    }
    views.sort_by(|a, b| (&a.plugin_name, &a.view.name).cmp(&(&b.plugin_name, &b.view.name)));
    // What is about other people waits for a second person.
    if !super::multi_user(&state).await? {
        views.retain(|v| !v.view.several_people);
    }
    Ok(Json(views))
}

pub(super) async fn failing_connections(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<TrackerFailing>>, ApiError> {
    manager(&state, &current).await?;
    let mut by = std::collections::BTreeMap::<String, u32>::new();
    for (tracker, _) in state
        .store()
        .imports()
        .all_failing()
        .await
        .map_err(crate::services::ServiceError::from)?
    {
        *by.entry(tracker).or_default() += 1;
    }
    Ok(Json(
        by.into_iter()
            .map(|(tracker, connections)| TrackerFailing { tracker, connections })
            .collect(),
    ))
}

/// Stithy's API for long-lived plugins' WebAssembly, as a person:
/// the one a call is for, or someone who let the plugin act as them.
pub(crate) struct AppApi {
    state: crate::http::WeakAppState,
}

impl AppApi {
    pub(crate) fn new(state: &AppState) -> Self {
        Self {
            state: state.downgrade(),
        }
    }
}

#[async_trait::async_trait]
impl crate::services::plugins::app::ApiGate for AppApi {
    async fn request(
        &self,
        plugin: &stithy_core::plugin::PluginInfo,
        user: stithy_core::UserId,
        allowed: &[stithy_core::plugin::ApiScope],
        project: Option<ProjectId>,
        method: String,
        path: String,
        body: Option<String>,
    ) -> Result<(u16, String), String> {
        use axum::response::IntoResponse as _;

        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let user = state
            .store()
            .users()
            .get(user)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("that person isn't there any more")?;
        if user.disabled {
            return Err(format!("{} can't sign in any more", user.username));
        }
        let now = stithy_core::now_unix();
        let current = CurrentUser {
            session: stithy_store::AuthSession {
                token_hash: format!("plugin:{}", plugin.manifest.id),
                user_id: user.id,
                csrf_token: String::new(),
                created_at: now,
                last_seen_at: now,
                expires_at: now + 60,
                remember: false,
            },
            user,
        };
        let body = match body.as_deref().map(serde_json::from_str::<serde_json::Value>) {
            None => None,
            Some(Ok(body)) => Some(body),
            Some(Err(e)) => return Err(format!("the body isn't JSON: {e}")),
        };
        let response = match as_viewer(&state, &current, plugin, allowed, project, &method, &path, body).await {
            Ok(response) => response,
            Err(refused) => refused.into_response(),
        };
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), 16 << 20)
            .await
            .map_err(|e| format!("the answer couldn't be read: {e}"))?;
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    }

    fn views_changed(&self, plugin: &str, project: Option<ProjectId>, payload: serde_json::Value) {
        if let Some(state) = self.state.upgrade() {
            state.bus().publish(stithy_core::Event::PluginChanged {
                plugin: plugin.to_owned(),
                project_id: project,
                payload,
            });
        }
    }

    async fn issue(
        &self,
        project: ProjectId,
        reference: String,
        url: Option<String>,
    ) -> Result<Option<serde_json::Value>, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        // What an import keeps of it, as of its last sync; else its tracker now.
        if let Some(item) = state
            .store()
            .imports()
            .item_for_issue(project, &reference, url.as_deref())
            .await
            .map_err(|e| e.to_string())?
        {
            return Ok(Some(serde_json::json!({
                "key": item.external_key,
                "title": item.synced_title,
                "description": item.synced_description,
                "labels": item.synced_labels,
                "updated": item.synced_updated_at,
            })));
        }
        match state
            .imports()
            .issue_now(project, &reference, url.as_deref())
            .await
            .map_err(|e| e.to_string())?
        {
            None => Err("no connection of the project serves that issue".into()),
            Some(found) => Ok(found.map(|item| {
                serde_json::json!({
                    "key": item.key,
                    "title": item.title,
                    "description": item.description,
                    "labels": item.labels,
                    "url": item.url,
                    "updated": item.updated_at,
                })
            })),
        }
    }

    async fn page(&self, project: ProjectId, url: String) -> Result<Option<serde_json::Value>, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        match state
            .imports()
            .site_page(project, &url)
            .await
            .map_err(|e| e.to_string())?
        {
            None => Err("no pages site of the project serves that page".into()),
            Some(found) => Ok(found.map(|page| serde_json::to_value(page).unwrap_or_default())),
        }
    }

    async fn mcp_servers(&self, project: ProjectId) -> Result<Vec<String>, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        let mut names: Vec<String> = mcp_servers(&found)?.into_keys().collect();
        names.sort();
        Ok(names)
    }

    async fn mcp_tools(
        &self,
        project: ProjectId,
        person: Option<stithy_core::UserId>,
        server: String,
    ) -> Result<serde_json::Value, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        let server = mcp_servers(&found)?
            .remove(&server)
            .ok_or_else(|| format!("the project has no MCP server “{server}” (its .mcp.json)"))?;
        let request = crate::mcp_client::Request {
            server,
            op: crate::mcp_client::Op::List,
        };
        match crate::http::run_mcp(&state, project, person, request).await? {
            crate::mcp_client::Reply::Tools(tools) => Ok(serde_json::json!(
                tools
                    .iter()
                    .map(|t| serde_json::json!({"name": t.name, "read_only": t.read_only}))
                    .collect::<Vec<_>>()
            )),
            crate::mcp_client::Reply::Error(e) => Err(e),
            crate::mcp_client::Reply::Text(_) => Err("the server answered something else".into()),
        }
    }

    async fn manages(&self, user: stithy_core::UserId, project: ProjectId) -> bool {
        let Some(state) = self.state.upgrade() else {
            return false;
        };
        let Ok(Some(user)) = state.store().users().get(user).await else {
            return false;
        };
        state.projects().can_manage(&user, project).await.unwrap_or(false)
    }

    fn label_floor(&self) -> String {
        self.state.upgrade().map_or_else(
            || "public".to_owned(),
            |s| s.engine().labels().label_floor().as_str().to_owned(),
        )
    }

    fn reads_up_to(&self, model: Option<&str>) -> String {
        self.state.upgrade().map_or_else(
            || "internal".to_owned(),
            |s| s.engine().labels().max_label(model).as_str().to_owned(),
        )
    }

    async fn repo_file(&self, project: ProjectId, rev: Option<String>, path: String) -> Result<Option<String>, String> {
        let path = repo_path(&path)?;
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        let rev = rev.unwrap_or_else(|| found.default_branch.clone());
        if rev.starts_with('-') || rev.contains(':') {
            return Err(format!("“{rev}” isn't a branch or a commit"));
        }
        stithy_git::show_file(&found.git_dir, &rev, &path)
            .await
            .map_err(|e| e.to_string())
    }

    async fn repo_commit(&self, project: ProjectId, rev: Option<String>) -> Result<Option<String>, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        let rev = rev.unwrap_or_else(|| found.default_branch.clone());
        if rev.starts_with('-') {
            return Err(format!("“{rev}” isn't a branch or a commit"));
        }
        stithy_git::resolve(&found.git_dir, &rev)
            .await
            .map_err(|e| e.to_string())
    }

    async fn worktree(&self, project: ProjectId, worktree: String) -> Result<serde_json::Value, String> {
        let (found, wt) = self.working_copy(project, &worktree).await?;
        let base_ref = wt.base_ref.clone().unwrap_or_else(|| found.default_branch.clone());
        let base = stithy_git::review::base_commit(&wt.path, Some(&base_ref)).await.ok();
        let head = stithy_git::resolve(&wt.path, "HEAD").await.ok().flatten();
        Ok(serde_json::json!({
            "path": wt.path,
            "branch": wt.branch,
            "base": base,
            "head": head,
        }))
    }

    async fn worktree_file(
        &self,
        project: ProjectId,
        worktree: String,
        path: String,
    ) -> Result<Option<String>, String> {
        let path = repo_path(&path)?;
        let (_, wt) = self.working_copy(project, &worktree).await?;
        let root = tokio::fs::canonicalize(&wt.path).await.map_err(|e| e.to_string())?;
        let file = match tokio::fs::canonicalize(root.join(&path)).await {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        // A link out of the working copy isn't its file.
        if !file.starts_with(&root) || !file.is_file() {
            return Ok(None);
        }
        let bytes = tokio::fs::read(&file).await.map_err(|e| e.to_string())?;
        if bytes.len() > 8 << 20 {
            return Err(format!("{path} is larger than 8 MiB"));
        }
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    async fn worktree_changes(&self, project: ProjectId, worktree: String) -> Result<Vec<String>, String> {
        let (found, wt) = self.working_copy(project, &worktree).await?;
        let base_ref = wt.base_ref.clone().unwrap_or_else(|| found.default_branch.clone());
        let base = stithy_git::review::base_commit(&wt.path, Some(&base_ref))
            .await
            .map_err(|e| e.to_string())?;
        Ok(stithy_git::review::changes(&wt.path, &base)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|c| c.path)
            .collect())
    }

    async fn deemed(
        &self,
        plugin: &stithy_core::plugin::PluginInfo,
        user: stithy_core::UserId,
    ) -> Vec<stithy_core::plugin::ApiScope> {
        let Some(state) = self.state.upgrade() else {
            return Vec::new();
        };
        let Ok(Some(user)) = state.store().users().get(user).await else {
            return Vec::new();
        };
        crate::services::plugins::deemed(plugin, &user)
    }

    async fn remote_head(&self, project: ProjectId, remote: String, branch: String) -> Result<Option<String>, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        git_name(&remote, "remote")?;
        git_name(&branch, "branch")?;
        crate::services::flows::checks::remote_head(&found.path, &remote, &branch)
            .await
            .map_err(|e| e.to_string())
    }

    async fn remote_tags(&self, project: ProjectId, remote: String) -> Result<Vec<(String, String)>, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        git_name(&remote, "remote")?;
        crate::services::flows::checks::remote_tags(&found.path, &remote)
            .await
            .map_err(|e| e.to_string())
    }

    async fn checks(&self, project: ProjectId, branch: String) -> Result<Option<serde_json::Value>, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        let branch = match branch.trim() {
            "" => found.default_branch.clone(),
            b => b.to_owned(),
        };
        git_name(&branch, "branch")?;
        let checks = crate::services::flows::checks::head_checks(state.imports(), &found, &branch)
            .await
            .map_err(|e| e.to_string())?;
        Ok(checks.map(|(head, c)| serde_json::json!({"head": head, "outcome": c.outcome(), "text": c.describe(), "branch": branch})))
    }

    async fn step_prepare(&self, project: ProjectId, nodes: serde_json::Value) -> Result<serde_json::Value, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let nodes: Vec<stithy_core::Node> =
            serde_json::from_value(nodes).map_err(|e| format!("the steps aren't steps: {e}"))?;
        let nodes = crate::services::steps::prepare(&state, project, nodes).map_err(|e| e.to_string())?;
        serde_json::to_value(nodes).map_err(|e| e.to_string())
    }

    async fn step_start(
        &self,
        plugin: &str,
        project: ProjectId,
        person: stithy_core::UserId,
        node: stithy_core::Node,
        context: serde_json::Value,
    ) -> Result<String, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let user = state
            .store()
            .users()
            .get(person)
            .await
            .map_err(|e| e.to_string())?
            .filter(|u| !u.disabled)
            .ok_or("no such person, or they are disabled")?;
        // Only in a project they may work in.
        state
            .projects()
            .get_owned(&user, project)
            .await
            .map_err(|e| e.to_string())?;
        let ctx = crate::services::steps::Context::of(&state, plugin, project, &context)
            .await
            .map_err(|e| e.to_string())?;
        crate::services::steps::start(&state, plugin, project, &user, node, ctx)
            .await
            .map_err(|e| e.to_string())
    }

    async fn step_fill(
        &self,
        plugin: &str,
        project: ProjectId,
        text: String,
        context: serde_json::Value,
    ) -> Result<String, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        crate::services::steps::fill(&state, plugin, project, &text, &context)
            .await
            .map_err(|e| e.to_string())
    }

    async fn step_stop(&self, plugin: &str, handle: String) {
        if let Some(state) = self.state.upgrade() {
            crate::services::steps::stop(&state, plugin, &handle).await;
        }
    }

    async fn step_progress(&self, plugin: &str, handle: String) -> Option<String> {
        let state = self.state.upgrade()?;
        let progress = crate::services::steps::progress(&state, plugin, &handle).await?;
        Some(progress.to_string())
    }

    async fn need_raise(
        &self,
        plugin: &stithy_core::plugin::PluginInfo,
        project: ProjectId,
        key: String,
        need: serde_json::Value,
    ) -> Result<(), String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let text = |k: &str| {
            need.get(k)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned()
        };
        let (title, link) = (text("title"), text("link"));
        if title.is_empty() {
            return Err("a need has a title".into());
        }
        if key.is_empty() || key.len() > 200 {
            return Err("a need's key is 1 to 200 characters".into());
        }
        let link = if link.starts_with('/') && !link.starts_with("//") {
            link
        } else {
            format!("/p/{project}")
        };
        // People by id, and "owners" (the project's) and "admins", which a
        // plugin can't list without someone to ask the API as.
        let mut to: Vec<stithy_core::UserId> = Vec::new();
        let named: Vec<&str> = need
            .get("to")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect();
        let (owners, admins) = (named.contains(&"owners"), named.contains(&"admins"));
        to.extend(named.iter().filter_map(|v| v.parse().ok().map(stithy_core::UserId)));
        if owners || admins {
            for u in state.store().users().list().await.map_err(|e| e.to_string())? {
                if u.disabled || u.service || to.contains(&u.id) {
                    continue;
                }
                let manages = (admins && u.is_admin)
                    || (owners && state.projects().manages(&u, project).await.map_err(|e| e.to_string())?);
                if manages {
                    to.push(u.id);
                }
            }
        }
        let task_id = match need.get("task").and_then(serde_json::Value::as_str) {
            Some(t) => {
                let id = stithy_core::TaskId(t.parse().map_err(|_| format!("“{t}” isn't a task's id"))?);
                let task = state.tasks().get(id).await.map_err(|e| e.to_string())?;
                if task.project_id != project {
                    return Err("the task isn't the project's".into());
                }
                Some(id)
            }
            None => None,
        };
        state
            .notify()
            .raise(crate::services::Need::FromPlugin {
                project_id: project,
                plugin: plugin.manifest.id.clone(),
                key,
                title,
                text: text("text"),
                link,
                task_id,
                to,
            })
            .await
            .map_err(|e| e.to_string())
    }

    async fn hold_set(&self, hold: stithy_store::Hold) -> Result<(), String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        crate::services::holds::set(&state, hold)
            .await
            .map_err(|e| e.to_string())
    }

    async fn hold_clear(&self, plugin: &str, key: String) {
        if let Some(state) = self.state.upgrade()
            && let Err(e) = crate::services::holds::clear(&state, plugin, &key).await
        {
            tracing::warn!(plugin, "clearing a plugin's hold: {e}");
        }
    }

    async fn need_resolve(&self, plugin: &str, key: String) {
        if let Some(state) = self.state.upgrade()
            && let Err(e) = state.notify().resolve_from_plugin(plugin, &key).await
        {
            tracing::warn!(plugin, "resolving a plugin's need: {e}");
        }
    }

    async fn mcp_call(
        &self,
        project: ProjectId,
        person: Option<stithy_core::UserId>,
        server: String,
        tool: String,
        args: serde_json::Value,
    ) -> Result<String, String> {
        let state = self.state.upgrade().ok_or("Stithy is stopping")?;
        let found = state.projects().project(project).await.map_err(|e| e.to_string())?;
        let server = mcp_servers(&found)?
            .remove(&server)
            .ok_or_else(|| format!("the project has no MCP server “{server}” (its .mcp.json)"))?;
        let request = crate::mcp_client::Request {
            server,
            op: crate::mcp_client::Op::Call { tool, args },
        };
        match crate::http::run_mcp(&state, project, person, request).await? {
            crate::mcp_client::Reply::Text(text) => Ok(text),
            crate::mcp_client::Reply::Error(e) => Err(e),
            crate::mcp_client::Reply::Tools(_) => Err("the server answered something else".into()),
        }
    }
}

/// The largest request a plugin's webhook takes.
pub(super) const HOOK_LIMIT: usize = 1024 * 1024;

/// A request to a long-lived plugin's webhook. No session: the plugin
/// checks who sent it; its answer is the response.
pub(super) async fn plugin_webhook(
    State(state): State<AppState>,
    Path(path): Path<Vec<(String, String)>>,
    axum::extract::Query(query): axum::extract::Query<Vec<(String, String)>>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse as _;

    let headers: Vec<(String, String)> = headers
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "cookie" | "authorization"))
        .filter_map(|(name, value)| Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned())))
        .collect();
    let body = String::from_utf8(body.to_vec()).map_err(|_| ApiError::BadRequest("the body isn't text".into()))?;
    let part = |key: &str| {
        path.iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let (id, name) = (part("id"), part("name"));
    let request = crate::services::plugins::Webhook {
        method: method.as_str().to_owned(),
        path: part("rest"),
        query: query
            .into_iter()
            .map(|(k, v)| (k, serde_json::Value::String(v)))
            .collect(),
        headers,
        body,
    };
    let (status, out_headers, out) = state.plugins().webhook(&id, &name, request).await?;
    let mut response = (StatusCode::from_u16(status).unwrap_or(StatusCode::OK), out).into_response();
    for (name, value) in out_headers {
        let safe = !matches!(
            name.to_ascii_lowercase().as_str(),
            "set-cookie" | "content-length" | "transfer-encoding" | "connection"
        );
        if let (true, Ok(name), Ok(value)) = (
            safe,
            axum::http::HeaderName::from_bytes(name.as_bytes()),
            axum::http::HeaderValue::from_str(&value),
        ) {
            response.headers_mut().insert(name, value);
        }
    }
    Ok(response)
}

/// A plugin someone lets act as them.
#[derive(Serialize, TS)]
pub(super) struct Delegation {
    plugin: String,
    name: String,
    scopes: Vec<stithy_core::plugin::ApiScope>,
    /// What it may ask at most.
    may_ask: Vec<stithy_core::plugin::ApiScope>,
    since: i64,
}

/// The plugins that may act as the person asking, and those that could
/// (they ask for it and run).
pub(super) async fn delegations(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<Delegation>>, ApiError> {
    let plugins = state.plugins();
    let given = plugins.delegations_of(current.user.id).await?;
    let mut out = Vec::new();
    for info in plugins.list().await? {
        if info.granted.act_as.is_empty() || info.state != stithy_core::plugin::PluginState::Running {
            continue;
        }
        let (scopes, since) = given
            .iter()
            .find(|(p, _, _)| *p == info.manifest.id)
            .map(|(_, s, at)| (s.clone(), *at))
            .unwrap_or_default();
        out.push(Delegation {
            plugin: info.manifest.id.clone(),
            name: info.manifest.name.clone(),
            scopes,
            may_ask: info.granted.act_as.clone(),
            since,
        });
    }
    Ok(Json(out))
}

#[derive(Deserialize, TS)]
pub(super) struct DelegationBody {
    /// What the plugin may do as the person; empty: nothing (taken back).
    scopes: Vec<stithy_core::plugin::ApiScope>,
}

/// Lets a plugin act as the person asking, in what they choose (never more
/// than it was allowed to ask), or takes it back. Only from Stithy's own
/// pages: a plugin's view can't reach it.
pub(super) async fn delegate(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DelegationBody>,
) -> Result<Json<Vec<stithy_core::plugin::ApiScope>>, ApiError> {
    let scopes = state.plugins().delegate(&id, current.user.id, &body.scopes).await?;
    Ok(Json(scopes))
}

/// A remote's or branch's name as git takes it.
fn git_name(name: &str, what: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with('-') || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("“{name}” isn't a {what}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{THEMED, with_theme};

    fn themed(html: &str) -> String {
        String::from_utf8(with_theme(html.as_bytes().to_vec())).unwrap()
    }

    #[test]
    fn every_page_of_a_view_starts_with_stithys_look() {
        assert_eq!(
            themed("<!doctype html><html><head><title>X</title></head></html>"),
            format!("<!doctype html><html><head>{THEMED}<title>X</title></head></html>")
        );
        assert_eq!(
            themed("<!DOCTYPE html><p>Hi</p>"),
            format!("<!DOCTYPE html>{THEMED}<p>Hi</p>")
        );
        assert_eq!(themed("<p>Hi</p>"), format!("{THEMED}<p>Hi</p>"));
        assert_eq!(
            themed("<HEAD lang=\"en\"><style>b{}</style>"),
            format!("<HEAD lang=\"en\">{THEMED}<style>b{{}}</style>")
        );
        // It links the look itself: left as it is.
        let own = "<link rel=\"stylesheet\" href=\"/plugin-sdk/stithy.css\"><p>x</p>";
        assert_eq!(themed(own), own);
        // Not text: as it is.
        assert_eq!(with_theme(vec![0xff, 0xfe]), vec![0xff, 0xfe]);
    }
}
