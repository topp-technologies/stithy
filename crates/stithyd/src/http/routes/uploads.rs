//! Files to send along with prompts.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use serde::Deserialize;
use stithy_core::{MAX_ATTACHMENT_BYTES, ProjectId, UploadId};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, AppState};
use crate::services::UploadView;

/// The largest request body: one file and some slack.
pub(super) const BODY_LIMIT: usize = MAX_ATTACHMENT_BYTES as usize + 64 * 1024;

#[derive(Deserialize)]
pub(super) struct UploadQuery {
    name: String,
}

/// The file is the request body; its type is the content type.
pub(super) async fn upload(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    Query(q): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<UploadView>), ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let media_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let upload = state
        .uploads()
        .save(&project, &current.user, &q.name, media_type, &body)
        .await?;
    Ok((StatusCode::CREATED, Json(upload)))
}

pub(super) async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<UploadId>,
) -> Result<StatusCode, ApiError> {
    state.uploads().remove(&current.user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
