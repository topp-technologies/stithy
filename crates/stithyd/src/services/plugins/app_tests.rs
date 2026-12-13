//! Long-lived plugins in the daemon, with the test plugin
//! `plugins/fixtures/app`.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use stithy_core::plugin::PluginState;

use super::app::{AgentStart, CallFor};
use crate::http::session::CSRF_HEADER;
use crate::testing::{app_and_state, call, login_as, send};

const JOT: &str = r#"
id = "jot"
name = "Jot"
version = "1.0.0"
app = true
sql = true

[[tables]]
name = "notes"
columns = { title = "text", body = "text", score = "int" }
indexes = [["score"]]
search = ["title", "body"]

[[hooks]]
name = "check"
description = "Asked before a note is kept."

[[tools]]
name = "echo"
description = "Answers what it is given."

[[views]]
id = "page"
name = "Jot"
place = "page"

[[kinds]]
id = "stamp"
group = "action"
label = "Stamp"

[permissions]
storage_kib = 4
database_kib = 1024
events = ["task.created"]
webhooks = ["inbox"]
agent_context = true
act_as = ["tasks.read"]
connections = true
mcp = true
mail = true
"#;

/// Jot's WebAssembly again, as another plugin implementing Jot's hook.
fn checker() -> Vec<u8> {
    let manifest = JOT
        .replace("id = \"jot\"", "id = \"jot-check\"")
        .replace("name = \"Jot\"\nversion", "name = \"Jot check\"\nversion")
        .replace(
            "[[hooks]]\nname = \"check\"\ndescription = \"Asked before a note is kept.\"",
            "[[implements]]\nplugin = \"jot\"\nhook = \"check\"",
        );
    let items = b"CREATE TABLE items (id TEXT PRIMARY KEY, n BIGINT);".as_slice();
    super::package::pack_with(
        &manifest,
        wasm(),
        &[
            ("view/index.html", b"<!doctype html>".as_slice()),
            ("migrations/sqlite/0001_items.sql", items),
            ("migrations/postgres/0001_items.sql", items),
        ],
    )
}

fn wasm() -> &'static [u8] {
    stithy_plugin_dist::fixture("fixture_app").expect("plugins/fixtures/app is built")
}

fn jot_package() -> Vec<u8> {
    let items = b"CREATE TABLE items (id TEXT PRIMARY KEY, n BIGINT);".as_slice();
    super::package::pack_with(
        JOT,
        wasm(),
        &[
            ("view/index.html", b"<!doctype html>".as_slice()),
            ("migrations/sqlite/0001_items.sql", items),
            ("migrations/postgres/0001_items.sql", items),
        ],
    )
}

