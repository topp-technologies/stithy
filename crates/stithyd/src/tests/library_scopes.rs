//! The team library beyond the whole server: entries for a group of users or
//! a project's members, a project's workflows as a set, and entries as files.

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
async fn entries_for_a_group_or_a_project_and_files() {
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
    let (bob_id, carol_id) = (ids[0].clone(), ids[1].clone());
    let bob = login_as(&app, "bob", "bobs password").await;
    let carol = login_as(&app, "carol", "carols password").await;

    // Only an admin makes groups; everyone sees their names, members only theirs.
    let group = json!({ "name": "Backend", "members": [bob_id] });
    let (status, _) = call(&app, &bob, "POST", "/api/groups", Some(group.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, g) = call(&app, &alice, "POST", "/api/groups", Some(group)).await;
    assert_eq!(status, StatusCode::CREATED, "{g}");
    let group_id = g["id"].as_str().unwrap().to_owned();
    let (_, seen) = call(&app, &carol, "GET", "/api/groups", None).await;
    assert_eq!(seen[0]["name"], "Backend");
    assert_eq!(seen[0]["members"], json!([]));
    let (_, seen) = call(&app, &bob, "GET", "/api/groups", None).await;
    assert_eq!(
        (seen[0]["mine"].clone(), seen[0]["members"].clone()),
        (json!(true), json!([bob_id]))
    );

    // Bob shares a template with Backend; Carol isn't in it and can't share there.
    let source = serde_json::to_value(Workflow::pull_request_flow()).unwrap();
    let save =
        |name: &str, scope: Value| json!({ "kind": "workflow", "name": name, "workflow": source, "scope": scope });
    let (status, e) = call(
        &app,
        &bob,
        "POST",
        "/api/team-library",
        Some(save("Backend flow", json!({ "group": group_id }))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{e}");
    assert_eq!(e["entry"]["scope_name"], "Backend");
    let backend_id = e["entry"]["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library",
        Some(save("Mine", json!({ "group": group_id }))),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, list) = call(&app, &carol, "GET", "/api/team-library", None).await;
    assert!(names(&list).is_empty(), "{list}");
    let (status, _) = call(
        &app,
        &carol,
        "POST",
        &format!("/api/team-library/{backend_id}/use"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A group may hold a name everyone's has.
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        "/api/team-library",
        Some(save("Backend flow", json!({}))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, list) = call(&app, &carol, "GET", "/api/team-library", None).await;
    assert_eq!(names(&list), ["Backend flow"]);
    assert_eq!(list[0]["scope_name"], "Everyone");

    // A project's entry is for its members.
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let p = project["id"].as_str().unwrap().to_owned();
    call(
        &app,
        &alice,
        "PUT",
        &format!("/api/projects/{p}/members/{carol_id}"),
        Some(json!({ "role": "member" })),
    )
    .await;
    let (status, e) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library",
        Some(save("Ours", json!({ "project": p }))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{e}");
    let (_, list) = call(&app, &bob, "GET", "/api/team-library", None).await;
    assert_eq!(names(&list), ["Backend flow", "Backend flow"], "not the project's");
    let (_, list) = call(&app, &alice, "GET", "/api/team-library", None).await;
    assert_eq!(list.as_array().unwrap().len(), 3, "an admin sees all");

    // Files: exported, imported as a new entry and as a new version.
    let (status, file) = call(
        &app,
        &bob,
        "GET",
        &format!("/api/team-library/{backend_id}/export"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    assert_eq!(
        (file["stithy_team_library"].clone(), file["kind"].clone()),
        (json!(1), json!("workflow"))
    );
    let (status, e) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library/import",
        Some(json!({ "file": file, "name": "Imported" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{e}");
    let imported = e["id"].as_str().unwrap().to_owned();
    let (status, e) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library/import",
        Some(json!({ "file": file, "entry": imported })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{e}");
    assert_eq!(e["version"], 2);
    let mut broken = file.clone();
    broken["spec"]["states"] = json!([]);
    let (status, _) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library/import",
        Some(json!({ "file": broken })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let mut newer = file.clone();
    newer["stithy_team_library"] = json!(2);
    let (status, body) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library/import",
        Some(json!({ "file": newer })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Removing the group takes what was shared with it.
    let (status, _) = call(&app, &alice, "DELETE", &format!("/api/groups/{group_id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, list) = call(&app, &bob, "GET", "/api/team-library", None).await;
    assert_eq!(names(&list), ["Backend flow", "Imported"]);
}
