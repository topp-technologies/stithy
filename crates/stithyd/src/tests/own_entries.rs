//! One's own library next to the shared one: an entry of one's own is
//! nobody else's until its owner shares it.

use crate::testing::*;
use axum::http::StatusCode;
use serde_json::{Value, json};
use stithy_core::Workflow;

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn an_entry_of_ones_own_is_nobody_elses_until_it_is_shared() {
    let (app, _) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        "/api/users",
        Some(json!({ "username": "bob", "password": "bobs password" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bob = login_as(&app, "bob", "bobs password").await;

    // Bob keeps a template for himself: his own library.
    let source = serde_json::to_value(Workflow::pull_request_flow()).unwrap();
    let own = json!({ "kind": "workflow", "name": "Bob flow", "workflow": source });
    let (status, e) = call(&app, &bob, "POST", "/api/templates", Some(own.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{e}");
    let id = e["entry"]["id"].as_str().unwrap().to_owned();

    // It's in nobody's shared list, and not even the admin reaches it.
    for who in [&alice, &bob] {
        let (_, list) = call(&app, who, "GET", "/api/team-library", None).await;
        assert!(names(&list).is_empty(), "{list}");
    }
    let (_, list) = call(&app, &alice, "GET", "/api/templates", None).await;
    assert!(names(&list).is_empty(), "{list}");
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/team-library/{id}/use"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &app,
        &alice,
        "PUT",
        &format!("/api/team-library/{id}"),
        Some(json!({ "scope": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Bob shares it with everyone: now it's the team's, at the version it had.
    let (status, e) = call(
        &app,
        &bob,
        "PUT",
        &format!("/api/team-library/{id}"),
        Some(json!({ "scope": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{e}");
    assert_eq!(
        (e["entry"]["version"].clone(), e["entry"]["author"].clone()),
        (json!(1), json!("bob"))
    );
    let (_, list) = call(&app, &alice, "GET", "/api/team-library", None).await;
    assert_eq!(names(&list), ["Bob flow"]);
    for who in [&alice, &bob] {
        let (_, list) = call(&app, who, "GET", "/api/templates", None).await;
        assert_eq!(
            (names(&list), list[0]["shared"].clone()),
            (vec!["Bob flow".to_owned()], json!(true))
        );
    }
    let (status, used) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/team-library/{id}/use"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{used}");

    // The name is free again in his own.
    let (status, e) = call(&app, &bob, "POST", "/api/templates", Some(own)).await;
    assert_eq!(status, StatusCode::CREATED, "{e}");
}
