//! Users: the list (for names and authors), and the user's own account. Adding
//! and managing users: user_admin.rs.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{User, UserId, clean_display_name};
use ts_rs::TS;

use crate::auth;
use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};

pub fn password_ok(password: &str) -> Result<(), ApiError> {
    auth::check_password_policy(password).map_err(|e| ApiError::BadRequest(e.to_string()))
}

pub async fn get_user(state: &AppState, id: UserId) -> Result<User, ApiError> {
    state.store().users().get(id).await?.ok_or(ApiError::NotFound)
}

/// A user with the runner their agents run on.
#[derive(Serialize, TS)]
pub struct UserView {
    #[serde(flatten)]
    user: User,
    /// The name of their default runner ("C's laptop"); none: they have none yet.
    runs_as: Option<String>,
}

pub fn view(state: &AppState, user: User) -> UserView {
    UserView {
        runs_as: state.sessions().runners().default_name(&user),
        user,
    }
}

/// Everyone sees the enabled users (to add them to projects and to name
/// authors); admins see all of them.
pub(super) async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<UserView>>, ApiError> {
    let users = state.store().users().list().await?;
    Ok(Json(
        users
            .into_iter()
            .filter(|u| current.user.is_admin || !u.disabled)
            .map(|u| view(&state, u))
            .collect(),
    ))
}

#[derive(Deserialize)]
pub(super) struct UpdateAccount {
    display_name: Option<String>,
}

pub(super) async fn update_account(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<UpdateAccount>,
) -> Result<Json<User>, ApiError> {
    let name = clean_display_name(req.display_name.as_deref());
    state
        .store()
        .users()
        .set_display_name(current.user.id, name.as_deref())
        .await?;
    Ok(Json(get_user(&state, current.user.id).await?))
}

#[derive(Deserialize)]
pub(super) struct ChangePassword {
    current_password: String,
    new_password: String,
}

/// Changes the user's own password; other sessions of theirs are logged out.
pub(super) async fn change_password(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<ChangePassword>,
) -> Result<StatusCode, ApiError> {
    let limiter = state.login_limiter();
    let key = format!("user:{}", current.user.username);
    if limiter.is_blocked(&key) {
        return Err(ApiError::TooManyRequests);
    }
    let found = state
        .store()
        .users()
        .find_by_username(&current.user.username)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    if !auth::verify_password_blocking(req.current_password, found.password_hash).await {
        limiter.record_failure(&key);
        return Err(ApiError::BadRequest("the current password is wrong".into()));
    }
    limiter.reset(&key);
    password_ok(&req.new_password)?;
    let hash = auth::hash_password_blocking(req.new_password).await?;
    state.store().users().set_password(current.user.id, &hash).await?;
    state
        .store()
        .auth_sessions()
        .delete_others(current.user.id, &current.session.token_hash)
        .await?;
    tracing::info!(username = %current.user.username, "password changed");
    Ok(StatusCode::NO_CONTENT)
}

fn avatars(state: &AppState) -> crate::services::avatars::Avatars {
    crate::services::avatars::Avatars::new(&state.config().data_dir)
}

/// Who has a picture, by user id, with its version (to put in its address).
pub(super) async fn avatar_list(
    State(state): State<AppState>,
    _: CurrentUser,
) -> Result<Json<std::collections::HashMap<UserId, i64>>, ApiError> {
    Ok(Json(avatars(&state).list().await?))
}

/// A person's picture. Its address names its version, so it's kept for good.
pub(super) async fn avatar(
    State(state): State<AppState>,
    _: CurrentUser,
    axum::extract::Path(id): axum::extract::Path<UserId>,
) -> Result<axum::response::Response, ApiError> {
    use axum::http::header;
    use axum::response::IntoResponse;

    let (bytes, media_type) = avatars(&state).get(id).await?;
    Ok((
        [
            (header::CONTENT_TYPE, media_type),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "private, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Serialize)]
pub(super) struct AvatarSet {
    version: i64,
}

/// One's own picture: the image as the body.
pub(super) async fn set_avatar(
    State(state): State<AppState>,
    current: CurrentUser,
    body: axum::body::Bytes,
) -> Result<Json<AvatarSet>, ApiError> {
    let version = avatars(&state).set(current.user.id, &body).await?;
    Ok(Json(AvatarSet { version }))
}

pub(super) async fn remove_avatar(State(state): State<AppState>, current: CurrentUser) -> Result<StatusCode, ApiError> {
    avatars(&state).remove(current.user.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
