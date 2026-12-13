//! A person's notification settings: what they hear about, the emails, and
//! the notification channel plugins they use.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::NotificationPrefs;
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::ChannelSent;

#[derive(Serialize, TS)]
pub struct NotificationSettings {
    pub prefs: NotificationPrefs,
    /// Where emails go.
    pub email: Option<String>,
    /// The server can send emails (`[email]` in its config).
    pub email_configured: bool,
    /// Links in emails are complete (`public_url` is set).
    pub links_work: bool,
    /// The notification channel plugins that run on this server.
    pub channels: Vec<ChannelView>,
}

/// A notification channel plugin, as a person sets it up.
#[derive(Serialize, TS)]
pub struct ChannelView {
    /// Its plugin's id: the key in the settings' `channels`.
    pub id: String,
    pub name: String,
    /// What a person fills in (a JSON Schema object).
    #[ts(type = "Record<string, unknown> | null")]
    pub schema: Option<serde_json::Value>,
    /// How the last notice to it went, since the server started.
    pub last: Option<ChannelSent>,
}

#[derive(Deserialize, TS)]
pub struct SaveNotifications {
    pub prefs: NotificationPrefs,
    pub email: Option<String>,
}

#[derive(Serialize, TS)]
pub struct TestEmail {
    /// Where it went.
    pub to: String,
}

async fn view(state: &AppState, current: &CurrentUser) -> Result<NotificationSettings, ApiError> {
    let notify = state.notify();
    Ok(NotificationSettings {
        prefs: notify.prefs(current.user.id).await?,
        email: notify.address(current.user.id).await?,
        email_configured: notify.email_configured(),
        links_work: notify.has_public_url(),
        channels: notify
            .channels()
            .all()
            .into_iter()
            .map(|(id, channel)| ChannelView {
                last: notify.channel_sent(current.user.id, &id),
                name: channel.name.clone(),
                schema: channel.schema.clone(),
                id,
            })
            .collect(),
    })
}

pub(super) async fn get(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<NotificationSettings>, ApiError> {
    Ok(Json(view(&state, &current).await?))
}

pub(super) async fn save(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<SaveNotifications>,
) -> Result<Json<NotificationSettings>, ApiError> {
    state.notify().set_prefs(current.user.id, req.prefs, req.email).await?;
    Ok(Json(view(&state, &current).await?))
}

pub(super) async fn test_email(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<TestEmail>, ApiError> {
    let to = state.notify().send_test(current.user.id).await?;
    Ok(Json(TestEmail { to }))
}

/// Sends a test notice to one of the person's channels, with what they saved for it.
pub(super) async fn test_channel(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.notify().test_channel(current.user.id, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// One thing a person was told, in the app's list (the bell).
#[derive(Serialize, TS)]
pub struct InboxItem {
    /// What it is about: the same again replaces it.
    pub key: String,
    pub project_id: Option<stithy_core::ProjectId>,
    pub title: String,
    pub body: String,
    /// A path in Stithy; empty when what it led to was deleted.
    pub url: String,
    pub at: i64,
    pub read: bool,
}

#[derive(Serialize, TS)]
pub struct Inbox {
    /// The newest first.
    pub items: Vec<InboxItem>,
    pub unread: i64,
}

#[derive(Deserialize, TS)]
pub struct MarkRead {
    /// Those to mark; none: all of them.
    #[ts(optional)]
    pub keys: Option<Vec<String>>,
}

/// How many the list shows.
const SHOWN: i64 = 50;

pub async fn inbox(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Inbox>, ApiError> {
    let told = state.store().notifications();
    let user = current.user.id;
    Ok(Json(Inbox {
        items: told
            .list(user, SHOWN)
            .await?
            .into_iter()
            .map(|n| InboxItem {
                key: n.need_key,
                project_id: n.project_id,
                title: n.title,
                body: n.body,
                url: n.url,
                at: n.created_at,
                read: n.read_at.is_some(),
            })
            .collect(),
        unread: told.unread(user).await?,
    }))
}

pub async fn mark_read(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiJson(req): ApiJson<MarkRead>,
) -> Result<StatusCode, ApiError> {
    let user = current.user.id;
    state
        .store()
        .notifications()
        .mark_read(user, req.keys.as_deref(), stithy_core::now_unix())
        .await?;
    state.bus().publish(stithy_core::Event::InboxChanged { user_id: user });
    Ok(StatusCode::NO_CONTENT)
}
