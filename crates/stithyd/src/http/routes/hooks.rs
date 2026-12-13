use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use stithy_core::SessionId;

use crate::http::{ApiError, AppState};

pub const HOOK_TOKEN_HEADER: &str = "x-stithy-hook-token";

/// Receives events from agent instrumentation (Claude hooks, the pi extension).
/// Authenticated by the per-session token handed to the terminal, not by cookie.
///
/// The harness answers the hook when Stithy has something to say about it:
/// a read-only agent about to change something is refused; when a task's
/// agent asks the user with its harness's own tool, Stithy puts the questions
/// on the task instead and the harness skips its prompt (Claude Code: a
/// denied tool call).
pub(super) async fn receive(
    State(state): State<AppState>,
    Path(id): Path<SessionId>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let token = headers
        .get(HOOK_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or(ApiError::Unauthorized)?;
    let payload: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| ApiError::BadRequest(format!("invalid JSON: {e}")))?;
    let (session, questions) = state.sessions().handle_hook(id, token, &payload).await?;
    let asked = match questions {
        Some(questions) => state.assistant().take_over(&session, questions).await?,
        None => None,
    };
    let reply = state.sessions().hook_reply(&session, &payload, asked).await;
    Ok(match reply {
        Some(reply) => Json(reply).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}
