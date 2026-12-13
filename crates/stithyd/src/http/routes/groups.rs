//! Groups of users: an admin puts people together ("Backend",
//! "Design") so that what's shared, such as team library entries, can be for
//! them only.

use crate::http::session::CurrentUser;
use crate::http::{ApiError, AppState};
use crate::services::ServiceError;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use stithy_core::{UserGroupId, UserId, now_unix};
use ts_rs::TS;

/// A group as the Users page shows it.
#[derive(Debug, Serialize, TS)]
#[ts(rename = "UserGroupView")]
pub struct GroupView {
    pub id: UserGroupId,
    pub name: String,
    /// Its members; only an admin sees them for groups they aren't in.
    pub members: Vec<UserId>,
    /// The user is in it.
    pub mine: bool,
}

/// A new group, or a change to one.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "UserGroupSave")]
pub struct Save {
    pub name: String,
    pub members: Vec<UserId>,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/groups", get(list).post(create))
        .route("/groups/{id}", put(change).delete(remove))
}

fn store_err(e: stithy_store::StoreError) -> ApiError {
    match e {
        stithy_store::StoreError::Conflict => ApiError::Conflict("There is a group of that name already.".into()),
        e => ServiceError::from(e).into(),
    }
}

fn admin(current: &CurrentUser) -> Result<(), ApiError> {
    if current.user.is_admin {
        Ok(())
    } else {
        Err(ApiError::Denied("Only an admin manages groups.".into()))
    }
}

/// Everyone sees the groups' names (to share with them); members only an
/// admin, or someone in the group.
async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<GroupView>>, ApiError> {
    let groups = state.store().user_groups().list().await.map_err(store_err)?;
    Ok(Json(
        groups
            .into_iter()
            .map(|g| {
                let mine = g.members.contains(&current.user.id);
                GroupView {
                    id: g.id,
                    name: g.name,
                    members: if mine || current.user.is_admin {
                        g.members
                    } else {
                        Vec::new()
                    },
                    mine,
                }
            })
            .collect(),
    ))
}

fn name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(ApiError::BadRequest("Give the group a name.".into()));
    }
    if name.chars().count() > 60 {
        return Err(ApiError::BadRequest(
            "The name is too long (60 characters at most).".into(),
        ));
    }
    Ok(name.to_owned())
}

async fn members(state: &AppState, members: &[UserId]) -> Result<Vec<UserId>, ApiError> {
    let users = state.store().users().list().await.map_err(store_err)?;
    let mut out = Vec::new();
    for m in members {
        if !users.iter().any(|u| u.id == *m) {
            return Err(ApiError::BadRequest("A member isn't a user of this server.".into()));
        }
        if !out.contains(m) {
            out.push(*m);
        }
    }
    Ok(out)
}

async fn view(state: &AppState, id: UserGroupId, current: &CurrentUser) -> Result<GroupView, ApiError> {
    let g = state
        .store()
        .user_groups()
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or(ApiError::NotFound)?;
    Ok(GroupView {
        mine: g.members.contains(&current.user.id),
        id: g.id,
        name: g.name,
        members: g.members,
    })
}

async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<Save>,
) -> Result<(StatusCode, Json<GroupView>), ApiError> {
    admin(&current)?;
    let id = UserGroupId::new();
    let groups = state.store().user_groups();
    groups
        .create(id, &name(&req.name)?, now_unix())
        .await
        .map_err(store_err)?;
    groups
        .set_members(id, &members(&state, &req.members).await?)
        .await
        .map_err(store_err)?;
    Ok((StatusCode::CREATED, Json(view(&state, id, &current).await?)))
}

async fn change(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<UserGroupId>,
    Json(req): Json<Save>,
) -> Result<Json<GroupView>, ApiError> {
    admin(&current)?;
    let groups = state.store().user_groups();
    if !groups.rename(id, &name(&req.name)?).await.map_err(store_err)? {
        return Err(ApiError::NotFound);
    }
    groups
        .set_members(id, &members(&state, &req.members).await?)
        .await
        .map_err(store_err)?;
    Ok(Json(view(&state, id, &current).await?))
}

/// Removed, with what was shared with the group only.
async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<UserGroupId>,
) -> Result<StatusCode, ApiError> {
    admin(&current)?;
    if state.store().user_groups().delete(id).await.map_err(store_err)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}
