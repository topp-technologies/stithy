//! The team library: templates and blocks shared on the server, who may
//! change them, and updating a workflow made from one.

use crate::testing::*;
use axum::http::StatusCode;
use serde_json::{Value, json};
use stithy_core::{Step, Workflow};

fn wf(v: &Value) -> Workflow {
    serde_json::from_value(v.clone()).unwrap()
}

#[tokio::test]
async fn the_team_library_shares_templates_and_blocks_and_updates_what_was_made_from_them() {
    let (app, _) = app().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    for name in ["bob", "carol"] {
        let (status, _) = call(
            &app,
            &alice,
            "POST",
            "/api/users",
            Some(json!({ "username": name, "password": format!("{name}s password") })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let bob = login_as(&app, "bob", "bobs password").await;
    let carol = login_as(&app, "carol", "carols password").await;

    // Bob saves the Pull request column as a block; first only to see what stays behind.
    let source = serde_json::to_value(Workflow::pull_request_flow()).unwrap();
    let block = |dry: bool| {
        json!({ "kind": "block", "name": "PR", "description": "Open a pull request",
                "workflow": source, "first": "pull_request", "last": "pull_request", "dry_run": dry })
    };
    let (status, body) = call(&app, &bob, "POST", "/api/team-library", Some(block(true))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.get("entry").is_none() && body["issues"].as_array().unwrap().is_empty(),
        "{body}"
    );
    let (status, body) = call(&app, &bob, "POST", "/api/team-library", Some(block(false))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let block_id = body["entry"]["id"].as_str().unwrap().to_owned();
    assert_eq!(body["entry"]["columns"], json!(["Pull request"]));
    let (status, _) = call(&app, &bob, "POST", "/api/team-library", Some(block(false))).await;
    assert_eq!(status, StatusCode::CONFLICT, "one name per kind");
    // And the whole workflow as a template.
    let (status, body) = call(
        &app,
        &bob,
        "POST",
        "/api/team-library",
        Some(json!({ "kind": "workflow", "name": "PR flow", "workflow": source })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let template_id = body["entry"]["id"].as_str().unwrap().to_owned();

    // Carol sees both and may use them, not change them.
    let (_, list) = call(&app, &carol, "GET", "/api/team-library", None).await;
    let kinds: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["kind"].clone(), e["can_edit"].clone()))
        .collect();
    assert_eq!(
        kinds,
        [(json!("workflow"), json!(false)), (json!("block"), json!(false))]
    );
    assert_eq!(list[0]["author"], "bob");
    let (status, _) = call(&app, &carol, "DELETE", &format!("/api/team-library/{block_id}"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        &carol,
        "PUT",
        &format!("/api/team-library/{block_id}"),
        Some(json!({"name": "Mine"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, used) = call(
        &app,
        &carol,
        "POST",
        &format!("/api/team-library/{template_id}/use"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{used}");
    assert_eq!(used["workflow"]["origins"][0]["kind"], "workflow");
    assert_eq!(used["workflow"]["origins"][0]["version"], 1);

    // Carol adds the block after Code review, and renames a button of it.
    let target = serde_json::to_value(Workflow::plan_build_review()).unwrap();
    let (status, r) = call(
        &app,
        &carol,
        "POST",
        &format!("/api/team-library/{block_id}/use"),
        Some(json!({ "workflow": target, "after": "code_review" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{r}");
    assert!(r["issues"].as_array().unwrap().is_empty(), "{r}");
    let mut mine = wf(&r["workflow"]);
    // The preset records its built-in blocks; the team block comes after them.
    let place = match mine
        .origins
        .iter()
        .find(|o| matches!(o, stithy_core::Origin::Block { .. }))
    {
        Some(stithy_core::Origin::Block { place, version: 1, .. }) => place.clone(),
        o => panic!("{o:?}"),
    };
    let reply = place.nodes["reply_only"].clone();
    let push = place.nodes["push"].clone();
    mine.nodes.iter_mut().find(|n| n.id == reply).unwrap().label = Some("Just reply".into());
    let (_, ups) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library/updates",
        Some(json!({ "workflow": mine })),
    )
    .await;
    assert_eq!(ups, json!([]), "nothing newer yet");

    // Bob publishes v2: Push and Reply only renamed.
    let mut v2 = Workflow::pull_request_flow();
    for (id, label) in [("push", "Push it"), ("reply_only", "Reply")] {
        v2.nodes.iter_mut().find(|n| n.id == id).unwrap().label = Some(label.into());
    }
    let (status, body) = call(
        &app,
        &bob,
        "PUT",
        &format!("/api/team-library/{block_id}"),
        Some(json!({ "workflow": v2, "first": "pull_request", "last": "pull_request" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["entry"]["version"], 2);

    let (_, ups) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library/updates",
        Some(json!({ "workflow": mine })),
    )
    .await;
    assert_eq!(ups.as_array().unwrap().len(), 1, "{ups}");
    assert_eq!((ups[0]["from"].clone(), ups[0]["to"].clone()), (json!(1), json!(2)));
    assert_eq!(ups[0]["summary"], "2 steps changed.");

    let (status, r) = call(
        &app,
        &carol,
        "POST",
        &format!("/api/team-library/{block_id}/update"),
        Some(json!({ "workflow": mine })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{r}");
    let updated = wf(&r["workflow"]);
    assert_eq!(updated.node(&push).unwrap().label.as_deref(), Some("Push it"));
    assert_eq!(
        updated.node(&reply).unwrap().label.as_deref(),
        Some("Just reply"),
        "yours stays"
    );
    let issues = r["issues"].as_array().unwrap();
    assert_eq!(issues.len(), 1, "{r}");
    assert_eq!(issues[0]["node"], reply.as_str());
    assert!(
        updated
            .origins
            .iter()
            .any(|o| matches!(o, stithy_core::Origin::Block { version: 2, .. }))
    );
    // Still moves on to Done.
    assert!(
        updated
            .nodes
            .iter()
            .any(|n| matches!(&n.step, Step::MoveTo { to, .. } if to == "done"))
    );

    // The admin may remove Bob's; Carol's workflow keeps its copy, and there's nothing to update.
    let (status, _) = call(&app, &alice, "DELETE", &format!("/api/team-library/{block_id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, ups) = call(
        &app,
        &carol,
        "POST",
        "/api/team-library/updates",
        Some(json!({ "workflow": updated })),
    )
    .await;
    assert_eq!(ups, json!([]));
    let (status, _) = call(&app, &bob, "DELETE", &format!("/api/team-library/{template_id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "its author may too");
}
