//! A project's pages sites (Confluence's): signed in once, for plugins to
//! read pages that need it (`connections.page`).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;
use stithy_core::{PageSiteId, ProjectId};
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::{PageSiteInput, PageSites};

/// The project's pages sites, whose pages plugins read (knowledge checks its
/// sources there), and the trackers that read such sites.
pub(super) async fn page_sites(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<PageSites>, ApiError> {
    state.projects().get_managed(&current.user, id).await?;
    Ok(Json(state.imports().page_sites(id).await?))
}

/// What signing in to a site said.
#[derive(Serialize, TS)]
pub(super) struct PageSiteSaved {
    said: String,
}

pub(super) async fn add_page_site(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(input): ApiJson<PageSiteInput>,
) -> Result<(StatusCode, Json<PageSiteSaved>), ApiError> {
    state.projects().get_managed(&current.user, id).await?;
    let said = state.imports().save_page_site(id, input).await?;
    Ok((StatusCode::CREATED, Json(PageSiteSaved { said })))
}

pub(super) async fn delete_page_site(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, site)): Path<(ProjectId, PageSiteId)>,
) -> Result<StatusCode, ApiError> {
    state.projects().get_managed(&current.user, id).await?;
    state.imports().delete_page_site(id, site).await?;
    Ok(StatusCode::NO_CONTENT)
}
