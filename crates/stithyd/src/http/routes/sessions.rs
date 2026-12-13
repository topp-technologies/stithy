use std::collections::{BTreeMap, HashMap};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{
    AgentSession, AgentUsage, ChatImage, HarnessDescriptor, HarnessId, HarnessInfo, ModelInfo, Project, ProjectId,
    SessionId, Subrun, TaskId, UploadId, UserId, WorktreeId, now_unix,
};
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::{Chat, NewSession};

/// A harness: what it is, and whether it is installed for the user's account.
#[derive(Serialize, TS)]
pub(super) struct HarnessListing {
    #[serde(flatten)]
    info: HarnessInfo,
    descriptor: HarnessDescriptor,
}

/// What the server's harnesses are, without looking for them: names, modes,
/// what a profile may set.
pub(super) async fn harness_catalog(State(state): State<AppState>, _: CurrentUser) -> Json<Vec<HarnessDescriptor>> {
    Json(state.sessions().catalog().all().to_vec())
}

#[derive(Deserialize)]
pub(super) struct KindsQuery {
    context: Option<stithy_core::flow::FlowContext>,
}

/// The kinds of node the editors offer: all, or those a workflow
/// (`task`) or an automation (`project`) may use.
pub(super) async fn flow_kinds(
    State(state): State<AppState>,
    _: CurrentUser,
    Query(q): Query<KindsQuery>,
) -> Json<Vec<stithy_core::flow::KindInfo>> {
    let kinds = state.plugins().catalog().kinds();
    Json(match q.context {
        Some(context) => kinds.into_iter().filter(|k| k.allowed_in(context)).collect(),
        None => kinds,
    })
}

/// The server's harnesses, as installed for the user's own account.
pub(super) async fn harnesses(State(state): State<AppState>, current: CurrentUser) -> Json<Vec<HarnessListing>> {
    let sessions = state.sessions();
    let infos = sessions.harnesses(&current.user).await;
    Json(
        infos
            .into_iter()
            .filter_map(|info| {
                let descriptor = sessions.catalog().get(&info.harness)?.clone();
                Some(HarnessListing { info, descriptor })
            })
            .collect(),
    )
}

#[derive(Serialize, TS)]
pub(super) struct SessionList {
    sessions: Vec<AgentSession>,
    subruns: Vec<Subrun>,
}

pub(super) async fn list(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<SessionList>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let (sessions, subruns) = state.sessions().list(&project).await?;
    Ok(Json(SessionList { sessions, subruns }))
}

#[derive(Deserialize)]
pub(super) struct StartSession {
    /// None: the worktree the board's agents work in (the default branch's).
    worktree_id: Option<WorktreeId>,
    harness: HarnessId,
    prompt: Option<String>,
    model: Option<String>,
    title: Option<String>,
    /// A profile id.
    profile_id: Option<String>,
    /// Uploads sent along with the prompt.
    #[serde(default)]
    attachments: Vec<UploadId>,
    /// The mode to start in (Claude Code's permission modes, pi's default or plan).
    permission_mode: Option<String>,
    /// A library agent to run as; its harness replaces `harness`.
    agent: Option<String>,
    /// One of the person's runners instead of their default.
    runner: Option<stithy_core::RunnerId>,
    /// In a terminal rather than as a chat, where the harness has both.
    terminal: Option<bool>,
}

pub(super) async fn start(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<StartSession>,
) -> Result<(StatusCode, Json<AgentSession>), ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let worktree = match req.worktree_id {
        Some(id) => state.projects().get_worktree(&project, id).await?,
        None => crate::services::board_worktree(state.projects(), &project).await?,
    };
    let attachments = state
        .uploads()
        .attachments(&current.user, project.id, &req.attachments)
        .await?;
    // What its model may read of the files depends on where it runs.
    let model = req.model.filter(|m| !m.trim().is_empty());
    let launching = state
        .sessions()
        .launch_model(
            &project,
            req.harness.clone(),
            model.clone(),
            req.profile_id.clone(),
            req.agent.as_deref(),
        )
        .await?;
    let system_prompt = state
        .engine()
        .system_prompt_for(project.id, None, launching.as_deref(), Some(current.user.id))
        .await?;
    let session = state
        .sessions()
        .start(NewSession {
            terminal: req.terminal,
            project: &project,
            worktree: &worktree,
            harness: req.harness.clone(),
            prompt: req.prompt,
            model,
            title: req.title,
            task_id: None,
            spawned_by: None,
            system_prompt,
            profile: req.profile_id,
            user: Some(current.user.id),
            attachments,
            permission_mode: req.permission_mode,
            agent: req.agent,
            role: None,
            plugin_id: None,
            leave_out: Vec::new(),
            runner: req.runner,
        })
        .await?;
    state.uploads().sent(&current.user, &req.attachments).await;
    Ok((StatusCode::CREATED, Json(session)))
}

