//! Escalation (with several users): when nobody acts within the
//! project's time on what waits for a person (an agent's question, a
//! person's step, a proposal, an approval), the project's owners are told,
//! and those it was for are reminded. Once per waiting item.

use std::collections::HashMap;
use std::time::Duration;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, AppState};
use crate::services::{Need, ServiceError};
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use stithy_core::{ProjectId, ProjectRole, UserId, now_unix};
use ts_rs::TS;

/// How often waiting needs are looked at.
const EVERY: Duration = Duration::from_secs(60);
/// The shortest and longest time that can be set, in minutes.
const MIN_AFTER: u32 = 5;
const MAX_AFTER: u32 = 7 * 24 * 60;

/// What a project's owners set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct EscalationSettings {
    /// Tell the owners when nobody acted within this many minutes; none: never.
    #[serde(default)]
    pub after_min: Option<u32>,
}

/// A project's escalation, and whether the user may change it.
#[derive(Debug, Serialize, TS)]
pub struct ProjectEscalation {
    pub settings: EscalationSettings,
    pub can_manage: bool,
}

/// The routes, under `/api`.
pub fn routes() -> Router<AppState> {
    Router::new().route("/projects/{id}/escalation", get(get_escalation).put(set_escalation))
}

async fn settings(state: &AppState, project: ProjectId) -> Result<EscalationSettings, ServiceError> {
    Ok(state.store().projects().escalation(project).await?.unwrap_or_default())
}

async fn get_escalation(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<ProjectEscalation>, ApiError> {
    state.projects().get_owned(&current.user, id).await?;
    Ok(Json(ProjectEscalation {
        settings: settings(&state, id).await?,
        can_manage: state.projects().can_manage(&current.user, id).await?,
    }))
}

async fn set_escalation(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    Json(req): Json<EscalationSettings>,
) -> Result<Json<ProjectEscalation>, ApiError> {
    state.projects().get_managed(&current.user, id).await?;
    if let Some(m) = req.after_min
        && !(MIN_AFTER..=MAX_AFTER).contains(&m)
    {
        return Err(ServiceError::Invalid(format!("the time must be between {MIN_AFTER} minutes and 7 days")).into());
    }
    state
        .store()
        .projects()
        .set_escalation(id, Some(&req))
        .await
        .map_err(ServiceError::from)?;
    Ok(Json(ProjectEscalation {
        settings: req,
        can_manage: true,
    }))
}

/// Looks at what waits every minute.
pub fn spawn(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            if let Err(e) = tick_once(&state, now_unix()).await {
                tracing::warn!(error = %e, "escalating what waits failed");
            }
        }
    });
}

/// The project's owners (its creator among them).
async fn owners(state: &AppState, project: ProjectId) -> Result<Vec<UserId>, ServiceError> {
    let p = state.projects().project(project).await?;
    let mut out = vec![p.owner_id];
    for m in state.projects().members(&p).await? {
        if m.role == ProjectRole::Owner && !m.user.disabled && !out.contains(&m.user.id) {
            out.push(m.user.id);
        }
    }
    Ok(out)
}

/// Escalates what waited longer than its project allows; forgets what was dealt with.
pub async fn tick_once(state: &AppState, now: i64) -> Result<usize, ServiceError> {
    let store = state.store();
    let waiting = store.waiting_needs();
    let mut per_project: HashMap<ProjectId, Option<u32>> = HashMap::new();
    let mut told = 0;
    for w in waiting.due(now - i64::from(MIN_AFTER) * 60).await? {
        let Ok(need) = serde_json::from_str::<Need>(&w.need) else {
            waiting.remove(&w.key).await?;
            continue;
        };
        if !state.notify().still_open(&need).await? {
            waiting.remove(&w.key).await?;
            continue;
        }
        let after = match per_project.get(&w.project_id) {
            Some(a) => *a,
            None => {
                let a = settings(state, w.project_id).await?.after_min;
                per_project.insert(w.project_id, a);
                a
            }
        };
        let Some(after) = after else { continue };
        let waited = now - w.raised_at;
        if waited < i64::from(after) * 60 {
            continue;
        }
        let mut to = owners(state, w.project_id).await?;
        for u in state.notify().recipients(&need).await? {
            if !to.contains(&u) {
                to.push(u);
            }
        }
        waiting.set_escalated(&w.key).await?;
        state
            .notify()
            .raise(Need::Escalated {
                inner: Box::new(need),
                waited_min: waited / 60,
                to,
            })
            .await?;
        told += 1;
    }
    Ok(told)
}
