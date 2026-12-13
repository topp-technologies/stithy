use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{
    ImportPerson, ImportSource, ImportSourceId, LinkKind, Project, ProjectId, SyncedField, Task, TaskId, TaskLinkId,
    UserId, WebhookDelivery,
};
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::{PersonMapping, ServiceError, SourceInput, Suggestion, Unserved, Upstream, WebhookSeen};

async fn owned_source(
    state: &AppState,
    current: &CurrentUser,
    id: ImportSourceId,
) -> Result<(ImportSource, Project), ApiError> {
    let source = state.store().imports().get(id).await?.ok_or(ApiError::NotFound)?;
    let project = state.projects().get_owned(&current.user, source.project_id).await?;
    Ok((source, project))
}

/// Sources hold credentials: only the project's owners (and admins) set them up.
async fn managed_source(
    state: &AppState,
    current: &CurrentUser,
    id: ImportSourceId,
) -> Result<(ImportSource, Project), ApiError> {
    let (source, _) = owned_source(state, current, id).await?;
    let project = state.projects().get_managed(&current.user, source.project_id).await?;
    Ok((source, project))
}

#[derive(Serialize, TS)]
#[ts(rename = "ImportSources")]
pub(super) struct Sources {
    sources: Vec<ImportSource>,
    /// Those nothing on this server serves: shown, not synced.
    unserved: Vec<UnservedSource>,
    /// Every tracker there is a plugin for, on or not, as its plugin describes it.
    trackers: Vec<stithy_core::TrackerInfo>,
    /// Those whose plugin is on and may be used: a new connection can use only these.
    ready: Vec<String>,
    /// The last webhook delivery of those that got one since the server started.
    deliveries: Vec<WebhookSeen>,
    /// Those whose syncs fail: how many in a row, since when.
    failing: Vec<SourceFailing>,
    /// From the project's `origin` remote, to prefill a new forge source.
    suggestion: Option<Suggestion>,
}

#[derive(Serialize, TS)]
pub(super) struct SourceFailing {
    source: ImportSourceId,
    /// The syncs that failed in a row.
    failures: i64,
    /// When the first of them was.
    since: i64,
}

impl From<stithy_store::Failing> for SourceFailing {
    fn from(f: stithy_store::Failing) -> Self {
        Self {
            source: f.source,
            failures: f.failures,
            since: f.since,
        }
    }
}

#[derive(Serialize, TS)]
pub(super) struct UnservedSource {
    source: ImportSourceId,
    /// What it needs: `plugin` (no tracker plugin for it is installed and on).
    #[ts(type = r#""plugin""#)]
    needs: &'static str,
}

pub(super) async fn list(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<Sources>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let sources = state.imports().list(project.id).await?;
    Ok(Json(Sources {
        unserved: sources
            .iter()
            .filter_map(|s| {
                let needs = match state.imports().unserved(s)? {
                    Unserved::Plugin(_) => "plugin",
                };
                Some(UnservedSource { source: s.id, needs })
            })
            .collect(),
        deliveries: state.imports().deliveries(&sources),
        failing: state
            .store()
            .imports()
            .failing(project.id)
            .await
            .map_err(ServiceError::from)?
            .into_iter()
            .map(SourceFailing::from)
            .collect(),
        sources,
        trackers: state.imports().trackers(),
        ready: state.imports().ready(),
        suggestion: state.imports().suggestion(&project).await,
    }))
}

pub(super) async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(input): ApiJson<SourceInput>,
) -> Result<(StatusCode, Json<ImportSource>), ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    Ok((
        StatusCode::CREATED,
        Json(state.imports().create(&project, input).await?),
    ))
}

#[derive(Deserialize)]
pub(super) struct TestRequest {
    /// The saved source being edited, whose token is used unless a new one is given.
    source_id: Option<ImportSourceId>,
    #[serde(flatten)]
    input: SourceInput,
}

#[derive(Serialize)]
pub(super) struct TestResult {
    ok: bool,
    message: String,
}

