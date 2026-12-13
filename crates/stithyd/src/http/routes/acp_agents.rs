//! ACP agents an admin adds in Settings → Agents: each becomes a
//! harness. Only admins add and change them; their keys are set on each
//! runner.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use stithy_core::acp_agent::{AcpAgent, AcpAgentInput};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/acp-agents", get(list).post(add))
        .route("/acp-agents/{slug}", put(update).delete(remove))
}

fn admin(current: &CurrentUser) -> Result<(), ApiError> {
    if current.user.is_admin {
        Ok(())
    } else {
        Err(ApiError::Denied("Only admins add agents.".into()))
    }
}

async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<AcpAgent>>, ApiError> {
    admin(&current)?;
    Ok(Json(state.acp_agents().list().await?))
}

async fn add(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(input): ApiJson<AcpAgentInput>,
) -> Result<(StatusCode, Json<AcpAgent>), ApiError> {
    admin(&current)?;
    Ok((StatusCode::CREATED, Json(state.acp_agents().add(input).await?)))
}

async fn update(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(slug): Path<String>,
    ApiJson(input): ApiJson<AcpAgentInput>,
) -> Result<Json<AcpAgent>, ApiError> {
    admin(&current)?;
    Ok(Json(state.acp_agents().update(&slug, input).await?))
}

async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    admin(&current)?;
    state.acp_agents().remove(&slug).await?;
    Ok(StatusCode::NO_CONTENT)
}
