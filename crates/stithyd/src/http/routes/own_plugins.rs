//! Plugins for a team: anyone adds plugins of their own (views and
//! agent tools, acting as them, seen by those who turn them on) and shares
//! them through the team library with a group, a project's members or
//! everyone; each of those turns it on for themselves. The admins name
//! plugin managers (people or groups) who install plugins for everyone. The
//! core keeps the mechanism; this is who may use it.

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::ServiceError;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use stithy_core::plugin::{Permissions, PluginInfo, PluginState, PluginUse};
use stithy_core::{ProjectId, User, UserId};
use ts_rs::TS;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/my-plugins",
            get(mine)
                .post(add)
                .layer(axum::extract::DefaultBodyLimit::max(super::plugins::MAX_PACKAGE)),
        )
        .route("/my-plugins/{id}", delete(remove))
        .route("/my-plugins/{id}/use", put(turn_on).delete(turn_off))
        .route("/my-plugins/{id}/share", put(share).delete(unshare))
        .route("/plugin-managers", get(managers).patch(change_managers))
        .route("/plugins/people", get(peoples))
        .route("/plugins/{id}/everyones", post(make_everyones))
        .route("/plugins/{id}/groups", put(set_groups))
}

/// Who manages plugins for everyone (installs them, allows what they ask,
/// chooses where they're used, turns off people's own): the admins, and the
/// people and groups named plugin managers.
pub async fn may_manage(state: &AppState, user: &User) -> bool {
    if user.is_admin {
        return true;
    }
    if user.disabled {
        return false;
    }
    let managers = match state.plugins().managers().await {
        Ok(managers) => managers,
        Err(e) => {
            tracing::warn!(error = %e, "the plugin managers couldn't be read: not a manager for now");
            return false;
        }
    };
    if managers.contains(&format!("user:{}", user.id)) {
        return true;
    }
    let groups = state.store().user_groups().of_user(user.id).await.unwrap_or_default();
    groups.iter().any(|g| managers.contains(&format!("group:{g}")))
}

/// What a shared plugin's entry in the team library holds: the plugin, the
/// version shared and what changed in it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shared {
    pub plugin: String,
    pub version: String,
    #[serde(default)]
    pub note: String,
}

impl Shared {
    /// In words, for the team library: "Lanes 1.2.0: shows sub-tasks".
    pub fn summary(&self) -> String {
        if self.note.is_empty() {
            format!("{} {}", self.plugin, self.version)
        } else {
            format!("{} {}: {}", self.plugin, self.version, self.note)
        }
    }
}

/// Where a plugin is shared: its entry in the team library.
#[derive(Debug, Serialize, TS)]
pub struct PluginShare {
    pub entry: crate::http::routes::team_library::TeamEntry,
    /// The version shared, and what changed in it.
    pub version: String,
    pub note: String,
}

/// A person's own plugin as one person sees it.
#[derive(Debug, Serialize, TS)]
pub struct OwnPlugin {
    pub plugin: PluginInfo,
    /// What they allowed it and where; none: it isn't on for them.
    #[ts(optional)]
    pub used: Option<PluginUse>,
    /// How many people turned it on.
    pub users: u32,
    /// It asks for more than they allowed it (it was updated): until they
    /// allow it again, it runs with what it had.
    pub asks_more: bool,
    /// Its own: where its author shared it; shared with them: the entry.
    #[ts(optional)]
    pub share: Option<PluginShare>,
}

/// One of everyone's plugins, as a member sees it under "On this server".
#[derive(Debug, Serialize, TS)]
pub struct ServerPlugin {
    pub id: String,
    pub name: String,
    pub description: String,
    /// What it brings: `harness`, `tracker`, `channel`, `steps`, `tools`, `views`.
    pub brings: Vec<String>,
}

