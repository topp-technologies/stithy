//! Helpers for the daemon's HTTP tests: the app in memory, signing in,
//! calling routes.

use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use stithy_core::Username;
use stithy_store::Store;
use tower::ServiceExt;

use crate::config::Config;
use crate::http::{AppState, router, session};

/// The app; alice is its first user, an admin (password "correct horse battery").
pub async fn app() -> (Router, Store) {
    let (app, store, _) = app_and_state().await;
    (app, store)
}

/// [`app`], and the services behind it: e.g. to publish events.
pub async fn app_and_state() -> (Router, Store, AppState) {
    app_and_state_with(|_| {}).await
}

/// [`app_and_state`] with a config of its own.
pub async fn app_and_state_with(configure: impl FnOnce(&mut Config)) -> (Router, Store, AppState) {
    let store = stithy_store::testing::store().await;
    let hash = crate::auth::hash_password("correct horse battery").unwrap();
    store
        .users()
        .create(&Username::parse("alice").unwrap(), &hash, true)
        .await
        .unwrap();
    let mut config = Config {
        secure_cookies: false,
        data_dir: tempfile::tempdir().unwrap().keep(),
        // Shared by every test: the built-in plugins are compiled once.
        plugin_cache: Some(std::env::temp_dir().join("stithy-test-wasmtime-cache")),
        catalogs: Some(vec![catalog().to_string_lossy().into_owned()]),
        ..Config::default()
    };
    configure(&mut config);
    let state = AppState::new(config, &figment::Figment::new(), store.clone())
        .await
        .unwrap();
    let alice = store
        .users()
        .find_by_username(&Username::parse("alice").unwrap())
        .await
        .unwrap()
        .unwrap()
        .user;
    pair_in_process(&state, alice.id).await;
    let app = router(state.clone()).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 9999))));
    (app, store, state)
}

/// A runner in this process for `user`, on a tmux server of the test's own:
/// their agents run as the test's account, as on a runner of theirs.
pub async fn pair_in_process(state: &AppState, user: stithy_core::UserId) -> stithy_core::RunnerId {
    state
        .hub()
        .pair_in_process(user, in_process_runner(&state.config().data_dir))
        .await
        .unwrap()
}

/// A [`crate::runner::LocalRunner`] keeping its files in `data_dir`.
pub fn in_process_runner(data_dir: &std::path::Path) -> std::sync::Arc<dyn stithy_core::Runner> {
    let host: std::sync::Arc<dyn stithy_core::TerminalHost> = std::sync::Arc::new(stithy_term_tmux::TmuxHost::new(
        test_socket(),
        &data_dir.join("runtime"),
    ));
    host.prepare().unwrap();
    let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    std::sync::Arc::new(crate::runner::LocalRunner::new(host, exe, data_dir.to_owned()))
}

/// A tmux socket of this test process's own. Its agents' tmux servers
/// outlive the test, so the first one asked for in a process stops those
/// of test processes that have ended.
fn test_socket() -> String {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(stop_tmux_servers_of_ended_tests);
    format!("stithy-test-p{}-{}", std::process::id(), uuid::Uuid::new_v4().simple())
}

fn stop_tmux_servers_of_ended_tests() {
    let dir = std::env::var_os("TMUX_TMPDIR")
        .map_or_else(|| std::path::PathBuf::from("/tmp"), std::path::PathBuf::from)
        .join(format!("tmux-{}", nix::unistd::getuid()));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name
            .strip_prefix("stithy-test-p")
            .and_then(|rest| rest.split_once('-'))
            .and_then(|(pid, _)| pid.parse::<u32>().ok())
        else {
            continue;
        };
        if std::path::Path::new(&format!("/proc/{pid}")).exists() {
            continue;
        }
        let _ = std::process::Command::new("tmux")
            .args(["-L", &name, "kill-server"])
            .env_remove("TMUX")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = std::fs::remove_file(entry.path());
    }
}

