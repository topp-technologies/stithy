//! Sharing one's own plugin through the team library: those it is shared
//! with see it under Shared with you and turn it on for themselves; an
//! update reaches them, and one asking for more asks them again; unshared
//! or shared with fewer, it is turned off for the others.

use crate::http::session::CSRF_HEADER;
use crate::services::plugins::package::pack_with;
use crate::testing::*;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::json;

async fn upload(app: &axum::Router, client: &Client, bytes: Vec<u8>) -> (StatusCode, serde_json::Value) {
    let req = Request::post("/api/my-plugins")
        .header(header::COOKIE, &client.cookie)
        .header(CSRF_HEADER, &client.csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .unwrap();
    let (status, _, json) = send(app, req).await;
    (status, json)
}

fn lanes(version: &str, api: &str) -> Vec<u8> {
    let manifest = format!(
        "id = \"lanes\"\nname = \"Lanes\"\nversion = \"{version}\"\n\n[[views]]\nid = \"lanes\"\nname = \"Lanes\"\nplace = \"board\"\n\n[permissions]\napi = [{api}]\n"
    );
    pack_with(&manifest, &[], &[("view/index.html", b"<!doctype html>")])
}

#[tokio::test]
async fn sharing_ones_own_plugin() {
    let (app, _) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let mut ids = Vec::new();
    for name in ["bob", "carol", "dan"] {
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
    let dan = login_as(&app, "dan", "dans password").await;
    let (_, group) = call(
        &app,
        &alice,
        "POST",
        "/api/groups",
        Some(json!({ "name": "Web", "members": [ids[0], ids[1]] })),
    )
    .await;
    let web = group["id"].clone();

    let (status, own) = upload(&app, &bob, lanes("1.0.0", "\"tasks.read\"")).await;
    assert_eq!(status, StatusCode::CREATED, "{own}");
    let turn_on = |who: &Client, api: serde_json::Value| {
        let (app, who) = (app.clone(), who.clone());
        async move {
            call(
                &app,
                &who,
                "PUT",
                "/api/my-plugins/lanes/use",
                Some(json!({ "granted": { "api": api } })),
            )
            .await
        }
    };
    let mine = |who: &Client| {
        let (app, who) = (app.clone(), who.clone());
        async move { call(&app, &who, "GET", "/api/my-plugins", None).await.1 }
    };

    // Shared with a group Dan isn't in.
    let (status, shared) = call(
        &app,
        &bob,
        "PUT",
        "/api/my-plugins/lanes/share",
        Some(json!({ "scope": { "group": web }, "note": "first" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    assert_eq!(
        (
            shared["share"]["entry"]["scope_name"].clone(),
            shared["share"]["version"].clone()
        ),
        (json!("Web"), json!("1.0.0"))
    );
    let carols = mine(&carol).await;
    assert_eq!(carols["shared"][0]["plugin"]["manifest"]["id"], "lanes", "{carols}");
    assert_eq!(carols["shared"][0]["share"]["entry"]["author"], "bob");
    assert_eq!(mine(&dan).await["shared"], json!([]));
    assert_eq!(turn_on(&dan, json!([])).await.0, StatusCode::NOT_FOUND);
    let (status, used) = turn_on(&carol, json!(["tasks.read"])).await;
    assert_eq!((status, used["users"].clone()), (StatusCode::OK, json!(1)), "{used}");

    // A newer version asking for more reaches her with what she allowed, and asks her again.
    let (status, own) = upload(&app, &bob, lanes("1.1.0", "\"tasks.read\", \"people.read\"")).await;
    assert_eq!(status, StatusCode::CREATED, "{own}");
    assert_eq!(own["share"]["version"], "1.1.0");
    let carols = mine(&carol).await;
    let hers = &carols["shared"][0];
    assert_eq!(
        (hers["asks_more"].clone(), hers["used"]["granted"]["api"].clone()),
        (json!(true), json!(["tasks.read"]))
    );
    let (_, used) = turn_on(&carol, json!(["tasks.read", "people.read"])).await;
    assert_eq!(used["asks_more"], false);

    // Shared with fewer (a project she isn't in), she no longer has it.
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let members = format!("/api/projects/{}/members/{}", project["id"].as_str().unwrap(), ids[0]);
    call(&app, &alice, "PUT", &members, Some(json!({ "role": "member" }))).await;
    let (status, _) = call(
        &app,
        &bob,
        "PUT",
        "/api/my-plugins/lanes/share",
        Some(json!({ "scope": { "project": project["id"] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mine(&carol).await["shared"], json!([]));
    let (_, own) = call(&app, &bob, "GET", "/api/my-plugins", None).await;
    assert_eq!(own["own"][0]["users"], 0, "{own}");

    // The library's entry is the author's to change; unshared, it's gone.
    let (_, library) = call(&app, &bob, "GET", "/api/team-library", None).await;
    assert_eq!(library[0]["kind"], "plugin", "{library}");
    let (status, _) = call(&app, &bob, "DELETE", "/api/my-plugins/lanes/share", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, library) = call(&app, &bob, "GET", "/api/team-library", None).await;
    assert_eq!(library, json!([]));
}
