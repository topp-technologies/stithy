use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, header};
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use stithy_core::{User, Username, now_unix};
use stithy_store::AuthSession;
use ts_rs::TS;

use crate::auth;
use crate::http::session::{self, CurrentUser};
use crate::http::{ApiError, AppState};

#[derive(Deserialize)]
pub(super) struct LoginRequest {
    username: String,
    password: String,
    /// Stay signed in across browser restarts.
    #[serde(default)]
    remember: bool,
}

#[derive(Serialize, TS)]
pub(super) struct SessionInfo {
    user: User,
    csrf_token: String,
    /// The runner the user's agents run on (its name); `None`: they have none, so their agents can't start.
    runs_as: Option<String>,
}

pub(super) async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(req): Json<LoginRequest>,
) -> Result<(CookieJar, Json<SessionInfo>), ApiError> {
    let addr_key = format!("addr:{}", session::client_addr(&headers, peer, &state));
    let username = Username::parse(&req.username).map_err(|_| ApiError::Unauthorized);
    let user_key = format!("user:{}", req.username.trim().to_ascii_lowercase());
    let limiter = state.login_limiter();
    if limiter.is_blocked(&addr_key) || limiter.is_blocked(&user_key) {
        return Err(ApiError::TooManyRequests);
    }

    let found = match &username {
        Ok(name) => state.store().users().find_by_username(name).await?,
        Err(_) => None,
    };
    // Verify against a dummy hash for unknown users so timing does not reveal them.
    let hash = found.as_ref().map_or(DUMMY_HASH.as_str(), |f| f.password_hash.as_str());
    let valid = auth::verify_password_blocking(req.password, hash.to_owned()).await;
    // Disabled users and service accounts look like a wrong password.
    let Some(found) = found.filter(|f| valid && !f.user.disabled && !f.user.service) else {
        limiter.record_failure(&addr_key);
        limiter.record_failure(&user_key);
        tracing::info!(username = %req.username, client = %addr_key, "failed login");
        return Err(ApiError::Unauthorized);
    };
    limiter.reset(&user_key);

    let token = auth::random_token();
    let now = now_unix();
    let remember = req.remember;
    let session = AuthSession {
        token_hash: auth::token_hash(&token),
        user_id: found.user.id,
        csrf_token: auth::random_token(),
        created_at: now,
        last_seen_at: now,
        expires_at: now.saturating_add(session::session_ttl(&state, remember)),
        remember,
    };
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    state.store().auth_sessions().create(&session, user_agent).await?;
    tracing::info!(username = %found.user.username, "login");

    Ok((
        jar.add(session::session_cookie(&state, token, remember)),
        Json(SessionInfo {
            runs_as: state.sessions().runners().default_name(&found.user),
            user: found.user,
            csrf_token: session.csrf_token,
        }),
    ))
}

static DUMMY_HASH: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| auth::hash_password("dummy password for timing").expect("argon2 works"));

pub(super) async fn logout(
    State(state): State<AppState>,
    current: CurrentUser,
    jar: CookieJar,
) -> Result<(CookieJar, Json<serde_json::Value>), ApiError> {
    state
        .store()
        .auth_sessions()
        .delete(&current.session.token_hash)
        .await?;
    Ok((
        jar.add(session::clear_session_cookie(&state)),
        Json(serde_json::json!({ "ok": true })),
    ))
}

pub(super) async fn me(State(state): State<AppState>, current: CurrentUser) -> Json<SessionInfo> {
    Json(SessionInfo {
        runs_as: state.sessions().runners().default_name(&current.user),
        user: current.user,
        csrf_token: current.session.csrf_token,
    })
}