/// The catalog of the plugins that come with Stithy, as `stithy-catalog`
/// builds it (their views' pages stand-ins), made once per test process: the
/// default set every test server installs.
pub fn catalog() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        use sha2::Digest as _;
        use stithy_core::catalog::{CATALOG_FORMAT, CatalogEntry, CatalogIndex, CatalogVersion, EntryKind};

        let dir = tempfile::tempdir().unwrap().keep();
        let plugins = stithy_plugin_dist::PLUGINS
            .iter()
            .filter(|p| !p.manifest.is_empty())
            .map(|p| (p.manifest, p.wasm));
        let mut entries = Vec::new();
        for (toml, wasm) in plugins {
            let manifest = stithy_core::plugin::Manifest::parse(toml).unwrap();
            // Each view opens a page of its own (the built ones are the web UI's).
            let pages: Vec<String> = manifest.views.iter().map(|v| format!("view/{}", v.entry())).collect();
            let files: Vec<(&str, &[u8])> = pages
                .iter()
                .map(|p| (p.as_str(), &b"<!doctype html><title>view</title>"[..]))
                .collect();
            let package = if wasm.is_empty() {
                crate::services::plugins::package::pack_views(toml, &files)
            } else {
                crate::services::plugins::package::pack_with(toml, wasm, &files)
            };
            let file = format!("{}-{}.stithy", manifest.id, manifest.version);
            std::fs::write(dir.join(&file), &package).unwrap();
            entries.push(CatalogEntry {
                id: manifest.id.clone(),
                kind: EntryKind::Plugin,
                name: manifest.name.clone(),
                description: manifest.description.clone(),
                author: None,
                category: None,
                default: true,
                versions: vec![CatalogVersion {
                    version: manifest.version.clone(),
                    file,
                    sha256: sha2::Sha256::digest(&package)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect(),
                    manifest: Some(manifest),
                    needs: Vec::new(),
                    notes: None,
                }],
            });
        }
        let index = CatalogIndex {
            format: CATALOG_FORMAT,
            id: "stithy".into(),
            name: "Stithy".into(),
            entries,
        };
        std::fs::write(dir.join("index.json"), serde_json::to_vec(&index).unwrap()).unwrap();
        dir
    })
}

pub async fn send(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, serde_json::Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, headers, json)
}

