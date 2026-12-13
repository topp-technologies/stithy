//! Escalation: what nobody acted on within the project's time reaches its owners.

use crate::services::Need;
use crate::testing::*;
use axum::http::StatusCode;
use serde_json::json;
use stithy_core::{ProjectId, TaskId, now_unix};

#[tokio::test]
async fn what_waits_too_long_is_told_to_the_owners_once() {
    let (app, store, state) = { app_and_state().await };
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (status, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project: ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
    let (_, task) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/projects/{project}/tasks"),
        Some(json!({ "title": "Needs a person" })),
    )
    .await;
    let task_id: TaskId = serde_json::from_value(task["id"].clone()).unwrap();
    let place = stithy_core::place_key(task["state"].as_str().unwrap(), None);

    // Off by default; out of range is refused.
    let path = format!("/api/projects/{project}/escalation");
    let (status, view) = call(&app, &alice, "GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["settings"]["after_min"], json!(null));
    let (status, _) = call(&app, &alice, "PUT", &path, Some(json!({ "after_min": 1 }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let need = Need::PersonsStep {
        project_id: project,
        task_id,
        place,
        moved_by: Some("eve".into()),
    };
    state.notify().raise(need).await.unwrap();
    let now = now_unix();
    // Without a time set, nothing is escalated.
    assert_eq!(
        crate::http::routes::escalation::tick_once(&state, now + 3600)
            .await
            .unwrap(),
        0
    );

    let (status, view) = call(&app, &alice, "PUT", &path, Some(json!({ "after_min": 30 }))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    // Not yet: 20 minutes.
    assert_eq!(
        crate::http::routes::escalation::tick_once(&state, now + 20 * 60)
            .await
            .unwrap(),
        0
    );
    // 31 minutes: told once.
    assert_eq!(
        crate::http::routes::escalation::tick_once(&state, now + 31 * 60)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        crate::http::routes::escalation::tick_once(&state, now + 40 * 60)
            .await
            .unwrap(),
        0
    );
    // In the app too, with neither push nor email: the step, and that it waited.
    let (status, inbox) = call(&app, &alice, "GET", "/api/inbox", None).await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    assert_eq!(inbox["unread"], json!(2), "{inbox}");
    let items = inbox["items"].as_array().unwrap();
    assert!(
        items.iter().all(|i| i["url"].as_str().unwrap().starts_with('/')),
        "{inbox}"
    );
    assert!(
        items
            .iter()
            .any(|i| i["title"].as_str().unwrap().contains("Needs a person")
                || i["body"].as_str().unwrap().contains("Needs a person")),
        "{inbox}"
    );
    let first = items[0]["key"].as_str().unwrap().to_owned();
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        "/api/inbox/read",
        Some(json!({ "keys": [first] })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, inbox) = call(&app, &alice, "GET", "/api/inbox", None).await;
    assert_eq!(inbox["unread"], json!(1), "{inbox}");
    call(&app, &alice, "POST", "/api/inbox/read", Some(json!({}))).await;
    let (_, inbox) = call(&app, &alice, "GET", "/api/inbox", None).await;
    assert_eq!(inbox["unread"], json!(0), "{inbox}");

    // Dealt with before its time: forgotten.
    let (_, other) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/projects/{project}/tasks"),
        Some(json!({ "title": "Dealt with" })),
    )
    .await;
    let other_id: TaskId = serde_json::from_value(other["id"].clone()).unwrap();
    state
        .notify()
        .raise(Need::PersonsStep {
            project_id: project,
            task_id: other_id,
            place: "somewhere_else".into(),
            moved_by: None,
        })
        .await
        .unwrap();
    assert_eq!(
        crate::http::routes::escalation::tick_once(&state, now + 3600)
            .await
            .unwrap(),
        0
    );
    assert!(
        store
            .waiting_needs()
            .due(now + 3600)
            .await
            .unwrap()
            .iter()
            .all(|w| !w.key.contains(&other_id.to_string()))
    );
}
