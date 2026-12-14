use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::json;
use stithy_core::flow::KindInfo;
use stithy_core::plugin::PluginState;
use stithy_core::{Edge, Node, Outcome, PressedBy, Step, Test, Workflow};

use crate::http::session::CSRF_HEADER;
use crate::services::{Origin, ServiceError};
use crate::testing::{Client, app_and_state, call, login_as, send};

const MANIFEST: &str = r#"
id = "fixture"
name = "Fixture"
version = "1.0.0"

[[kinds]]
id = "echo"
group = "action"
label = "Echo"
schema = { type = "object", properties = { message = { type = "string" } } }

[[kinds]]
id = "fetch"
group = "action"
label = "Fetch"
can_fail = true

[[kinds]]
id = "fail"
group = "action"
label = "Fail"
can_fail = true

[[kinds]]
id = "trap"
group = "action"
label = "Trap"

[[kinds]]
id = "count"
group = "action"
label = "Count"

[[kinds]]
id = "has_text"
group = "gate"
label = "Has text"

[permissions]
storage_kib = 4
http = ["localhost"]
private_network = true
"#;

fn package(manifest: &str) -> Vec<u8> {
    let wasm = stithy_plugin_dist::fixture("fixture_block").expect("plugins/fixtures/block is built");
    super::package::pack(manifest, wasm)
}

async fn upload(app: &axum::Router, client: &Client, bytes: Vec<u8>) -> (StatusCode, serde_json::Value) {
    let req = Request::post("/api/plugins")
        .header(header::COOKIE, &client.cookie)
        .header(CSRF_HEADER, &client.csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .unwrap();
    let (status, _, json) = send(app, req).await;
    (status, json)
}

fn node(id: &str, state: &str, label: Option<&str>, step: Step) -> Node {
    Node {
        id: id.into(),
        state: state.into(),
        label: label.map(str::to_owned),
        x: 0.0,
        y: 0.0,
        stages: Vec::new(),
        step,
    }
}

fn plugin(kind: &str, config: serde_json::Value) -> Step {
    serde_json::from_value(
        json!({ "type": kind })
            .as_object()
            .unwrap()
            .clone()
            .into_iter()
            .chain(config.as_object().unwrap().clone())
            .collect::<serde_json::Map<_, _>>()
            .into(),
    )
    .unwrap()
}

#[tokio::test]
async fn an_installed_plugin_waits_for_its_grant_then_its_steps_and_gates_work() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;

    // A package that isn't one, and one whose WebAssembly uses more than its manifest asks.
    let (status, body) = upload(&app, &alice, b"nope".to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let asks_less = MANIFEST.replace("http = [\"localhost\"]\n", "");
    let (status, body) = upload(&app, &alice, package(&asks_less)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["message"].as_str().unwrap().contains("uses http"), "{body}");

    let (status, body) = upload(&app, &alice, package(MANIFEST)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["state"], "needs_grant");
    let kinds = |state: &crate::http::AppState| -> Vec<String> {
        state
            .plugins()
            .catalog()
            .kinds()
            .into_iter()
            .map(|k: KindInfo| k.id)
            // The plugins' kinds, without those of the plugins that come with Stithy.
            .filter(|id| id.contains('/') && !id.starts_with("workflow-health/"))
            .collect()
    };
    assert!(kinds(&state).is_empty(), "kinds of a plugin that waits for its grant");

    // Granted: running, its kinds offered.
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/fixture/grant",
        Some(json!({ "storage_kib": 4, "http": ["localhost"], "private_network": false })),
    )
    .await;
    assert_eq!(
        (status, body["state"].as_str()),
        (StatusCode::OK, Some("running")),
        "{body}"
    );
    let (_, offered) = call(&app, &alice, "GET", "/api/flow-kinds?context=task", None).await;
    let has_text = offered
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == "fixture/has_text")
        .unwrap();
    assert_eq!(
        (has_text["group"].as_str(), has_text["plugin"].as_str()),
        (Some("gate"), Some("fixture"))
    );

    // A workflow: Send runs Echo, an If on what it said moves to Review; Review's
    // gate wants a summary; Fail goes on by If it fails.
    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let mut wf = Workflow::simple();
    wf.nodes = vec![
        node(
            "send",
            "in_progress",
            Some("Send"),
            Step::Button {
                input: None,
                by: PressedBy::People,
            },
        ),
        node(
            "echo",
            "in_progress",
            None,
            plugin("fixture/echo", json!({ "message": "{{task.title}}!" })),
        ),
        node(
            "said",
            "in_progress",
            None,
            Step::If {
                value: "{{output}}".into(),
                test: Test::Contains,
                pattern: "Book rooms!".into(),
            },
        ),
        node(
            "to_review",
            "in_progress",
            None,
            Step::MoveTo {
                to: "review".into(),
                stage: None,
            },
        ),
        node(
            "summary",
            "review",
            Some("Has a summary"),
            plugin("fixture/has_text", json!({ "text": "{{doc.summary}}" })),
        ),
        node(
            "try",
            "backlog",
            Some("Try"),
            Step::Button {
                input: None,
                by: PressedBy::People,
            },
        ),
        node("fail", "backlog", None, plugin("fixture/fail", json!({}))),
        node(
            "to_done",
            "backlog",
            None,
            Step::MoveTo {
                to: "done".into(),
                stage: None,
            },
        ),
    ];
    let mut failed = Edge::then("fail", "to_done");
    failed.on = Outcome::Failed;
    let mut yes = Edge::then("said", "to_review");
    yes.on = Outcome::Yes;
    wf.edges = vec![
        Edge::then("send", "echo"),
        Edge::then("echo", "said"),
        yes,
        Edge::then("try", "fail"),
        failed,
    ];
    // Only a kind that says it can fail has "If it fails": Echo hasn't.
    let mut echo_failed = Edge::then("echo", "to_review");
    echo_failed.on = Outcome::Failed;
    let mut wrong = wf.clone();
    wrong.edges.push(echo_failed);
    let refused = state
        .tasks()
        .set_default_definition(&project, &wrong, "t")
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("doesn't go on by"), "{refused}");
    state.tasks().set_default_definition(&project, &wf, "t").await.unwrap();

    // A failed step goes on by If it fails.
    let task = state
        .tasks()
        .create(&project, "Book rooms", "", &[], None, "t")
        .await
        .unwrap();
    let task = state
        .engine()
        .press(task.id, "try", None, None, "user:alice", Origin::User)
        .await
        .unwrap();
    assert_eq!(task.state, "done");

    let task = state
        .tasks()
        .create(&project, "Book rooms", "", &[], None, "t")
        .await
        .unwrap();
    let task = state
        .engine()
        .move_task(task.id, "in_progress", None, "user:alice")
        .await
        .unwrap();
    // No summary: the plugin's gate refuses the move Echo's chain makes.
    let refused = state
        .engine()
        .press(task.id, "send", None, None, "user:alice", Origin::User)
        .await
        .unwrap_err();
    let ServiceError::Refused(refusal) = refused else {
        panic!("not refused: {refused:?}")
    };
    assert_eq!(refusal.gates[0].name, "Has a summary");
    assert_eq!(refusal.gates[0].reason.as_deref(), Some("the text is empty"));
    state
        .tasks()
        .set_document(&task, "summary", "Hourly slots.", "t", None)
        .await
        .unwrap();
    let task = state
        .engine()
        .press(task.id, "send", None, None, "user:alice", Origin::User)
        .await
        .unwrap();
    assert_eq!(task.state, "review");

    // Its log says what it did.
    let (_, log) = call(&app, &alice, "GET", "/api/plugins/fixture/log", None).await;
    assert!(
        log.as_array()
            .unwrap()
            .iter()
            .any(|l| l["message"].as_str().unwrap().starts_with("echo in")),
        "{log}"
    );
}

