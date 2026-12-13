//! Launch profiles.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use stithy_core::{Profile, ProfileId, ProfileSpec};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};

pub(super) async fn list_profiles(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<Profile>>, ApiError> {
    Ok(Json(state.profiles().list(&current.user).await?))
}

pub(super) async fn create_profile(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(spec): ApiJson<ProfileSpec>,
) -> Result<(StatusCode, Json<Profile>), ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(state.profiles().create(&current.user, spec).await?),
    ))
}

pub(super) async fn update_profile(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProfileId>,
    ApiJson(spec): ApiJson<ProfileSpec>,
) -> Result<Json<Profile>, ApiError> {
    Ok(Json(state.profiles().update(&current.user, id, spec).await?))
}

pub(super) async fn delete_profile(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProfileId>,
) -> Result<StatusCode, ApiError> {
    state.profiles().delete(&current.user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
