//! A plugin for everyone limited to groups: only their members see its
//! views (and their agents get its tools); only the managers set it.

use crate::http::session::CSRF_HEADER;
use crate::services::plugins::package::pack_with;
use crate::testing::*;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::json;

#[tokio::test]
async fn an_everyones_plugin_used_by_groups() {
    let (app, _) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let mut ids = Vec::new();
    for name in ["bob", "carol"] {
        let (_, user) = call(
            &app,
            &alice,
            "POST",
            "/api/users",
            Some(json!({ "username": name, "password": format!("{name}s password") })),
        )
        .await;
        ids.push(user["id"].as_str().unwrap().to_owned());
    }
    let bob = login_as(&app, "bob", "bobs password").await;
    let carol = login_as(&app, "carol", "carols password").await;
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let project = project["id"].as_str().unwrap().to_owned();
    for id in &ids {
        let uri = format!("/api/projects/{project}/members/{id}");
        call(&app, &alice, "PUT", &uri, Some(json!({ "role": "member" }))).await;
    }
    let (_, group) = call(
        &app,
        &alice,
        "POST",
        "/api/groups",
        Some(json!({ "name": "Web", "members": [ids[0]] })),
    )
    .await;

    let manifest = "id = \"rota\"\nname = \"Rota\"\nversion = \"1.0.0\"\n\n[[views]]\nid = \"rota\"\nname = \"Rota\"\nplace = \"board\"\n";
    let req = Request::post("/api/plugins")
        .header(header::COOKIE, &alice.cookie)
        .header(CSRF_HEADER, &alice.csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(pack_with(
            manifest,
            &[],
            &[("view/index.html", b"<!doctype html>")],
        )))
        .unwrap();
    let (status, _, installed) = send(&app, req).await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let views = |who: &Client| {
        let (app, who, uri) = (app.clone(), who.clone(), format!("/api/plugin-views?project={project}"));
        async move {
            call(&app, &who, "GET", &uri, None)
                .await
                .1
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| !crate::testing::shipped_view(v["plugin"].as_str()))
                .count()
        }
    };
    assert_eq!((views(&bob).await, views(&carol).await), (1, 1));

    // Only a manager limits it.
    let limit = json!({ "groups": [group["id"]] });
    let (status, _) = call(&app, &bob, "PUT", "/api/plugins/rota/groups", Some(limit.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, info) = call(&app, &alice, "PUT", "/api/plugins/rota/groups", Some(limit)).await;
    assert_eq!(
        (status, info["groups"].clone()),
        (StatusCode::OK, json!([group["id"]])),
        "{info}"
    );
    assert_eq!((views(&bob).await, views(&carol).await), (1, 0));
    let bridge = json!({ "project": project, "method": "GET", "path": format!("/projects/{project}/board") });
    let (status, _) = call(&app, &carol, "POST", "/api/plugins/rota/bridge", Some(bridge)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/rota/groups",
        Some(json!({ "groups": ["01a24744-0000-7000-8000-000000000000"] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "an unknown group");

    // For everyone again.
    let (_, info) = call(&app, &alice, "PUT", "/api/plugins/rota/groups", Some(json!({}))).await;
    assert_eq!(info.get("groups"), None);
    assert_eq!(views(&carol).await, 1);
}