/// What Settings → Plugins shows a person: their own plugins, those shared
/// with them, and everyone's.
#[derive(Debug, Serialize, TS)]
pub struct MyPlugins {
    pub own: Vec<OwnPlugin>,
    pub shared: Vec<OwnPlugin>,
    pub server: Vec<ServerPlugin>,
}

fn brings(info: &PluginInfo) -> Vec<String> {
    let m = &info.manifest;
    let mut out = Vec::new();
    if m.harness {
        out.push("harness");
    }
    if m.tracker.is_some() {
        out.push("tracker");
    }
    if m.channel.is_some() {
        out.push("channel");
    }
    if !m.kinds.is_empty() {
        out.push("steps");
    }
    if !m.tools.is_empty() {
        out.push("tools");
    }
    if !m.views.is_empty() {
        out.push("views");
    }
    out.into_iter().map(str::to_owned).collect()
}

fn own_view(
    state: &AppState,
    plugin: PluginInfo,
    user: UserId,
    entry: Option<&crate::http::routes::team_library::PluginEntry>,
) -> OwnPlugin {
    let uses = state.plugins().uses_of(&plugin.manifest.id);
    let used = uses.iter().find(|u| u.user == user).cloned();
    OwnPlugin {
        users: u32::try_from(uses.len()).unwrap_or(u32::MAX),
        asks_more: used.as_ref().is_some_and(|u| u.asks_more(&plugin.manifest.permissions)),
        used,
        share: entry.map(|e| PluginShare {
            entry: e.view.clone(),
            // From a catalog (a plugin collection's): updated for all at once.
            version: if plugin.catalog.is_some() {
                plugin.manifest.version.clone()
            } else {
                e.shared.version.clone()
            },
            note: e.shared.note.clone(),
        }),
        plugin,
    }
}

/// The entry a person's own plugin is shared by (its author's), if any,
/// and whether the person who asked sees it.
fn entry_of<'a>(
    entries: &'a [(crate::http::routes::team_library::PluginEntry, bool)],
    plugin: &PluginInfo,
) -> Option<(&'a crate::http::routes::team_library::PluginEntry, bool)> {
    entries
        .iter()
        .find(|(e, _)| e.shared.plugin == plugin.manifest.id && Some(e.template.created_by) == plugin.owner)
        .map(|(e, sees)| (e, *sees))
}

async fn mine(State(state): State<AppState>, current: CurrentUser) -> Result<Json<MyPlugins>, ApiError> {
    let all = state.plugins().list().await?;
    let entries = crate::http::routes::team_library::plugin_entries(&state, &current.user).await?;
    let mut own = Vec::new();
    let mut shared = Vec::new();
    let mut server = Vec::new();
    for plugin in all {
        let entry = entry_of(&entries, &plugin);
        match plugin.owner {
            Some(owner) if owner == current.user.id => {
                own.push(own_view(&state, plugin, current.user.id, entry.map(|(e, _)| e)));
            }
            Some(_) => {
                if let Some((e, true)) = entry {
                    shared.push(own_view(&state, plugin, current.user.id, Some(e)));
                }
            }
            None if plugin.state == PluginState::Running => server.push(ServerPlugin {
                brings: brings(&plugin),
                id: plugin.manifest.id,
                name: plugin.manifest.name,
                description: plugin.manifest.description,
            }),
            None => {}
        }
    }
    own.sort_by(|a, b| a.plugin.manifest.name.cmp(&b.plugin.manifest.name));
    shared.sort_by(|a, b| a.plugin.manifest.name.cmp(&b.plugin.manifest.name));
    server.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(MyPlugins { own, shared, server }))
}

/// The body is the `.stithy` package.
async fn add(
    State(state): State<AppState>,
    current: CurrentUser,
    body: Bytes,
) -> Result<(StatusCode, Json<OwnPlugin>), ApiError> {
    add_package(&state, &current, &body).await
}

