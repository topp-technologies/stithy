//! Tool API for agents, authenticated by their session's hook token. The MCP
//! proxy (`stithyd mcp`) and the pi extension translate to it.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use stithy_core::{AgentSession, SessionId};

use super::hooks::HOOK_TOKEN_HEADER;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::agent_tools::{ToolOutput, ToolView};

async fn caller(state: &AppState, id: SessionId, headers: &HeaderMap) -> Result<AgentSession, ApiError> {
    let token = headers
        .get(HOOK_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or(ApiError::Unauthorized)?;
    Ok(state.sessions().verify_token(id, token).await?)
}

#[derive(Serialize)]
pub(super) struct ToolList {
    tools: Vec<ToolView>,
}

pub(super) async fn list_tools(
    State(state): State<AppState>,
    Path(id): Path<SessionId>,
    headers: HeaderMap,
) -> Result<Json<ToolList>, ApiError> {
    let session = caller(&state, id, &headers).await?;
    Ok(Json(ToolList {
        tools: state.agent_tools().specs_for(&session).await?,
    }))
}

pub(super) async fn call_tool(
    State(state): State<AppState>,
    Path((id, tool)): Path<(SessionId, String)>,
    headers: HeaderMap,
    ApiJson(args): ApiJson<serde_json::Value>,
) -> Result<Json<ToolOutput>, ApiError> {
    let session = caller(&state, id, &headers).await?;
    Ok(Json(state.agent_tools().call(&session, &tool, &args).await))
}

#[derive(Deserialize)]
pub(super) struct ModeQuery {
    current: String,
}

#[derive(Serialize)]
pub(super) struct ModeRequest {
    /// The mode to switch to; none when nothing was asked in time.
    mode: Option<String>,
}

/// Long poll of a harness extension while its harness waits on something of
/// its own (omp's plan review): the answer its adapter made of a follow-up
/// (`follow_up`; omp's `{choice, feedback}`), or `{}` after a while.
pub(super) async fn answer(
    State(state): State<AppState>,
    Path(id): Path<SessionId>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    caller(&state, id, &headers).await?;
    let answer = state.sessions().answer(id, std::time::Duration::from_secs(25)).await;
    Ok(Json(answer.unwrap_or_else(|| serde_json::json!({}))))
}

/// Long poll of the pi extension: answers once the session is asked to
/// switch away from its current mode, or after a while with no mode.
pub(super) async fn mode_request(
    State(state): State<AppState>,
    Path(id): Path<SessionId>,
    Query(query): Query<ModeQuery>,
    headers: HeaderMap,
) -> Result<Json<ModeRequest>, ApiError> {
    caller(&state, id, &headers).await?;
    let mode = state
        .sessions()
        .mode_request(id, &query.current, std::time::Duration::from_secs(25))
        .await;
    Ok(Json(ModeRequest { mode }))
}