async fn upload(app: &axum::Router, client: &crate::testing::Client, bytes: Vec<u8>) -> (StatusCode, Value) {
    let req = Request::post("/api/plugins")
        .header(header::COOKIE, &client.cookie)
        .header(CSRF_HEADER, &client.csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .unwrap();
    let (status, _, json) = send(app, req).await;
    (status, json)
}

#[tokio::test]
async fn a_long_lived_plugin_keeps_its_tables_hears_what_happens_and_acts_only_as_those_who_let_it() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let plugins = state.plugins();

    // Migrations for one backend only are refused.
    let half = super::package::pack_with(
        JOT,
        wasm(),
        &[
            ("view/index.html", b"<!doctype html>".as_slice()),
            ("migrations/sqlite/0001_items.sql", b"SELECT 1".as_slice()),
        ],
    );
    assert_eq!(upload(&app, &alice, half).await.0, StatusCode::BAD_REQUEST);

    let (status, body) = upload(&app, &alice, jot_package()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["state"], "needs_grant", "it asks for a database, events and more");
    let grant = json!({
        "storage_kib": 4,
        "database_kib": 1024,
        "events": ["task.created"],
        "webhooks": ["inbox"],
        "agent_context": true,
        "act_as": ["tasks.read"],
        "mcp": true,
    });
    let (status, body) = call(&app, &alice, "PUT", "/api/plugins/jot/grant", Some(grant.clone())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["state"], "running", "{body}");

    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let nobody = CallFor::default();
    let op = |op: &'static str, request: Value| {
        let plugins = plugins.clone();
        async move { plugins.call_app("jot", op, &request, nobody).await }
    };

    // Its table: rows in, found, searched.
    op(
        "insert",
        json!({"title": "Deploy", "body": "run the migration first", "score": 3}),
    )
    .await
    .unwrap();
    op("insert", json!({"title": "Lunch", "body": "soup", "score": 1}))
        .await
        .unwrap();
    let found: Value = serde_json::from_str(&op("find", json!({"where": {"score": {">": 2}}})).await.unwrap()).unwrap();
    assert_eq!(found[0]["title"], "Deploy");
    let hits: Value = serde_json::from_str(&op("search", json!({"text": "migr", "query": {}})).await.unwrap()).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1);
    // A call that fails halfway leaves nothing behind.
    assert!(op("half", json!({"title": "Half"})).await.is_err());
    assert_eq!(op("count", json!({})).await.unwrap(), "2");
    // Its SQL: the migration it ships ran; its tables only.
    let sql: Value = serde_json::from_str(
        &op(
            "sql",
            json!({"statement": "SELECT COUNT(*) AS n FROM items", "params": []}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(sql["rows"][0]["n"], 0);
    assert!(
        op("sql", json!({"statement": "SELECT * FROM users", "params": []}))
            .await
            .is_err(),
        "Stithy's own tables are out of reach"
    );

    // Events and timers are kept until it took them.
    plugins
        .emit("task.created", Some(project.id), json!({"id": "t1"}))
        .await;
    plugins.emit("task.removed", Some(project.id), json!({})).await;
    op(
        "set-timer",
        json!({"name": "soon", "at": stithy_core::now_unix() - 1, "payload": {"n": 1}}),
    )
    .await
    .unwrap();
    plugins.deliver_due().await;
    let mut seen: Vec<String> = serde_json::from_str(&op("seen", json!({})).await.unwrap()).unwrap();
    seen.sort();
    assert_eq!(
        seen,
        ["event:task.created", "timer:soon"],
        "only what it was allowed to hear"
    );
    // (Budgets, which comes with Stithy, keeps a timer of its own.)
    let left = store.plugin_deliveries().due(i64::MAX, 10).await.unwrap();
    assert!(left.iter().all(|d| d.plugin == "budgets"), "{left:?}");

    // Its hook: another plugin implements it, and may refuse.
    let (status, body) = upload(&app, &alice, checker()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let narrow = json!({"storage_kib": 4, "database_kib": 1024});
    let (status, body) = call(&app, &alice, "PUT", "/api/plugins/jot-check/grant", Some(narrow)).await;
    assert_eq!(body["state"], "running", "{status} {body}");
    let asked: Value = serde_json::from_str(&op("ask", json!("yes")).await.unwrap()).unwrap();
    assert_eq!(
        asked,
        json!([{"plugin": "jot-check", "ok": {"hook": "check", "from": "jot", "seen": "yes"}}])
    );
    let refused: Value = serde_json::from_str(&op("ask", json!("no")).await.unwrap()).unwrap();
    assert_eq!(refused[0]["error"], "refused");

    // Its views hear what it tells them.
    let mut bus = state.bus().subscribe();
    let told = op(
        "changed",
        json!({"project": project.id.to_string(), "payload": {"n": 1}}),
    )
    .await
    .unwrap();
    assert_eq!(told, "told");
    let heard = loop {
        if let stithy_core::Event::PluginChanged {
            plugin,
            project_id,
            payload,
        } = bus.recv().await.unwrap()
        {
            break (plugin, project_id, payload);
        }
    };
    assert_eq!(heard, ("jot".to_owned(), Some(project.id), json!({"n": 1})));
    // Connections only when allowed; the project's MCP servers (it has none).
    let refused = op("issue", json!({"project": project.id.to_string(), "reference": "X-1"})).await;
    assert!(
        refused
            .unwrap_err()
            .contains("wasn't allowed to read through connections")
    );
    let servers = op("mcp", json!({"project": project.id.to_string()})).await.unwrap();
    assert_eq!(servers, "[]");

    // Its webhook answers whoever sends to it; another name isn't there.
    let hook = |name: &str| {
        Request::post(format!("/api/plugins/jot/hooks/{name}"))
            .body(Body::from("hello"))
            .unwrap()
    };
    let answer = tower::ServiceExt::oneshot(app.clone(), hook("inbox")).await.unwrap();
    assert_eq!(answer.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(answer.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"got hello");
    assert_eq!(send(&app, hook("other")).await.0, StatusCode::NOT_FOUND);

    // What agents start with.
    let added = plugins
        .agent_context(&AgentStart {
            project: project.id,
            task: None,
            person: None,
            model: None,
            max_label: None,
        })
        .await;
    // After it, knowledge's (it comes with Stithy).
    assert!(
        added.starts_with(&format!("Fixture knows project {}\n\n", project.id)),
        "{added}"
    );

    // Acting as someone: only once they let it, and only in what it may ask.
    let board = format!("/projects/{}/board", project.id);
    let as_alice = json!({"person": user.id.to_string(), "path": board});
    assert!(op("as", as_alice.clone()).await.unwrap_err().contains("didn't let"));
    assert!(
        op("api", json!({"path": board}))
            .await
            .unwrap_err()
            .contains("no one is looking")
    );
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/jot/delegation",
        Some(json!({"scopes": ["tasks.read", "tasks.write"]})),
    )
    .await;
    assert_eq!((status, body), (StatusCode::OK, json!(["tasks.read"])));
    let (_, mine) = call(&app, &alice, "GET", "/api/plugin-delegations", None).await;
    // (Automations, which comes with Stithy, asks too.)
    assert!(mine.as_array().unwrap().iter().any(|d| d["plugin"] == "jot"), "{mine}");
    let answer: Value = serde_json::from_str(&op("as", as_alice.clone()).await.unwrap()).unwrap();
    assert_eq!(answer["status"], 200, "{answer}");
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/jot/delegation",
        Some(json!({"scopes": []})),
    )
    .await;
    assert!(op("as", as_alice).await.is_err(), "taken back");
    // A view's call is the viewer's.
    let (status, got) = call(
        &app,
        &alice,
        "POST",
        "/api/plugins/jot/call",
        Some(json!({"project": project.id, "view": "page", "name": "hi", "args": {"a": 1}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["name"], "hi");

    // Over the size it was allowed, it keeps nothing more.
    let small = json!({"storage_kib": 4, "database_kib": 1, "events": [], "webhooks": [], "act_as": []});
    call(&app, &alice, "PUT", "/api/plugins/jot/grant", Some(small)).await;
    let full = op("insert", json!({"title": "More"})).await;
    assert!(full.unwrap_err().contains("KiB"), "over its size");

    // Removed, its tables and what it was to be told go with it.
    assert!(store.plugin_data().size("jot").await.unwrap() > 0);
    plugins.remove("jot").await.unwrap();
    assert_eq!(store.plugin_data().size("jot").await.unwrap(), 0);
    assert!(
        plugins
            .get("jot-check")
            .await
            .is_ok_and(|p| p.state == PluginState::Running)
    );
}

#[tokio::test]
async fn a_plugin_with_mail_sends_e_mail_the_way_the_server_does() {
    let (app, _, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let plugins = state.plugins();
    let (status, body) = upload(&app, &alice, jot_package()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let grant = |mail: bool| json!({"storage_kib": 4, "database_kib": 1024, "mail": mail});
    call(&app, &alice, "PUT", "/api/plugins/jot/grant", Some(grant(true))).await;
    let mail = json!({"to": "ada@example.com", "subject": "A note", "text": "Kept <one>."});
    let send = |request: Value| {
        let plugins = plugins.clone();
        async move { plugins.call_app("jot", "mail", &request, CallFor::default()).await }
    };

    // A server that sends no e-mail says so.
    let refused = send(mail.clone()).await.unwrap_err();
    assert!(refused.contains("[email]"), "{refused}");

    let mailer = std::sync::Arc::new(crate::services::email::FakeMailer::default());
    plugins.set_mailer(Some(mailer.clone()));
    assert_eq!(send(mail.clone()).await.unwrap(), "sent");
    let sent = mailer.sent.lock().unwrap().clone();
    assert_eq!(
        (sent[0].to.as_str(), sent[0].subject.as_str()),
        ("ada@example.com", "A note")
    );
    assert!(sent[0].html.contains("Kept &lt;one&gt;."), "{}", sent[0].html);
    let bad = send(json!({"to": "not an address", "subject": "x", "text": ""}))
        .await
        .unwrap_err();
    assert!(bad.contains("not an e-mail address"), "{bad}");

    // Not granted: refused.
    call(&app, &alice, "PUT", "/api/plugins/jot/grant", Some(grant(false))).await;
    let refused = send(mail).await.unwrap_err();
    assert!(refused.contains("may not send e-mail"), "{refused}");
    assert_eq!(mailer.sent.lock().unwrap().len(), 1);
}
