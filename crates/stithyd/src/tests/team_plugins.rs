//! Plugins for a team: anyone adds plugins of their own, seen only by those
//! who turn them on; the admins name plugin managers who install for everyone
//! and may turn off people's own.

use crate::http::session::CSRF_HEADER;
use crate::services::plugins::package::pack_with;
use crate::testing::*;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::json;

async fn upload(app: &axum::Router, client: &Client, uri: &str, bytes: Vec<u8>) -> (StatusCode, serde_json::Value) {
    let req = Request::post(uri)
        .header(header::COOKIE, &client.cookie)
        .header(CSRF_HEADER, &client.csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .unwrap();
    let (status, _, json) = send(app, req).await;
    (status, json)
}

#[tokio::test]
async fn own_plugins_and_plugin_managers() {
    let (app, _) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let mut ids = Vec::new();
    for name in ["bob", "carol"] {
        let (status, user) = call(
            &app,
            &alice,
            "POST",
            "/api/users",
            Some(json!({ "username": name, "password": format!("{name}s password") })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        ids.push(user["id"].as_str().unwrap().to_owned());
    }
    let carol_id = ids[1].clone();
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

    let manifest = "id = \"lanes\"\nname = \"Lanes\"\nversion = \"1.0.0\"\n\n[[views]]\nid = \"lanes\"\nname = \"Lanes\"\nplace = \"board\"\n\n[permissions]\napi = [\"tasks.read\"]\n";
    let package = pack_with(manifest, &[], &[("view/index.html", b"<!doctype html>")]);

    // Bob adds it for himself; it shows once he turns it on, with what he allowed.
    let (status, own) = upload(&app, &bob, "/api/my-plugins", package.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{own}");
    assert_eq!(own["used"], json!(null));
    let views = |who: &Client| {
        let (app, who, uri) = (app.clone(), who.clone(), format!("/api/plugin-views?project={project}"));
        async move {
            let views = call(&app, &who, "GET", &uri, None).await.1;
            // Without the plugins that come with Stithy (knowledge).
            json!(
                views
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|v| !crate::testing::shipped_view(v["plugin"].as_str()))
                    .collect::<Vec<_>>()
            )
        }
    };
    assert_eq!(views(&bob).await, json!([]));
    let (status, own) = call(
        &app,
        &bob,
        "PUT",
        "/api/my-plugins/lanes/use",
        Some(json!({ "granted": { "api": ["tasks.read"] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert_eq!(
        (own["users"].clone(), own["used"]["granted"]["api"].clone()),
        (json!(1), json!(["tasks.read"]))
    );
    assert_eq!(views(&bob).await[0]["plugin"], "lanes");
    let (_, mine) = call(&app, &bob, "GET", "/api/my-plugins", None).await;
    assert_eq!(mine["own"][0]["plugin"]["manifest"]["id"], "lanes", "{mine}");

    // Nobody else sees it or may turn it on (until it is shared).
    let (_, mine) = call(&app, &carol, "GET", "/api/my-plugins", None).await;
    assert_eq!(mine["own"], json!([]));
    let (status, _) = call(
        &app,
        &carol,
        "PUT",
        "/api/my-plugins/lanes/use",
        Some(json!({ "granted": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let bridge = json!({ "project": project, "method": "GET", "path": format!("/projects/{project}/board") });
    let (status, _) = call(&app, &carol, "POST", "/api/plugins/lanes/bridge", Some(bridge.clone())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, board) = call(&app, &bob, "POST", "/api/plugins/lanes/bridge", Some(bridge)).await;
    assert_eq!(status, StatusCode::OK, "{board}");

    // Steps and gates are never a person's own.
    let kinds =
        "id = \"desk\"\nname = \"Desk\"\nversion = \"1\"\n\n[[kinds]]\nid = \"x\"\ngroup = \"action\"\nlabel = \"X\"\n";
    let (status, refused) = upload(
        &app,
        &bob,
        "/api/my-plugins",
        crate::services::plugins::package::pack(kinds, b"\0asm"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    // Only the managers install for everyone: the admins, and whom they name.
    let (_, access) = call(&app, &carol, "GET", "/api/plugins/access", None).await;
    assert_eq!(access["manage"], false);
    assert_eq!(
        call(&app, &carol, "GET", "/api/plugins", None).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, _) = call(
        &app,
        &carol,
        "PATCH",
        "/api/plugin-managers",
        Some(json!({ "add": { "users": [carol_id] } })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "only an admin names them");
    let (_, group) = call(
        &app,
        &alice,
        "POST",
        "/api/groups",
        Some(json!({ "name": "Ops", "members": [carol_id] })),
    )
    .await;
    let (status, managers) = call(
        &app,
        &alice,
        "PATCH",
        "/api/plugin-managers",
        Some(json!({ "add": { "groups": [group["id"]] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{managers}");
    let (_, access) = call(&app, &carol, "GET", "/api/plugins/access", None).await;
    assert_eq!(access["manage"], true);

    // A manager sees people's own plugins (never what they show) and may turn one off for everyone.
    let (_, peoples) = call(&app, &carol, "GET", "/api/plugins/people", None).await;
    assert_eq!(
        (
            peoples[0]["plugin"]["manifest"]["id"].clone(),
            peoples[0]["users"].clone()
        ),
        (json!("lanes"), json!(1))
    );
    assert_eq!(
        call(&app, &bob, "GET", "/api/plugins/people", None).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, _) = call(
        &app,
        &carol,
        "PUT",
        "/api/plugins/lanes/enabled",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(views(&bob).await, json!([]));

    // Made everyone's, it waits for a manager's grant, then shows to all.
    let (status, made) = call(&app, &carol, "POST", "/api/plugins/lanes/everyones", None).await;
    assert_eq!((status, made["state"].clone()), (StatusCode::OK, json!("needs_grant")));
    call(
        &app,
        &carol,
        "PUT",
        "/api/plugins/lanes/grant",
        Some(json!({ "api": ["tasks.read"] })),
    )
    .await;
    call(
        &app,
        &carol,
        "PUT",
        "/api/plugins/lanes/enabled",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(views(&bob).await[0]["plugin"], "lanes");
}
