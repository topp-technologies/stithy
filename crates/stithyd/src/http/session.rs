//! Cookie sessions, CSRF and Origin checks.

use std::net::SocketAddr;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, SameSite};
use stithy_core::{User, now_unix};
use stithy_store::AuthSession;

use super::{ApiError, AppState};
use crate::auth::{self, constant_time_eq};

pub const CSRF_HEADER: &str = "x-csrf-token";

/// Only refresh `last_seen_at`/expiry this often, to keep writes down.
const TOUCH_INTERVAL_SECS: i64 = 300;

/// A login without "Remember me" ends with the browser, or after this long unused.
const UNREMEMBERED_TTL_SECS: i64 = 12 * 3600;

/// How long a session lasts from its last use.
pub fn session_ttl(state: &AppState, remember: bool) -> i64 {
    if remember {
        state.config().session_ttl_secs()
    } else {
        UNREMEMBERED_TTL_SECS.min(state.config().session_ttl_secs())
    }
}

/// The logged-in user. Extracting it enforces authentication, and for
/// state-changing methods also the CSRF header.
#[derive(Clone)]
pub struct CurrentUser {
    pub user: User,
    pub session: AuthSession,
}

/// A request the daemon makes to its own API for someone (a plugin view's
/// bridge, its WebAssembly): that person, without a cookie. Only the
/// daemon can put it on a request.
#[derive(Clone)]
pub(crate) struct ActingAs(pub(crate) CurrentUser);

/// The plugin a request through the bridge comes from (its id); only the
/// daemon can put it on a request.
#[derive(Clone)]
pub(crate) struct ByPlugin(pub(crate) String);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        if let Some(ActingAs(current)) = parts.extensions.get::<ActingAs>() {
            return Ok(current.clone());
        }
        let token = session_token(state, &parts.headers).ok_or(ApiError::Unauthorized)?;
        let hash = auth::token_hash(&token);
        let now = now_unix();
        let (session, user) = state
            .store()
            .auth_sessions()
            .find_valid(&hash, now)
            .await?
            .ok_or(ApiError::Unauthorized)?;

        if is_state_changing(&parts.method) {
            let sent = parts.headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok());
            if !sent.is_some_and(|sent| constant_time_eq(sent.as_bytes(), session.csrf_token.as_bytes())) {
                return Err(ApiError::Forbidden("missing or invalid CSRF token"));
            }
        }

        if now - session.last_seen_at >= TOUCH_INTERVAL_SECS {
            let expires = now.saturating_add(session_ttl(state, session.remember));
            state.store().auth_sessions().touch(&hash, now, expires).await?;
        }
        Ok(Self { user, session })
    }
}

pub fn session_token(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let name = state.config().session_cookie();
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(Cookie::split_parse)
        .filter_map(Result::ok)
        .find(|c| c.name() == name)
        .map(|c| c.value().to_owned())
}

/// The login cookie: remembered ones last the session's lifetime, the others
/// are browser-session cookies, gone when the browser closes.
pub fn session_cookie(state: &AppState, token: String, remember: bool) -> Cookie<'static> {
    let cookie = Cookie::build((state.config().session_cookie(), token))
        .path("/")
        .http_only(true)
        .secure(state.config().secure_cookies)
        .same_site(SameSite::Strict);
    if remember {
        cookie
            .max_age(time::Duration::seconds(state.config().session_ttl_secs()))
            .build()
    } else {
        cookie.build()
    }
}

pub fn clear_session_cookie(state: &AppState) -> Cookie<'static> {
    let mut cookie = session_cookie(state, String::new(), false);
    cookie.make_removal();
    cookie
}

/// Address used for rate limiting: the socket peer, or the proxy-reported client.
pub fn client_addr(headers: &HeaderMap, peer: SocketAddr, state: &AppState) -> String {
    if state.config().trust_forwarded_for {
        // The right-most entry is the one our (trusted) proxy appended.
        if let Some(ip) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return ip.to_owned();
        }
    }
    peer.ip().to_string()
}

fn is_state_changing(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// Rejects cross-origin state-changing requests and WebSocket upgrades. Browsers
/// always send `Origin` on these; requests without it (curl, scripts) pass and
/// still need a session plus CSRF token.
pub async fn origin_guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let is_upgrade = headers.contains_key(header::UPGRADE);
    if (is_state_changing(request.method()) || is_upgrade)
        && let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
        && !origin_allowed(origin, headers, state.config().public_url.as_deref())
    {
        return ApiError::Forbidden("cross-origin request rejected").into_response();
    }
    next.run(request).await
}

fn origin_allowed(origin: &str, headers: &HeaderMap, public_url: Option<&str>) -> bool {
    if let Some(public) = public_url {
        return origin.trim_end_matches('/') == public.trim_end_matches('/');
    }
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    origin
        .split_once("://")
        .is_some_and(|(scheme, rest)| matches!(scheme, "http" | "https") && rest == host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_origin_check() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "example.com:7420".parse().unwrap());
        assert!(origin_allowed("http://example.com:7420", &headers, None));
        assert!(origin_allowed("https://example.com:7420", &headers, None));
        assert!(!origin_allowed("https://evil.com", &headers, None));
        assert!(origin_allowed(
            "https://stithy.example",
            &headers,
            Some("https://stithy.example/")
        ));
        assert!(!origin_allowed(
            "http://example.com:7420",
            &headers,
            Some("https://stithy.example")
        ));
    }
}