#[tokio::test]
async fn a_plugin_reaches_only_granted_hosts_and_three_crashes_stop_it() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    upload(&app, &alice, package(MANIFEST)).await;
    let grant = |private: bool| json!({ "storage_kib": 4, "http": ["localhost"], "private_network": private });
    call(&app, &alice, "PUT", "/api/plugins/fixture/grant", Some(grant(false))).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let app = axum::Router::new().route("/ping", axum::routing::get(|| async { "pong" }));
        axum::serve(listener, app).await.unwrap();
    });

    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let values = std::collections::HashMap::new();
    let run = |kind: &str, config: serde_json::Value| {
        let Step::Plugin(step) = plugin(kind, config) else {
            unreachable!()
        };
        let (state, project, values) = (state.clone(), project.clone(), values.clone());
        async move {
            let call = super::Call {
                project: &project,
                input: "",
                output: None,
                values: &values,
                person: None,
            };
            state.plugins().run_step(&step, call).await
        }
    };

    // localhost is granted, but it is this machine: refused without private networks.
    let url = format!("http://localhost:{port}/ping");
    let refused = run("fixture/fetch", json!({ "url": url })).await.unwrap_err();
    assert!(refused.contains("private network"), "{refused}");
    let refused = run(
        "fixture/fetch",
        json!({ "url": format!("http://127.0.0.1:{port}/ping") }),
    )
    .await
    .unwrap_err();
    assert!(refused.contains("isn't allowed to reach 127.0.0.1"), "{refused}");
    call(&app, &alice, "PUT", "/api/plugins/fixture/grant", Some(grant(true))).await;
    let (_, output) = run("fixture/fetch", json!({ "url": url })).await.unwrap();
    assert_eq!(output.as_deref(), Some("200 pong"));

    // Without the host it still runs, and its requests are refused.
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/fixture/grant",
        Some(json!({ "storage_kib": 0, "http": [], "private_network": false })),
    )
    .await;
    let refused = run("fixture/fetch", json!({ "url": url })).await.unwrap_err();
    assert!(refused.contains("isn't allowed to reach localhost"), "{refused}");
    assert!(
        run("fixture/count", json!({}))
            .await
            .unwrap_err()
            .contains("wasn't allowed to keep")
    );
    call(&app, &alice, "PUT", "/api/plugins/fixture/grant", Some(grant(true))).await;

    // Storage persists between calls, within its size.
    run("fixture/count", json!({})).await.unwrap();
    assert_eq!(run("fixture/count", json!({})).await.unwrap().1.as_deref(), Some("2"));

    // Three crashes: stopped, its kinds gone, the admins told; a restart brings it back.
    let mut stops = state.plugins().subscribe_stops();
    for _ in 0..3 {
        let why = run("fixture/trap", json!({})).await.unwrap_err();
        assert!(why.contains("crashed"), "{why}");
    }
    let (_, list) = call(&app, &alice, "GET", "/api/plugins", None).await;
    let info = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["manifest"]["id"] == "fixture")
        .unwrap();
    assert_eq!(info["state"], "stopped", "{info}");
    assert!(info["problem"].as_str().unwrap().contains("3 times"));
    assert!(
        run("fixture/count", json!({}))
            .await
            .unwrap_err()
            .contains("isn't running")
    );
    let stop = stops.try_recv().expect("the stop is announced");
    let need = crate::services::Need::PluginStopped {
        project_id: stop.project,
        harness: stop.harness,
        plugin: stop.plugin,
        name: stop.name,
        problem: stop.problem,
        at: stop.at,
        to: vec![user.id],
    };
    let notice = state.notify().notice(&need).await.unwrap().unwrap();
    assert_eq!(notice.title, "The plugin Fixture was stopped");
    assert_eq!(notice.url, "/marketplace/installed");
    assert!(
        notice.body.starts_with("Stopped after failing 3 times"),
        "{}",
        notice.body
    );
    assert_eq!(state.notify().recipients(&need).await.unwrap(), vec![user.id]);
    let (_, info) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/fixture/enabled",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(info["state"], "running");
    assert_eq!(run("fixture/count", json!({})).await.unwrap().1.as_deref(), Some("3"));

    // Only admins manage plugins; removing it takes its kinds.
    let (status, _) = call(&app, &alice, "DELETE", "/api/plugins/fixture", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(
        !state
            .plugins()
            .catalog()
            .kinds()
            .iter()
            .any(|k| k.id.starts_with("fixture/"))
    );
}

