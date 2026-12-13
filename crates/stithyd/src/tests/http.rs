//! The daemon's HTTP API with several users: members, admin and access.

use crate::testing::*;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};

/// A project of alice's with a task, a session and a comment, and bob, who
/// is not a member.
struct Fixture {
    app: Router,
    alice: Client,
    bob: Client,
    bob_id: String,
    project: String,
    worktree: String,
    task: String,
    session: String,
    comment: String,
}

async fn fixture() -> Fixture {
    let (app, store) = { app().await };
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (status, bob) = call(
        &app,
        &alice,
        "POST",
        "/api/users",
        Some(serde_json::json!({ "username": "bob", "password": "bobs password", "display_name": "Bob" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bob_id = bob["id"].as_str().unwrap().to_owned();

    let repo = git_repo();
    let (status, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(serde_json::json!({ "path": repo })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (_, worktrees) = call(
        &app,
        &alice,
        "GET",
        &format!("/api/projects/{project_id}/worktrees"),
        None,
    )
    .await;
    let worktree = worktrees[0]["id"].as_str().unwrap().to_owned();
    let (status, task) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/projects/{project_id}/tasks"),
        Some(serde_json::json!({ "title": "Secret task" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let (status, comment) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/projects/{project_id}/worktrees/{worktree}/comments"),
        Some(serde_json::json!({ "path": "README", "side": "new", "line": 1, "line_text": "hi", "body": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{comment}");

    let now = stithy_core::now_unix();
    let session = stithy_core::AgentSession {
        chat: false,
        id: stithy_core::SessionId::new(),
        project_id: serde_json::from_value(project["id"].clone()).unwrap(),
        worktree_id: serde_json::from_value(worktrees[0]["id"].clone()).unwrap(),
        task_id: None,
        harness: stithy_core::HarnessId::CLAUDE,
        model: None,
        profile_id: None,
        user_id: None,
        run_as: None,
        harness_session_id: None,
        parent_id: None,
        relation: stithy_core::Relation::Root,
        title: "s".into(),
        state: stithy_core::SessionState::Exited,
        number: 0,
        terminal: "stithy-none".into(),
        activity: None,
        permission_mode: None,
        quiet_since: None,
        resume_at: None,
        agent: None,
        role: None,
        plugin_id: None,
        sandboxed: false,
        unsandboxed: None,
        started_by: None,
        exit: None,
        spent: None,
        created_at: now,
        updated_at: now,
    };
    let session = store.sessions().create(&session, "hook").await.unwrap();

    let bob = login_as(&app, "bob", "bobs password").await;
    Fixture {
        app,
        alice,
        bob,
        bob_id,
        project: project_id,
        worktree,
        task: task["id"].as_str().unwrap().to_owned(),
        session: session.id.to_string(),
        comment: comment["id"].as_str().unwrap().to_owned(),
    }
}

/// One request per route family that takes a project, worktree, task or session id.
fn scoped_routes(f: &Fixture) -> Vec<(&'static str, String, Option<serde_json::Value>)> {
    use serde_json::json;
    let (p, w, t, s, c) = (&f.project, &f.worktree, &f.task, &f.session, &f.comment);
    let wt = format!("/api/projects/{p}/worktrees/{w}");
    vec![
        ("DELETE", format!("/api/projects/{p}"), None),
        ("GET", format!("/api/projects/{p}/members"), None),
        (
            "PUT",
            format!("/api/projects/{p}/members/{}", f.bob_id),
            Some(json!({ "role": "owner" })),
        ),
        ("GET", format!("/api/projects/{p}/worktrees"), None),
        (
            "POST",
            format!("/api/projects/{p}/worktrees"),
            Some(json!({ "name": "x" })),
        ),
        ("POST", format!("/api/projects/{p}/worktrees/sync"), None),
        ("GET", format!("/api/projects/{p}/review-drafts"), None),
        ("GET", format!("/api/projects/{p}/people"), None),
        (
            "PUT",
            format!("/api/tasks/{t}/assignee"),
            Some(json!({ "user_id": null })),
        ),
        ("GET", format!("{wt}/changes"), None),
        ("GET", format!("{wt}/diff?path=README"), None),
        ("GET", format!("{wt}/files"), None),
        ("GET", format!("{wt}/file?path=README"), None),
        ("GET", format!("{wt}/comments"), None),
        (
            "POST",
            format!("{wt}/comments"),
            Some(json!({ "path": "README", "side": "new", "line": 1, "line_text": "hi", "body": "x" })),
        ),
        ("PATCH", format!("{wt}/comments/{c}"), Some(json!({ "body": "y" }))),
        ("DELETE", format!("{wt}/comments/{c}"), None),
        ("POST", format!("{wt}/comments/send"), Some(json!({ "session_id": s }))),
        ("DELETE", wt.clone(), None),
        ("GET", format!("/api/projects/{p}/sessions"), None),
        (
            "POST",
            format!("/api/projects/{p}/sessions"),
            Some(json!({ "worktree_id": w, "harness": "claude" })),
        ),
        ("GET", format!("/api/tasks/{t}/holds"), None),
        ("GET", format!("/api/projects/{p}/workflow"), None),
        ("GET", format!("/api/projects/{p}/board"), None),
        (
            "POST",
            format!("/api/projects/{p}/tasks"),
            Some(json!({ "title": "x" })),
        ),
        ("GET", format!("/api/tasks/{t}"), None),
        ("PATCH", format!("/api/tasks/{t}"), Some(json!({ "title": "x" }))),
        ("DELETE", format!("/api/tasks/{t}"), None),
        (
            "POST",
            format!("/api/tasks/{t}/move"),
            Some(json!({ "state": "backlog" })),
        ),
        ("POST", format!("/api/tasks/{t}/buttons/start"), Some(json!({}))),
        ("GET", format!("/api/tasks/{t}/events"), None),
        ("POST", format!("/api/tasks/{t}/notes"), Some(json!({ "text": "x" }))),
        ("GET", format!("/api/tasks/{t}/documents/plan"), None),
        (
            "PUT",
            format!("/api/tasks/{t}/documents/plan"),
            Some(json!({ "content": "x" })),
        ),
        ("GET", format!("/api/tasks/{t}/sessions"), None),
        ("GET", format!("/api/sessions/{s}"), None),
        ("PATCH", format!("/api/sessions/{s}"), Some(json!({ "title": "x" }))),
        ("DELETE", format!("/api/sessions/{s}"), None),
        ("POST", format!("/api/sessions/{s}/resume"), None),
        ("POST", format!("/api/sessions/{s}/fork"), Some(json!({}))),
        ("POST", format!("/api/sessions/{s}/stop"), None),
        (
            "POST",
            format!("/api/sessions/{s}/prompt"),
            Some(json!({ "text": "x" })),
        ),
        (
            "POST",
            format!("/api/sessions/{s}/permission"),
            Some(json!({ "allow": true })),
        ),
        ("GET", format!("/api/sessions/{s}/chat"), None),
        ("GET", format!("/api/sessions/{s}/terminal"), None),
    ]
}

#[tokio::test]
async fn non_members_get_404_on_every_project_route() {
    let f = fixture().await;
    for (method, uri, body) in scoped_routes(&f) {
        let (status, json) = call(&f.app, &f.bob, method, &uri, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {json}");
    }
    let (_, projects) = call(&f.app, &f.bob, "GET", "/api/projects", None).await;
    assert_eq!(projects, serde_json::json!([]));
    // The project and its records are all still there.
    let (status, _) = call(&f.app, &f.alice, "GET", &format!("/api/tasks/{}", f.task), None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn members_work_in_the_project_but_only_owners_manage_it() {
    let f = fixture().await;
    let (p, bob_id) = (&f.project, &f.bob_id);
    let member = Some(serde_json::json!({ "role": "member" }));
    let (status, _) = call(
        &f.app,
        &f.alice,
        "PUT",
        &format!("/api/projects/{p}/members/{bob_id}"),
        member,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (_, projects) = call(&f.app, &f.bob, "GET", "/api/projects", None).await;
    assert_eq!(projects[0]["id"], p.as_str());
    assert_eq!(projects[0]["role"], "member");
    assert_eq!(projects[0]["can_manage"], false);
    for uri in [
        format!("/api/projects/{p}/board"),
        format!("/api/tasks/{}", f.task),
        format!("/api/sessions/{}", f.session),
        format!("/api/projects/{p}/worktrees/{}/comments", f.worktree),
    ] {
        let (status, json) = call(&f.app, &f.bob, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {json}");
    }
    // Alice's comment isn't sent yet: a draft only she sees, and counts.
    let comments = format!("/api/projects/{p}/worktrees/{}/comments", f.worktree);
    let (_, bobs) = call(&f.app, &f.bob, "GET", &comments, None).await;
    assert_eq!(bobs, serde_json::json!([]));
    let (_, alices) = call(&f.app, &f.alice, "GET", &comments, None).await;
    assert_eq!(alices[0]["id"], f.comment.as_str());
    let drafts = format!("/api/projects/{p}/review-drafts");
    let (_, bobs) = call(&f.app, &f.bob, "GET", &drafts, None).await;
    assert_eq!(bobs, serde_json::json!({}));
    let (_, alices) = call(&f.app, &f.alice, "GET", &drafts, None).await;
    assert_eq!(alices[&f.worktree], 1);
    let (status, _) = call(
        &f.app,
        &f.bob,
        "POST",
        &format!("/api/tasks/{}/notes", f.task),
        Some(serde_json::json!({ "text": "hi" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, events) = call(&f.app, &f.bob, "GET", &format!("/api/tasks/{}/events", f.task), None).await;
    assert!(events.as_array().unwrap().iter().any(|e| e["actor"] == "user:bob"));

    // Owner-only actions are refused outright, now that bob may know the project.
    let owner = Some(serde_json::json!({ "role": "owner" }));
    let (status, _) = call(
        &f.app,
        &f.bob,
        "PUT",
        &format!("/api/projects/{p}/members/{bob_id}"),
        owner,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&f.app, &f.bob, "DELETE", &format!("/api/projects/{p}"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &f.app,
        &f.bob,
        "PATCH",
        &format!("/api/projects/{p}/worktrees/{}/comments/{}", f.worktree, f.comment),
        Some(serde_json::json!({ "body": "mine now" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The last owner cannot leave; bob can.
    let (_, alice) = call(&f.app, &f.alice, "GET", "/api/auth/me", None).await;
    let alice_id = alice["user"]["id"].as_str().unwrap();
    let (status, _) = call(
        &f.app,
        &f.alice,
        "DELETE",
        &format!("/api/projects/{p}/members/{alice_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        &f.app,
        &f.bob,
        "DELETE",
        &format!("/api/projects/{p}/members/{bob_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&f.app, &f.bob, "GET", &format!("/api/projects/{p}/board"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn tasks_are_assigned_to_the_projects_people() {
    let f = fixture().await;
    let (p, t, bob_id) = (&f.project, &f.task, &f.bob_id);
    let assign = |user: serde_json::Value| Some(serde_json::json!({ "user_id": user }));
    // Bob isn't in the project: not one of its people.
    let (_, people) = call(&f.app, &f.alice, "GET", &format!("/api/projects/{p}/people"), None).await;
    assert_eq!(people.as_array().unwrap().len(), 1, "{people}");
    let uri = format!("/api/tasks/{t}/assignee");
    let (status, _) = call(&f.app, &f.alice, "PUT", &uri, assign(bob_id.as_str().into())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A member is; he can take the task himself, and it's logged.
    let (status, _) = call(
        &f.app,
        &f.alice,
        "PUT",
        &format!("/api/projects/{p}/members/{bob_id}"),
        Some(serde_json::json!({ "role": "member" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, people) = call(&f.app, &f.bob, "GET", &format!("/api/projects/{p}/people"), None).await;
    assert_eq!(people.as_array().unwrap().len(), 2, "{people}");
    assert_eq!(people[1]["display_name"], "Bob");
    let (status, task) = call(&f.app, &f.bob, "PUT", &uri, assign(bob_id.as_str().into())).await;
    assert_eq!(status, StatusCode::OK, "{task}");
    assert_eq!(task["assignee_id"], bob_id.as_str());
    let (_, events) = call(&f.app, &f.bob, "GET", &format!("/api/tasks/{t}/events"), None).await;
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["message"] == "Took the task"),
        "{events}"
    );

    // Out of the project, the task is nobody's again.
    let (status, _) = call(
        &f.app,
        &f.alice,
        "DELETE",
        &format!("/api/projects/{p}/members/{bob_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, task) = call(&f.app, &f.alice, "GET", &format!("/api/tasks/{t}"), None).await;
    assert_eq!(task["assignee_id"], serde_json::Value::Null, "{task}");
}

#[tokio::test]
async fn user_admin_and_own_account() {
    let f = fixture().await;
    let bob_id = &f.bob_id;

    // Members cannot manage users or add projects.
    let (status, _) = call(
        &f.app,
        &f.bob,
        "PATCH",
        &format!("/api/users/{bob_id}"),
        Some(serde_json::json!({ "is_admin": true })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &f.app,
        &f.bob,
        "POST",
        "/api/projects",
        Some(serde_json::json!({ "path": "/tmp" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Changing the own password needs the current one.
    let change =
        |current: &str| Some(serde_json::json!({ "current_password": current, "new_password": "a new password" }));
    let (status, _) = call(&f.app, &f.bob, "POST", "/api/auth/password", change("wrong one")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(&f.app, &f.bob, "POST", "/api/auth/password", change("bobs password")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, me) = call(
        &f.app,
        &f.bob,
        "PATCH",
        "/api/auth/me",
        Some(serde_json::json!({ "display_name": "  Bob B. " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["display_name"], "Bob B.");
    let bob = login_as(&f.app, "bob", "a new password").await;

    // The last admin stays an admin.
    let (_, alice) = call(&f.app, &f.alice, "GET", "/api/auth/me", None).await;
    let alice_id = alice["user"]["id"].as_str().unwrap();
    let (status, _) = call(
        &f.app,
        &f.alice,
        "PATCH",
        &format!("/api/users/{alice_id}"),
        Some(serde_json::json!({ "is_admin": false })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Disabling logs bob out and keeps him out.
    let (status, user) = call(
        &f.app,
        &f.alice,
        "PATCH",
        &format!("/api/users/{bob_id}"),
        Some(serde_json::json!({ "disabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(user["disabled"], true);
    let (status, _) = call(&f.app, &bob, "GET", "/api/auth/me", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let req = Request::post("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"username":"bob","password":"a new password"}"#))
        .unwrap();
    assert_eq!(send(&f.app, req).await.0, StatusCode::UNAUTHORIZED);
}

/// Agents run only on runners: someone without one starts none, and
/// opens no terminal on another person's.
#[tokio::test]
async fn nobody_runs_agents_without_a_runner() {
    let f = fixture().await;
    let (p, t) = (&f.project, &f.task);
    let (status, _) = call(
        &f.app,
        &f.alice,
        "PUT",
        &format!("/api/projects/{p}/members/{}", f.bob_id),
        Some(serde_json::json!({ "role": "owner" })),
    )
    .await;
    assert!(status.is_success());
    // Even owning the project, bob opens no shell on alice's runner and
    // starts no agent: he has no runner.
    let (status, body) = call(
        &f.app,
        &f.bob,
        "POST",
        &format!("/api/tasks/{t}/terminals"),
        Some(serde_json::json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["message"].as_str().unwrap().contains("only its person"), "{body}");
    let (status, body) = call(
        &f.app,
        &f.bob,
        "POST",
        &format!("/api/tasks/{t}/sessions"),
        Some(serde_json::json!({ "harness": "claude" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("Settings → Account → Runners"),
        "{body}"
    );
}
