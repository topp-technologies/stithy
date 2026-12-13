//! Company tools: a company's own Jira and Bitbucket are served through the
//! core's imports.

use std::collections::HashMap;
use std::net::SocketAddr;

use crate::testing::*;
use axum::Router;
use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use serde_json::{Value, json};

/// A Jira Data Center: no Cloud search, a bearer token, pages by offset.
async fn jira_data_center() -> String {
    let app = Router::new().route(
        "/rest/api/2/search",
        get(
            |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                assert_eq!(headers.get("authorization").unwrap(), "Bearer pat");
                assert_eq!(q["startAt"], "0");
                axum::Json(json!({ "total": 1, "issues": [{
                    "id": "10001",
                    "key": "ENG-1",
                    "fields": {
                        "summary": "Export as CSV",
                        "description": "h2. Steps",
                        "status": { "name": "Open", "statusCategory": { "key": "new" } },
                        "labels": [],
                        "issuetype": { "name": "Story" },
                        "updated": "2024-05-01T12:00:00.000+0200"
                    }
                }] }))
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn input(tracker: &str, base_url: &str, query: &str) -> Value {
    json!({
        "tracker": tracker,
        "name": "",
        "base_url": base_url,
        "username": "",
        "token": "pat",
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
async fn a_companys_own_trackers_are_served() {
    let (app, _) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, system) = call(&app, &alice, "GET", "/api/system", None).await;
    // Alice alone: nothing about other people shows.
    assert_eq!(system["multi_user"], false);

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

    let (status, body) = call(
        &app,
        &alice,
        "POST",
        &sources,
        Some(input("bitbucket", "https://bitbucket.acme.test", "PRJ/app")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // A Jira Data Center, with a personal access token: its issues come in.
    let jira = jira_data_center().await;
    let (status, source) = call(
        &app,
        &alice,
        "POST",
        &sources,
        Some(input("jira-server", &jira, "project = ENG")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{source}");
    let id = source["id"].as_str().unwrap();
    let (status, synced) = call(&app, &alice, "POST", &format!("/api/imports/{id}/sync"), None).await;
    assert_eq!(status, StatusCode::OK, "{synced}");
    assert_eq!(synced["last_error"], Value::Null, "{synced}");
    let (_, board) = call(&app, &alice, "GET", &format!("/api/projects/{p}/board"), None).await;
    assert!(
        board["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["title"] == "Export as CSV"),
        "{board}"
    );

    let (_, list) = call(&app, &alice, "GET", &sources, None).await;
    assert_eq!(list["unserved"], json!([]), "{list}");

    // A second person signs in: now the server is one of several.
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        "/api/users",
        Some(json!({ "username": "bob", "password": "bobs password" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, system) = call(&app, &alice, "GET", "/api/system", None).await;
    assert_eq!(system["multi_user"], true);
}
