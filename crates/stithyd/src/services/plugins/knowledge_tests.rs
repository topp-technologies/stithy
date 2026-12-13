//! Knowledge, the plugin that comes with Stithy (`plugins/knowledge`), in the
//! daemon: an agent proposes with a source, a person accepts, the next agent
//! starts with it, and a person's answer to an agent is kept as a decision.

use serde_json::{Value, json};

use super::PluginTool;
use super::app::AgentStart;
use crate::testing::{app_and_state, call, login_as};

#[tokio::test]
async fn knowledge_comes_with_stithy_and_agents_propose_people_accept_and_answers_are_kept() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let plugins = state.plugins();
    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let task = state
        .tasks()
        .create(&project, "Greet people", "Say hello by name.", &[], None, "user:alice")
        .await
        .unwrap();

    // Its tools are an agent's like any plugin's.
    let tools = plugins.tools_for(project.id, &plugins.who(Some(user.id)).await.unwrap());
    let names: Vec<&str> = tools
        .iter()
        .filter(|t| t.plugin == "knowledge")
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "knowledge_search",
            "knowledge_get",
            "knowledge_propose",
            "knowledge_dispute"
        ]
    );
    let tool = |name: &str| -> PluginTool { tools.iter().find(|t| t.name == name).unwrap().clone() };
    let context = json!({
        "project": project.name, "project_id": project.id,
        "task": { "id": task.id, "number": task.number, "title": task.title },
        "session": 1, "person": user.id,
    });
    let agent = |name: &'static str, args: Value| {
        let (plugins, tool, context) = (plugins.clone(), tool(name), context.clone());
        async move {
            plugins
                .call_tool(project.id, Some(user.id), &tool, &args, &context)
                .await
        }
    };

    // Without a source it is sent back; with one it is saved for this task.
    let bare = agent(
        "knowledge_propose",
        json!({"title": "greet() says hello", "body": "It greets.", "category": "Architecture", "sources": []}),
    )
    .await;
    assert!(
        bare.as_ref().is_err_and(|t| t.contains("Name where it came from")),
        "{bare:?}"
    );
    let saved = agent(
        "knowledge_propose",
        json!({
            "title": "greet() greets by name", "body": "`greet(name)` returns `Hello, <name>!`.",
            "category": "Architecture",
            "sources": [{"kind": "code", "ref": "README.md:1", "quote": "hello"}],
        }),
    )
    .await
    .unwrap();
    assert!(saved.starts_with("Saved as K1."), "{saved}");
    // "1" finds K1 by its number.
    let found = agent("knowledge_search", json!({"query": "1"})).await.unwrap();
    assert!(found.contains("K1"), "{found}");

    // Another task's agent doesn't know it before a person accepted it.
    let start = |task| AgentStart {
        project: project.id,
        task,
        person: Some(user.id),
        model: None,
        max_label: None,
    };
    let other = state
        .tasks()
        .create(&project, "Say goodbye", "", &[], None, "user:alice")
        .await
        .unwrap();
    assert!(!plugins.agent_context(&start(Some(&other))).await.contains("K1"));

    // A person reviews it in its page, through the view's API.
    let view = |method: &str, path: &str, body: Option<Value>| {
        json!({
            "project": project.id, "view": "entries", "name": "api",
            "args": { "method": method, "path": format!("/projects/{}/knowledge{path}", project.id), "body": body },
        })
    };
    let (status, list) = call(
        &app,
        &alice,
        "POST",
        "/api/plugins/knowledge/call",
        Some(view("GET", "?state=proposed", None)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{list}");
    assert_eq!(list["to_review"], 1, "{list}");
    let id = list["entries"][0]["id"].clone();
    let (status, body) = call(
        &app,
        &alice,
        "POST",
        "/api/plugins/knowledge/call",
        Some(view("POST", "/review", Some(json!({"ids": [id], "accept": true})))),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(plugins.agent_context(&start(Some(&other))).await.contains("K1"));

    // A person's answer to an agent is a decision of the project.
    plugins
        .emit(
            "question.answered",
            Some(project.id),
            json!({
                "task": { "id": task.id, "number": task.number, "title": task.title },
                "question": "Which database?", "answer": "SQLite, one file.", "context": null, "actor": "user:alice",
            }),
        )
        .await;
    plugins.deliver_due().await;
    let (_, decisions) = call(
        &app,
        &alice,
        "POST",
        "/api/plugins/knowledge/call",
        Some(view("GET", "?show=all&category=Decision", None)),
    )
    .await;
    assert_eq!(decisions["entries"][0]["title"], "Which database?", "{decisions}");

    // A deleted project's knowledge goes with it.
    let rows = || async {
        let mut tx = stithy_store::PluginTx::default();
        let sql = "SELECT COUNT(*) AS n FROM entries WHERE project = $1";
        let found = store
            .plugin_data()
            .query(&mut tx, "knowledge", sql, &[json!(project.id)])
            .await
            .unwrap();
        found[0]["n"].as_i64().unwrap()
    };
    assert_eq!(rows().await, 2);
    state.projects().remove(&project).await.unwrap();
    // As the daemon passes the event on.
    plugins
        .emit("project.removed", Some(project.id), json!({ "id": project.id }))
        .await;
    plugins.deliver_due().await;
    assert_eq!(rows().await, 0);
}
