//! Workflow health, the plugin that comes with Stithy
//! (`plugins/workflow-health`), in the daemon: it records friction and time
//! per column from the core's events, its panel and badge show it, its page
//! sums up the projects, and its agent's proposal waits for a person.

use std::time::Duration;

use serde_json::{Value, json};
use stithy_core::ProjectId;

use crate::testing::*;

/// A call of its view, as the person looking: `name` with `args`; in a project, or on its page.
async fn view(
    app: &axum::Router,
    who: &Client,
    project: Option<ProjectId>,
    view: &str,
    name: &str,
    args: Value,
) -> Value {
    let (status, body) = call(
        app,
        who,
        "POST",
        "/api/plugins/workflow-health/call",
        Some(json!({ "project": project, "view": view, "name": name, "args": args })),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    body
}

#[tokio::test]
async fn it_records_where_tasks_are_held_up_and_its_agent_proposes() {
    let (app, store, state) = app_and_state().await;
    // What `serve` starts: the core's events for plugins.
    crate::http::spawn_plugin_events(&state);
    crate::http::held_up::spawn(&state);
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let pid: ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
    let project = state.projects().project(pid).await.unwrap();
    let user = store.users().list().await.unwrap().into_iter().next().unwrap();

    let task = state
        .tasks()
        .create(&project, "Book rooms", "", &[], None, "user:alice")
        .await
        .unwrap();
    let pw = state.tasks().task_workflow(&task).await.unwrap();
    let (first, second) = (pw.workflow.states[0].id.clone(), pw.workflow.states[1].id.clone());
    // On, then back by a person: sent back; a terminal where someone ran the tests.
    state
        .engine()
        .move_task(task.id, &second, None, "user:alice")
        .await
        .unwrap();
    let task = state
        .engine()
        .move_task(task.id, &first, None, "user:alice")
        .await
        .unwrap();
    state
        .tasks()
        .signal(&task, "terminal.closed", None, "$ node --test\n# pass 3");

    // Its panel: the column it was held up in, the most first.
    let mut health = Value::Null;
    for _ in 0..100 {
        health = view(
            &app,
            &alice,
            Some(pid),
            "health",
            "friction",
            json!({ "workflow": pw.id, "days": 30 }),
        )
        .await;
        let kinds: Vec<&str> = health["places"][0]["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k["kind"].as_str())
            .collect();
        if kinds.contains(&"sent_back") && kinds.contains(&"by_hand") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let place = &health["places"][0];
    assert_eq!(place["place"], first.as_str(), "{health}");
    assert_eq!(place["total"], 3, "sent back counts 2, by hand 1: {health}");
    assert_eq!(place["tasks"][0]["number"], task.number, "{health}");
    // The column it left: one stay, timed.
    let left = health["places"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["place"] == second.as_str())
        .expect("the column it stayed in");
    assert_eq!(left["spells"], 1, "{health}");

    // Moved on by hand, not by a button: friction where it went.
    let kinds: Vec<&str> = left["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|k| k["kind"].as_str())
        .collect();
    assert_eq!(kinds, ["manual_move"], "{health}");

    // The editor's badge: the columns that held tasks up.
    let badge = view(&app, &alice, Some(pid), "health", "badge", json!({ "workflow": pw.id })).await;
    assert_eq!(badge, json!(2));

    // Its page sums the projects up.
    let across = view(&app, &alice, None, "across", "across", json!({ "days": 30 })).await;
    assert_eq!(across["projects"][0]["workflows"][0]["total"], 4, "{across}");

    // Its reviewer's tools: what was recorded, and a proposal for a person to apply.
    let plugins = state.plugins();
    let tools = plugins.tools_for(pid, &plugins.who(Some(user.id)).await.unwrap());
    let tool = |name: &str| tools.iter().find(|t| t.name == name).expect(name).clone();
    let context = json!({ "project_id": pid, "session_id": null, "person": user.id });
    let said = plugins
        .call_tool(
            pid,
            Some(user.id),
            &tool("workflow_health_friction"),
            &json!({}),
            &context,
        )
        .await
        .unwrap();
    assert!(
        said.contains("sent back by a person") && said.contains("node --test"),
        "{said}"
    );
    let mut changed = pw.workflow.clone();
    changed.name = "Kanban, checked".into();
    let said = plugins
        .call_tool(
            pid,
            Some(user.id),
            &tool("workflow_health_propose"),
            &json!({ "workflow": changed, "summary": "Run the tests", "changes": [
                { "what": "A test step", "why": "#1 ran them by hand", "tasks": [task.number] }
            ] }),
            &context,
        )
        .await
        .unwrap();
    assert!(said.contains("Proposed: it waits"), "{said}");
    let proposal = state.assistant().proposal(&project).await.unwrap().expect("it waits");
    assert_eq!(proposal.plugin.as_deref(), Some("workflow-health"));
    assert_eq!(proposal.workflow_id, Some(pw.id));
    assert_eq!(proposal.workflow.name, "Kanban, checked");

    // Proposing is only for a plugin: a person's own request through the API is refused.
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/projects/{pid}/workflow-proposal"),
        Some(json!({ "workflow": changed, "summary": "x" })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);

    // The task goes: so does what was recorded of it.
    state.tasks().delete(&task).await.unwrap();
    for _ in 0..100 {
        let health = view(&app, &alice, Some(pid), "health", "badge", json!({ "workflow": pw.id })).await;
        if health == json!(0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("a removed task's friction stays");
}

/// A person's button that leads back (Plan review's "Request changes") sends the task back, as a drag back does.
#[tokio::test]
async fn a_button_back_is_sent_back() {
    let (app, _store, state) = app_and_state().await;
    crate::http::spawn_plugin_events(&state);
    crate::http::held_up::spawn(&state);
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let pid: ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
    let (_, workflow) = call(
        &app,
        &alice,
        "POST",
        "/api/workflow-compose",
        Some(json!({ "plan": "plan", "review": "yours", "finish": "done" })),
    )
    .await;
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        &format!("/api/projects/{pid}/workflow"),
        Some(workflow),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    let project = state.projects().project(pid).await.unwrap();
    let task = state
        .tasks()
        .create(&project, "Filter", "", &[], None, "user:alice")
        .await
        .unwrap();
    let task = state
        .engine()
        .move_task(task.id, "plan_review", None, "workflow")
        .await
        .unwrap();
    let back = state
        .engine()
        .available(&task)
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.label == "Request changes")
        .expect("Plan review's Request changes");
    let (status, body) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/tasks/{}/buttons/{}", task.id, back.id),
        Some(json!({ "input": "Filter in todo.js" })),
    )
    .await;
    // Its prompt to the builder fails (none runs here), which takes the task back; the move back was made all the same.
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");

    let pw = state.tasks().task_workflow(&task).await.unwrap();
    for _ in 0..100 {
        let health = view(
            &app,
            &alice,
            Some(pid),
            "health",
            "friction",
            json!({ "workflow": pw.id }),
        )
        .await;
        if health["recent"]
            .as_array()
            .is_some_and(|r| r.iter().any(|f| f["kind"] == "sent_back"))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("a button back isn't sent back");
}
