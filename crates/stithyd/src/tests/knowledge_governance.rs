//! Knowledge governance with team knowledge: the label policy's floor (the
//! kernel's), every entry handed to an agent recorded, and what is past its
//! time removed by the plugin's daily tidying.

use crate::services::plugins::app::CallFor;
use crate::testing::*;
use axum::http::StatusCode;
use serde_json::{Value, json};

#[tokio::test]
async fn label_floor_reads_and_retention() {
    let (app, store, state) = app_and_state_with(|c| c.label_policy.min_label = stithy_core::Label::Internal).await;
    // Its retention is the plugin's own configuration (`[plugin.knowledge]`).
    let configs = [("knowledge".to_owned(), json!({"keep_ended_days": 30}))].into();
    state.plugins().set_configs(configs, None);
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let p = project["id"].as_str().unwrap().to_owned();
    let knowledge = |method: &'static str, path: String, body: Option<Value>| {
        let args = json!({"method": method, "path": format!("/projects/{p}/knowledge{path}"), "body": body});
        let req = json!({"project": p, "view": "entries", "name": "api", "args": args});
        let (app, alice) = (app.clone(), alice.clone());
        async move { call(&app, &alice, "POST", "/api/plugins/knowledge/call", Some(req)).await }
    };

    // Public is raised to the floor, internal.
    let entry = json!({ "title": "Prices are in euros", "body": "So it is.", "category": "Requirement", "label": "public", "sources": [] });
    let (status, k) = knowledge("POST", String::new(), Some(entry)).await;
    assert_eq!(status, StatusCode::OK, "{k}");
    assert_eq!(k["label"], "internal");
    let id = k["id"].as_str().unwrap().to_owned();

    // An agent reads it: the read is recorded with person and model.
    let plugins = state.plugins();
    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project_id: stithy_core::ProjectId = serde_json::from_value(json!(p)).unwrap();
    let who = plugins.who(Some(user.id)).await.unwrap();
    let get = plugins
        .tools_for(project_id, &who)
        .into_iter()
        .find(|t| t.name == "knowledge_get")
        .unwrap();
    let context = json!({"project_id": p, "person": user.id, "model": "llama3", "session": 1});
    let read = plugins
        .call_tool(project_id, Some(user.id), &get, &json!({"numbers": [1]}), &context)
        .await;
    assert!(
        read.as_ref().is_ok_and(|t| t.contains("Prices are in euros")),
        "{read:?}"
    );
    let reads = || async {
        let req = json!({"project": p, "view": "team", "name": "reads", "args": {}});
        call(&app, &alice, "POST", "/api/plugins/knowledge/call", Some(req))
            .await
            .1
    };
    let seen = reads().await;
    assert_eq!(
        (
            seen[0]["number"].clone(),
            seen[0]["model"].clone(),
            seen[0]["how"].clone()
        ),
        (json!(1), json!("llama3"), json!("get")),
        "{seen}"
    );

    // Ended (it no longer holds), and 31 days on: removed; a year on, the reads too.
    let (status, said) = knowledge(
        "POST",
        format!("/{id}/disputes"),
        Some(json!({ "reason": "Dollars now." })),
    )
    .await;
    assert!(status.is_success(), "{said}");
    let (_, list) = knowledge("GET", String::new(), None).await;
    let dispute = list["entries"][0]["disputes"][0]["id"].as_str().unwrap().to_owned();
    let (status, said) = knowledge(
        "POST",
        format!("/disputes/{dispute}/settle"),
        Some(json!({ "how": "end_disputed" })),
    )
    .await;
    assert!(status.is_success(), "{said}");
    let tidy = |days: i64| {
        let at = stithy_core::now_unix() + days * 86_400;
        let req = json!({"name": "tidy", "payload": {"now": at}});
        let plugins = plugins.clone();
        async move { plugins.call_app("knowledge", "timer", &req, CallFor::default()).await }
    };
    tidy(31).await.unwrap();
    let (_, list) = knowledge("GET", "?show=all".into(), None).await;
    assert_eq!(list["entries"], json!([]), "{list}");
    assert_eq!(reads().await.as_array().map(Vec::len), Some(1));
    tidy(366).await.unwrap();
    assert_eq!(reads().await, json!([]));
}
