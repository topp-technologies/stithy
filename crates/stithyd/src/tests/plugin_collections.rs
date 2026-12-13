//! Plugin collections: made on this server alone, connected to a
//! remote (an empty one gets the collection, one with a collection is
//! joined), seen by whom they are for, never listed as projects.

use crate::testing::*;
use axum::http::StatusCode;
use serde_json::json;

async fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test]
async fn a_collection_starts_here_gets_a_remote_and_is_joined_elsewhere() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, _, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        "/api/users",
        Some(json!({ "username": "bob", "password": "bobs password" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bob = login_as(&app, "bob", "bobs password").await;

    // Alice's own: a repository with the template's files in one commit.
    let (status, ops) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Ops plugins", "only_me": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ops}");
    let id = ops["id"].as_str().unwrap().to_owned();
    assert!(ops["deploy_key"].as_str().unwrap().starts_with("ssh-ed25519 "), "{ops}");
    assert_eq!(ops["scope_name"], "Only you");
    assert_eq!(ops["plugins"], json!([]));
    let repo = state.collections().repo(id.parse().unwrap()).unwrap();
    for file in ["AGENTS.md", "README.md", ".gitignore", "stithy-collection.toml"] {
        assert!(repo.join(file).is_file(), "{file}");
    }
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).await.trim(), "1");

    // Not a project anyone sees; not Bob's to see.
    let (_, projects) = call(&app, &alice, "GET", "/api/projects", None).await;
    assert_eq!(projects, json!([]), "{projects}");
    let (_, theirs) = call(&app, &bob, "GET", "/api/plugin-collections", None).await;
    assert_eq!(theirs, json!([]));
    let (status, _) = call(&app, &bob, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A plugin folder shows in its list.
    std::fs::create_dir_all(repo.join("lanes/view")).unwrap();
    std::fs::write(
        repo.join("lanes/stithy-plugin.toml"),
        "id = \"lanes\"\nname = \"Lanes\"\nversion = \"0.1.0\"\ndescription = \"Lanes of tasks.\"\n",
    )
    .unwrap();
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(got["plugins"][0]["id"], "lanes", "{got}");
    assert_eq!(got["plugins"][0]["name"], "Lanes");
    std::fs::remove_dir_all(repo.join("lanes")).unwrap();

    // An empty remote gets the collection.
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "--quiet", "--bare", "-b", "main"]).await;
    let url = remote.path().to_string_lossy().into_owned();
    let (status, connected) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/remote"),
        Some(json!({ "url": url })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    assert_eq!(connected["remote"], url.as_str());
    assert_eq!(connected["writable"], true);
    assert!(
        git(remote.path(), &["show", "main:stithy-collection.toml"])
            .await
            .contains("Ops plugins")
    );

    // Bob makes one for everyone and joins the same remote: it takes the remote's name.
    let (_, team) = call(
        &app,
        &bob,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Mine" })),
    )
    .await;
    assert_eq!(team["scope_name"], "Everyone", "{team}");
    let team_id = team["id"].as_str().unwrap().to_owned();
    let (status, joined) = call(
        &app,
        &bob,
        "POST",
        &format!("/api/plugin-collections/{team_id}/remote"),
        Some(json!({ "url": url })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    assert_eq!(joined["name"], "Ops plugins");
    let (_, alices) = call(&app, &alice, "GET", "/api/plugin-collections", None).await;
    assert_eq!(
        alices.as_array().unwrap().len(),
        2,
        "an admin sees what is shared: {alices}"
    );

    // A repository that isn't a collection is refused, and the collection keeps its remote.
    let other = git_repo();
    let (status, refused) = call(
        &app,
        &bob,
        "POST",
        &format!("/api/plugin-collections/{team_id}/remote"),
        Some(json!({ "url": other.to_string_lossy() })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let team_repo = state.collections().repo(team_id.parse().unwrap()).unwrap();
    assert_eq!(git(&team_repo, &["remote", "get-url", "origin"]).await.trim(), url);

    // Only who made it (or an admin) removes it; its folder goes, the remote keeps it.
    let (status, _) = call(&app, &bob, "DELETE", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "Alice's own isn't Bob's to see");
    let (status, _) = call(&app, &alice, "DELETE", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!repo.exists());
    assert!(git(remote.path(), &["rev-parse", "main"]).await.len() > 10);
}

#[tokio::test]
async fn a_new_plugin_starts_on_its_makers_branch_with_a_view() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, _, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Mine", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();

    let (status, made) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Lane view" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["id"], "lane-view");
    let (status, again) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Lane  View" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");
    // What it does, said when it's made, is its description; else a line to replace.
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Rota", "description": "Who is on call this week." })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // On Alice's branch for it, in a worktree of its own; main doesn't have it yet.
    let repo = state.collections().repo(id.parse().unwrap()).unwrap();
    let wt = repo.join(".stithy/worktrees/dev-alice-lane-view");
    for file in [
        "lane-view/stithy-plugin.toml",
        "lane-view/view/index.html",
        "lane-view/view/app.js",
    ] {
        assert!(wt.join(file).is_file(), "{file}");
    }
    assert_eq!(
        git(&wt, &["branch", "--show-current"]).await.trim(),
        "dev/alice/lane-view"
    );
    assert!(
        git(&wt, &["log", "-1", "--format=%s"])
            .await
            .contains("Start the plugin Lane view")
    );
    assert!(!repo.join("lane-view").exists());
    let manifest = stithy_core::plugin::Manifest::parse(
        &std::fs::read_to_string(wt.join("lane-view/stithy-plugin.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        (manifest.name.as_str(), manifest.version.as_str()),
        ("Lane view", "0.1.0")
    );
    assert_eq!(manifest.description, "Lane view: what it does, in a sentence.");
    let rota = stithy_core::plugin::Manifest::parse(
        &std::fs::read_to_string(repo.join(".stithy/worktrees/dev-alice-rota/rota/stithy-plugin.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(rota.description, "Who is on call this week.");

    // Listed as Alice develops it, not released yet.
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    let lane = got["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "lane-view")
        .unwrap();
    assert_eq!(
        (lane["developing"].clone(), lane["released"].clone()),
        (json!(true), json!(false))
    );

    // Its sessions: none yet, in the collection's project.
    let (status, sessions) = call(
        &app,
        &alice,
        "GET",
        &format!("/api/plugin-collections/{id}/plugins/lane-view/sessions"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sessions}");
    assert_eq!(sessions["sessions"], json!([]));
    assert_eq!(sessions["project_id"], made["project_id"]);
    // A plugin that isn't there has none to start.
    let (status, _) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins/nothing/sessions"),
        Some(json!({ "harness": "demo" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

async fn fetch(app: &axum::Router, uri: &str) -> (StatusCode, String) {
    use tower::ServiceExt as _;
    let res = app
        .clone()
        .oneshot(axum::http::Request::get(uri).body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn its_developer_sees_the_working_copy_until_they_stop() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, store, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let user = store
        .users()
        .find_by_username(&stithy_core::Username::parse("alice").unwrap())
        .await
        .unwrap()
        .unwrap()
        .user;
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Mine", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Lane view" })),
    )
    .await;

    // Its page shows in her projects, as the working copy.
    let views_uri = format!("/api/plugin-views?project={}", project.id);
    let (_, views) = call(&app, &alice, "GET", &views_uri, None).await;
    let view = views
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["plugin"] == "lane-view")
        .unwrap_or_else(|| panic!("{views}"))
        .clone();
    assert_eq!(view["api"], json!(["tasks.read"]));
    let token = view["dev"]["token"].as_str().unwrap().to_owned();
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(got["plugins"][0]["live"], json!(true));

    // Its files come from her worktree, as they are now; nothing outside its view folder.
    let (status, html) = fetch(&app, &format!("/plugins/lane-view/dev/{token}/index.html")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<h1>Lane view</h1>"), "{html}");
    let wt = state
        .collections()
        .repo(id.parse().unwrap())
        .unwrap()
        .join(".stithy/worktrees/dev-alice-lane-view");
    std::fs::write(wt.join("lane-view/view/index.html"), "<!doctype html><p>changed</p>").unwrap();
    assert!(
        fetch(&app, &format!("/plugins/lane-view/dev/{token}/index.html"))
            .await
            .1
            .contains("changed")
    );
    std::os::unix::fs::symlink(
        wt.join("lane-view/stithy-plugin.toml"),
        wt.join("lane-view/view/out.txt"),
    )
    .unwrap();
    assert_eq!(
        fetch(&app, &format!("/plugins/lane-view/dev/{token}/out.txt")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&app, "/plugins/lane-view/dev/wrong/index.html").await.0,
        StatusCode::NOT_FOUND
    );

    // Its bridge answers as her, within what it asks.
    let bridge = "/api/plugins/lane-view/bridge";
    let board = json!({ "project": project.id, "method": "GET", "path": format!("/projects/{}/board", project.id) });
    let (status, answer) = call(&app, &alice, "POST", bridge, Some(board.clone())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let people = json!({ "project": project.id, "method": "GET", "path": "/users" });
    assert_ne!(call(&app, &alice, "POST", bridge, Some(people)).await.0, StatusCode::OK);

    // Stopped: no view, no bridge, no files.
    let develop = format!("/api/plugin-collections/{id}/plugins/lane-view/develop");
    assert_eq!(
        call(&app, &alice, "DELETE", &develop, None).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, views) = call(&app, &alice, "GET", &views_uri, None).await;
    assert!(!views.to_string().contains("lane-view"), "{views}");
    assert_ne!(call(&app, &alice, "POST", bridge, Some(board)).await.0, StatusCode::OK);
    assert_eq!(
        fetch(&app, &format!("/plugins/lane-view/dev/{token}/index.html"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // And on again.
    assert_eq!(
        call(&app, &alice, "PUT", &develop, None).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, views) = call(&app, &alice, "GET", &views_uri, None).await;
    assert!(views.to_string().contains("lane-view"), "{views}");
}

#[tokio::test]
async fn a_working_copy_runs_its_webassembly_for_its_developer() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, store, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let user = store
        .users()
        .find_by_username(&stithy_core::Username::parse("alice").unwrap())
        .await
        .unwrap()
        .unwrap()
        .user;
    let project = state.projects().add(&user, &crate::testing::git_repo()).await.unwrap();
    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Mine", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Counter" })),
    )
    .await;
    let wt = state
        .collections()
        .repo(id.parse().unwrap())
        .unwrap()
        .join(".stithy/worktrees/dev-alice-counter");
    let develop = format!("/api/plugin-collections/{id}/plugins/counter/develop");
    let echo = json!({ "project": project.id, "view": "main", "name": "echo", "args": { "hi": 1 } });
    let views_uri = format!("/api/plugin-views?project={}", project.id);
    let problem = async || {
        let (_, views) = call(&app, &alice, "GET", &views_uri, None).await;
        views
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["plugin"] == "counter")
            .map(|v| v["dev"]["problem"].clone())
            .unwrap()
    };

    // Views alone: nothing runs, and nothing is wrong.
    assert_eq!(problem().await, serde_json::Value::Null);
    assert_ne!(
        call(&app, &alice, "POST", "/api/plugins/counter/call", Some(echo.clone()))
            .await
            .0,
        StatusCode::OK
    );

    // Built: its view calls are answered by it, for her.
    let manifest = std::fs::read_to_string(wt.join("counter/stithy-plugin.toml"))
        .unwrap()
        .replace("[permissions]\n", "[permissions]\nstorage_kib = 4\n");
    std::fs::write(wt.join("counter/stithy-plugin.toml"), manifest).unwrap();
    let wasm = stithy_plugin_dist::fixture("fixture_view").expect("plugins/fixtures/view is built");
    std::fs::write(wt.join("counter/plugin.wasm"), wasm).unwrap();
    assert_eq!(
        call(&app, &alice, "PUT", &develop, None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(problem().await, serde_json::Value::Null);
    let (status, answer) = call(&app, &alice, "POST", "/api/plugins/counter/call", Some(echo.clone())).await;
    assert_eq!((status, answer), (StatusCode::OK, json!({ "hi": 1 })));

    // A broken build says why, and runs no more.
    std::fs::write(wt.join("counter/plugin.wasm"), b"not webassembly").unwrap();
    call(&app, &alice, "PUT", &develop, None).await;
    assert!(problem().await.is_string());
    assert_ne!(
        call(&app, &alice, "POST", "/api/plugins/counter/call", Some(echo.clone()))
            .await
            .0,
        StatusCode::OK
    );

    // Fixed, then stopped: nothing of it runs.
    std::fs::write(wt.join("counter/plugin.wasm"), wasm).unwrap();
    call(&app, &alice, "PUT", &develop, None).await;
    assert_eq!(
        call(&app, &alice, "POST", "/api/plugins/counter/call", Some(echo.clone()))
            .await
            .0,
        StatusCode::OK
    );
    call(&app, &alice, "DELETE", &develop, None).await;
    assert_ne!(
        call(&app, &alice, "POST", "/api/plugins/counter/call", Some(echo))
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_plugin_only_the_server_runs_is_tried_on_it_and_installed_again_as_it_changes() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, _, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Mine", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Steps" })),
    )
    .await;
    let wt = state
        .collections()
        .repo(id.parse().unwrap())
        .unwrap()
        .join(".stithy/worktrees/dev-alice-steps");
    let manifest = |version: &str| {
        format!(
            "id = \"steps\"\nname = \"Steps\"\nversion = \"{version}\"\n\n[[kinds]]\nid = \"echo\"\ngroup = \"action\"\nlabel = \"Echo\"\n\n[permissions]\nstorage_kib = 4\nhttp = [\"localhost\"]\nprivate_network = true\n"
        )
    };
    std::fs::write(wt.join("steps/stithy-plugin.toml"), manifest("0.1.0")).unwrap();
    std::fs::remove_dir_all(wt.join("steps/view")).unwrap();
    let wasm = stithy_plugin_dist::fixture("fixture_block").expect("plugins/fixtures/block is built");
    std::fs::write(wt.join("steps/plugin.wasm"), wasm).unwrap();

    // Only the server runs its steps: the collection says so.
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert!(got["plugins"][0]["server_only"].is_string(), "{got}");

    let trial = format!("/api/plugin-collections/{id}/plugins/steps/trial");
    let (status, info) = call(&app, &alice, "PUT", &trial, None).await;
    assert_eq!(status, StatusCode::OK, "{info}");
    assert_eq!(
        (info["state"].clone(), info["manifest"]["version"].clone()),
        (json!("running"), json!("0.1.0"))
    );
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(got["plugins"][0]["trial"]["by"], "alice");

    // A change in the worktree installs it again, as the runner hears of it.
    std::fs::write(wt.join("steps/stithy-plugin.toml"), manifest("0.1.1")).unwrap();
    let worktree_id = state.store().plugin_trials().all().await.unwrap().remove(0).worktree_id;
    crate::services::collections::dev::spawn_runner(state.collections().clone(), state.plugins().clone(), state.bus());
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    state.bus().publish(stithy_core::Event::WorktreeChanged {
        project_id: c["project_id"].as_str().unwrap().parse().unwrap(),
        worktree_id,
    });
    let mut version = String::new();
    for _ in 0..100 {
        version = state.plugins().get("steps").await.unwrap().manifest.version;
        if version == "0.1.1" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(version, "0.1.1");

    // Stopped: it stays installed, installed again no more.
    assert_eq!(
        call(&app, &alice, "DELETE", &trial, None).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert!(got["plugins"][0]["trial"].is_null(), "{got}");
    assert_eq!(state.plugins().get("steps").await.unwrap().manifest.version, "0.1.1");
}

/// A development session of `user`'s in `worktree`, between turns.
fn dev_session(
    project: stithy_core::ProjectId,
    worktree: stithy_core::WorktreeId,
    user: stithy_core::UserId,
    plugin: &str,
) -> stithy_core::AgentSession {
    let now = stithy_core::now_unix();
    stithy_core::AgentSession {
        chat: false,
        id: stithy_core::SessionId::new(),
        project_id: project,
        worktree_id: worktree,
        task_id: None,
        harness: stithy_core::HarnessId::CLAUDE,
        model: None,
        profile_id: None,
        user_id: Some(user),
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
        role: Some(stithy_core::collection::PLUGIN_DEV_ROLE.into()),
        plugin_id: Some(plugin.into()),
        sandboxed: false,
        unsandboxed: None,
        started_by: None,
        exit: None,
        spent: None,
        created_at: now,
        updated_at: now,
    }
}

#[tokio::test]
async fn work_is_committed_and_pushed_and_teammates_changes_are_merged_in() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, store, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let user = store
        .users()
        .find_by_username(&stithy_core::Username::parse("alice").unwrap())
        .await
        .unwrap()
        .unwrap()
        .user;
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "--quiet", "--bare", "-b", "main"]).await;
    let url = remote.path().to_string_lossy().into_owned();
    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Ours", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    let (status, c) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/remote"),
        Some(json!({ "url": url })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{c}");
    call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Lane view" })),
    )
    .await;
    let branch = "dev/alice/lane-view";
    // The new plugin's branch is on the remote at once.
    assert!(
        git(remote.path(), &["log", "-1", "--format=%s", branch])
            .await
            .contains("Start the plugin Lane view")
    );

    // A turn's work is committed as Alice and pushed.
    let collection = state.collections().get(&user, id.parse().unwrap()).await.unwrap();
    let wt = store
        .worktrees()
        .list_for_project(collection.project_id)
        .await
        .unwrap()
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(branch))
        .unwrap();
    std::fs::write(wt.path.join("lane-view/view/app.js"), "// Alice's lanes\n").unwrap();
    let session = dev_session(collection.project_id, wt.id, user.id, "lane-view");
    let session = store.sessions().create(&session, "hook").await.unwrap();
    // Alice's alone to type into: it works in her copy.
    let mut someone = user.clone();
    someone.id = stithy_core::UserId::new();
    assert!(state.sessions().may_type(&user, &session).is_ok());
    assert!(state.sessions().may_type(&someone, &session).is_err());
    let commit = state
        .collections()
        .after_turn(state.sessions(), &session)
        .await
        .unwrap();
    assert!(commit.is_some());
    assert_eq!(
        git(remote.path(), &["log", "-1", "--format=%s %an", branch])
            .await
            .trim(),
        "Work on lane-view alice"
    );
    // Nothing changed: nothing committed.
    assert!(
        state
            .collections()
            .after_turn(state.sessions(), &session)
            .await
            .unwrap()
            .is_none()
    );
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(got["plugins"][0]["unreleased"], 2, "{got}");

    // A teammate changes main elsewhere: it is fetched and merged into Alice's branch, which is pushed.
    let elsewhere = tempfile::tempdir().unwrap();
    let theirs = elsewhere.path().join("c");
    git(elsewhere.path(), &["clone", "--quiet", &url, "c"]).await;
    let teammate = ["-c", "user.name=Bo", "-c", "user.email=bo@example.com"];
    std::fs::write(theirs.join("README.md"), "Our plugins, by Bo\n").unwrap();
    git(&theirs, &[&teammate[..], &["commit", "-qam", "Say who"]].concat()).await;
    git(&theirs, &["push", "-q", "origin", "main"]).await;
    state.collections().sync(state.sessions(), &collection).await.unwrap();
    let repo = state.collections().repo(collection.id).unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.join("README.md")).unwrap(),
        "Our plugins, by Bo\n"
    );
    assert_eq!(
        std::fs::read_to_string(wt.path.join("README.md")).unwrap(),
        "Our plugins, by Bo\n"
    );
    assert!(
        git(remote.path(), &["log", "-1", "--format=%s", branch])
            .await
            .contains("Merge the collection's main")
    );

    // Both change the same lines: the merge is undone and the conflict shown.
    std::fs::create_dir_all(theirs.join("lane-view/view")).unwrap();
    git(&theirs, &["fetch", "-q", "origin", branch]).await;
    git(
        &theirs,
        &[
            &teammate[..],
            &["merge", "-q", "--no-edit", &format!("origin/{branch}")],
        ]
        .concat(),
    )
    .await;
    std::fs::write(theirs.join("lane-view/view/app.js"), "// Bo's lanes\n").unwrap();
    git(&theirs, &[&teammate[..], &["commit", "-qam", "Bo's take"]].concat()).await;
    git(&theirs, &["push", "-q", "origin", "main"]).await;
    std::fs::write(wt.path.join("lane-view/view/app.js"), "// Alice's other lanes\n").unwrap();
    state
        .collections()
        .after_turn(state.sessions(), &session)
        .await
        .unwrap();
    state.collections().sync(state.sessions(), &collection).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(wt.path.join("lane-view/view/app.js")).unwrap(),
        "// Alice's other lanes\n"
    );
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    assert_eq!(got["plugins"][0]["conflict"], json!(["lane-view/view/app.js"]), "{got}");
}

#[tokio::test]
async fn a_release_is_main_a_tag_and_the_collections_catalog() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, _, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "--quiet", "--bare", "-b", "main"]).await;
    let url = remote.path().to_string_lossy().into_owned();
    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Ours", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/remote"),
        Some(json!({ "url": url })),
    )
    .await;
    call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Lane view" })),
    )
    .await;
    let release = format!("/api/plugin-collections/{id}/plugins/lane-view/release");

    let (status, done) = call(&app, &alice, "POST", &release, Some(json!({ "version": "0.1.0" }))).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(
        (done["tag"].clone(), done["pushed"].clone()),
        (json!("lane-view/v0.1.0"), json!(true))
    );
    assert!(
        git(remote.path(), &["show", "main:lane-view/stithy-plugin.toml"])
            .await
            .contains("0.1.0")
    );
    assert!(
        git(remote.path(), &["tag", "--list"])
            .await
            .contains("lane-view/v0.1.0")
    );
    let index: stithy_core::catalog::CatalogIndex =
        serde_json::from_str(&git(remote.path(), &["show", "stithy-catalog:index.json"]).await).unwrap();
    assert_eq!(index.name, "Ours");
    assert_eq!(index.entries[0].versions[0].file, "lane-view-0.1.0.stithy");
    git(
        remote.path(),
        &["cat-file", "-e", "stithy-catalog:lane-view-0.1.0.stithy"],
    )
    .await;
    let (_, got) = call(&app, &alice, "GET", &format!("/api/plugin-collections/{id}"), None).await;
    let p = &got["plugins"][0];
    assert_eq!(
        (
            p["released"].clone(),
            p["released_version"].clone(),
            p["unreleased"].clone()
        ),
        (json!(true), json!("0.1.0"), json!(0)),
        "{got}"
    );

    // Not newer, or not a version: refused. Nor is the same plugin again.
    for version in ["0.1.0", "0.0.9", "one"] {
        let (status, _) = call(&app, &alice, "POST", &release, Some(json!({ "version": version }))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{version}");
    }
    let (status, said) = call(&app, &alice, "POST", &release, Some(json!({ "version": "0.1.1" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(said.to_string().contains("Nothing changed since 0.1.0"), "{said}");

    // Installed here for everyone: a release updates it.
    let package = std::fs::read(dir.join(&id).join("catalog/lane-view-0.1.0.stithy")).unwrap();
    state.plugins().install(&package, "user:alice").await.unwrap();
    let wt = state
        .collections()
        .repo(id.parse().unwrap())
        .unwrap()
        .join(".stithy/worktrees/dev-alice-lane-view");
    std::fs::write(wt.join("lane-view/view/app.js"), "// lanes\n").unwrap();
    let (status, done) = call(
        &app,
        &alice,
        "POST",
        &release,
        Some(json!({ "version": "0.2.0", "notes": "Lanes" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["installed"], true);
    assert_eq!(
        state.plugins().get("lane-view").await.unwrap().manifest.version,
        "0.2.0"
    );
    let index: stithy_core::catalog::CatalogIndex =
        serde_json::from_str(&git(remote.path(), &["show", "stithy-catalog:index.json"]).await).unwrap();
    let versions: Vec<_> = index.entries[0]
        .versions
        .iter()
        .map(|v| (v.version.as_str(), v.notes.as_deref()))
        .collect();
    assert_eq!(versions, [("0.1.0", None), ("0.2.0", Some("Lanes"))]);
    assert!(
        git(remote.path(), &["show", "main:lane-view/view/app.js"])
            .await
            .contains("lanes")
    );
}

#[tokio::test]
async fn another_server_joining_the_collection_installs_its_releases_and_gets_the_next() {
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "--quiet", "--bare", "-b", "main"]).await;
    let url = remote.path().to_string_lossy().into_owned();

    // Here: Alice makes and releases a plugin.
    let here_dir = tempfile::tempdir().unwrap();
    let dir = here_dir.path().to_owned();
    let (here, _, here_state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&here, "alice", "correct horse battery").await;
    let (_, c) = call(
        &here,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Ours", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    call(
        &here,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/remote"),
        Some(json!({ "url": url })),
    )
    .await;
    call(
        &here,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "Lane view" })),
    )
    .await;
    let release = format!("/api/plugin-collections/{id}/plugins/lane-view/release");
    let (status, _) = call(&here, &alice, "POST", &release, Some(json!({ "version": "1.0.0" }))).await;
    assert_eq!(status, StatusCode::OK);

    // There (its admin, called Carol here): she joins it; the marketplace offers its plugin to her, not to Dave.
    let there_dir = tempfile::tempdir().unwrap();
    let dir = there_dir.path().to_owned();
    let (there, _, there_state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let carol = login_as(&there, "alice", "correct horse battery").await; // the admin there, a server of its own
    call(
        &there,
        &carol,
        "POST",
        "/api/users",
        Some(json!({ "username": "dave", "password": "daves password" })),
    )
    .await;
    let dave = login_as(&there, "dave", "daves password").await;
    let (_, joined) = call(
        &there,
        &carol,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Theirs", "only_me": true })),
    )
    .await;
    let joined = joined["id"].as_str().unwrap().to_owned();
    let (status, got) = call(
        &there,
        &carol,
        "POST",
        &format!("/api/plugin-collections/{joined}/remote"),
        Some(json!({ "url": url })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["name"], "Ours");
    let (_, market) = call(&there, &carol, "GET", "/api/marketplace", None).await;
    let offer = market["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["entry"]["id"] == "lane-view")
        .cloned()
        .unwrap_or_else(|| panic!("{market}"));
    let catalog = offer["catalog"].as_str().unwrap().to_owned();
    assert!(
        market["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == catalog.as_str() && c["name"] == "Ours"),
        "{market}"
    );
    let (_, theirs) = call(&there, &dave, "GET", "/api/marketplace", None).await;
    assert!(
        !theirs["offers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["catalog"] == catalog.as_str()),
        "{theirs}"
    );
    assert!(
        !theirs["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == catalog.as_str())
    );

    let (status, installed) = call(
        &there,
        &carol,
        "POST",
        "/api/marketplace/install",
        Some(json!({ "catalog": catalog, "id": "lane-view", "allow": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");

    // A fix released here arrives there with the next fetch.
    let wt = here_state
        .collections()
        .repo(id.parse().unwrap())
        .unwrap()
        .join(".stithy/worktrees/dev-alice-lane-view");
    std::fs::write(wt.join("lane-view/view/app.js"), "// fixed\n").unwrap();
    let (status, _) = call(&here, &alice, "POST", &release, Some(json!({ "version": "1.0.1" }))).await;
    assert_eq!(status, StatusCode::OK);
    let c = there_state
        .store()
        .plugin_collections()
        .get(joined.parse().unwrap())
        .await
        .unwrap()
        .unwrap();
    there_state
        .collections()
        .sync(there_state.sessions(), &c)
        .await
        .unwrap();
    there_state.collections().publish_catalogs(there_state.plugins()).await;
    assert_eq!(
        there_state.plugins().get("lane-view").await.unwrap().manifest.version,
        "1.0.1"
    );
}

#[tokio::test]
async fn the_assistant_has_a_plugin_built_in_a_development_session_of_the_persons_collection() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, _, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    // The demo agent in its terminal: a chat's holder is stithyd, which the test binary isn't.
    state.sessions().terminals_by_default();
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, me) = call(&app, &alice, "GET", "/api/auth/me", None).await;
    let user: stithy_core::UserId = serde_json::from_value(me["user"]["id"].clone()).unwrap();
    // The assistant talks to Alice (a board's conversation: no task).
    let mut assistant = dev_session(stithy_core::ProjectId::new(), stithy_core::WorktreeId::new(), user, "x");
    assistant.role = Some(stithy_core::ASSISTANT_ROLE.into());
    assistant.plugin_id = None;
    let tools = state.agent_tools();
    let said = tools.call(&assistant, "plugin_collections", &json!({})).await;
    assert!(said.text.contains("no plugin collection"), "{}", said.text);

    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Mine", "only_me": true })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    assistant.project_id = c["project_id"].as_str().unwrap().parse().unwrap();
    let said = tools
        .call(
            &assistant,
            "develop_plugin",
            &json!({ "collection": "mine", "new_name": "Task graph", "request": "A graph of the tasks.", "harness": "demo" }),
        )
        .await;
    assert!(!said.is_error, "{}", said.text);
    assert!(
        said.text
            .contains(&format!("/marketplace/develop/{id}/task-graph/sessions/")),
        "{}",
        said.text
    );
    let c: stithy_core::PluginCollection = state
        .store()
        .plugin_collections()
        .get(id.parse().unwrap())
        .await
        .unwrap()
        .unwrap();
    let me = state.collections().person(user).await.unwrap();
    let sessions = state.collections().sessions_of(&me, &c, "task-graph").await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(
        sessions[0].role.as_deref(),
        Some(stithy_core::collection::PLUGIN_DEV_ROLE)
    );

    // Listed with its open session; more goes to that one.
    let said = tools.call(&assistant, "plugin_collections", &json!({})).await;
    assert!(
        said.text.contains("task-graph") && said.text.contains(&sessions[0].id.to_string()),
        "{}",
        said.text
    );
    let said = tools
        .call(
            &assistant,
            "develop_plugin",
            &json!({ "collection": id, "plugin": "task-graph", "request": "Bigger." }),
        )
        .await;
    assert!(
        said.text.starts_with("Sent to the open development session"),
        "{}",
        said.text
    );
    assert_eq!(
        state
            .collections()
            .sessions_of(&me, &c, "task-graph")
            .await
            .unwrap()
            .len(),
        1
    );
    let said = tools
        .call(
            &assistant,
            "plugin_session_status",
            &json!({ "session": sessions[0].id.to_string() }),
        )
        .await;
    assert!(said.text.starts_with("It is "), "{}", said.text);
}

#[tokio::test]
async fn a_collections_plugin_is_added_for_its_people_who_turn_it_on_and_get_its_releases() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().to_owned();
    let (app, _, state) = app_and_state_with(|c| c.plugin_collections_dir = Some(dir.clone())).await;
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let mut ids = Vec::new();
    for name in ["bob", "carol"] {
        let (_, user) = call(
            &app,
            &alice,
            "POST",
            "/api/users",
            Some(json!({ "username": name, "password": format!("{name}s password") })),
        )
        .await;
        ids.push(user["id"].as_str().unwrap().to_owned());
    }
    let bob = login_as(&app, "bob", "bobs password").await;
    let carol = login_as(&app, "carol", "carols password").await;
    let (_, g) = call(
        &app,
        &alice,
        "POST",
        "/api/groups",
        Some(json!({ "name": "Ops", "members": [ids[0]] })),
    )
    .await;
    let (_, c) = call(
        &app,
        &alice,
        "POST",
        "/api/plugin-collections",
        Some(json!({ "name": "Ops plugins", "group": g["id"] })),
    )
    .await;
    let id = c["id"].as_str().unwrap().to_owned();
    call(
        &app,
        &alice,
        "POST",
        &format!("/api/plugin-collections/{id}/plugins"),
        Some(json!({ "name": "On call" })),
    )
    .await;
    let release = format!("/api/plugin-collections/{id}/plugins/on-call/release");
    let (status, _) = call(&app, &alice, "POST", &release, Some(json!({ "version": "1.0.0" }))).await;
    assert_eq!(status, StatusCode::OK);

    // Bob is in the group: it is offered to him to add for its people.
    let (_, market) = call(&app, &bob, "GET", "/api/marketplace", None).await;
    let offer = market["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["entry"]["id"] == "on-call")
        .cloned()
        .unwrap();
    assert_eq!(
        (offer["for_people"].clone(), offer["added"].clone()),
        (json!(true), json!(false)),
        "{offer}"
    );
    let catalog = offer["catalog"].as_str().unwrap().to_owned();
    assert_eq!(catalog, format!("collection-{id}"));
    let add = json!({ "catalog": catalog, "id": "on-call" });
    let (status, added) = call(&app, &bob, "POST", "/api/marketplace/add-for-people", Some(add.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    let info = state.plugins().get("on-call").await.unwrap();
    assert_eq!(
        info.owner.map(|o| o.to_string()),
        c["created_by"].as_str().map(str::to_owned),
        "held by who made the collection"
    );
    assert_eq!(info.catalog.as_deref(), Some(catalog.as_str()));
    let (_, market) = call(&app, &bob, "GET", "/api/marketplace", None).await;
    let offer = market["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["entry"]["id"] == "on-call")
        .cloned()
        .unwrap();
    assert_eq!(
        (offer["added"].clone(), offer["installed"].clone()),
        (json!(true), json!("1.0.0"))
    );
    // Adding it again changes nothing.
    let (status, _) = call(&app, &bob, "POST", "/api/marketplace/add-for-people", Some(add.clone())).await;
    assert_eq!(status, StatusCode::OK);

    // Shared with him: he turns it on for himself.
    let (_, mine) = call(&app, &bob, "GET", "/api/my-plugins", None).await;
    assert_eq!(mine["shared"][0]["plugin"]["manifest"]["id"], "on-call", "{mine}");
    let (status, own) = call(
        &app,
        &bob,
        "PUT",
        "/api/my-plugins/on-call/use",
        Some(json!({ "granted": { "api": ["tasks.read"] } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{own}");

    // Carol isn't: neither offered nor addable, nor hers to turn on.
    let (status, _) = call(&app, &carol, "POST", "/api/marketplace/add-for-people", Some(add)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, mine) = call(&app, &carol, "GET", "/api/my-plugins", None).await;
    assert_eq!(mine["shared"], json!([]), "{mine}");

    // The next release reaches everyone using it.
    let wt = state
        .collections()
        .repo(id.parse().unwrap())
        .unwrap()
        .join(".stithy/worktrees/dev-alice-on-call");
    std::fs::write(wt.join("on-call/view/app.js"), "// rota\n").unwrap();
    let (status, done) = call(&app, &alice, "POST", &release, Some(json!({ "version": "1.1.0" }))).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let info = state.plugins().get("on-call").await.unwrap();
    assert_eq!(
        (info.manifest.version.as_str(), info.catalog.as_deref()),
        ("1.1.0", Some(catalog.as_str()))
    );
    let (_, mine) = call(&app, &bob, "GET", "/api/my-plugins", None).await;
    assert_eq!(mine["shared"][0]["share"]["version"], "1.1.0", "{mine}");
    assert_eq!(mine["shared"][0]["used"]["granted"]["api"], json!(["tasks.read"]));
}
