//! Knowledge for a team (the plugin's team part): an entry limited to some
//! people, who reviews proposals, an entry shared with another project as a
//! copy that follows it, and an entry holding a secret turned down.

use crate::testing::*;
use axum::http::StatusCode;
use serde_json::{Value, json};

fn titles(list: &Value) -> Vec<String> {
    list["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("no entries: {list}"))
        .iter()
        .map(|e| e["title"].as_str().unwrap().to_owned())
        .collect()
}

/// Knowledge's API, as its page calls it.
async fn knowledge(
    app: &axum::Router,
    who: &Client,
    project: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let args = json!({"method": method, "path": format!("/projects/{project}/knowledge{path}"), "body": body});
    let call_ = json!({"project": project, "view": "entries", "name": "api", "args": args});
    call(app, who, "POST", "/api/plugins/knowledge/call", Some(call_)).await
}

/// One of team knowledge's calls, as its entry's dialog makes it.
async fn team(app: &axum::Router, who: &Client, project: &str, name: &str, args: Value) -> (StatusCode, Value) {
    let call_ = json!({"project": project, "view": "entry", "name": name, "args": args});
    call(app, who, "POST", "/api/plugins/knowledge/call", Some(call_)).await
}

#[tokio::test]
async fn limited_entries_reviewers_shares_and_secrets() {
    let (app, _store) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let (status, bob) = call(
        &app,
        &alice,
        "POST",
        "/api/users",
        Some(json!({ "username": "bob", "password": "bobs password" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bob_id = bob["id"].as_str().unwrap().to_owned();
    let bob = login_as(&app, "bob", "bobs password").await;
    let mut projects = Vec::new();
    for _ in 0..2 {
        let (_, project) = call(
            &app,
            &alice,
            "POST",
            "/api/projects",
            Some(json!({ "path": git_repo() })),
        )
        .await;
        let p = project["id"].as_str().unwrap().to_owned();
        let uri = format!("/api/projects/{p}/members/{bob_id}");
        call(&app, &alice, "PUT", &uri, Some(json!({ "role": "member" }))).await;
        projects.push(p);
    }
    let (p, other) = (projects[0].clone(), projects[1].clone());
    let add = |title: &str| json!({ "title": title, "body": "So it is.", "category": "Requirement", "sources": [] });
    let (status, open) = knowledge(&app, &alice, &p, "POST", "", Some(add("Prices are public"))).await;
    assert_eq!(status, StatusCode::OK, "{open}");
    let open_id = open["id"].as_str().unwrap().to_owned();
    let (_, closed) = knowledge(&app, &alice, &p, "POST", "", Some(add("Margins are 40 percent"))).await;
    let closed_id = closed["id"].as_str().unwrap().to_owned();

    // A secret is turned down, saying what it seems to be.
    let mut secret = add("The deploy key");
    secret["body"] = json!("Use AKIAIOSFODNN7EXAMPLE for S3.");
    let (status, said) = knowledge(&app, &alice, &p, "POST", "", Some(secret)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(said.to_string().contains("seems to hold an AWS access key"), "{said}");

    // Alice limits the margins to herself: Bob no longer sees them, the list says so.
    let (status, shown) = team(
        &app,
        &alice,
        &p,
        "set_audience",
        json!({"id": closed_id, "users": [], "groups": []}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let me = shown["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "alice")
        .unwrap()["id"]
        .clone();
    let (status, shown) = team(
        &app,
        &alice,
        &p,
        "set_audience",
        json!({"id": closed_id, "users": [me]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let (_, list) = knowledge(&app, &bob, &p, "GET", "?state=accepted", None).await;
    assert_eq!(titles(&list), ["Prices are public"]);
    let (_, list) = knowledge(&app, &alice, &p, "GET", "?state=accepted", None).await;
    assert_eq!(titles(&list).len(), 2);
    let panel = &list["panels"][&closed_id][0];
    assert_eq!(
        (panel["title"].clone(), panel["text"].clone()),
        (json!("Only"), json!("alice")),
        "{list}"
    );
    // Its buttons open the plugin's own dialog.
    let buttons = |list: &Value, id: &str| -> Vec<String> {
        list["panels"][id]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|p| p["button"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(buttons(&list, &closed_id), ["Who sees it…", "Share…"], "{list}");
    let who_sees = &list["panels"][&closed_id]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["button"] == "Who sees it…")
        .unwrap()["open"];
    assert_eq!(
        (who_sees["plugin"].clone(), who_sees["view"].clone()),
        (json!("knowledge"), json!("entry"))
    );
    // Bob didn't write the other one and doesn't own the project: he may share it, not limit it.
    let (_, his) = knowledge(&app, &bob, &p, "GET", "?state=accepted", None).await;
    assert_eq!(buttons(&his, &open_id), ["Share…"], "{his}");
    // The list offers its filter: the limited entry.
    assert_eq!(
        (list["filters"][0]["key"].clone(), list["filters"][0]["count"].clone()),
        (json!("knowledge/limited"), json!(1)),
        "{list}"
    );
    let (_, only) = knowledge(&app, &alice, &p, "GET", "?only=knowledge/limited", None).await;
    assert_eq!(titles(&only).len(), 1, "{only}");
    // Bob can't say who sees an entry he can't see.
    let (status, _) = team(&app, &bob, &p, "set_audience", json!({"id": closed_id, "users": []})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Only Alice reviews: Bob's accepting is turned down.
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        "/api/plugins/knowledge/call",
        Some(json!({"project": p, "view": "team", "name": "set_reviewers", "args": {"users": [me]}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, list) = knowledge(&app, &bob, &p, "GET", "", None).await;
    assert_eq!(list["can_review"], json!(false), "{list}");

    // Shared with the other project: a copy there, which follows an edit.
    let (status, shared) = team(&app, &alice, &p, "share", json!({"id": open_id, "project": other})).await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    assert_eq!(shared["shares"][0]["number"], 1, "{shared}");
    let (status, _) = team(&app, &alice, &p, "share", json!({"id": open_id, "project": other})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut edited = add("Prices are public, in euros");
    edited["category"] = json!("Requirement");
    let (status, said) = knowledge(&app, &alice, &p, "PUT", &format!("/{open_id}"), Some(edited)).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let (_, there) = knowledge(&app, &bob, &other, "GET", "?state=accepted", None).await;
    assert_eq!(titles(&there), ["Prices are public, in euros"]);
    let copy_id = there["entries"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(there["panels"][&copy_id][0]["title"], "Follows", "{there}");

    // The copy is changed through its entry.
    let (status, said) = knowledge(
        &app,
        &alice,
        &other,
        "PUT",
        &format!("/{copy_id}"),
        Some(add("Mine now")),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(said.to_string().contains("It follows K1 of"), "{said}");

    // Limiting the entry limits its copy: Bob no longer sees it there either.
    let (status, _) = team(&app, &alice, &p, "set_audience", json!({"id": open_id, "users": [me]})).await;
    assert_eq!(status, StatusCode::OK);
    let (_, there) = knowledge(&app, &bob, &other, "GET", "?state=accepted", None).await;
    assert_eq!(titles(&there), Vec::<String>::new());

    // Bob's own entry, limited to himself: Alice, who owns the project, still sees it.
    let (_, note) = knowledge(&app, &bob, &p, "POST", "", Some(add("Bob's note"))).await;
    let note_id = note["id"].as_str().unwrap().to_owned();
    let (status, shown) = team(
        &app,
        &bob,
        &p,
        "set_audience",
        json!({"id": note_id, "users": [bob_id]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    let (_, list) = knowledge(&app, &alice, &p, "GET", "", None).await;
    assert!(titles(&list).contains(&"Bob's note".to_owned()), "{list}");
}