async fn add_package(
    state: &AppState,
    current: &CurrentUser,
    body: &[u8],
) -> Result<(StatusCode, Json<OwnPlugin>), ApiError> {
    let state = state.clone();
    let plugin = state.plugins().install_own(body, &current.user).await?;
    // A newer version of one it shares: those it's shared with get it, and
    // the entry says which version they have.
    let entries = crate::http::routes::team_library::plugin_entries(&state, &current.user).await?;
    let entry = match entry_of(&entries, &plugin) {
        Some((e, _)) if e.shared.version != plugin.manifest.version => {
            let shared = Shared {
                plugin: plugin.manifest.id.clone(),
                version: plugin.manifest.version.clone(),
                note: String::new(),
            };
            crate::http::routes::team_library::share_plugin(
                &state,
                &current.user,
                Some(&e.template),
                &plugin.manifest.name,
                &plugin.manifest.description,
                crate::http::routes::team_library::scope_of(&e.template),
                shared,
            )
            .await?;
            crate::http::routes::team_library::plugin_entries(&state, &current.user).await?
        }
        _ => entries,
    };
    let entry = entry_of(&entry, &plugin).map(|(e, _)| e);
    Ok((
        StatusCode::CREATED,
        Json(own_view(&state, plugin.clone(), current.user.id, entry)),
    ))
}

/// A person's own plugin, if it is `user`'s or shared with them.
async fn usable(state: &AppState, user: &User, plugin: &PluginInfo) -> Result<bool, ApiError> {
    Ok(match plugin.owner {
        Some(owner) if owner == user.id => true,
        Some(_) => {
            let entries = crate::http::routes::team_library::plugin_entries(state, user).await?;
            matches!(entry_of(&entries, plugin), Some((_, true)))
        }
        None => false,
    })
}

/// A person's own plugin that `current` may turn on: theirs, or shared with them.
async fn may_use(state: &AppState, current: &CurrentUser, id: &str) -> Result<PluginInfo, ApiError> {
    let plugin = state.plugins().get(id).await?;
    if usable(state, &current.user, &plugin).await? {
        Ok(plugin)
    } else {
        Err(ServiceError::NotFound.into())
    }
}

/// A person's own plugin that is `current`'s.
async fn owned(state: &AppState, current: &CurrentUser, id: &str) -> Result<PluginInfo, ApiError> {
    let plugin = state.plugins().get(id).await?;
    if plugin.owner == Some(current.user.id) {
        Ok(plugin)
    } else {
        Err(ServiceError::NotFound.into())
    }
}

/// Removes the entries a plugin is shared by.
async fn drop_entries(state: &AppState, user: &User, plugin: &PluginInfo) -> Result<(), ApiError> {
    let entries = crate::http::routes::team_library::plugin_entries(state, user).await?;
    for (e, _) in entries.iter().filter(|(e, _)| e.shared.plugin == plugin.manifest.id) {
        state
            .store()
            .templates()
            .delete(e.template.id)
            .await
            .map_err(ServiceError::from)?;
    }
    Ok(())
}

/// Turns a person's own plugin off for those who may no longer use it (it
/// was unshared, or shared with fewer people); its author keeps it.
pub async fn prune(state: &AppState, plugin: &str) -> Result<(), ApiError> {
    let Ok(info) = state.plugins().get(plugin).await else {
        return Ok(());
    };
    if info.owner.is_none() {
        return Ok(());
    }
    for used in state.plugins().uses_of(plugin) {
        let Some(user) = state.store().users().get(used.user).await.map_err(ServiceError::from)? else {
            continue;
        };
        if !usable(state, &user, &info).await? {
            state.plugins().turn_off(plugin, used.user).await?;
        }
    }
    Ok(())
}

