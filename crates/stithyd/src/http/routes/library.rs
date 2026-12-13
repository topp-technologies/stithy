//! The library's agents.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use stithy_core::{LibraryItem, LibraryItemId, ProjectId};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::{LibraryInput, LibraryItemView};

#[derive(Deserialize)]
pub(super) struct Scope {
    /// A project's agents besides the global ones; without it, the global ones.
    project: Option<ProjectId>,
}

pub(super) async fn list(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(q): Query<Scope>,
) -> Result<Json<Vec<LibraryItemView>>, ApiError> {
    Ok(Json(state.library().list(&current.user, q.project).await?))
}

pub(super) async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(q): Query<Scope>,
    ApiJson(input): ApiJson<LibraryInput>,
) -> Result<(StatusCode, Json<LibraryItem>), ApiError> {
    let item = state.library().create(&current.user, q.project, input).await?;
    Ok((StatusCode::CREATED, Json(item)))
}

pub(super) async fn update(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<LibraryItemId>,
    ApiJson(input): ApiJson<LibraryInput>,
) -> Result<Json<LibraryItem>, ApiError> {
    Ok(Json(state.library().update(&current.user, id, input).await?))
}

pub(super) async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<LibraryItemId>,
) -> Result<StatusCode, ApiError> {
    state.library().delete(&current.user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