/// The ids of the harnesses agents can start with.
async fn harness_ids(app: &axum::Router, client: &Client) -> Vec<String> {
    let (_, list) = call(app, client, "GET", "/api/harnesses", None).await;
    list.as_array()
        .unwrap()
        .iter()
        .map(|h| h["descriptor"]["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn the_shipped_harnesses_are_ordinary_plugins_and_a_removed_one_stays_removed() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;

    // Installed on the first start, allowed what they ask.
    let (_, list) = call(&app, &alice, "GET", "/api/plugins", None).await;
    let claude = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["manifest"]["id"] == "harness-claude")
        .expect("Claude Code comes with Stithy")
        .clone();
    assert_eq!(
        (claude["state"].as_str(), claude["catalog"].as_str()),
        (Some("running"), Some("stithy"))
    );
    assert_eq!(claude["granted"]["programs"], json!(["claude"]));
    assert!(
        claude["granted"]["files"]
            .as_array()
            .unwrap()
            .contains(&json!("~/.claude"))
    );
    assert_eq!(
        harness_ids(&app, &alice).await,
        ["claude", "pi", "omp", "demo", "demo-acp", "copilot"]
    );

    // A package that is the same harness as one installed is refused.
    let demo = stithy_plugin_dist::PLUGINS
        .iter()
        .find(|p| p.name == "harness_demo" || p.manifest.contains("\"harness-demo\""))
        .expect("the demo harness is built");
    let other = demo.manifest.replace("\"harness-demo\"", "\"other-demo\"");
    let (status, body) = upload(&app, &alice, super::package::pack(&other, demo.wasm)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["message"].as_str().unwrap().contains("already the harness"),
        "{body}"
    );

    // Removed, it isn't offered, and the next start doesn't bring it back.
    let (status, _) = call(&app, &alice, "DELETE", "/api/plugins/harness-demo", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        harness_ids(&app, &alice).await,
        ["claude", "pi", "omp", "demo-acp", "copilot"]
    );
    // A load that began before the removal and fails doesn't bring it back.
    store
        .plugins()
        .set_state("harness-demo", PluginState::Stopped, Some("it failed"), 0)
        .await
        .unwrap();
    assert!(store.plugins().get("harness-demo").await.unwrap().is_none());
    let again = super::PluginService::start(
        store.clone(),
        &state.config().data_dir,
        state.config().plugin_cache.clone(),
        super::Registries::default(),
        crate::services::SecretBox::open(&state.config().data_dir.join("secret.key")).unwrap(),
        test_catalogs(&[]),
    )
    .await
    .unwrap();
    assert!(again.get("harness-demo").await.is_err());
    let (_, market) = call(&app, &alice, "GET", "/api/marketplace", None).await;
    let demo_offer = market["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["entry"]["id"] == "harness-demo")
        .expect("the catalog offers it");
    assert!(demo_offer.get("installed").is_none(), "{demo_offer}");

    // An uploaded harness waits for what it may reach in the accounts.
    let (status, body) = upload(&app, &alice, super::package::pack(&other, demo.wasm)).await;
    assert_eq!(
        (status, body["state"].as_str()),
        (StatusCode::CREATED, Some("needs_grant")),
        "{body}"
    );
    assert_eq!(
        harness_ids(&app, &alice).await,
        ["claude", "pi", "omp", "demo-acp", "copilot"]
    );
    let (status, body) = call(&app, &alice, "DELETE", "/api/plugins/other-demo", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // Added again from the catalog: it waits, then runs as allowed.
    let (status, body) = call(
        &app,
        &alice,
        "POST",
        "/api/marketplace/install",
        Some(json!({ "catalog": "stithy", "id": "harness-demo" })),
    )
    .await;
    assert_eq!(
        (status, body["state"].as_str()),
        (StatusCode::CREATED, Some("needs_grant")),
        "{body}"
    );
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/harness-demo/grant",
        Some(json!({ "storage_kib": 0, "http": [], "private_network": false, "programs": ["stithyd"], "files": ["~/.local/share/stithy/demo"] })),
    )
    .await;
    assert_eq!(body["state"], "running", "{status} {body}");
    assert_eq!(body["granted"]["files"], json!(["~/.local/share/stithy/demo"]));
    assert_eq!(
        harness_ids(&app, &alice).await,
        ["claude", "pi", "omp", "demo", "demo-acp", "copilot"]
    );
    let adapter = state.sessions().adapter_for(&stithy_core::HarnessId::DEMO).unwrap();
    assert_eq!(adapter.fence().unwrap().files, ["~/.local/share/stithy/demo"]);
}

/// The tests' catalog of Stithy's plugins, and these folders.
fn test_catalogs(more: &[&std::path::Path]) -> crate::services::catalogs::Catalogs {
    use crate::services::catalogs::{Catalogs, Location};
    Catalogs::new(
        std::iter::once(crate::testing::catalog())
            .chain(more.iter().copied())
            .map(|d| Location::Dir(d.to_path_buf()))
            .collect(),
    )
}

/// Writes a catalog `extra` into `dir` offering these packages of one plugin.
fn write_catalog(dir: &std::path::Path, packages: &[(&str, Vec<u8>)]) {
    use sha2::Digest as _;
    use stithy_core::catalog::{CatalogEntry, CatalogIndex, CatalogVersion, EntryKind};
    let mut versions = Vec::new();
    for (toml, package) in packages {
        let manifest = stithy_core::plugin::Manifest::parse(toml).unwrap();
        let file = format!("{}-{}.stithy", manifest.id, manifest.version);
        std::fs::write(dir.join(&file), package).unwrap();
        versions.push(CatalogVersion {
            version: manifest.version.clone(),
            file,
            sha256: sha2::Sha256::digest(package)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            manifest: Some(manifest),
            needs: Vec::new(),
            notes: None,
        });
    }
    let first = versions[0].manifest.clone().unwrap();
    let index = CatalogIndex {
        format: 1,
        id: "extra".into(),
        name: "Extra".into(),
        entries: vec![CatalogEntry {
            id: first.id.clone(),
            kind: EntryKind::Plugin,
            name: first.name.clone(),
            description: String::new(),
            author: None,
            category: None,
            default: false,
            versions,
        }],
    };
    std::fs::write(dir.join("index.json"), serde_json::to_vec(&index).unwrap()).unwrap();
}

async fn start_with(
    state: &crate::http::AppState,
    catalogs: crate::services::catalogs::Catalogs,
) -> super::PluginService {
    super::PluginService::start(
        state.store().clone(),
        &state.config().data_dir,
        state.config().plugin_cache.clone(),
        super::Registries::default(),
        crate::services::SecretBox::open(&state.config().data_dir.join("secret.key")).unwrap(),
        catalogs,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_catalogs_plugin_updates_by_itself_unless_it_asks_more_or_is_a_new_major_version() {
    use stithy_core::catalog::{EntryKind, Wait};
    let (_app, _, state) = app_and_state().await;
    let dir = tempfile::tempdir().unwrap();
    let version = |v: &str| MANIFEST.replace("version = \"1.0.0\"", &format!("version = \"{v}\""));
    let (v1, v11) = (version("1.0.0"), version("1.1.0"));
    write_catalog(dir.path(), &[(&v1, package(&v1))]);
    let svc = start_with(&state, test_catalogs(&[dir.path()])).await;

    // Not in the default set: nothing is installed until someone does.
    assert!(svc.get("fixture").await.is_err());
    let (catalog, entry) = svc.catalogs().entry(None, EntryKind::Plugin, "fixture").unwrap();
    assert_eq!(catalog, "extra");
    let info = svc
        .install_entry(&catalog, &entry, None, "user:alice", true)
        .await
        .unwrap();
    assert_eq!(
        (info.state, info.catalog.as_deref()),
        (PluginState::Running, Some("extra"))
    );

    // A newer minor version asking no more is installed by itself; the old one is kept.
    write_catalog(dir.path(), &[(&v1, package(&v1)), (&v11, package(&v11))]);
    svc.catalogs().refresh().await;
    svc.update_all().await;
    let info = svc.get("fixture").await.unwrap();
    assert_eq!(
        (info.manifest.version.as_str(), info.previous.as_deref()),
        ("1.1.0", Some("1.0.0"))
    );
    assert_eq!(info.state, PluginState::Running);

    // One asking for more waits.
    let v12 = version("1.2.0").replace("http = [\"localhost\"]", "http = [\"localhost\", \"example.com\"]");
    write_catalog(dir.path(), &[(&v11, package(&v11)), (&v12, package(&v12))]);
    svc.catalogs().refresh().await;
    svc.update_all().await;
    assert_eq!(svc.get("fixture").await.unwrap().manifest.version, "1.1.0");
    let offer =
        |offers: Vec<stithy_core::catalog::Offer>| offers.into_iter().find(|o| o.entry.id == "fixture").unwrap();
    let update = offer(svc.offers().await.unwrap()).update.unwrap();
    assert_eq!((update.version.as_str(), update.waits), ("1.2.0", Some(Wait::AsksMore)));

    // So does a new major version; "not now" is remembered.
    let v2 = version("2.0.0");
    write_catalog(dir.path(), &[(&v11, package(&v11)), (&v2, package(&v2))]);
    svc.catalogs().refresh().await;
    svc.update_all().await;
    assert_eq!(svc.get("fixture").await.unwrap().manifest.version, "1.1.0");
    assert_eq!(
        offer(svc.offers().await.unwrap()).update.unwrap().waits,
        Some(Wait::Major)
    );
    svc.skip_update("fixture", "2.0.0").await.unwrap();
    assert!(offer(svc.offers().await.unwrap()).update.unwrap().skipped);

    // Confirmed, it is installed; going back returns to what it was, and isn't undone by itself.
    let (catalog, entry) = svc.catalogs().entry(None, EntryKind::Plugin, "fixture").unwrap();
    svc.install_entry(&catalog, &entry, Some("2.0.0"), "user:alice", false)
        .await
        .unwrap();
    assert_eq!(svc.get("fixture").await.unwrap().previous.as_deref(), Some("1.1.0"));
    let back = svc.go_back("fixture", "user:alice").await.unwrap();
    assert_eq!(back.manifest.version, "1.1.0");
    svc.update_all().await;
    assert_eq!(svc.get("fixture").await.unwrap().manifest.version, "1.1.0");

    // A package that isn't the one the catalog lists is refused.
    std::fs::write(dir.path().join("fixture-2.0.0.stithy"), b"other").unwrap();
    let err = svc
        .install_entry(&catalog, &entry, Some("2.0.0"), "user:alice", true)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("SHA-256"), "{err}");
}

#[tokio::test]
async fn a_channel_plugin_gets_what_a_person_turned_it_on_for() {
    let (app, _, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let manifest = r#"
id = "pager"
name = "Pager"
version = "1.0.0"

[channel]
schema = { type = "object", properties = { url = { type = "string", title = "Send to" }, token = { type = "string", format = "password" } } }

[permissions]
http = ["localhost"]
private_network = true
"#;
    let wasm = stithy_plugin_dist::fixture("fixture_channel").expect("plugins/fixtures/channel is built");
    let (status, body) = upload(&app, &alice, super::package::pack(manifest, wasm)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/pager/grant",
        Some(json!({ "http": ["localhost"], "private_network": true })),
    )
    .await;

    // Where the notices arrive.
    let (got, mut seen) = tokio::sync::mpsc::unbounded_channel::<(Option<String>, serde_json::Value)>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/notice",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, axum::Json(v): axum::Json<serde_json::Value>| {
                    let got = got.clone();
                    async move {
                        let auth = headers.get("authorization").map(|a| a.to_str().unwrap().to_owned());
                        got.send((auth, v)).unwrap();
                        "ok"
                    }
                },
            ),
        );
        axum::serve(listener, app).await.unwrap();
    });

    // It is offered with what a person fills in.
    let (_, settings) = call(&app, &alice, "GET", "/api/notifications", None).await;
    assert_eq!(settings["channels"][0]["id"], "pager");
    assert_eq!(
        settings["channels"][0]["schema"]["properties"]["url"]["title"],
        "Send to"
    );

    let mut prefs = settings["prefs"].clone();
    prefs["channels"] = json!({ "pager": { "on": true, "settings": { "url": format!("http://localhost:{port}/notice"), "token": "xoxb-1" } } });
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        "/api/notifications",
        Some(json!({ "prefs": prefs, "email": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["prefs"]["channels"]["pager"]["kinds"]["agent_asks"], true);
    // Its secret is kept sealed: the page gets that it's set, not what it is.
    assert!(!body.to_string().contains("xoxb-1"), "{body}");
    assert!(body["prefs"]["channels"]["pager"]["settings"]["token"]["$sealed"].is_string());
    prefs = body["prefs"].clone();

    // A test arrives as push would show it.
    let (status, body) = call(&app, &alice, "POST", "/api/notifications/channels/pager/test", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (auth, notice) = seen.recv().await.unwrap();
    assert_eq!(notice["title"], "Stithy: a test");
    assert_eq!(auth.as_deref(), Some("Bearer xoxb-1"));
    let (_, settings) = call(&app, &alice, "GET", "/api/notifications", None).await;
    assert_eq!(settings["channels"][0]["last"]["error"], serde_json::Value::Null);

    // What needs the person goes there too, beside push: a plugin stopped (admins).
    let me = state.store().users().list().await.unwrap()[0].id;
    state
        .notify()
        .raise(crate::services::Need::PluginStopped {
            project_id: None,
            plugin: "pager".into(),
            harness: false,
            name: "Pager".into(),
            problem: "it crashed".into(),
            at: 1,
            to: vec![me],
        })
        .await
        .unwrap();
    let (_, notice) = seen.recv().await.unwrap();
    assert!(notice["title"].as_str().unwrap().contains("Pager"), "{notice}");

    // What the channel answers when it can't send is the person's to read.
    prefs["channels"]["pager"]["settings"] = json!({ "fail": "no such room" });
    call(
        &app,
        &alice,
        "PUT",
        "/api/notifications",
        Some(json!({ "prefs": prefs, "email": null })),
    )
    .await;
    let (status, body) = call(&app, &alice, "POST", "/api/notifications/channels/pager/test", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["message"], "no such room");
    let (_, settings) = call(&app, &alice, "GET", "/api/notifications", None).await;
    assert_eq!(settings["channels"][0]["last"]["error"], "no such room");
}

#[tokio::test]
async fn a_steps_secret_setting_is_kept_sealed_and_reaches_only_the_plugin() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let secret = MANIFEST.replace(
        "properties = { message = { type = \"string\" } }",
        "properties = { message = { type = \"string\", format = \"password\" } }",
    );
    upload(&app, &alice, package(&secret)).await;
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/fixture/grant",
        Some(json!({ "storage_kib": 4, "http": ["localhost"], "private_network": false })),
    )
    .await;

    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let mut wf = Workflow::simple();
    wf.name = "Secretive".into();
    wf.nodes = vec![node(
        "echo",
        "in_progress",
        Some("Echo"),
        plugin("fixture/echo", json!({ "message": "s3cret" })),
    )];
    let added = state.tasks().add_workflow(&project, &wf, None).await.unwrap();

    // Kept sealed: the page and the database get no more than that.
    let (_, listed) = call(
        &app,
        &alice,
        "GET",
        &format!("/api/projects/{}/workflows", project.id),
        None,
    )
    .await;
    assert!(!listed.to_string().contains("s3cret"), "{listed}");
    assert!(listed.to_string().contains("$sealed"), "{listed}");
    let kept = state.tasks().workflows(project.id).await.unwrap();
    let kept = &kept.iter().find(|w| w.id == added.id).unwrap().workflow;
    let Step::Plugin(step) = &kept.nodes[0].step else {
        unreachable!()
    };

    // The plugin's call gets the text.
    let values = std::collections::HashMap::new();
    let run = |project: stithy_core::Project| {
        let (state, values, step) = (state.clone(), values.clone(), step.clone());
        async move {
            let call = super::Call {
                project: &project,
                input: "",
                output: None,
                values: &values,
                person: None,
            };
            state.plugins().run_step(&step, call).await
        }
    };
    let (_, output) = run(project.clone()).await.unwrap();
    assert_eq!(output.as_deref(), Some("s3cret"));

    // Saved again as the page has it, it stays; copied to another project, it has to be filled in again.
    state
        .tasks()
        .set_workflow(&project, added.id, kept, "test", None)
        .await
        .unwrap();
    let other = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let refused = run(other).await.unwrap_err();
    assert!(refused.contains("“message” was set somewhere else"), "{refused}");
}