pub fn login_req(password: &str, origin: Option<&str>) -> Request<Body> {
    let mut req = Request::post("/api/auth/login")
        .header(header::HOST, "localhost:7420")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(origin) = origin {
        req = req.header(header::ORIGIN, origin);
    }
    req.body(Body::from(format!(r#"{{"username":"Alice","password":"{password}"}}"#)))
        .unwrap()
}

/// A logged-in client: session cookie plus CSRF token.
#[derive(Clone)]
pub struct Client {
    pub cookie: String,
    pub csrf: String,
}

pub async fn login_as(app: &Router, username: &str, password: &str) -> Client {
    let req = Request::post("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "username": username, "password": password }).to_string(),
        ))
        .unwrap();
    let (status, headers, body) = send(app, req).await;
    assert_eq!(status, StatusCode::OK, "login {username}");
    let set_cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    Client {
        cookie: set_cookie.split(';').next().unwrap().to_owned(),
        csrf: body["csrf_token"].as_str().unwrap().to_owned(),
    }
}

pub async fn call(
    app: &Router,
    client: &Client,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, &client.cookie)
        .header(session::CSRF_HEADER, &client.csrf);
    if body.is_some() {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
    let (status, _, json) = send(app, req.body(body).unwrap()).await;
    (status, json)
}

pub fn git_repo() -> std::path::PathBuf {
    let dir = tempfile::tempdir().unwrap().keep();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@e",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(dir.join("README"), "hi\n").unwrap();
    git(&["add", "README"]);
    git(&["commit", "-q", "-m", "init"]);
    dir
}

/// The harnesses that come with Stithy, loaded from their plugins as the
/// daemon loads them, allowed what they ask and the temporary folder
/// (compiled once for every test, in a shared cache).
pub async fn shipped_harnesses() -> crate::services::harnesses::Harnesses {
    use std::sync::Arc;

    use stithy_plugin_host::harness::{Level, WasmHarness, Watch};
    use stithy_plugin_host::{HostConfig, Limits, PluginError, PluginHost};

    struct Quiet;
    impl Watch for Quiet {
        fn log(&self, _level: Level, _message: String) {}
        fn failed(&self, call: &str, error: &PluginError) {
            panic!("the shipped harness failed in {call}: {error}");
        }
    }

    let host = Arc::new(
        PluginHost::new(&HostConfig {
            cache_dir: Some(std::env::temp_dir().join("stithy-test-wasmtime-cache")),
        })
        .unwrap(),
    );
    let mut adapters: Vec<Arc<dyn stithy_core::HarnessAdapter>> = Vec::new();
    for shipped in stithy_plugin_dist::PLUGINS {
        let manifest = stithy_core::plugin::Manifest::parse(shipped.manifest).unwrap();
        if !manifest.harness {
            continue;
        }
        let component = host.compile(shipped.wasm).unwrap();
        let limits = Limits {
            memory_bytes: 1 << 30,
            call_time: std::time::Duration::from_secs(30),
        };
        // Tests keep transcripts in temporary folders.
        let mut fence = stithy_core::fence::Fence::of(&manifest.permissions);
        fence.files.push(std::env::temp_dir().to_string_lossy().into_owned());
        adapters.push(Arc::new(
            WasmHarness::load(host.clone(), &component, limits, fence, Arc::new(Quiet))
                .await
                .unwrap()
                .with_component(shipped.wasm.into()),
        ));
    }
    let harnesses = crate::services::harnesses::Harnesses::default();
    harnesses.set(adapters);
    harnesses
}

/// The trackers that come with Stithy (Jira, GitHub, GitLab), loaded from
/// their plugins as the daemon loads them, allowed what they ask.
pub fn shipped_trackers() -> crate::services::trackers::Trackers {
    use std::collections::HashMap;
    use std::sync::Arc;

    use stithy_plugin_host::{HostConfig, Limits, PluginError, PluginHost};

    use crate::services::trackers::{TrackerWatch, Trackers, WasmTracker};

    struct Quiet;
    impl TrackerWatch for Quiet {
        fn log(&self, _level: &'static str, _message: String) {}
        fn failed(&self, op: &str, error: &PluginError) {
            panic!("the shipped tracker failed in {op}: {error}");
        }
    }

    let host = Arc::new(
        PluginHost::new(&HostConfig {
            cache_dir: Some(std::env::temp_dir().join("stithy-test-wasmtime-cache")),
        })
        .unwrap(),
    );
    let mut trackers = HashMap::new();
    for shipped in stithy_plugin_dist::PLUGINS {
        let manifest = stithy_core::plugin::Manifest::parse(shipped.manifest).unwrap();
        let Some(info) = manifest.tracker.clone() else {
            continue;
        };
        let component = host.compile(shipped.wasm).unwrap();
        let limits = Limits {
            memory_bytes: 256 << 20,
            call_time: std::time::Duration::from_secs(20),
        };
        let tracker = WasmTracker::load(
            host.clone(),
            &component,
            limits,
            manifest.permissions.clone(),
            manifest.name.clone(),
            info.clone(),
            Arc::new(Quiet),
        )
        .unwrap();
        trackers.insert(info.id, Arc::new(tracker));
    }
    let registry = Trackers::default();
    registry.set(trackers);
    registry
}

/// The plugins that come with Stithy and have views of their own: a test
/// about other plugins' views leaves theirs out.
pub(crate) const SHIPPED_VIEWS: &[&str] = &[
    "knowledge",
    "automations",
    "workflow-health",
    "usage",
    "budgets",
    "backlog",
    "whose-turn",
    "table",
];

/// Whether `plugin` is one of [`SHIPPED_VIEWS`].
pub(crate) fn shipped_view(plugin: Option<&str>) -> bool {
    plugin.is_some_and(|p| SHIPPED_VIEWS.contains(&p))
}