/// Loads a session and its project, enforcing ownership.
async fn owned(state: &AppState, current: &CurrentUser, id: SessionId) -> Result<(AgentSession, Project), ApiError> {
    let session = state.sessions().get(id).await?;
    let project = state.projects().get_owned(&current.user, session.project_id).await?;
    Ok((session, project))
}

/// Like [`owned`], for acting in the session's account: typing, resuming, forking.
async fn controlled(
    state: &AppState,
    current: &CurrentUser,
    id: SessionId,
) -> Result<(AgentSession, Project), ApiError> {
    let (session, project) = owned(state, current, id).await?;
    state.sessions().may_type(&current.user, &session)?;
    Ok((session, project))
}

#[derive(Serialize, TS)]
pub(super) struct SessionDetail {
    #[serde(flatten)]
    session: AgentSession,
    attach_command: String,
    /// Whether the current user may type into it.
    can_type: bool,
    /// Context use and plan limits, as the harness last reported them.
    usage: Option<AgentUsage>,
    /// A hold (a budget's) stopped it, and still holds it: why. It goes on
    /// by itself once nothing holds it.
    held: Option<String>,
    /// The person's runner it runs on; none: one that was removed, or from before runners.
    machine: Option<Machine>,
}

/// A session's runner, as its page shows it.
#[derive(Serialize, TS)]
pub struct Machine {
    name: String,
    online: bool,
}

pub(super) async fn get(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
) -> Result<Json<SessionDetail>, ApiError> {
    let (session, _) = owned(&state, &current, id).await?;
    let attach_command = state.sessions().attach_command(&session).await;
    let can_type = state.sessions().may_type(&current.user, &session).is_ok();
    let usage = state.sessions().usage(session.id);
    let held = crate::services::holds::of_session(&state, &session).await?;
    let machine = session.run_as.as_deref().map(|account| {
        let (name, online) = state
            .sessions()
            .runners()
            .describe(account)
            .unwrap_or_else(|| ("a removed runner".into(), false));
        Machine { name, online }
    });
    Ok(Json(SessionDetail {
        session,
        attach_command,
        can_type,
        usage,
        held,
        machine,
    }))
}

#[derive(Deserialize)]
pub(super) struct Rename {
    title: String,
}

pub(super) async fn rename(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    ApiJson(req): ApiJson<Rename>,
) -> Result<Json<AgentSession>, ApiError> {
    let (session, _) = owned(&state, &current, id).await?;
    Ok(Json(state.sessions().rename(&session, &req.title).await?))
}