pub(super) async fn test(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<TestRequest>,
) -> Result<Json<TestResult>, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    let existing = match req.source_id {
        Some(sid) => Some(state.imports().get(&project, sid).await?),
        None => None,
    };
    let outcome = state.imports().test(&project, req.input, existing.as_ref()).await?;
    Ok(Json(match outcome {
        Ok(message) => TestResult { ok: true, message },
        Err(message) => TestResult { ok: false, message },
    }))
}

pub(super) async fn update(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ImportSourceId>,
    ApiJson(input): ApiJson<SourceInput>,
) -> Result<Json<ImportSource>, ApiError> {
    let (source, project) = managed_source(&state, &current, id).await?;
    Ok(Json(state.imports().update(&project, &source, input).await?))
}

pub(super) async fn delete(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ImportSourceId>,
) -> Result<StatusCode, ApiError> {
    let (source, _) = managed_source(&state, &current, id).await?;
    state.imports().delete(&source).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Where the tracker sends a source's webhook deliveries, and the secret
/// they carry; for those who set the source up.
#[derive(Serialize, TS)]
#[ts(rename = "ImportWebhook")]
pub(super) struct Webhook {
    /// The address's path on this server (`/api/hooks/connections/<id>`).
    path: String,
    secret: String,
}

pub(super) async fn webhook_info(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ImportSourceId>,
) -> Result<Json<Webhook>, ApiError> {
    let (source, _) = managed_source(&state, &current, id).await?;
    Ok(Json(Webhook {
        path: format!("/api/hooks/connections/{}", source.id),
        secret: state.imports().webhook_secret(&source),
    }))
}

/// The largest webhook delivery taken.
pub(super) const WEBHOOK_LIMIT: usize = 1024 * 1024;

/// A delivery from the tracker. No session: it carries the source's secret,
/// which its tracker plugin checks.
pub(super) async fn webhook(
    State(state): State<AppState>,
    Path(id): Path<ImportSourceId>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<StatusCode, ApiError> {
    let delivery = WebhookDelivery {
        headers: headers
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "cookie" | "authorization"))
            .filter_map(|(name, value)| Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned())))
            .collect(),
        body: String::from_utf8(body.to_vec()).map_err(|_| ApiError::BadRequest("the body isn't text".into()))?,
    };
    state.imports().webhook(id, delivery).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Syncs now (or waits for the sync that runs); the outcome (including a
/// failure) is on the returned source.
pub(super) async fn sync(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ImportSourceId>,
) -> Result<Json<ImportSource>, ApiError> {
    let (source, project) = owned_source(&state, &current, id).await?;
    Ok(Json(state.imports().sync_now(&project, &source).await?))
}

async fn owned_task(state: &AppState, current: &CurrentUser, id: TaskId) -> Result<Task, ApiError> {
    let task = state.tasks().get(id).await?;
    state.projects().get_owned(&current.user, task.project_id).await?;
    Ok(task)
}

#[derive(Deserialize)]
pub(super) struct NewLink {
    url: String,
    title: Option<String>,
    kind: Option<LinkKind>,
}

pub(super) async fn add_link(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<NewLink>,
) -> Result<Json<Task>, ApiError> {
    let task = owned_task(&state, &current, id).await?;
    Ok(Json(
        state
            .imports()
            .add_link(&task, &req.url, req.title.as_deref(), req.kind)
            .await?,
    ))
}

pub(super) async fn remove_link(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, link)): Path<(TaskId, TaskLinkId)>,
) -> Result<Json<Task>, ApiError> {
    let task = owned_task(&state, &current, id).await?;
    Ok(Json(state.imports().remove_link(&task, link).await?))
}

/// The people a source's tracker named, and who they are here.
pub(super) async fn people(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ImportSourceId>,
) -> Result<Json<Vec<ImportPerson>>, ApiError> {
    let (source, _) = managed_source(&state, &current, id).await?;
    Ok(Json(state.imports().people(&source).await?))
}

#[derive(Deserialize, TS)]
#[ts(rename = "MapImportPerson")]
pub(super) struct MapPerson {
    user_id: Option<UserId>,
    /// Match them automatically again (`user_id` is then ignored).
    #[serde(default)]
    #[ts(optional)]
    auto: Option<bool>,
}

