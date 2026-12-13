//! The marketplace: what the catalogs offer, installing from them, updates
//! and going back. Anyone signed in sees what is offered; the plugin
//! managers install, update and go back.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::catalog::{EntryKind, Offer};
use stithy_core::plugin::PluginInfo;
use ts_rs::TS;

use super::plugins::manager;
use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::catalogs::CatalogInfo;

/// What the catalogs offer.
#[derive(Serialize, TS)]
pub struct Marketplace {
    pub catalogs: Vec<CatalogInfo>,
    pub offers: Vec<Offer>,
}

pub(super) async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Marketplace>, ApiError> {
    let hidden = hidden(&state, &current).await?;
    let mut catalogs = state.plugins().catalogs().infos();
    catalogs.retain(|c| c.id.as_ref().is_none_or(|id| !hidden.contains(id)));
    let mut offers = state.plugins().offers().await?;
    offers.retain(|o| !hidden.contains(&o.catalog));
    for o in offers.iter_mut().filter(|o| o.added) {
        o.on_for_me = state.plugins().used_by(&o.entry.id, current.user.id).await.is_ok();
    }
    Ok(Json(Marketplace { catalogs, offers }))
}

/// The catalogs of plugin collections the person doesn't reach.
async fn hidden(state: &AppState, current: &CurrentUser) -> Result<Vec<String>, ApiError> {
    Ok(state
        .collections()
        .hidden_catalogs(state.plugins().catalogs(), &current.user)
        .await?)
}

/// That catalog, unless it is a plugin collection's the person doesn't reach.
async fn reached(state: &AppState, current: &CurrentUser, catalog: &str) -> Result<(), ApiError> {
    if hidden(state, current).await?.iter().any(|h| h == catalog) {
        return Err(ApiError::NotFound);
    }
    Ok(())
}

