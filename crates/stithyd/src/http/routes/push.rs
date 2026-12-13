//! Web Push: the VAPID key and this device's subscription.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use serde::{Deserialize, Serialize};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::NewSubscription;

#[derive(Serialize)]
pub(super) struct PushKey {
    public_key: String,
}

pub(super) async fn key(State(state): State<AppState>, _: CurrentUser) -> Json<PushKey> {
    Json(PushKey {
        public_key: state.push().public_key().to_owned(),
    })
}

pub(super) async fn subscribe(
    State(state): State<AppState>,
    current: CurrentUser,
    headers: HeaderMap,
    ApiJson(sub): ApiJson<NewSubscription>,
) -> Result<StatusCode, ApiError> {
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    state.push().subscribe(&current.user, sub, user_agent).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct Unsubscribe {
    endpoint: String,
}

pub(super) async fn unsubscribe(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<Unsubscribe>,
) -> Result<StatusCode, ApiError> {
    state.push().unsubscribe(&current.user, &req.endpoint).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(super) struct TestResult {
    /// Devices the push services accepted the notification for.
    delivered: usize,
}

pub(super) async fn test(State(state): State<AppState>, current: CurrentUser) -> Result<Json<TestResult>, ApiError> {
    let delivered = state.push().send_test(&current.user).await?;
    Ok(Json(TestResult { delivered }))
}
