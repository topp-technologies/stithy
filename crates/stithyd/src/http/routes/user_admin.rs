//! Several users: administering them, and project members.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{ProjectId, ProjectRole, User, UserId, Username, clean_display_name};
use stithy_store::StoreError;
use ts_rs::TS;

use crate::auth;
use crate::http::routes::users::{UserView, get_user, password_ok, view};
use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use axum::Router;
use axum::routing::{get, patch, post, put};

/// The routes for several users, under `/api`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users", post(create))
        .route("/users/{user}", patch(update))
        .route("/users/{user}/password", post(reset_password))
        .route("/projects/{project}/members", get(members))
        .route(
            "/projects/{project}/members/{user}",
            put(set_member).delete(remove_member),
        )
}

fn require_admin(current: &CurrentUser) -> Result<(), ApiError> {
    if current.user.is_admin {
        Ok(())
    } else {
        Err(ApiError::Forbidden("only admins can manage users"))
    }
}

#[derive(Deserialize)]
pub struct NewUser {
    username: String,
    /// None for a service account.
    #[serde(default)]
    password: Option<String>,
    display_name: Option<String>,
    #[serde(default)]
    is_admin: bool,
    /// A service account: never signs in; automations run as it.
    #[serde(default)]
    service: bool,
}

pub async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<NewUser>,
) -> Result<(StatusCode, Json<User>), ApiError> {
    require_admin(&current)?;
    let username = Username::parse(&req.username).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let users = state.store().users();
    let created = if req.service {
        if req.is_admin {
            return Err(ApiError::BadRequest("a service account can't be an admin".into()));
        }
        users.create_service(&username).await
    } else {
        let password = req
            .password
            .ok_or_else(|| ApiError::BadRequest("enter a password".into()))?;
        password_ok(&password)?;
        let hash = auth::hash_password_blocking(password).await?;
        users.create(&username, &hash, req.is_admin).await
    };
    let mut user = match created {
        Ok(user) => user,
        Err(StoreError::Conflict) => return Err(ApiError::Conflict(format!("{username} already exists"))),
        Err(e) => return Err(e.into()),
    };
    user.display_name = clean_display_name(req.display_name.as_deref());
    if user.display_name.is_some() {
        users.set_display_name(user.id, user.display_name.as_deref()).await?;
    }
    tracing::info!(%username, service = req.service, by = %current.user.username, "user created");
    Ok((StatusCode::CREATED, Json(user)))
}

#[derive(Deserialize)]
pub struct UpdateUser {
    /// An empty string clears it.
    display_name: Option<String>,
    is_admin: Option<bool>,
    disabled: Option<bool>,
}

pub async fn update(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<UserId>,
    ApiJson(req): ApiJson<UpdateUser>,
) -> Result<Json<UserView>, ApiError> {
    require_admin(&current)?;
    let user = get_user(&state, id).await?;
    let users = state.store().users();
    if let Some(name) = &req.display_name {
        users
            .set_display_name(id, clean_display_name(Some(name)).as_deref())
            .await?;
    }
    if req.is_admin == Some(true) && user.service {
        return Err(ApiError::BadRequest("a service account can't be an admin".into()));
    }
    if let Some(is_admin) = req.is_admin
        && !users.set_admin(id, is_admin).await?
    {
        return Err(ApiError::Conflict("at least one enabled admin must remain".into()));
    }
    if let Some(disabled) = req.disabled {
        if disabled && id == current.user.id {
            return Err(ApiError::Conflict("you cannot disable your own account".into()));
        }
        if !users.set_disabled(id, disabled).await? {
            return Err(ApiError::Conflict("at least one enabled admin must remain".into()));
        }
        if disabled {
            let ended = state.store().auth_sessions().delete_for_user(id).await?;
            tracing::info!(username = %user.username, ended, by = %current.user.username, "user disabled");
        }
    }
    if req.disabled.is_some() || req.is_admin.is_some() {
        // Which projects the user sees may have changed.
        state.bus().publish(stithy_core::Event::ProjectsChanged);
    }
    Ok(Json(view(&state, get_user(&state, id).await?)))
}

#[derive(Deserialize)]
pub struct ResetPassword {
    password: String,
}

/// Sets another user's password and logs out their sessions.
pub async fn reset_password(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<UserId>,
    ApiJson(req): ApiJson<ResetPassword>,
) -> Result<StatusCode, ApiError> {
    require_admin(&current)?;
    let user = get_user(&state, id).await?;
    if user.service {
        return Err(ApiError::BadRequest(
            "a service account never signs in: it has no password".into(),
        ));
    }
    password_ok(&req.password)?;
    let hash = auth::hash_password_blocking(req.password).await?;
    state.store().users().set_password(id, &hash).await?;
    if id == current.user.id {
        state
            .store()
            .auth_sessions()
            .delete_others(id, &current.session.token_hash)
            .await?;
    } else {
        state.store().auth_sessions().delete_for_user(id).await?;
    }
    tracing::info!(username = %user.username, by = %current.user.username, "password reset");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, TS)]
#[ts(rename = "Member")]
pub struct MemberView {
    user: User,
    role: ProjectRole,
}

#[derive(Serialize, TS)]
pub struct MemberList {
    members: Vec<MemberView>,
    /// The current user may add, change and remove members.
    can_manage: bool,
}

pub async fn members(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<MemberList>, ApiError> {
    let (project, role) = state.projects().access(&current.user, id).await?;
    let members = state.projects().members(&project).await?;
    Ok(Json(MemberList {
        members: members
            .into_iter()
            .map(|m| MemberView {
                user: m.user,
                role: m.role,
            })
            .collect(),
        can_manage: current.user.is_admin || role == Some(ProjectRole::Owner),
    }))
}

#[derive(Deserialize)]
pub struct SetMember {
    role: ProjectRole,
}

/// Adds a member or changes their role.
pub async fn set_member(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, user)): Path<(ProjectId, UserId)>,
    ApiJson(req): ApiJson<SetMember>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    let user = get_user(&state, user).await?;
    state.projects().set_member(&project, &user, req.role).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes a member. Members may also remove themselves (leave).
pub async fn remove_member(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, user)): Path<(ProjectId, UserId)>,
) -> Result<StatusCode, ApiError> {
    let project = if user == current.user.id {
        state.projects().get_owned(&current.user, id).await?
    } else {
        state.projects().get_managed(&current.user, id).await?
    };
    state.projects().remove_member(&project, user).await?;
    Ok(StatusCode::NO_CONTENT)
}