/// Sets who a tracker's person is here.
pub(super) async fn map_person(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, person)): Path<(ImportSourceId, String)>,
    ApiJson(req): ApiJson<MapPerson>,
) -> Result<Json<ImportPerson>, ApiError> {
    let (source, project) = managed_source(&state, &current, id).await?;
    Ok(Json(
        state
            .imports()
            .map_person(
                &project,
                &source,
                &person,
                if req.auto == Some(true) {
                    PersonMapping::Auto
                } else {
                    PersonMapping::Hand(req.user_id)
                },
                &format!("user:{}", current.user.username),
            )
            .await?,
    ))
}

/// What the task's tracker has that local edits hold back; null when the
/// task wasn't imported.
pub(super) async fn upstream(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Option<Upstream>>, ApiError> {
    let task = owned_task(&state, &current, id).await?;
    let project = state.projects().project(task.project_id).await?;
    Ok(Json(state.imports().upstream(&project, &task).await?))
}

#[derive(Deserialize, TS)]
#[ts(rename = "SettleUpstream")]
pub(super) struct Settle {
    field: SyncedField,
    /// Take the tracker's value; false keeps the task's.
    take: bool,
}

pub(super) async fn settle(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<Settle>,
) -> Result<Json<Task>, ApiError> {
    let task = owned_task(&state, &current, id).await?;
    let project = state.projects().project(task.project_id).await?;
    Ok(Json(
        state
            .imports()
            .settle(
                &project,
                &task,
                req.field,
                req.take,
                &format!("user:{}", current.user.username),
            )
            .await?,
    ))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::{Value, json};
    use stithy_core::{ImportOptions, ImportSource, ImportSourceId, ProjectId};

    use crate::testing::*;

    fn input(tracker: &str, username: &str, query: &str) -> Value {
        json!({
            "tracker": tracker,
            "name": "",
            "base_url": "https://tracker.acme.test",
            "username": username,
            "token": "tok",
            "query": query,
            "options": { "assignee": null, "labels": null, "state": "open", "issues": true, "pull_requests": true },
            "target_state": null,
            "import_labels": true,
            "extra_labels": [],
            "poll_minutes": 0,
            "enabled": true,
        })
    }

    #[tokio::test]
    async fn a_webhook_delivery_counts_only_with_the_connections_secret() {
        use axum::body::Body;
        use axum::http::Request;
        use hmac::{Hmac, KeyInit, Mac};
        use sha2::Sha256;

        let (app, _) = app().await;
        let alice = login_as(&app, "alice", "correct horse battery").await;
        let (_, project) = call(
            &app,
            &alice,
            "POST",
            "/api/projects",
            Some(json!({ "path": git_repo() })),
        )
        .await;
        let p = project["id"].as_str().unwrap().to_owned();
        // Paused: the sync a delivery asks for doesn't reach out here.
        let mut github = input("github", "", "acme/app");
        github["enabled"] = json!(false);
        let (status, source) = call(
            &app,
            &alice,
            "POST",
            &format!("/api/projects/{p}/imports"),
            Some(github),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{source}");
        let id = source["id"].as_str().unwrap();
        let (_, hook) = call(&app, &alice, "GET", &format!("/api/imports/{id}/webhook"), None).await;
        let path = hook["path"].as_str().unwrap();
        let secret = hook["secret"].as_str().unwrap();
        assert_eq!(path, format!("/api/hooks/connections/{id}"));
        assert_eq!(secret.len(), 40);

        let body = r#"{"action":"submitted","review":{"state":"approved"},"pull_request":{"number":212}}"#;
        let deliver = |signature: String| {
            Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json")
                .header("x-github-event", "pull_request_review")
                .header("x-hub-signature-256", signature)
                .body(Body::from(body))
                .unwrap()
        };
        let sign = |key: &str| {
            let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
            mac.update(body.as_bytes());
            let bytes = mac.finalize().into_bytes();
            format!(
                "sha256={}",
                bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
            )
        };

        // Signed with another secret: refused, nothing noted.
        let (status, _, refused) = send(&app, deliver(sign("guessed"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
        let (_, list) = call(&app, &alice, "GET", &format!("/api/projects/{p}/imports"), None).await;
        assert_eq!(list["deliveries"], json!([]));

        let (status, _, _) = send(&app, deliver(sign(secret))).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        let (_, list) = call(&app, &alice, "GET", &format!("/api/projects/{p}/imports"), None).await;
        assert_eq!(list["deliveries"][0]["source"], json!(id));
        assert_eq!(
            list["deliveries"][0]["summary"],
            "pull_request_review (approved) on #212"
        );

        // Unknown connections are not found.
        let other = Request::builder()
            .method("POST")
            .uri(format!("/api/hooks/connections/{}", ImportSourceId::new()))
            .body(Body::from("{}"))
            .unwrap();
        assert_eq!(send(&app, other).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_tracker_without_its_plugin_is_kept_not_served() {
        let (app, store) = app().await;
        let alice = login_as(&app, "alice", "correct horse battery").await;
        let (_, project) = call(
            &app,
            &alice,
            "POST",
            "/api/projects",
            Some(json!({ "path": git_repo() })),
        )
        .await;
        let p = project["id"].as_str().unwrap().to_owned();
        let sources = format!("/api/projects/{p}/imports");

        // Jira Cloud asks for the account's email with the token.
        let (status, body) = call(&app, &alice, "POST", &sources, Some(input("jira", "", "project = ENG"))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["message"], "enter the email");
        let cloud = input("jira", "me@acme.test", "project = ENG");
        let (status, body) = call(&app, &alice, "POST", &sources, Some(cloud)).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");

        // Nothing on this server is Bitbucket Data Center: its plugin is turned off.
        let (status, _) = call(
            &app,
            &alice,
            "PUT",
            "/api/plugins/tracker-bitbucket/enabled",
            Some(json!({"enabled": false})),
        )
        .await;
        assert!(status.is_success(), "{status}");
        let why = "No plugin for Bitbucket is installed and on: add it, or turn it on, in the marketplace";
        let bitbucket = input("bitbucket", "", "PRJ/app");
        let (status, body) = call(&app, &alice, "POST", &sources, Some(bitbucket.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["message"], why);
        let (status, body) = call(&app, &alice, "POST", &format!("{sources}/test"), Some(bitbucket)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");

        // One from when the server had its plugin stays: marked, not
        // synced, and it can still be paused.
        let project_id: ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
        let kept = ImportSource {
            id: ImportSourceId::new(),
            project_id,
            tracker: "bitbucket".into(),
            name: "Bitbucket".into(),
            base_url: "https://bitbucket.acme.test".into(),
            username: String::new(),
            has_token: false,
            query: "PRJ/app".into(),
            options: ImportOptions::default(),
            target_state: None,
            workflow_rules: Vec::new(),
            label_map: Vec::new(),
            import_labels: true,
            extra_labels: Vec::new(),
            poll_minutes: 5,
            enabled: true,
            last_sync_at: None,
            last_result: None,
            last_error: None,
            last_change: None,
            last_change_at: None,
            created_at: 0,
            updated_at: 0,
        };
        store.imports().create(&kept, None).await.unwrap();
        let (_, list) = call(&app, &alice, "GET", &sources, None).await;
        assert_eq!(list["sources"].as_array().unwrap().len(), 2, "{list}");
        assert_eq!(list["unserved"], json!([{"source": kept.id, "needs": "plugin"}]));
        let (status, body) = call(&app, &alice, "POST", &format!("/api/imports/{}/sync", kept.id), None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["message"], why);
        let mut paused = input("bitbucket", "", "PRJ/app");
        paused["enabled"] = json!(false);
        paused.as_object_mut().unwrap().remove("token");
        let (status, body) = call(
            &app,
            &alice,
            "PATCH",
            &format!("/api/imports/{}", kept.id),
            Some(paused),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["enabled"], false);
    }
}