pub(super) async fn delete(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
) -> Result<StatusCode, ApiError> {
    // A running agent is stopped first.
    let (session, _) = owned(&state, &current, id).await?;
    state.sessions().delete_all(&current.user, &[session]).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What a resumed or forked session is told: the board assistant's prompt, or its task's.
async fn system_prompt(
    state: &AppState,
    session: &AgentSession,
    project: &Project,
) -> Result<Option<String>, ApiError> {
    if session.is_board_assistant() {
        return Ok(Some(state.assistant().system_prompt(project).await?));
    }
    if let Some(plugin) = &session.plugin_id
        && let Some(c) = state
            .store()
            .plugin_collections()
            .of_project(project.id)
            .await
            .map_err(crate::services::ServiceError::from)?
    {
        let user = match session.user_id {
            Some(id) => state
                .store()
                .users()
                .get(id)
                .await
                .map_err(crate::services::ServiceError::from)?,
            None => None,
        };
        if let Some(user) = user {
            let worktree = state.projects().get_worktree(project, session.worktree_id).await?;
            let name = std::fs::read_to_string(worktree.path.join(plugin).join("stithy-plugin.toml"))
                .ok()
                .and_then(|t| stithy_core::plugin::Manifest::parse(&t).ok())
                .map_or_else(|| plugin.clone(), |m| m.name);
            return Ok(Some(crate::services::collections::dev::system_prompt(
                &c, plugin, &name, &user,
            )));
        }
    }
    Ok(state
        .engine()
        .system_prompt_for(
            session.project_id,
            session.task_id,
            session.model.as_deref(),
            session.user_id,
        )
        .await?)
}

pub(super) async fn resume(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
) -> Result<Json<AgentSession>, ApiError> {
    let (session, project) = controlled(&state, &current, id).await?;
    let worktree = state.projects().get_worktree(&project, session.worktree_id).await?;
    let system_prompt = system_prompt(&state, &session, &project).await?;
    Ok(Json(state.sessions().resume(&session, &worktree, system_prompt).await?))
}

#[derive(Deserialize, Default)]
pub(super) struct Fork {
    prompt: Option<String>,
    /// Run the fork in another worktree of the same project.
    worktree_id: Option<WorktreeId>,
}

pub(super) async fn fork(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    ApiJson(req): ApiJson<Fork>,
) -> Result<(StatusCode, Json<AgentSession>), ApiError> {
    let (session, project) = controlled(&state, &current, id).await?;
    let worktree = state
        .projects()
        .get_worktree(&project, req.worktree_id.unwrap_or(session.worktree_id))
        .await?;
    let system_prompt = system_prompt(&state, &session, &project).await?;
    let forked = state
        .sessions()
        .fork(&session, &worktree, req.prompt, system_prompt, Some(current.user.id))
        .await?;
    Ok((StatusCode::CREATED, Json(forked)))
}

pub(super) async fn stop(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
) -> Result<Json<AgentSession>, ApiError> {
    let (session, _) = owned(&state, &current, id).await?;
    Ok(Json(state.sessions().stop(&session).await?))
}

/// The agent a usage limit stopped doesn't continue on its own.
pub(super) async fn cancel_resume(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
) -> Result<Json<AgentSession>, ApiError> {
    let (session, _) = owned(&state, &current, id).await?;
    Ok(Json(state.sessions().cancel_resume(&session).await?))
}

#[derive(Deserialize)]
pub(super) struct Prompt {
    text: String,
    #[serde(default = "yes")]
    submit: bool,
    /// Uploads sent along with the prompt.
    #[serde(default)]
    attachments: Vec<UploadId>,
}

fn yes() -> bool {
    true
}

pub(super) async fn prompt(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    ApiJson(req): ApiJson<Prompt>,
) -> Result<StatusCode, ApiError> {
    let (session, _) = controlled(&state, &current, id).await?;
    let attachments = state
        .uploads()
        .attachments(&current.user, session.project_id, &req.attachments)
        .await?;
    state
        .sessions()
        .send_prompt_with(&session, &req.text, req.submit, &attachments)
        .await?;
    state.uploads().sent(&current.user, &req.attachments).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct PermissionAnswer {
    #[serde(default)]
    allow: bool,
    /// One of the options a session without a terminal's agent offered.
    #[serde(default)]
    option: Option<String>,
}

/// Answers the permission prompt the agent is waiting on.
pub(super) async fn permission(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    ApiJson(req): ApiJson<PermissionAnswer>,
) -> Result<StatusCode, ApiError> {
    let (session, _) = controlled(&state, &current, id).await?;
    match req.option.as_deref() {
        Some(option) => state.sessions().answer_permission_with(&session, option).await?,
        None => state.sessions().answer_permission(&session, req.allow).await?,
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Answers what a chat's agent asks with its own question tool:
/// `{answers: [{options, text}]}`, one per question; none turns them down.
pub(super) async fn answer_questions(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    ApiJson(req): ApiJson<crate::services::Answer>,
) -> Result<StatusCode, ApiError> {
    let (session, _) = controlled(&state, &current, id).await?;
    state.sessions().answer_questions(&session, &req.answers).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Stops what a session without a terminal is doing; the agent stays.
pub(super) async fn cancel(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
) -> Result<StatusCode, ApiError> {
    let (session, _) = controlled(&state, &current, id).await?;
    state.sessions().cancel_turn(&session).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct SetMode {
    mode: String,
}

/// Switches the session's permission mode (Claude Code's Shift+Tab).
pub(super) async fn set_mode(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    ApiJson(req): ApiJson<SetMode>,
) -> Result<Json<AgentSession>, ApiError> {
    let (session, _) = controlled(&state, &current, id).await?;
    Ok(Json(state.sessions().set_permission_mode(&session, &req.mode).await?))
}

pub(super) async fn models(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(harness): Path<HarnessId>,
) -> Result<Json<Vec<ModelInfo>>, ApiError> {
    Ok(Json(
        state.sessions().models(&current.user, harness).await?.as_ref().clone(),
    ))
}

#[derive(Deserialize)]
pub(super) struct ChatQuery {
    /// A sub-agent's id, for its conversation instead of the session's.
    agent: Option<String>,
}

pub(super) async fn chat(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    Query(q): Query<ChatQuery>,
) -> Result<Json<Chat>, ApiError> {
    let (session, _) = owned(&state, &current, id).await?;
    Ok(Json(state.sessions().chat(&session, q.agent.as_deref()).await?))
}

/// An image of the conversation, as the chat refers to it.
pub(super) async fn chat_image(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, entry, index)): Path<(SessionId, String, usize)>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    use base64::Engine;

    let (session, _) = owned(&state, &current, id).await?;
    let image = state
        .sessions()
        .chat_image(&session, ChatImage { entry, index })
        .await?;
    // Only raster images are shown inline; anything else could carry script.
    let media_type = match image.media_type.as_str() {
        t @ ("image/png" | "image/jpeg" | "image/gif" | "image/webp") => t,
        _ => return Err(crate::services::ServiceError::NotFound.into()),
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(image.data.as_bytes())
        .map_err(|_| crate::services::ServiceError::NotFound)?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, media_type),
            // A transcript entry never changes.
            (
                axum::http::header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Serialize, TS)]
pub(super) struct TaskRef {
    id: TaskId,
    number: i64,
    title: String,
    state: String,
    state_name: String,
    /// Who the task is assigned to, if anyone.
    assignee_id: Option<UserId>,
    /// This agent's question waits on the task for an answer: it needs
    /// someone as much as one waiting in its terminal.
    asks: bool,
}

#[derive(Serialize, TS)]
pub(super) struct ActiveAgent {
    #[serde(flatten)]
    session: AgentSession,
    project_name: String,
    task: Option<TaskRef>,
    /// Harness-internal sub-agents still running.
    subagents: Vec<Subrun>,
    /// Its last few steps, oldest first.
    recent: Vec<String>,
}

/// Running sessions across all of the user's projects, for the agents sidebar.
pub(super) async fn active(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<Vec<ActiveAgent>>, ApiError> {
    let projects: HashMap<ProjectId, Project> = state
        .projects()
        .list(&current.user)
        .await?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    let mut workflows = HashMap::new();
    let mut agents = Vec::new();
    let mut subruns: HashMap<SessionId, Vec<Subrun>> = HashMap::new();
    for run in state.store().sessions().open_subruns().await? {
        subruns.entry(run.session_id).or_default().push(run);
    }
    for session in state.store().sessions().list_running().await? {
        let Some(project) = projects.get(&session.project_id) else {
            continue;
        };
        let task = match session.task_id {
            Some(id) => state.store().tasks().get(id).await?,
            None => None,
        };
        let task = match task {
            Some(t) => {
                let key = state.tasks().task_workflow(&t).await?;
                if let std::collections::hash_map::Entry::Vacant(e) = workflows.entry(key.id) {
                    e.insert(key.workflow);
                }
                let state_name = workflows[&key.id]
                    .state(&t.state)
                    .map_or_else(|| t.state.clone(), |s| s.name.clone());
                Some(TaskRef {
                    id: t.id,
                    number: t.number,
                    title: t.title,
                    state: t.state,
                    state_name,
                    assignee_id: t.assignee_id,
                    asks: t.question.as_ref().is_some_and(|q| q.session_id == Some(session.id)),
                })
            }
            None => None,
        };
        agents.push(ActiveAgent {
            subagents: subruns.remove(&session.id).unwrap_or_default(),
            recent: state.sessions().recent(session.id),
            session,
            project_name: project.name.clone(),
            task,
        });
    }
    Ok(Json(agents))
}

fn valid_pref_name(name: &str) -> bool {
    // Notification settings are checked on their own route.
    name != stithy_core::NotificationPrefs::PREF
        && !name.is_empty()
        && name.len() <= 40
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Upper bound for one stored preference.
const MAX_PREF_BYTES: usize = 64 * 1024;

/// A change to an object preference: fields set, items added to or removed
/// from list fields. Two tabs changing different parts keep both changes.
#[derive(Debug, Default, Deserialize)]
pub(super) struct PrefPatch {
    #[serde(default)]
    set: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    add: BTreeMap<String, Vec<serde_json::Value>>,
    #[serde(default)]
    remove: BTreeMap<String, Vec<serde_json::Value>>,
}

/// `patch` applied to `value`; `None` when there is no object to change.
fn merge_pref(value: serde_json::Value, patch: PrefPatch) -> Option<serde_json::Value> {
    let serde_json::Value::Object(mut obj) = value else {
        return None;
    };
    for (key, v) in patch.set {
        obj.insert(key, v);
    }
    for (key, items) in patch.add {
        let list = obj.entry(key).or_insert_with(|| serde_json::Value::Array(Vec::new()));
        if let serde_json::Value::Array(list) = list {
            for item in items {
                if !list.contains(&item) {
                    list.push(item);
                }
            }
        }
    }
    for (key, items) in patch.remove {
        if let Some(serde_json::Value::Array(list)) = obj.get_mut(&key) {
            list.retain(|x| !items.contains(x));
        }
    }
    Some(serde_json::Value::Object(obj))
}

/// One read-change-write of a preference at a time.
static PREF_PATCHES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Changes part of a preference on the server and returns it whole. Nothing
/// stored (the other tab ended the tutorial): nothing changes, null.
pub(super) async fn patch_pref(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(name): Path<String>,
    ApiJson(patch): ApiJson<PrefPatch>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !valid_pref_name(&name) {
        return Err(ApiError::BadRequest("invalid preference name".into()));
    }
    let _one = PREF_PATCHES.lock().await;
    let prefs = state.store().prefs();
    let stored = prefs
        .get(current.user.id, &name)
        .await?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or(serde_json::Value::Null);
    let Some(merged) = merge_pref(stored, patch) else {
        return Ok(Json(serde_json::Value::Null));
    };
    let json = merged.to_string();
    if json.len() > MAX_PREF_BYTES {
        return Err(ApiError::BadRequest("preference value too large".into()));
    }
    prefs.set(current.user.id, &name, &json, now_unix()).await?;
    Ok(Json(merged))
}

pub(super) async fn get_pref(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !valid_pref_name(&name) {
        return Err(ApiError::NotFound);
    }
    let value = state.store().prefs().get(current.user.id, &name).await?;
    Ok(Json(
        value
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or(serde_json::Value::Null),
    ))
}

pub(super) async fn set_pref(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(name): Path<String>,
    ApiJson(value): ApiJson<serde_json::Value>,
) -> Result<StatusCode, ApiError> {
    if !valid_pref_name(&name) {
        return Err(ApiError::BadRequest("invalid preference name".into()));
    }
    let json = value.to_string();
    if json.len() > MAX_PREF_BYTES {
        return Err(ApiError::BadRequest("preference value too large".into()));
    }
    state
        .store()
        .prefs()
        .set(current.user.id, &name, &json, now_unix())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn two_tabs_keep_each_others_progress() {
        let stored = json!({ "item": "board", "screen": 2, "ticked": ["a"], "seen": ["x"] });
        // One tab ticks an item off while the other saw something.
        let patch = |v: serde_json::Value| serde_json::from_value::<PrefPatch>(v).unwrap();
        let one = merge_pref(stored, patch(json!({ "add": { "ticked": ["b"] } }))).unwrap();
        let both = merge_pref(
            one,
            patch(json!({ "add": { "seen": ["y", "x"] }, "set": { "paused": true } })),
        )
        .unwrap();
        assert_eq!(
            both,
            json!({ "item": "board", "screen": 2, "ticked": ["a", "b"], "seen": ["x", "y"], "paused": true })
        );
        let unticked = merge_pref(both, patch(json!({ "remove": { "ticked": ["a"] } }))).unwrap();
        assert_eq!(unticked["ticked"], json!(["b"]));
        // Ended elsewhere: nothing to change.
        assert_eq!(
            merge_pref(serde_json::Value::Null, patch(json!({ "set": { "screen": 1 } }))),
            None
        );
    }
}
