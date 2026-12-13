//! Team automations, the plugin on automations' hooks: an automation runs
//! as a service account an owner picked (its author only pauses it then), a
//! run that starts an agent waits for an approval when asked, a budget is
//! more than nothing, and people outside the project keep out.

use std::time::Duration;

use crate::http::AppState;
use crate::testing::*;
use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};

/// Automations' page API, as a person looking at it.
async fn api(
    app: &Router,
    who: &Client,
    project: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let args = json!({"method": method, "path": path, "body": body});
    let request = json!({"project": project, "view": "automations", "name": "api", "args": args});
    call(app, who, "POST", "/api/plugins/automations/call", Some(request)).await
}

/// A flow: by hand or a webhook, then one step.
fn flow(trigger: &str, step: Value) -> Value {
    let mut step = step;
    step["id"] = json!("step1");
    step["state"] = json!("");
    step["x"] = json!(300);
    step["y"] = json!(0);
    json!({
        "nodes": [{"id": "trigger1", "state": "", "x": 0, "y": 0, "type": trigger}, step],
        "edges": [{"from": "trigger1", "to": "step1", "on": "done"}],
    })
}

async fn user(app: &Router, admin: &Client, body: Value) -> String {
    let (status, user) = call(app, admin, "POST", "/api/users", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{user}");
    user["id"].as_str().unwrap().to_owned()
}

/// Hands the plugins what is due until the automation's newest run is no longer running.
async fn settled(state: &AppState, app: &Router, who: &Client, project: &str, id: &str) -> Value {
    for _ in 0..500 {
        state.plugins().deliver_due().await;
        let (_, runs) = api(app, who, project, "GET", &format!("/automations/{id}/runs"), None).await;
        if let Some(run) = runs.as_array().and_then(|r| r.first())
            && run["state"] != "running"
        {
            return run.clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the run never settled");
}

#[tokio::test]
async fn service_accounts_asking_first_budgets_and_others_kept_out() {
    let (app, _store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let p = project["id"].as_str().unwrap().to_owned();
    let base = format!("/projects/{p}/automations");
    let svc = user(&app, &alice, json!({ "username": "nightly-bot", "service": true })).await;
    // A service account runs where it is a member.
    call(
        &app,
        &alice,
        "PUT",
        &format!("/api/projects/{p}/members/{svc}"),
        Some(json!({ "role": "member" })),
    )
    .await;
    let bob_id = user(&app, &alice, json!({ "username": "bob", "password": "bobs password" })).await;
    call(
        &app,
        &alice,
        "PUT",
        &format!("/api/projects/{p}/members/{bob_id}"),
        Some(json!({ "role": "member" })),
    )
    .await;
    let bob = login_as(&app, "bob", "bobs password").await;
    user(
        &app,
        &alice,
        json!({ "username": "carol", "password": "carols password" }),
    )
    .await;
    let carol = login_as(&app, "carol", "carols password").await;
    let task = |title: &str| json!({"type": "create_task", "title": title, "description": "", "labels": []});

    // The editor's options: whom it runs as (the service account among them, for an owner), asking first, a budget.
    let (status, fields) = api(&app, &alice, &p, "GET", &format!("{base}/fields"), None).await;
    assert_eq!(status, StatusCode::OK, "{fields}");
    let keys: Vec<&str> = fields
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["run_as", "ask_first", "month_usd"]);
    let choices = fields[0]["choices"].to_string();
    assert!(
        choices.contains(&svc) && choices.contains("service account"),
        "{choices}"
    );
    let (_, fields) = api(&app, &bob, &p, "GET", &format!("{base}/fields"), None).await;
    assert!(
        !fields[0]["choices"].to_string().contains(&svc),
        "a member picks only themselves"
    );

    // Run as the service account: it needs nobody's leave, and runs.
    let body = json!({"name": "Nightly", "flow": flow("manual", task("Nightly check")), "options": {"run_as": svc}});
    let (status, saved) = api(&app, &alice, &p, "POST", &base, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["automation"]["runs_as"], "nightly-bot", "{saved}");
    let id = saved["automation"]["id"].as_str().unwrap().to_owned();
    let (status, run) = api(
        &app,
        &alice,
        &p,
        "POST",
        &format!("/automations/{id}/run"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let run = settled(&state, &app, &alice, &p, &id).await;
    assert_eq!(run["state"], "succeeded", "{run}");
    let made = state.tasks().list(p.parse().unwrap()).await.unwrap();
    assert!(made.iter().any(|t| t.title == "Nightly check"));
    // Its line on the page says so, and the team library is a link away.
    let (_, list) = api(&app, &alice, &p, "GET", &base, None).await;
    assert!(list[0]["panels"].to_string().contains("save it there"), "{list}");
    // There it goes: its triggers and steps.
    let (status, entry) = call(
        &app,
        &alice,
        "POST",
        "/api/team-library/items",
        Some(json!({"category": "automations/automation", "id": id})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{entry}");
    assert_eq!(entry["kind"], "item", "{entry}");
    assert!(
        entry["summary"].as_str().unwrap().ends_with(": creates a task"),
        "{entry}"
    );
    // From there into the project, paused, by the plugin.
    let (status, added) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/team-library/{}/add-item", entry["id"].as_str().unwrap()),
        Some(json!({"project": p})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert!(
        added["link"]
            .as_str()
            .unwrap()
            .contains("/views/automations/automations?at="),
        "{added}"
    );

    // A member picks nobody else, and doesn't change one that runs as someone an owner picked; pausing it they may.
    let mine = json!({"name": "Bob's", "flow": flow("webhook", task("Bob's")), "options": {"run_as": svc}});
    let (status, _) = api(&app, &bob, &p, "POST", &base, Some(mine)).await;
    assert_ne!(status, StatusCode::OK);
    let (status, saved) = api(
        &app,
        &bob,
        &p,
        "POST",
        &base,
        Some(json!({"name": "Bob's", "flow": flow("webhook", task("Bob's"))})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let bobs = format!("/automations/{}", saved["automation"]["id"].as_str().unwrap());
    let as_svc = |title: &str, enabled: bool| json!({"name": "Bob's", "enabled": enabled, "flow": flow("webhook", task(title)), "options": {"run_as": svc}});
    let (status, why) = api(&app, &alice, &p, "PUT", &bobs, Some(as_svc("Bob's", true))).await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let (status, _) = api(&app, &bob, &p, "PUT", &bobs, Some(as_svc("Something else", true))).await;
    assert_ne!(status, StatusCode::OK, "no text of theirs runs as that account");
    let (status, paused) = api(&app, &bob, &p, "PUT", &bobs, Some(as_svc("Bob's", false))).await;
    assert_eq!(status, StatusCode::OK, "{paused}");

    // A budget is more than nothing.
    let body = json!({"name": "Free", "flow": flow("manual", task("Free")), "options": {"month_usd": 0}});
    let (status, why) = api(&app, &alice, &p, "POST", &base, Some(body)).await;
    assert_ne!(status, StatusCode::OK, "{why}");

    // A run that would start an agent waits for an approval when it asks first; declined, it doesn't start.
    let agent = json!({"type": "start_session", "harness": "claude", "prompt": "Review"});
    let body = json!({"name": "Review", "flow": flow("webhook", agent), "options": {"ask_first": true, "run_as": svc}});
    let (status, saved) = api(&app, &alice, &p, "POST", &base, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let id = saved["automation"]["id"].as_str().unwrap().to_owned();
    let token = saved["token"].as_str().unwrap();
    let req = axum::http::Request::post(format!("/api/plugins/automations/hooks/run/{token}"))
        .body(axum::body::Body::from("main"))
        .unwrap();
    let (status, _, _) = send(&app, req).await;
    assert!(status.is_success(), "{status}");
    let run = settled(&state, &app, &alice, &p, &id).await;
    assert_eq!(run["state"], "approval", "{run}");
    let (status, declined) = api(
        &app,
        &alice,
        &p,
        "POST",
        &format!("/automation-runs/{}/decline", run["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{declined}");
    let run = settled(&state, &app, &alice, &p, &id).await;
    assert_eq!(run["state"], "declined", "{run}");

    // Nor does it run as someone outside the project.
    let carol_id = user(
        &app,
        &alice,
        json!({ "username": "dave", "password": "daves password" }),
    )
    .await;
    let body = json!({"name": "Dave's", "flow": flow("manual", task("Dave")), "options": {"run_as": carol_id}});
    let (status, why) = api(&app, &alice, &p, "POST", &base, Some(body)).await;
    assert_ne!(status, StatusCode::OK, "{why}");

    // Someone outside the project sees none of it.
    let (status, _) = api(&app, &carol, &p, "GET", &base, None).await;
    assert_ne!(status, StatusCode::OK);
}