/// A stored session of an ordinary agent in `project`, and its hook token.
async fn agent_in(
    store: &stithy_store::Store,
    state: &crate::http::AppState,
    project: &stithy_core::Project,
) -> (stithy_core::AgentSession, String) {
    let worktree = state.projects().worktree_list(project).await.unwrap().remove(0);
    let now = stithy_core::now_unix();
    let session = stithy_core::AgentSession {
        chat: false,
        id: stithy_core::SessionId::new(),
        project_id: project.id,
        worktree_id: worktree.id,
        task_id: None,
        harness: stithy_core::HarnessId::CLAUDE,
        model: None,
        profile_id: None,
        user_id: None,
        run_as: None,
        harness_session_id: None,
        parent_id: None,
        relation: stithy_core::Relation::Root,
        title: "t".into(),
        state: stithy_core::SessionState::Starting,
        number: 0,
        terminal: "stithy-x".into(),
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
    let token = format!("tok-{}", session.id);
    (store.sessions().create(&session, &token).await.unwrap(), token)
}

async fn as_agent(
    app: &axum::Router,
    session: &stithy_core::AgentSession,
    token: &str,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> serde_json::Value {
    let req = Request::builder()
        .method(method)
        .uri(format!("/api/agent/{}/{path}", session.id))
        .header("x-stithy-hook-token", token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let (status, _, json) = send(app, req).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json
}

#[tokio::test]
async fn an_agent_gets_the_tools_of_the_plugins_used_in_its_project() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let manifest = r#"
id = "deploy-desk"
name = "Deploy desk"
version = "1.0.0"

[[tools]]
name = "echo"
description = "Says its text back."
input = { type = "object", properties = { text = { type = "string" } }, required = ["text"] }

[[tools]]
name = "where"
description = "Where it was called from."

[[tools]]
name = "count"
description = "Counts its calls."

[[tools]]
name = "fail"
description = "Answers an error."

[[tools]]
name = "trap"
description = "Crashes."

[permissions]
storage_kib = 4
http = ["localhost"]
"#;
    let wasm = stithy_plugin_dist::fixture("fixture_tool").expect("plugins/fixtures/tool is built");
    let (status, body) = upload(&app, &alice, super::package::pack(manifest, wasm)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/deploy-desk/grant",
        Some(json!({ "storage_kib": 4, "http": ["localhost"], "private_network": false })),
    )
    .await;

    // Listed for choosing what a library agent or a step leaves out.
    let (_, groups) = call(&app, &alice, "GET", "/api/agent-tools", None).await;
    let desk = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["plugin"] == "deploy-desk")
        .unwrap();
    assert_eq!(desk["tools"][0]["name"], "deploy_desk_echo");

    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let (agent, token) = agent_in(&store, &state, &project).await;

    // Listed beside Stithy's own, named after the plugin, with their input.
    let listed = as_agent(&app, &agent, &token, "GET", "tools", None).await;
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"get_task") && names.contains(&"deploy_desk_echo"),
        "{names:?}"
    );
    let echo = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "deploy_desk_echo")
        .unwrap();
    assert_eq!(echo["input_schema"]["required"], json!(["text"]));
    assert!(
        echo["description"]
            .as_str()
            .unwrap()
            .contains("from the plugin Deploy desk")
    );

    // Called: the answer, where from, what it keeps, its own error.
    let said = as_agent(
        &app,
        &agent,
        &token,
        "POST",
        "tools/deploy_desk_echo",
        Some(json!({ "text": "hi" })),
    )
    .await;
    assert_eq!(said, json!({ "text": "hi", "is_error": false }));
    let from = as_agent(&app, &agent, &token, "POST", "tools/deploy_desk_where", Some(json!({}))).await;
    let from: serde_json::Value = serde_json::from_str(from["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        (from["project"].clone(), from["session"].clone()),
        (json!(project.name), json!(agent.number))
    );
    as_agent(&app, &agent, &token, "POST", "tools/deploy_desk_count", Some(json!({}))).await;
    let counted = as_agent(&app, &agent, &token, "POST", "tools/deploy_desk_count", Some(json!({}))).await;
    assert_eq!(counted["text"], "2");
    let failed = as_agent(&app, &agent, &token, "POST", "tools/deploy_desk_fail", Some(json!({}))).await;
    assert_eq!(
        failed,
        json!({ "text": "the deploy service said no", "is_error": true })
    );

    // What plugins do is recorded: each call, not its arguments.
    state.plugins().set_rules(std::sync::Arc::new(Audits)).await.unwrap();
    as_agent(
        &app,
        &agent,
        &token,
        "POST",
        "tools/deploy_desk_echo",
        Some(json!({ "text": "secret" })),
    )
    .await;
    as_agent(&app, &agent, &token, "POST", "tools/deploy_desk_fail", Some(json!({}))).await;
    let lines = store.plugins().audit_lines(0, 10).await.unwrap();
    let tools: Vec<_> = lines
        .iter()
        .filter(|l| l.kind == stithy_core::plugin::AuditKind::Tool)
        .map(|l| (l.plugin.as_deref(), l.what.as_str(), l.result.as_str(), l.project))
        .collect();
    assert_eq!(
        tools[..2],
        [
            (
                Some("deploy-desk"),
                "Called fail",
                "failed: the deploy service said no",
                Some(project.id)
            ),
            (Some("deploy-desk"), "Called echo", "done", Some(project.id)),
        ]
    );
    assert!(!format!("{lines:?}").contains("secret"));
    state
        .plugins()
        .set_rules(std::sync::Arc::new(super::rules::NoRules))
        .await
        .unwrap();

    // Left out (by its library agent or its step, kept with the session): not listed.
    store
        .sessions()
        .set_tools_off(agent.id, &["deploy_desk_fail".into()])
        .await
        .unwrap();
    let listed = as_agent(&app, &agent, &token, "GET", "tools", None).await;
    assert!(!listed.to_string().contains("deploy_desk_fail") && listed.to_string().contains("deploy_desk_echo"));
    store
        .sessions()
        .set_tools_off(agent.id, &["deploy-desk".into()])
        .await
        .unwrap();
    let listed = as_agent(&app, &agent, &token, "GET", "tools", None).await;
    assert!(
        !listed.to_string().contains("deploy_desk"),
        "a plugin's id leaves out all of its"
    );
    store.sessions().set_tools_off(agent.id, &[]).await.unwrap();

    // Not used in the project: neither listed nor called.
    let other = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/deploy-desk/projects",
        Some(json!({ "projects": [other.id] })),
    )
    .await;
    let listed = as_agent(&app, &agent, &token, "GET", "tools", None).await;
    assert!(!listed.to_string().contains("deploy_desk"), "{listed}");
    let refused = as_agent(
        &app,
        &agent,
        &token,
        "POST",
        "tools/deploy_desk_echo",
        Some(json!({ "text": "hi" })),
    )
    .await;
    assert_eq!(refused["is_error"], true);

    // Crashing three times stops it, like any plugin.
    let (agent, token) = agent_in(&store, &state, &other).await;
    for _ in 0..3 {
        let crashed = as_agent(&app, &agent, &token, "POST", "tools/deploy_desk_trap", Some(json!({}))).await;
        assert_eq!(crashed["is_error"], true, "{crashed}");
    }
    assert_eq!(
        state.plugins().get("deploy-desk").await.unwrap().state,
        stithy_core::plugin::PluginState::Stopped
    );
}

