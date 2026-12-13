//! The plugin policy and audit: only signed plugins, caps on
//! what plugins may be allowed, people's own kept out of restricted
//! projects; what plugins did, recorded.

use crate::http::session::CSRF_HEADER;
use crate::services::plugins::package::{pack_with, public_key, sign};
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

fn views(id: &str, api: &str) -> Vec<u8> {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1\"\n\n[[views]]\nid = \"v\"\nname = \"{id}\"\nplace = \"board\"\n\n[permissions]\napi = [{api}]\n"
    );
    pack_with(&manifest, &[], &[("view/index.html", b"<!doctype html>")])
}

#[tokio::test]
async fn the_plugin_policy_and_audit() {
    let (app, _) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let (_, bob) = call(
        &app,
        &alice,
        "POST",
        "/api/users",
        Some(json!({ "username": "bob", "password": "bobs password" })),
    )
    .await;
    let bob_id = bob["id"].as_str().unwrap().to_owned();
    let bob = login_as(&app, "bob", "bobs password").await;
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let project_name = project["name"].as_str().unwrap().to_owned();
    let project = project["id"].as_str().unwrap().to_owned();
    let uri = format!("/api/projects/{project}/members/{bob_id}");
    call(&app, &alice, "PUT", &uri, Some(json!({ "role": "member" }))).await;

    // Before any policy: an unsigned plugin goes in, allowed to change tasks.
    let (status, _) = upload(&app, &alice, "/api/plugins", views("loose", "\"tasks.write\"")).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, info) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/loose/grant",
        Some(json!({ "api": ["tasks.write"] })),
    )
    .await;
    assert_eq!(info["granted"]["api"], json!(["tasks.write"]));

    // Only admins see the policy.
    assert_eq!(
        call(&app, &bob, "GET", "/api/plugin-policy", None).await.0,
        StatusCode::FORBIDDEN
    );
    let (_, mut policy) = call(&app, &alice, "GET", "/api/plugin-policy", None).await;
    assert_eq!(policy["signed_only"], false);

    // Only signed, by the platform key; plugins may not change tasks; restricted project.
    let secret = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
    policy["signed_only"] = json!(true);
    policy["keys"] = json!([{ "name": "platform", "key": public_key(&secret) }]);
    policy["everyone"]["change_tasks"] = json!(false);
    policy["restricted"] = json!([project]);
    let (status, saved) = call(&app, &alice, "PUT", "/api/plugin-policy", Some(policy)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["turned_off"], json!(["loose"]), "the unsigned one is turned off");
    assert_eq!(
        saved["policy"]["keys"][0]["fingerprint"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        9
    );
    let (_, loose) = call(&app, &alice, "GET", "/api/plugins", None).await;
    let loose = loose
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["manifest"]["id"] == "loose")
        .unwrap()
        .clone();
    assert_eq!(loose["state"], "disabled");
    assert!(loose["problem"].as_str().unwrap().contains("plugin policy"), "{loose}");
    let (status, _) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/loose/enabled",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "it can't be turned on again");

    // Unsigned is refused; signed goes in, and its grant is cut to the cap.
    let (status, refused) = upload(
        &app,
        &alice,
        "/api/plugins",
        views("board", "\"tasks.read\", \"tasks.write\""),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let signed = sign(&views("board", "\"tasks.read\", \"tasks.write\""), &secret).unwrap();
    let (status, info) = upload(&app, &alice, "/api/plugins", signed).await;
    assert_eq!(status, StatusCode::CREATED, "{info}");
    let (_, info) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/board/grant",
        Some(json!({ "api": ["tasks.read", "tasks.write"] })),
    )
    .await;
    assert_eq!(info["granted"]["api"], json!(["tasks.read"]));
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/board/enabled",
        Some(json!({ "enabled": true })),
    )
    .await;

    // Through it Bob reads; a change is refused, and both are in the audit.
    let read = json!({ "project": project, "method": "GET", "path": format!("/projects/{project}/board") });
    let (status, _) = call(&app, &bob, "POST", "/api/plugins/board/bridge", Some(read)).await;
    assert_eq!(status, StatusCode::OK);
    let change = json!({ "project": project, "method": "POST", "path": format!("/projects/{project}/tasks"), "body": { "title": "x" } });
    let (status, _) = call(&app, &bob, "POST", "/api/plugins/board/bridge", Some(change)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Bob's own signed plugin doesn't show in the restricted project.
    let own = sign(&views("mine", "\"tasks.read\""), &secret).unwrap();
    let (status, _) = upload(&app, &bob, "/api/my-plugins", own).await;
    assert_eq!(status, StatusCode::CREATED);
    call(
        &app,
        &bob,
        "PUT",
        "/api/my-plugins/mine/use",
        Some(json!({ "granted": { "api": ["tasks.read"] } })),
    )
    .await;
    let (_, shown) = call(&app, &bob, "GET", &format!("/api/plugin-views?project={project}"), None).await;
    let shown: Vec<_> = shown
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["plugin"].clone())
        .filter(|p| !crate::testing::shipped_view(p.as_str()))
        .collect();
    assert_eq!(shown, [json!("board")]);

    // The audit: grants, the refusals, the read counted.
    assert_eq!(
        call(&app, &bob, "GET", "/api/plugin-audit", None).await.0,
        StatusCode::FORBIDDEN
    );
    let (_, audit) = call(&app, &alice, "GET", "/api/plugin-audit?days=1", None).await;
    let lines = audit["lines"].as_array().unwrap();
    let has = |kind: &str, plugin: &str| lines.iter().any(|l| l["kind"] == kind && l["plugin"] == plugin);
    assert!(has("refused", "board"), "{audit}");
    assert!(has("grant", "board"));
    let policy = lines
        .iter()
        .find(|l| l["kind"] == "policy")
        .expect("the policy's change");
    assert!(policy.get("plugin").is_none());
    assert_eq!(
        policy["what"],
        "Only signed plugins: on; added the key platform; change tasks, for everyone: no; restricted: a removed project"
            .replace("a removed project", project_name.as_str())
    );
    assert!(
        lines
            .iter()
            .any(|l| l["kind"] == "refused" && l["actor"] == "bob" && l["what"].as_str().unwrap().starts_with("POST"))
    );
    assert_eq!(audit["reads"][0]["count"], 1, "{audit}");
    let req = Request::get("/api/plugin-audit.csv?days=1")
        .header(header::COOKIE, &alice.cookie)
        .body(Body::empty())
        .unwrap();
    let (status, headers, _) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/csv; charset=utf-8");
}