async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let plugin = owned(&state, &current, &id).await?;
    drop_entries(&state, &current.user, &plugin).await?;
    state.plugins().remove(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whom to share a plugin with, and what changed since it was shared last.
#[derive(Debug, Deserialize, TS)]
pub struct ShareSave {
    /// Everyone when left out.
    #[serde(default)]
    #[ts(optional)]
    pub scope: Option<crate::http::routes::team_library::Scope>,
    #[serde(default)]
    pub note: String,
}

/// Shares one's own plugin through the team library at its version, or
/// shares its new version (those using it see what changed).
async fn share(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(save): ApiJson<ShareSave>,
) -> Result<Json<OwnPlugin>, ApiError> {
    let plugin = owned(&state, &current, &id).await?;
    let entries = crate::http::routes::team_library::plugin_entries(&state, &current.user).await?;
    let existing = entry_of(&entries, &plugin).map(|(e, _)| &e.template);
    let shared = Shared {
        plugin: id.clone(),
        version: plugin.manifest.version.clone(),
        note: save.note.trim().chars().take(500).collect(),
    };
    crate::http::routes::team_library::share_plugin(
        &state,
        &current.user,
        existing,
        &plugin.manifest.name,
        &plugin.manifest.description,
        save.scope.unwrap_or_default(),
        shared,
    )
    .await?;
    prune(&state, &id).await?;
    state
        .plugins()
        .record_grant(
            &id,
            Some(current.user.id),
            format!("Shared it ({})", plugin.manifest.version),
        )
        .await;
    let entries = crate::http::routes::team_library::plugin_entries(&state, &current.user).await?;
    let entry = entry_of(&entries, &plugin).map(|(e, _)| e);
    Ok(Json(own_view(&state, plugin.clone(), current.user.id, entry)))
}

/// Shares it no more: those it was shared with no longer use it.
async fn unshare(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let plugin = owned(&state, &current, &id).await?;
    drop_entries(&state, &current.user, &plugin).await?;
    prune(&state, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What a person allows their plugin, and where.
#[derive(Debug, Deserialize, TS)]
pub struct UseSave {
    pub granted: Permissions,
    /// Only in these of their projects; none: in all.
    #[serde(default)]
    #[ts(optional)]
    pub projects: Option<Vec<ProjectId>>,
}

async fn turn_on(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(save): ApiJson<UseSave>,
) -> Result<Json<OwnPlugin>, ApiError> {
    may_use(&state, &current, &id).await?;
    let used = state
        .plugins()
        .turn_on(&id, current.user.id, &save.granted, save.projects)
        .await?;
    state
        .plugins()
        .record_grant(
            &id,
            Some(current.user.id),
            format!(
                "Turned it on for themselves: {}",
                crate::http::routes::plugin_grant_words(&used.granted)
            ),
        )
        .await;
    let plugin = state.plugins().get(&id).await?;
    let entries = crate::http::routes::team_library::plugin_entries(&state, &current.user).await?;
    let entry = entry_of(&entries, &plugin).map(|(e, _)| e);
    Ok(Json(own_view(&state, plugin.clone(), current.user.id, entry)))
}

async fn turn_off(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.plugins().turn_off(&id, current.user.id).await?;
    state
        .plugins()
        .record_grant(&id, Some(current.user.id), "Turned it off for themselves".into())
        .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Besides the admins, who may install plugins for everyone.
#[derive(Debug, Default, Serialize, Deserialize, TS)]
pub struct PluginManagers {
    #[serde(default)]
    pub users: Vec<UserId>,
    #[serde(default)]
    pub groups: Vec<stithy_core::UserGroupId>,
}

/// Who to name, and who no longer: applied to the managers as they are, so
/// two admins changing them at once both have their way.
#[derive(Debug, Default, Deserialize, TS)]
#[ts(rename = "PluginManagersChange")]
pub struct ManagersChange {
    #[serde(default)]
    #[ts(optional)]
    pub add: Option<PluginManagers>,
    #[serde(default)]
    #[ts(optional)]
    pub remove: Option<PluginManagers>,
}

fn members(m: Option<PluginManagers>) -> Vec<String> {
    let m = m.unwrap_or_default();
    m.users
        .iter()
        .map(|u| format!("user:{u}"))
        .chain(m.groups.iter().map(|g| format!("group:{g}")))
        .collect()
}

fn admin(current: &CurrentUser) -> Result<(), ApiError> {
    if current.user.is_admin {
        Ok(())
    } else {
        Err(ApiError::Denied("Only an admin names the plugin managers.".into()))
    }
}

async fn managers(State(state): State<AppState>, _: CurrentUser) -> Result<Json<PluginManagers>, ApiError> {
    let mut out = PluginManagers {
        users: Vec::new(),
        groups: Vec::new(),
    };
    for member in state.plugins().managers().await? {
        match member.split_once(':') {
            Some(("user", id)) => out.users.extend(id.parse().ok().map(UserId)),
            Some(("group", id)) => out.groups.extend(id.parse().ok().map(stithy_core::UserGroupId)),
            _ => {}
        }
    }
    Ok(Json(out))
}

/// Names plugin managers, or no longer.
async fn change_managers(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(change): ApiJson<ManagersChange>,
) -> Result<Json<PluginManagers>, ApiError> {
    admin(&current)?;
    state
        .plugins()
        .change_managers(&members(change.add), &members(change.remove))
        .await?;
    managers(State(state), current).await
}

/// A person's own plugin as the managers see it: never what it shows.
#[derive(Debug, Serialize, TS)]
pub struct PeoplesPlugin {
    pub plugin: PluginInfo,
    /// How many people turned it on.
    pub users: u32,
}

async fn peoples(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<PeoplesPlugin>>, ApiError> {
    crate::http::routes::plugin_manager(&state, &current).await?;
    let mut out: Vec<PeoplesPlugin> = state
        .plugins()
        .list()
        .await?
        .into_iter()
        .filter(|p| p.owner.is_some())
        .map(|plugin| PeoplesPlugin {
            users: u32::try_from(state.plugins().uses_of(&plugin.manifest.id).len()).unwrap_or(u32::MAX),
            plugin,
        })
        .collect();
    out.sort_by(|a, b| a.plugin.manifest.name.cmp(&b.plugin.manifest.name));
    Ok(Json(out))
}

/// Who uses an everyone's plugin's views and tools.
#[derive(Debug, Deserialize, TS)]
pub struct PluginGroups {
    /// These groups' members; left out: everyone.
    #[serde(default)]
    #[ts(optional)]
    pub groups: Option<Vec<stithy_core::UserGroupId>>,
}

/// A manager limits an everyone's plugin's views and tools to groups, or
/// gives them to everyone again.
async fn set_groups(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(save): ApiJson<PluginGroups>,
) -> Result<Json<PluginInfo>, ApiError> {
    crate::http::routes::plugin_manager(&state, &current).await?;
    if let Some(groups) = &save.groups {
        let known = state.store().user_groups().list().await.map_err(ServiceError::from)?;
        if let Some(g) = groups.iter().find(|g| !known.iter().any(|k| k.id == **g)) {
            return Err(ApiError::BadRequest(format!("There is no group {g}.")));
        }
    }
    let what = match &save.groups {
        None => "Let everyone use it".to_owned(),
        Some(g) => format!("Let only {} group(s) use it", g.len()),
    };
    let info = state.plugins().set_groups(&id, save.groups).await?;
    state.plugins().record_grant(&id, Some(current.user.id), what).await;
    Ok(Json(info))
}

/// A manager makes a person's own plugin everyone's; it waits for their grant.
async fn make_everyones(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<PluginInfo>, ApiError> {
    crate::http::routes::plugin_manager(&state, &current).await?;
    let plugin = state.plugins().get(&id).await?;
    drop_entries(&state, &current.user, &plugin).await?;
    let info = state.plugins().make_everyones(&id).await?;
    state
        .plugins()
        .record_grant(&id, Some(current.user.id), "Made it a plugin for everyone".into())
        .await;
    Ok(Json(info))
}
