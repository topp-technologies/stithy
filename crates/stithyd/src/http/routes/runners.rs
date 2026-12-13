//! People's runners: pairing a machine with a one-time code, the
//! runners' WebSocket, and a person's (or an admin's) list of them.

use std::net::SocketAddr;

use axum::Json;
use axum::Router;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use stithy_core::{RunnerId, UserId, now_unix};
use ts_rs::TS;

use crate::http::session::{self, CurrentUser};
use crate::http::{ApiError, ApiJson, AppState};
use crate::runner::hub::RunnerInfo;

/// How long a pairing code works.
const CODE_SECS: i64 = 15 * 60;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/runners", get(mine))
        .route("/runners/all", get(all))
        .route("/runners/code", post(new_code))
        .route("/runners/pair", post(pair))
        .route("/runners/connect", get(connect))
        .route("/runners/{runner}", axum::routing::patch(rename).delete(revoke))
        .route("/runners/{runner}/default", post(make_default))
}

fn hash(code: &str) -> String {
    let code: String = code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    sha2::Sha256::digest(code.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The person's runners.
async fn mine(State(state): State<AppState>, current: CurrentUser) -> Json<Vec<RunnerInfo>> {
    Json(state.hub().list(Some(current.user.id)))
}

/// Every runner on the server, for admins.
async fn all(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<RunnerInfo>>, ApiError> {
    if !current.user.is_admin {
        return Err(ApiError::Forbidden("only admins see everyone's runners"));
    }
    Ok(Json(state.hub().list(None)))
}

#[derive(Deserialize)]
struct CodeFor {
    /// A service account's, for admins (it has no sign-in to pair from).
    user_id: Option<UserId>,
}

/// A code that pairs a runner, and the command that uses it.
#[derive(Serialize, TS)]
pub struct PairingCode {
    pub code: String,
    #[ts(type = "number")]
    pub expires_at: i64,
}

async fn new_code(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(wanted): ApiJson<CodeFor>,
) -> Result<Json<PairingCode>, ApiError> {
    let user = match wanted.user_id {
        Some(id) if id != current.user.id => {
            if !current.user.is_admin {
                return Err(ApiError::Forbidden("only admins pair runners for others"));
            }
            let user = super::users::get_user(&state, id).await?;
            if !user.service {
                return Err(ApiError::BadRequest(
                    "people pair their own runners (Settings → Account → Runners); admins only pair service accounts'"
                        .into(),
                ));
            }
            user.id
        }
        _ => current.user.id,
    };
    Ok(Json(make_code(state.store(), user).await?))
}

/// A one-time code that pairs a runner with `user`: from the web, or from
/// `stithyd runner code` on the server.
pub async fn make_code(store: &stithy_store::Store, user: UserId) -> anyhow::Result<PairingCode> {
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    // Easy to type: no 0/O, 1/I.
    const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let raw: String = bytes
        .iter()
        .map(|b| LETTERS[usize::from(*b) % LETTERS.len()] as char)
        .collect();
    let code = format!("{}-{}", &raw[..5], &raw[5..]);
    let expires_at = now_unix() + CODE_SECS;
    store.runners().add_code(&hash(&code), user, expires_at).await?;
    Ok(PairingCode { code, expires_at })
}

#[derive(Deserialize)]
struct Pair {
    code: String,
    name: String,
    /// The runner's Ed25519 public key, base64.
    public_key: String,
}

#[derive(Serialize)]
struct Paired {
    runner: RunnerId,
}

/// A runner pairs with the code its person got: no sign-in, the code is it.
async fn pair(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<Pair>,
) -> Result<(StatusCode, Json<Paired>), ApiError> {
    use base64::Engine;
    let addr_key = format!("pair:{}", session::client_addr(&headers, peer, &state));
    let limiter = state.login_limiter();
    if limiter.is_blocked(&addr_key) {
        return Err(ApiError::TooManyRequests);
    }
    let key = base64::engine::general_purpose::STANDARD
        .decode(req.public_key.trim())
        .ok()
        .filter(|k| k.len() == 32)
        .ok_or_else(|| ApiError::BadRequest("not an Ed25519 public key".into()))?;
    let Some(user) = state.store().runners().take_code(&hash(&req.code), now_unix()).await? else {
        limiter.record_failure(&addr_key);
        return Err(ApiError::BadRequest(
            "that code is unknown or used up: make a new one under Settings → Account → Runners".into(),
        ));
    };
    let name: String = req.name.trim().chars().filter(|c| !c.is_control()).take(80).collect();
    let name = if name.is_empty() { "A machine".to_owned() } else { name };
    let public_key = base64::engine::general_purpose::STANDARD.encode(key);
    let stored = match state
        .store()
        .runners()
        .create(user, &name, &public_key, now_unix())
        .await
    {
        Ok(stored) => stored,
        Err(stithy_store::StoreError::Conflict) => {
            return Err(ApiError::Conflict("this runner is paired already".into()));
        }
        Err(e) => return Err(e.into()),
    };
    let id = stored.id;
    state.hub().add(stored);
    tracing::info!(runner = %id, %name, "a runner was paired");
    Ok((StatusCode::CREATED, Json(Paired { runner: id })))
}

/// A runner's connection: it proves who it is with its key.
async fn connect(State(state): State<AppState>, ws: WebSocketUpgrade) -> Response {
    let hub = state.hub().clone();
    ws.max_message_size(64 * 1024 * 1024)
        .on_upgrade(move |socket| hub.accept(socket))
}

/// One of the person's runners, or any for an admin.
fn own(state: &AppState, current: &CurrentUser, id: RunnerId, admin_too: bool) -> Result<RunnerInfo, ApiError> {
    let info = state.hub().info_of(id).ok_or(ApiError::NotFound)?;
    if info.user_id == current.user.id || (admin_too && current.user.is_admin) {
        Ok(info)
    } else {
        Err(ApiError::NotFound)
    }
}

#[derive(Deserialize)]
struct Rename {
    name: String,
}

async fn rename(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<RunnerId>,
    ApiJson(req): ApiJson<Rename>,
) -> Result<Json<RunnerInfo>, ApiError> {
    let info = own(&state, &current, id, true)?;
    let name: String = req.name.trim().chars().filter(|c| !c.is_control()).take(80).collect();
    if name.is_empty() {
        return Err(ApiError::BadRequest("give it a name".into()));
    }
    state.store().runners().rename(id, &name).await?;
    state.hub().refresh(info.user_id).await?;
    state.hub().info_of(id).map(Json).ok_or(ApiError::NotFound)
}

async fn make_default(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<RunnerId>,
) -> Result<Json<Vec<RunnerInfo>>, ApiError> {
    let info = own(&state, &current, id, true)?;
    state.store().runners().set_default(info.user_id, id).await?;
    state.hub().refresh(info.user_id).await?;
    Ok(Json(state.hub().list(Some(info.user_id))))
}

/// Revokes a runner: it can't connect again until paired anew.
async fn revoke(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<RunnerId>,
) -> Result<StatusCode, ApiError> {
    let info = own(&state, &current, id, true)?;
    // Its sessions end with it: nothing could reach them any more.
    state.sessions().end_on_runner(&id.to_string(), &info.name).await?;
    state.store().runners().delete(id).await?;
    state.hub().remove(id);
    state.hub().refresh(info.user_id).await?;
    tracing::info!(runner = %id, by = %current.user.username, "a runner was revoked");
    Ok(StatusCode::NO_CONTENT)
}