/// Reads the catalogs again and installs the updates that don't wait.
pub(super) async fn refresh(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Marketplace>, ApiError> {
    manager(&state, &current).await?;
    state.plugins().catalogs().refresh().await;
    state.plugins().update_all().await;
    list(State(state), current).await
}

#[derive(Deserialize, TS)]
pub struct AddForPeople {
    /// A plugin collection's catalog.
    pub catalog: String,
    pub id: String,
}

/// Adds a plugin collection's plugin for the collection's people: installed
/// once as a person's own (held by who made the collection) and shared with
/// the collection's scope; each person turns it on for themselves, with
/// what they allow it. Anyone the collection is for may.
pub(super) async fn add_for_people(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<AddForPeople>,
) -> Result<(StatusCode, Json<PluginInfo>), ApiError> {
    use crate::services::ServiceError;
    reached(&state, &current, &req.catalog).await?;
    let plugins = state.plugins();
    let collection = plugins.catalogs().collection_of(&req.catalog).ok_or_else(|| {
        ServiceError::Invalid(
            "Only a plugin collection's plugins are added for its people; a plugin manager installs the others.".into(),
        )
    })?;
    let c = state
        .store()
        .plugin_collections()
        .get(collection)
        .await
        .map_err(ServiceError::from)?
        .ok_or(ApiError::NotFound)?;
    let (catalog, entry) = plugins
        .catalogs()
        .entry(Some(&req.catalog), EntryKind::Plugin, &req.id)
        .ok_or(ApiError::NotFound)?;
    if let Ok(info) = plugins.get(&req.id).await {
        if info.owner.is_some() && info.catalog.as_deref() == Some(catalog.as_str()) {
            return Ok((StatusCode::OK, Json(info)));
        }
        return Err(
            ServiceError::Conflict(format!("Another plugin called “{}” is installed here already.", req.id)).into(),
        );
    }
    let version = entry.newest().ok_or(ApiError::NotFound)?.clone();
    let holder = match c.created_by {
        Some(id) => state
            .store()
            .users()
            .get(id)
            .await
            .map_err(ServiceError::from)?
            .unwrap_or_else(|| current.user.clone()),
        None => current.user.clone(),
    };
    let bytes = plugins
        .catalogs()
        .fetch(&catalog, &version.file, &version.sha256)
        .await
        .map_err(ServiceError::Invalid)?;
    let info = plugins.install_own_from(&bytes, &holder, Some(&catalog)).await?;
    // For the collection's people: shared where the collection is (one person's: theirs alone).
    if c.owner_id.is_none() {
        super::team_library::share_plugin(
            &state,
            &holder,
            None,
            &info.manifest.name,
            &info.manifest.description,
            super::team_library::Scope {
                group: c.group_id,
                project: c.scope_project_id,
            },
            super::own_plugins::Shared {
                plugin: info.manifest.id.clone(),
                version: info.manifest.version.clone(),
                note: format!("From {}", c.name),
            },
        )
        .await?;
    }
    plugins
        .record_grant(
            &info.manifest.id,
            Some(current.user.id),
            format!(
                "Added {} {} for the people of {}",
                info.manifest.name, info.manifest.version, c.name
            ),
        )
        .await;
    Ok((StatusCode::CREATED, Json(info)))
}

#[derive(Deserialize, TS)]
pub struct InstallRequest {
    /// The catalog's id.
    pub catalog: String,
    pub id: String,
    /// None: the newest this Stithy runs.
    #[serde(default)]
    #[ts(optional)]
    pub version: Option<String>,
    /// The person saw what it asks and allows it all.
    #[serde(default)]
    pub allow: bool,
}

/// Installs a plugin from a catalog, or updates it to that version.
pub(super) async fn install(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<InstallRequest>,
) -> Result<(StatusCode, Json<PluginInfo>), ApiError> {
    manager(&state, &current).await?;
    reached(&state, &current, &req.catalog).await?;
    let (catalog, entry) = state
        .plugins()
        .catalogs()
        .entry(Some(&req.catalog), EntryKind::Plugin, &req.id)
        .ok_or(ApiError::NotFound)?;
    let before = state.plugins().get(&req.id).await.ok();
    let by = format!("user:{}", current.user.username);
    let info = state
        .plugins()
        .install_entry(&catalog, &entry, req.version.as_deref(), &by, req.allow)
        .await?;
    let what = match before {
        Some(b) => format!(
            "Updated {} from {} to {}",
            info.manifest.name, b.manifest.version, info.manifest.version
        ),
        None => format!("Added {} {} for everyone", info.manifest.name, info.manifest.version),
    };
    state.plugins().record_grant(&req.id, Some(current.user.id), what).await;
    Ok((StatusCode::CREATED, Json(info)))
}

#[derive(Deserialize, TS)]
pub struct SkipRequest {
    pub version: String,
}

/// "Not now" to a newer version.
pub(super) async fn skip(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    ApiJson(req): ApiJson<SkipRequest>,
) -> Result<StatusCode, ApiError> {
    manager(&state, &current).await?;
    state.plugins().skip_update(&id, &req.version).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Goes back to the version it had before its last update.
pub(super) async fn back(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<PluginInfo>, ApiError> {
    manager(&state, &current).await?;
    let before = state.plugins().get(&id).await?;
    let info = state
        .plugins()
        .go_back(&id, &format!("user:{}", current.user.username))
        .await?;
    state
        .plugins()
        .record_grant(
            &id,
            Some(current.user.id),
            format!(
                "Went back from {} {} to {}",
                info.manifest.name, before.manifest.version, info.manifest.version
            ),
        )
        .await;
    Ok(Json(info))
}

#[derive(Deserialize, TS)]
pub struct AddRequest {
    /// The catalog's id.
    pub catalog: String,
    /// `workflow`, `block`, or `item` (of a category a plugin adds).
    pub kind: EntryKind,
    pub id: String,
    #[serde(default)]
    #[ts(optional)]
    pub version: Option<String>,
    /// Its name in the library; the catalog's when left out.
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    /// Takes the place of the person's entry of that name.
    #[serde(default)]
    pub replace: bool,
    /// The person saw which plugins it needs and what they may do: install
    /// those not installed, allowed what they ask.
    #[serde(default)]
    pub install_plugins: bool,
    /// An item's project, when its category goes into one.
    #[serde(default)]
    #[ts(optional, type = "string")]
    pub project: Option<stithy_core::ProjectId>,
}

/// A workflow or block added to the library, and the plugins installed for it.
#[derive(Serialize, TS)]
pub struct Added {
    /// The library's new entry (a workflow, a block).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub entry: Option<crate::services::templates::LibraryEntry>,
    /// Where an item went, as its plugin says (its page).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub link: Option<String>,
    pub plugins: Vec<PluginInfo>,
}

/// Adds a catalog's workflow or block to the person's library, installing
/// the plugins whose kinds of node it uses first (a plugin manager's, and
/// only when asked to).
pub(super) async fn add(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<AddRequest>,
) -> Result<(StatusCode, Json<Added>), ApiError> {
    use crate::services::templates::{EntryFile, Import, check_format, import, spec_from_file};
    use crate::services::{ServiceError, ServiceResult};
    if req.kind == EntryKind::Item {
        return add_item(state, current, req).await;
    }
    if req.kind == EntryKind::Plugin {
        return Err(ServiceError::Invalid("a plugin is installed, not added".into()).into());
    }
    reached(&state, &current, &req.catalog).await?;
    let plugins = state.plugins();
    let (catalog, entry) = plugins
        .catalogs()
        .entry(Some(&req.catalog), req.kind, &req.id)
        .ok_or(ApiError::NotFound)?;
    let version = match &req.version {
        Some(v) => entry.version(v),
        None => entry.newest(),
    }
    .ok_or(ApiError::NotFound)?
    .clone();
    let bytes = plugins
        .catalogs()
        .fetch(&catalog, &version.file, &version.sha256)
        .await
        .map_err(ServiceError::Invalid)?;
    let file: EntryFile = serde_json::from_slice(&bytes)
        .map_err(|e| ServiceError::Invalid(format!("{} isn't a library file: {e}", entry.name)))?;
    check_format(file.stithy_team_library)?;
    let spec = spec_from_file(file.kind, &file.spec)?;

    // The plugins its nodes need, each once.
    let mut needed: Vec<String> = version
        .needs
        .iter()
        .chain(spec.plugin_kinds().iter())
        .filter_map(|k| k.split_once('/').map(|(p, _)| p.to_owned()))
        .collect();
    needed.sort();
    needed.dedup();
    let mut missing = Vec::new();
    for id in needed {
        if plugins.get(&id).await.is_err() {
            let offer = plugins.catalogs().entry(None, EntryKind::Plugin, &id).ok_or_else(|| {
                ServiceError::Invalid(format!(
                    "{} needs the plugin “{id}”, which no catalog offers",
                    entry.name
                ))
            })?;
            missing.push(offer);
        }
    }
    let mut installed = Vec::new();
    if !missing.is_empty() {
        let names: Vec<&str> = missing.iter().map(|(_, e)| e.name.as_str()).collect();
        if !req.install_plugins {
            return Err(
                ServiceError::Conflict(format!("{} needs {} installed first", entry.name, names.join(", "))).into(),
            );
        }
        if !super::own_plugins::may_manage(&state, &current.user).await {
            return Err(ServiceError::Denied(format!(
                "{} needs {}: ask an admin to install {}",
                entry.name,
                names.join(", "),
                if names.len() == 1 { "it" } else { "them" }
            ))
            .into());
        }
        let by = format!("user:{}", current.user.username);
        for (c, e) in &missing {
            let info: ServiceResult<PluginInfo> = plugins.install_entry(c, e, None, &by, true).await;
            let info = info?;
            plugins
                .record_grant(
                    &info.manifest.id,
                    Some(current.user.id),
                    format!(
                        "Added {} {} for {}",
                        info.manifest.name, info.manifest.version, entry.name
                    ),
                )
                .await;
            installed.push(info);
        }
    }
    let (added, _) = import(
        &state,
        &current.user,
        Import {
            file,
            name: req.name,
            replace: req.replace,
        },
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(Added {
            entry: Some(added),
            link: None,
            plugins: installed,
        }),
    ))
}

/// Hands an item of a category a plugin adds (an automation) to that
/// plugin, which makes it (in the project picked) and says where it is.
async fn add_item(
    state: AppState,
    current: CurrentUser,
    req: AddRequest,
) -> Result<(StatusCode, Json<Added>), ApiError> {
    use crate::services::ServiceError;
    let plugins = state.plugins();
    let (catalog, entry) = plugins
        .catalogs()
        .entry(Some(&req.catalog), EntryKind::Item, &req.id)
        .ok_or(ApiError::NotFound)?;
    let category = entry.category.clone().unwrap_or_default();
    // The category before fetching its file: a missing plugin is said first.
    crate::services::catalog_items::category(&state, &current.user, &category).await?;
    let version = match &req.version {
        Some(v) => entry.version(v),
        None => entry.newest(),
    }
    .ok_or(ApiError::NotFound)?
    .clone();
    let bytes = plugins
        .catalogs()
        .fetch(&catalog, &version.file, &version.sha256)
        .await
        .map_err(ServiceError::Invalid)?;
    let item: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| ServiceError::Invalid(format!("{} isn't JSON: {e}", entry.name)))?;
    let name = req.name.as_deref().unwrap_or(&entry.name);
    let link = crate::services::catalog_items::add(&state, &current.user, &category, req.project, name, item).await?;
    Ok((
        StatusCode::CREATED,
        Json(Added {
            entry: None,
            link,
            plugins: Vec::new(),
        }),
    ))
}