#[tokio::test]
async fn a_package_s_views_are_served_from_its_view_folder_with_a_strict_policy() {
    let (app, _store, _state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let manifest = r#"id = "deploy-desk"
name = "Deploy desk"
version = "1.0.0"

[[tools]]
name = "echo"
description = "Says back what it is given."

[[views]]
id = "deploys"
name = "Deploys"
place = "board"

[permissions]
storage_kib = 4
http = ["localhost"]
api = ["tasks.read"]
"#;
    let wasm = stithy_plugin_dist::fixture("fixture_tool").expect("plugins/fixtures/tool is built");
    // A view whose page isn't in the package is refused.
    let (status, body) = upload(&app, &alice, super::package::pack(manifest, wasm)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("view/index.html"), "{body}");
    let bad = super::package::pack_with(manifest, wasm, &[("view/index.html", b"x"), ("view/a b.js", b"x")]);
    assert_eq!(upload(&app, &alice, bad).await.0, StatusCode::BAD_REQUEST);

    let page = b"<!doctype html><script src=\"app.js\"></script>";
    let package = super::package::pack_with(
        manifest,
        wasm,
        &[
            ("view/index.html", page),
            ("view/app.js", b"parent.postMessage({}, '*')"),
        ],
    );
    let (status, body) = upload(&app, &alice, package).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["manifest"]["views"][0]["place"], "board");
    assert_eq!(body["manifest"]["permissions"]["api"], json!(["tasks.read"]));

    // Served without a session, framed only by Stithy, reaching nothing.
    let get = |path: &str| Request::get(path).body(Body::empty()).unwrap();
    let res = tower::ServiceExt::oneshot(app.clone(), get("/plugins/deploy-desk/view/index.html"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let csp = res.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(
        csp.contains("connect-src 'none'")
            && csp.contains("sandbox allow-scripts")
            && csp.contains("frame-ancestors 'self'")
    );
    assert_eq!(res.headers()[header::CONTENT_TYPE], "text/html");
    let res = tower::ServiceExt::oneshot(app.clone(), get("/plugins/deploy-desk/view/app.js"))
        .await
        .unwrap();
    assert_eq!(res.headers()[header::CONTENT_TYPE], "text/javascript");
    for missing in [
        "/plugins/deploy-desk/view/nope.js",
        "/plugins/deploy-desk/view/..%2Fx",
        "/plugins/other/view/index.html",
    ] {
        let res = tower::ServiceExt::oneshot(app.clone(), get(missing)).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{missing}");
    }

    // Removed: its files go.
    call(&app, &alice, "DELETE", "/api/plugins/deploy-desk", None).await;
    let res = tower::ServiceExt::oneshot(app.clone(), get("/plugins/deploy-desk/view/index.html"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // A package of views alone needs no WebAssembly.
    let only = "id = \"board-plus\"\nname = \"Board plus\"\nversion = \"1.0.0\"\n\n[[views]]\nid = \"lanes\"\nname = \"Lanes\"\nplace = \"board\"\n";
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for (name, bytes) in [
        ("stithy-plugin.toml", only.as_bytes()),
        ("view/index.html", page.as_slice()),
    ] {
        let mut h = tar::Header::new_gnu();
        h.set_size(bytes.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, name, bytes).unwrap();
    }
    let package = tar.into_inner().unwrap().finish().unwrap();
    let (status, body) = upload(&app, &alice, package).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["state"], "running", "it asks for nothing: it runs at once");
    let res = tower::ServiceExt::oneshot(app.clone(), get("/plugins/board-plus/view/index.html"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    call(&app, &alice, "DELETE", "/api/plugins/board-plus", None).await;
    let res = tower::ServiceExt::oneshot(app.clone(), get("/plugins/deploy-desk/view/index.html"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// A package of views alone: its manifest and its page.
fn views_package(manifest: &str) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for (name, bytes) in [
        ("stithy-plugin.toml", manifest.as_bytes()),
        ("view/index.html", b"<!doctype html>".as_slice()),
    ] {
        let mut h = tar::Header::new_gnu();
        h.set_size(bytes.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, name, bytes).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

#[tokio::test]
async fn a_view_reaches_the_api_through_the_bridge_only_as_far_as_its_grant() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let manifest = "id = \"lanes\"\nname = \"Lanes\"\nversion = \"1.0.0\"\n\n[[views]]\nid = \"lanes\"\nname = \"Lanes\"\nplace = \"board\"\n\n[permissions]\napi = [\"tasks.write\", \"agents.read\"]\n";
    let (status, body) = upload(&app, &alice, views_package(manifest)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        body["state"], "needs_grant",
        "using the API is asked, so an admin allows it"
    );

    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let other = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let bridge = |project: stithy_core::ProjectId, method: &str, path: String, body: Option<serde_json::Value>| {
        let app = app.clone();
        let alice = alice.clone();
        let method = method.to_owned();
        async move {
            call(
                &app,
                &alice,
                "POST",
                "/api/plugins/lanes/bridge",
                Some(json!({ "project": project, "method": method, "path": path, "body": body })),
            )
            .await
        }
    };
    let board = format!("/projects/{}/board", project.id);
    // Not allowed yet: it doesn't run.
    assert_eq!(
        bridge(project.id, "GET", board.clone(), None).await.0,
        StatusCode::NOT_FOUND
    );

    // Allowed to read tasks only.
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/lanes/grant",
        Some(json!({ "api": ["tasks.read"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, views) = call(
        &app,
        &alice,
        "GET",
        &format!("/api/plugin-views?project={}", project.id),
        None,
    )
    .await;
    let views = not_shipped(views);
    assert_eq!(status, StatusCode::OK, "{views}");
    assert_eq!(views[0]["view"]["place"], "board", "{views}");
    assert_eq!(views[0]["api"], json!(["tasks.read"]));
    let (status, got) = bridge(project.id, "GET", board.clone(), None).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert!(got["workflow"].is_object());
    let tasks = format!("/projects/{}/tasks", project.id);
    let (status, body) = bridge(
        project.id,
        "POST",
        tasks.clone(),
        Some(json!({ "title": "From a view" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.to_string().contains("wasn't allowed to change tasks"), "{body}");
    let (status, body) = bridge(project.id, "GET", format!("/projects/{}/sessions", project.id), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.to_string().contains("wasn't allowed to see agents"), "{body}");
    // What views never reach, whatever they were allowed.
    for (method, path) in [
        ("GET", "/plugins".to_owned()),
        ("POST", "/auth/logout".to_owned()),
        ("PUT", format!("/projects/{}/sandbox", project.id)),
        ("GET", "/projects/../plugins".to_owned()),
    ] {
        let (status, body) = bridge(project.id, method, path.clone(), None).await;
        assert!(
            status == StatusCode::FORBIDDEN || status == StatusCode::BAD_REQUEST,
            "{method} {path}: {status} {body}"
        );
    }

    // Allowed to change tasks and see agents: as the viewer, through the workflow.
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/lanes/grant",
        Some(json!({ "api": ["tasks.write", "agents.read"] })),
    )
    .await;
    let (status, task) = bridge(project.id, "POST", tasks, Some(json!({ "title": "From a view" }))).await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let id = task["id"].as_str().unwrap().to_owned();
    let (status, moved) = bridge(
        project.id,
        "POST",
        format!("/tasks/{id}/move"),
        Some(json!({ "state": "in_progress", "past_gates": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["state"], "in_progress");
    let (status, _) = bridge(
        project.id,
        "POST",
        format!("/tasks/{id}/notes"),
        Some(json!({ "text": "seen in Lanes" })),
    )
    .await;
    assert!(status.is_success(), "{status}");
    let (_, got) = bridge(project.id, "GET", format!("/tasks/{id}"), None).await;
    assert_eq!(got["title"], "From a view", "{got}");
    let (status, sessions) = bridge(project.id, "GET", format!("/projects/{}/sessions", project.id), None).await;
    assert_eq!(status, StatusCode::OK, "{sessions}");
    // Starting agents wasn't granted.
    let (status, _) = bridge(
        project.id,
        "POST",
        format!("/tasks/{id}/sessions"),
        Some(json!({ "harness": "claude" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Another project's task isn't reached through this one, nor that project itself.
    assert_eq!(
        bridge(other.id, "GET", format!("/tasks/{id}"), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        bridge(project.id, "GET", format!("/projects/{}/board", other.id), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // Not used in a project: refused there.
    call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/lanes/projects",
        Some(json!({ "projects": [other.id] })),
    )
    .await;
    assert_eq!(bridge(project.id, "GET", board, None).await.0, StatusCode::FORBIDDEN);
    let (_, views) = call(
        &app,
        &alice,
        "GET",
        &format!("/api/plugin-views?project={}", project.id),
        None,
    )
    .await;
    let views = not_shipped(views);
    assert_eq!(views, json!([]), "not shown in a project it isn't used in");
}

#[tokio::test]
async fn a_view_calls_its_plugins_webassembly_as_the_viewer() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let manifest = "id = \"weather\"\nname = \"Weather\"\nversion = \"1.0.0\"\n\n[[views]]\nid = \"forecast\"\nname = \"Forecast\"\nplace = \"page\"\n\n[[views]]\nid = \"setup\"\nname = \"Setup\"\nplace = \"settings\"\n\n[permissions]\nstorage_kib = 4\napi = [\"tasks.write\"]\n";
    let wasm = stithy_plugin_dist::fixture("fixture_view").expect("plugins/fixtures/view is built");
    let package = super::package::pack_with(manifest, wasm, &[("view/index.html", b"<!doctype html>")]);
    let (status, body) = upload(&app, &alice, package).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // WebAssembly that isn't a view handler is refused for a plugin of views.
    let other = stithy_plugin_dist::fixture("fixture_tool").expect("plugins/fixtures/tool is built");
    let wrong = super::package::pack_with(manifest, other, &[("view/index.html", b"<!doctype html>")]);
    assert_eq!(upload(&app, &alice, wrong).await.0, StatusCode::BAD_REQUEST);

    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let call_it = |view: &str, name: &str, args: serde_json::Value| {
        let (app, alice) = (app.clone(), alice.clone());
        let body = json!({ "project": project.id, "view": view, "name": name, "args": args });
        async move { call(&app, &alice, "POST", "/api/plugins/weather/call", Some(body)).await }
    };
    // Waits for storage to be allowed.
    assert_eq!(call_it("forecast", "echo", json!({})).await.0, StatusCode::NOT_FOUND);
    let (status, body) = call(
        &app,
        &alice,
        "PUT",
        "/api/plugins/weather/grant",
        Some(json!({ "storage_kib": 4, "api": ["tasks.read"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, got) = call_it("forecast", "echo", json!({ "city": "Kiel" })).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got, json!({ "city": "Kiel" }));
    let (_, got) = call_it("forecast", "where", json!(null)).await;
    assert_eq!(got["project"], json!(project.id), "{got}");
    assert_eq!(got["view"], "forecast");
    assert_eq!(got["viewer"]["username"], "alice");
    assert_eq!(call_it("forecast", "count", json!(null)).await.1, json!(1));
    assert_eq!(
        call_it("forecast", "count", json!(null)).await.1,
        json!(2),
        "it keeps what it stores"
    );
    let (status, got) = call_it("forecast", "fail", json!(null)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(got["message"], "the forecast service said no");
    let (status, got) = call_it("forecast", "trap", json!(null)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(got["message"].as_str().unwrap().starts_with("Weather:"), "{got}");
    // Only for its own views.
    assert_eq!(call_it("radar", "echo", json!({})).await.0, StatusCode::NOT_FOUND);

    // Its WebAssembly reaches the API as the viewer, as far as it was allowed.
    let (status, got) = call_it("forecast", "board", json!(null)).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got, json!({ "status": 200, "tasks": 0 }));
    let (_, got) = call_it("forecast", "make", json!("From the forecast")).await;
    assert_eq!(got["status"], 403, "reading was allowed, not changing: {got}");
    assert!(
        got["body"].as_str().unwrap().contains("wasn't allowed to change tasks"),
        "{got}"
    );
    let grant = json!({ "storage_kib": 4, "api": ["tasks.write"] });
    call(&app, &alice, "PUT", "/api/plugins/weather/grant", Some(grant)).await;
    let (_, got) = call_it("forecast", "make", json!("From the forecast")).await;
    assert_eq!(got["status"], 201, "{got}");
    assert_eq!(call_it("forecast", "board", json!(null)).await.1["tasks"], 1);

    // Its settings page: an admin's, of no project, so no project's API.
    let setup = |name: &str| {
        let (app, alice) = (app.clone(), alice.clone());
        let body = json!({ "view": "setup", "name": name, "args": null });
        async move { call(&app, &alice, "POST", "/api/plugins/weather/call", Some(body)).await }
    };
    let (status, got) = setup("where").await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["project"], json!(null));
    assert_eq!(setup("count").await.1, json!(3), "the same storage as its views");
    let (status, got) = setup("board").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(got["message"].as_str().unwrap().contains("no project"), "{got}");
    // Not in a project, and not listed with its views.
    assert_eq!(call_it("setup", "where", json!(null)).await.0, StatusCode::NOT_FOUND);
    let (_, views) = call(
        &app,
        &alice,
        "GET",
        &format!("/api/plugin-views?project={}", project.id),
        None,
    )
    .await;
    let views = not_shipped(views);
    assert_eq!(views.as_array().unwrap().len(), 1, "{views}");

    // The SDK views load is Stithy's, without a session.
    let get = |uri: &str| axum::http::Request::get(uri).body(axum::body::Body::empty()).unwrap();
    let sdk = tower::ServiceExt::oneshot(app.clone(), get("/plugin-sdk/stithy.js"))
        .await
        .unwrap();
    assert_eq!(sdk.status(), StatusCode::OK);
    assert!(
        sdk.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/javascript")
    );
    let types = tower::ServiceExt::oneshot(app.clone(), get("/plugin-sdk/api.d.ts"))
        .await
        .unwrap();
    assert_eq!(types.status(), StatusCode::OK);
    let missing = tower::ServiceExt::oneshot(app, get("/plugin-sdk/other.js"))
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

/// A settings page's WebAssembly in a test: no API.
struct NoApi;

#[async_trait::async_trait]
impl stithy_plugin_host::view::Api for NoApi {
    async fn request(&self, _: String, _: String, _: Option<String>) -> Result<(u16, String), String> {
        Err("no API in this test".into())
    }
}

#[tokio::test]
async fn a_persons_own_plugin_shows_and_answers_only_for_those_who_turned_it_on() {
    let (_app, store, state) = app_and_state().await;
    let user = |name: &str| {
        let store = store.clone();
        let name = stithy_core::Username::parse(name).unwrap();
        async move { store.users().create(&name, "h", false).await.unwrap() }
    };
    let (mara, jun, ole) = (user("mara").await, user("jun").await, user("ole").await);
    let plugins = state.plugins();
    let manifest = "id = \"notes\"\nname = \"Notes\"\nversion = \"1.0.0\"\n\n[[views]]\nid = \"page\"\nname = \"Notes\"\nplace = \"page\"\n\n[[views]]\nid = \"setup\"\nname = \"Setup\"\nplace = \"settings\"\n\n[permissions]\nstorage_kib = 4\napi = [\"tasks.read\"]\n";
    let wasm = stithy_plugin_dist::fixture("fixture_view").expect("plugins/fixtures/view is built");
    let own = super::package::pack_with(manifest, wasm, &[("view/index.html", b"<!doctype html>")]);

    // Steps and gates are everyone's: never a person's own.
    let refused = plugins.install_own(&package(MANIFEST), &mara).await;
    assert!(
        matches!(&refused, Err(ServiceError::Invalid(why)) if why.contains("steps and gates")),
        "{refused:?}"
    );

    let info = plugins.install_own(&own, &mara).await.unwrap();
    assert_eq!(
        (info.owner, info.state),
        (Some(mara.id), stithy_core::plugin::PluginState::Running)
    );
    // Nobody else may put a plugin of the same id, for themselves or for everyone.
    assert!(matches!(
        plugins.install_own(&own, &jun).await,
        Err(ServiceError::Conflict(_))
    ));
    assert!(matches!(
        plugins.install(&own, "user:admin").await,
        Err(ServiceError::Conflict(_))
    ));

    let project = state
        .projects()
        .add(&store.users().list().await.unwrap()[0], &crate::testing::git_repo())
        .await
        .unwrap();
    // Not on for anyone yet, its own author included.
    assert!(own_views(plugins, project.id, &super::Who::person(Some(mara.id), vec![])).is_empty());

    let asked: stithy_core::plugin::Permissions =
        serde_json::from_value(json!({ "storage_kib": 8, "api": ["tasks.read", "people.read"] })).unwrap();
    plugins.turn_on("notes", mara.id, &asked, None).await.unwrap();
    let used = plugins
        .turn_on("notes", jun.id, &Default::default(), None)
        .await
        .unwrap();
    assert_eq!(used.granted.storage_kib, 0);
    let views = own_views(plugins, project.id, &super::Who::person(Some(mara.id), vec![]));
    assert_eq!(views.len(), 1, "the page, not the settings page");
    assert_eq!(
        views[0].api,
        [stithy_core::plugin::ApiScope::TasksRead],
        "what she allowed, as far as it asks"
    );
    assert_eq!(
        own_views(plugins, project.id, &super::Who::person(Some(jun.id), vec![])).len(),
        1
    );
    assert!(own_views(plugins, project.id, &super::Who::person(Some(ole.id), vec![])).is_empty());

    // Each keeps their own data; one who didn't allow storage keeps none.
    let count = |who: stithy_core::UserId| async move {
        plugins
            .call_view(
                "notes",
                super::Viewer {
                    project: None,
                    user: who,
                },
                "count",
                &json!(null),
                &json!({}),
                Box::new(NoApi),
            )
            .await
    };
    assert_eq!(count(mara.id).await, Ok("1".into()));
    assert_eq!(count(mara.id).await, Ok("2".into()));
    let jun_count = count(jun.id).await;
    assert!(jun_count.is_err() || jun_count == Ok("1".into()), "{jun_count:?}");
    plugins.turn_on("notes", jun.id, &asked, None).await.unwrap();
    assert_eq!(count(jun.id).await, Ok("1".into()));
    assert!(count(ole.id).await.is_err(), "not on for him");
    assert!(matches!(
        plugins.used_by("notes", ole.id).await,
        Err(ServiceError::NotFound)
    ));

    // Turned off, it is gone for them, and so is what it kept.
    plugins.turn_off("notes", mara.id).await.unwrap();
    assert!(own_views(plugins, project.id, &super::Who::person(Some(mara.id), vec![])).is_empty());
    plugins.turn_on("notes", mara.id, &asked, None).await.unwrap();
    assert_eq!(count(mara.id).await, Ok("1".into()));

    // An admin turning it off turns it off for everyone.
    plugins.set_enabled("notes", false).await.unwrap();
    assert!(own_views(plugins, project.id, &super::Who::person(Some(jun.id), vec![])).is_empty());

    // Made everyone's, it waits for the managers' grant.
    let info = plugins.make_everyones("notes").await.unwrap();
    assert_eq!(
        (info.owner, info.state),
        (None, stithy_core::plugin::PluginState::NeedsGrant)
    );
    assert!(plugins.uses_of("notes").is_empty());

    assert!(plugins.set_managers(&["someone".into()]).await.is_err());
    let group = format!("group:{}", uuid::Uuid::new_v4());
    assert_eq!(
        plugins.set_managers(std::slice::from_ref(&group)).await.unwrap(),
        [group]
    );
}

#[tokio::test]
async fn an_everyones_plugin_limited_to_groups_shows_only_to_their_members() {
    let (_app, store, state) = app_and_state().await;
    let user = |name: &str| {
        let store = store.clone();
        let name = stithy_core::Username::parse(name).unwrap();
        async move { store.users().create(&name, "h", false).await.unwrap() }
    };
    let (mara, jun) = (user("mara").await, user("jun").await);
    let group = stithy_core::UserGroupId::new();
    store.user_groups().create(group, "Web", 1).await.unwrap();
    store.user_groups().set_members(group, &[mara.id]).await.unwrap();
    let plugins = state.plugins();
    let manifest = "id = \"board-extras\"\nname = \"Extras\"\nversion = \"1.0.0\"\n\n[[views]]\nid = \"x\"\nname = \"Extras\"\nplace = \"board\"\n";
    let pkg = super::package::pack_with(manifest, &[], &[("view/index.html", b"<!doctype html>")]);
    plugins.install(&pkg, "user:admin").await.unwrap();
    let project = state
        .projects()
        .add(&store.users().list().await.unwrap()[0], &crate::testing::git_repo())
        .await
        .unwrap();
    let pid = project.id;
    let sees = |who: stithy_core::UserId| async move {
        let who = plugins.who(Some(who)).await.unwrap();
        own_views(plugins, pid, &who).len()
    };
    assert_eq!((sees(mara.id).await, sees(jun.id).await), (1, 1));

    // Limited to Web: Mara sees it, Jun doesn't, and may not call it.
    let info = plugins.set_groups("board-extras", Some(vec![group])).await.unwrap();
    assert_eq!(info.groups, Some(vec![group]));
    assert_eq!((sees(mara.id).await, sees(jun.id).await), (1, 0));
    assert!(plugins.used_by("board-extras", jun.id).await.is_err());

    // The group gone, nobody uses it (it doesn't become everyone's).
    store.user_groups().delete(group).await.unwrap();
    plugins.reload_all().await.unwrap();
    assert_eq!(plugins.get("board-extras").await.unwrap().groups, Some(vec![]));
    assert_eq!(sees(mara.id).await, 0);

    // For everyone again.
    plugins.set_groups("board-extras", None).await.unwrap();
    assert_eq!(sees(jun.id).await, 1);
    // A person's own plugin has no group limit.
    let own = "id = \"mine\"\nname = \"Mine\"\nversion = \"1\"\n\n[[views]]\nid = \"m\"\nname = \"Mine\"\nplace = \"board\"\n";
    plugins
        .install_own(
            &super::package::pack_with(own, &[], &[("view/index.html", b"<!doctype html>")]),
            &jun,
        )
        .await
        .unwrap();
    assert!(plugins.set_groups("mine", Some(vec![])).await.is_err());
}

/// Rules that only record what plugins do.
struct Audits;

impl super::rules::PluginRules for Audits {
    fn refuses(&self, _: &super::rules::Offered<'_>) -> Option<String> {
        None
    }
    fn cut(&self, granted: &stithy_core::plugin::Permissions, _: bool) -> stithy_core::plugin::Permissions {
        granted.clone()
    }
    fn without_own(&self, _: Option<stithy_core::ProjectId>) -> bool {
        false
    }
    fn audits(&self) -> bool {
        true
    }
}

/// The views of plugins a test installed, without those that come with Stithy (knowledge's).
fn own_views(
    plugins: &super::PluginService,
    project: stithy_core::ProjectId,
    who: &super::Who,
) -> Vec<stithy_core::plugin::PluginView> {
    plugins
        .views_for(project, who)
        .into_iter()
        .filter(|v| !crate::testing::shipped_view(Some(v.plugin.as_str())))
        .collect()
}

/// A list of views as the API gives it, without those of the plugins that come with Stithy.
fn not_shipped(views: serde_json::Value) -> serde_json::Value {
    match views {
        serde_json::Value::Array(list) => list
            .into_iter()
            .filter(|v| !crate::testing::shipped_view(v["plugin"].as_str()))
            .collect(),
        other => other,
    }
}

#[tokio::test]
async fn removing_a_plugin_says_what_goes_and_keeps_its_data_unless_asked() {
    use stithy_core::plugin::Effect;
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (status, body) = upload(&app, &alice, package(MANIFEST)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    store.plugins().storage_set("fixture", "", "k", b"kept").await.unwrap();

    let (status, report) = call(&app, &alice, "GET", "/api/plugins/fixture/removal", None).await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let report: stithy_core::plugin::RemovalReport = serde_json::from_value(report).unwrap();
    assert!(report.keeps_data && report.blocked.is_none());
    let kinds = report.parts.iter().find(|p| p.name.starts_with("Node types")).unwrap();
    assert_eq!(kinds.effect, Effect::Disappears);
    assert!(report.parts.iter().any(|p| p.effect == Effect::Stays));

    // Removed, it is gone, but what it kept stays for when it comes back.
    let (status, _) = call(&app, &alice, "DELETE", "/api/plugins/fixture", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(state.plugins().get("fixture").await.is_err());
    let (_, list) = call(&app, &alice, "GET", "/api/plugins", None).await;
    assert!(!list.to_string().contains("\"fixture\""), "{list}");
    assert_eq!(
        store
            .plugins()
            .storage_get("fixture", "", "k")
            .await
            .unwrap()
            .as_deref(),
        Some(&b"kept"[..])
    );
    let (status, body) = upload(&app, &alice, package(MANIFEST)).await;
    assert_eq!(
        (status, body["state"].as_str()),
        (StatusCode::CREATED, Some("needs_grant")),
        "{body}"
    );
    assert_eq!(
        store
            .plugins()
            .storage_get("fixture", "", "k")
            .await
            .unwrap()
            .as_deref(),
        Some(&b"kept"[..])
    );

    // Asked to, its data goes with it.
    let (status, _) = call(&app, &alice, "DELETE", "/api/plugins/fixture?delete_data=true", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(store.plugins().storage_get("fixture", "", "k").await.unwrap(), None);
}

#[tokio::test]
async fn a_catalogs_block_goes_into_the_library_with_the_plugins_it_needs() {
    use sha2::Digest as _;
    use stithy_core::catalog::{CatalogEntry, CatalogIndex, CatalogVersion, EntryKind};
    let (app, _, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let dir = tempfile::tempdir().unwrap();

    // A block whose second node is the fixture plugin's step.
    let mut file: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../catalog/library/code-review.stithy.json")).unwrap();
    let state_id = file["spec"]["states"][0]["id"].as_str().unwrap().to_owned();
    file["spec"]["nodes"].as_array_mut().unwrap().push(
        serde_json::to_value(node(
            "ping",
            &state_id,
            Some("Ping"),
            plugin("fixture/echo", json!({ "message": "hi" })),
        ))
        .unwrap(),
    );
    let block = serde_json::to_vec(&file).unwrap();
    let plugin_pkg = package(MANIFEST);
    std::fs::write(dir.path().join("review.stithy.json"), &block).unwrap();
    std::fs::write(dir.path().join("fixture.stithy"), &plugin_pkg).unwrap();
    let sha = |b: &[u8]| {
        sha2::Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect::<String>()
    };
    let index = CatalogIndex {
        format: 1,
        id: "extra".into(),
        name: "Extra".into(),
        entries: vec![
            CatalogEntry {
                id: "fixture".into(),
                kind: EntryKind::Plugin,
                name: "Fixture".into(),
                description: String::new(),
                author: None,
                category: None,
                default: false,
                versions: vec![CatalogVersion {
                    version: "1.0.0".into(),
                    file: "fixture.stithy".into(),
                    sha256: sha(&plugin_pkg),
                    manifest: Some(stithy_core::plugin::Manifest::parse(MANIFEST).unwrap()),
                    needs: Vec::new(),
                    notes: None,
                }],
            },
            CatalogEntry {
                id: "review".into(),
                kind: EntryKind::Block,
                name: "Review with a ping".into(),
                description: String::new(),
                author: None,
                category: None,
                default: false,
                versions: vec![CatalogVersion {
                    version: "1.0.0".into(),
                    file: "review.stithy.json".into(),
                    sha256: sha(&block),
                    manifest: None,
                    needs: vec!["fixture/echo".into()],
                    notes: None,
                }],
            },
        ],
    };
    std::fs::write(dir.path().join("index.json"), serde_json::to_vec(&index).unwrap()).unwrap();
    let catalogs = state.plugins().catalogs();
    catalogs.add_location(crate::services::catalogs::Location::Dir(dir.path().to_path_buf()));
    catalogs.refresh().await;

    // Without saying to install the plugin, it says what it needs.
    let req = json!({ "catalog": "extra", "kind": "block", "id": "review" });
    let (status, body) = call(&app, &alice, "POST", "/api/marketplace/add", Some(req.clone())).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("needs Fixture installed first"),
        "{body}"
    );

    // Confirmed, the plugin comes allowed, and the block is in the library.
    let mut req = req;
    req["install_plugins"] = json!(true);
    let (status, body) = call(&app, &alice, "POST", "/api/marketplace/add", Some(req)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["plugins"][0]["state"], "running", "{body}");
    assert_eq!(body["entry"]["name"], "Code review");
    let (_, library) = call(&app, &alice, "GET", "/api/templates", None).await;
    assert!(library.to_string().contains("Code review"), "{library}");
}

#[tokio::test]
async fn the_assistant_finds_a_plugin_in_the_marketplace_and_proposes_it_without_installing() {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (status, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": crate::testing::git_repo() })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id: stithy_core::ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    let project = state.projects().get_owned(&user, project_id).await.unwrap();
    let session = state
        .assistant()
        .start(&user, &project, Some("hi".into()), Vec::new())
        .await
        .unwrap();
    let tools = state.agent_tools();

    // Removed, the backlog is offered again; the search finds it.
    let (status, body) = call(&app, &alice, "DELETE", "/api/plugins/backlog", None).await;
    assert!(status.is_success(), "{body}");
    let found = tools
        .call(&session, "marketplace_search", &json!({ "query": "backlog" }))
        .await;
    assert!(
        !found.is_error && found.text.contains("\"id\": \"backlog\""),
        "{}",
        found.text
    );

    let proposed = tools
        .call(
            &session,
            "marketplace_propose",
            &json!({ "catalog": "stithy", "kind": "plugin", "id": "backlog", "why": "A page for what isn't planned yet." }),
        )
        .await;
    assert!(proposed.text.contains("Proposed Backlog"), "{}", proposed.text);
    assert!(state.plugins().get("backlog").await.is_err(), "it isn't installed");

    // The card is the project's; dismissed, it goes.
    let path = format!("/api/projects/{project_id}/assistant");
    let (_, view) = call(&app, &alice, "GET", &path, None).await;
    assert_eq!(view["market_proposal"]["id"], "backlog", "{view}");
    assert_eq!(view["market_proposal"]["why"], "A page for what isn't planned yet.");
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        &format!("{path}/market-proposal/close"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, view) = call(&app, &alice, "GET", &path, None).await;
    assert!(view.get("market_proposal").is_none(), "{view}");
}
