mod error;
pub(crate) mod held_up;
mod rate_limit;
pub mod session;
mod web;

pub mod routes;

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderName, HeaderValue};
use stithy_store::Store;
use tower_http::compression::CompressionLayer;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::services::{
    AgentTools, AssistantService, EventBus, ImportService, LibraryService, NotifyService, Presence, ProfileService,
    ProjectService, PullRequestService, PushService, ReviewService, SecretBox, SessionManager, SnapshotService,
    TaskService, TerminalService, UploadService, WorkflowEngine,
};

pub use error::ApiError;

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

/// An [`AppState`] that doesn't keep it alive (for what the state itself holds).
#[derive(Clone)]
pub struct WeakAppState(std::sync::Weak<Inner>);

impl WeakAppState {
    pub fn upgrade(&self) -> Option<AppState> {
        self.0.upgrade().map(|inner| AppState { inner })
    }
}

struct Inner {
    config: Config,
    store: Store,
    login_limiter: rate_limit::RateLimiter,
    bus: EventBus,
    projects: ProjectService,
    collections: crate::services::collections::Collections,
    sessions: SessionManager,
    tasks: TaskService,
    engine: WorkflowEngine,
    plugins: crate::services::plugins::PluginService,
    acp_agents: crate::services::acp_agents::AcpAgentService,
    agent_tools: AgentTools,
    assistant: AssistantService,
    reviews: ReviewService,
    profiles: ProfileService,
    library: LibraryService,
    imports: ImportService,
    push: PushService,
    notify: NotifyService,
    uploads: UploadService,
    terminals: TerminalService,
    hub: Arc<crate::runner::hub::Hub>,
    /// `/api`, for the plugin views' bridge.
    api: std::sync::OnceLock<Router<AppState>>,
}

impl AppState {
    pub async fn new(config: Config, figment: &figment::Figment, store: Store) -> anyhow::Result<Self> {
        let bus = EventBus::new();
        // The harnesses are plugins (those that come with Stithy are installed on the first start): loaded before anything asks for one.
        let harness_plugins = crate::services::harnesses::Harnesses::default();
        harness_plugins.set_preferred(config.default_harness.as_deref().and_then(|h| h.parse().ok()));
        for (harness, learned) in store.harness_learned().all().await? {
            harness_plugins.learn(&harness, learned);
        }
        let kinds = crate::services::plugins::Catalog::default();
        let trackers = crate::services::trackers::Trackers::default();
        let channels = crate::services::channels::Channels::default();
        let secrets = SecretBox::open(&config.data_dir.join("secret.key"))?;
        let acp_agents =
            crate::services::acp_agents::AcpAgentService::start(store.clone(), harness_plugins.clone()).await?;
        let plugins = crate::services::plugins::PluginService::start(
            store.clone(),
            &config.data_dir,
            config.plugin_cache.clone(),
            crate::services::plugins::Registries {
                catalog: kinds.clone(),
                harnesses: harness_plugins.clone(),
                trackers: trackers.clone(),
                channels: channels.clone(),
            },
            secrets.clone(),
            crate::services::catalogs::Catalogs::with(
                crate::services::catalogs::Catalogs::locations(config.catalogs.as_deref()),
                config.catalog_keys.clone(),
                Some(config.data_dir.join("cache/catalogs")),
            ),
        )
        .await?;
        // What plugins are told of the config: `[plugin.<id>]`.
        let configs: std::collections::HashMap<String, serde_json::Value> = if figment.contains("plugin") {
            figment
                .extract_inner("plugin")
                .map_err(|e| anyhow::anyhow!("invalid plugin configuration: {e}"))?
        } else {
            Default::default()
        };
        plugins.set_configs(configs, config.time_zone.clone());

        // People's runners, where every agent runs: their agents' hooks and
        // tools come in through them.
        let hub = crate::runner::hub::Hub::load(
            store.clone(),
            format!("http://{}/api", loopback_addr(config.listen)),
            &config.data_dir,
        )
        .await?;
        {
            let bus = bus.clone();
            hub.on_change(move || bus.publish(stithy_core::Event::RunnersChanged));
        }
        let accounts: Arc<dyn crate::runner::Accounts> = hub.clone();
        let runners = Arc::new(crate::runner::Runners::new(accounts));
        let sessions = SessionManager::new(
            store.clone(),
            bus.clone(),
            runners,
            harness_plugins,
            format!("http://{}/api", loopback_addr(config.listen)),
        );
        let projects = ProjectService::new(store.clone(), bus.clone(), config.allowed_project_roots.clone());
        let collections = crate::services::collections::Collections::new(
            store.clone(),
            projects.clone(),
            config
                .plugin_collections_dir
                .clone()
                .or_else(|| stithy_core::paths::plugin_collections_root(&crate::runner::paths::process_env())),
        );
        let tasks = TaskService::new(store.clone(), bus.clone())
            .with_harnesses(sessions.catalog().clone())
            .with_kinds(kinds)
            .with_secrets(secrets.clone());
        let uploads = UploadService::new(store.clone(), &config.data_dir)?;
        let imports =
            ImportService::new(store.clone(), bus.clone(), tasks.clone(), secrets.clone())?.with_trackers(trackers);
        let pull_requests = PullRequestService::new(
            store.clone(),
            bus.clone(),
            tasks.clone(),
            sessions.clone(),
            projects.clone(),
            imports.clone(),
        );
        let engine = WorkflowEngine::new(
            tasks.clone(),
            sessions.clone(),
            projects.clone(),
            uploads.clone(),
            pull_requests,
            store.clone(),
            bus.clone(),
        );
        if let Ok(zone) = stithy_core::schedule::time_zone(config.time_zone.as_deref()) {
            engine.set_time_zone(zone);
        }
        engine.set_plugins(plugins.clone());
        let reviews = ReviewService::new(store.clone(), bus.clone(), sessions.clone());
        reviews.spawn();
        SnapshotService::new(store.clone(), bus.clone(), tasks.clone(), sessions.clone()).spawn();
        let assistant = AssistantService::new(
            store.clone(),
            bus.clone(),
            sessions.clone(),
            projects.clone(),
            tasks.clone(),
            engine.clone(),
            Duration::from_secs(2),
        );
        let terminals = TerminalService::new(
            store.clone(),
            bus.clone(),
            sessions.clone(),
            projects.clone(),
            tasks.clone(),
        );
        let library = LibraryService::new(store.clone(), bus.clone(), projects.clone(), sessions.catalog().clone());
        let agent_tools = AgentTools::new(
            tasks.clone(),
            sessions.clone(),
            projects.clone(),
            engine.clone(),
            imports.clone(),
            reviews.clone(),
            assistant.clone(),
            library.clone(),
        )
        .with_plugins(plugins.clone())
        .with_collections(collections.clone());
        let profiles = ProfileService::new(store.clone(), sessions.catalog().clone());
        let push = PushService::new(
            store.clone(),
            &config.data_dir.join("vapid.key"),
            config.public_url.as_deref(),
            config.dev,
        )?;
        let mailer = config.email.as_ref().map(crate::services::email::mailer).transpose()?;
        plugins.set_mailer(mailer.clone());
        let notify = NotifyService::new(
            store.clone(),
            bus.clone(),
            projects.clone(),
            tasks.clone(),
            sessions.clone(),
            assistant.clone(),
            push.clone(),
            mailer,
            Presence::new(),
            config.public_url.as_deref(),
        )
        .with_channels(channels.clone(), secrets.clone());
        engine.labels().set_policy(config.label_policy.clone());
        let state = Self {
            inner: Arc::new(Inner {
                profiles,
                library,
                projects,
                collections,
                sessions,
                tasks,
                engine,
                plugins,
                acp_agents,
                agent_tools,
                assistant,
                reviews,
                imports,
                push,
                notify,
                uploads,
                terminals,
                hub,
                api: std::sync::OnceLock::new(),
                bus,
                config,
                store,
                // 10 failed attempts per 5 minutes per client address and per username.
                login_limiter: rate_limit::RateLimiter::new(10, Duration::from_secs(300)),
            }),
        };
        state.plugins().set_api(Arc::new(routes::plugins::AppApi::new(&state)));
        // Steps plugins started, ending with their agents' turns.
        crate::services::steps::spawn(&state);
        // What plugins pause (a budget's): agents go on when it lets them.
        crate::services::holds::spawn(&state);
        // The organisation's plugin policy (company catalogs, held updates).
        routes::plugin_policy::start(&state);
        // Escalating what waits for someone too long.
        routes::escalation::spawn(&state);
        Ok(state)
    }

    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn acp_agents(&self) -> &crate::services::acp_agents::AcpAgentService {
        &self.inner.acp_agents
    }

    pub fn plugins(&self) -> &crate::services::plugins::PluginService {
        &self.inner.plugins
    }

    pub fn bus(&self) -> &EventBus {
        &self.inner.bus
    }

    pub fn projects(&self) -> &ProjectService {
        &self.inner.projects
    }

    pub fn collections(&self) -> &crate::services::collections::Collections {
        &self.inner.collections
    }

    pub fn sessions(&self) -> &SessionManager {
        &self.inner.sessions
    }

    pub fn tasks(&self) -> &TaskService {
        &self.inner.tasks
    }

    pub fn engine(&self) -> &WorkflowEngine {
        &self.inner.engine
    }

    pub fn agent_tools(&self) -> &AgentTools {
        &self.inner.agent_tools
    }

    pub fn assistant(&self) -> &AssistantService {
        &self.inner.assistant
    }

    /// People's runners.
    pub fn hub(&self) -> &Arc<crate::runner::hub::Hub> {
        &self.inner.hub
    }

    pub fn terminals(&self) -> &TerminalService {
        &self.inner.terminals
    }

    pub fn reviews(&self) -> &ReviewService {
        &self.inner.reviews
    }

    pub fn profiles(&self) -> &ProfileService {
        &self.inner.profiles
    }

    pub fn library(&self) -> &LibraryService {
        &self.inner.library
    }

    pub fn imports(&self) -> &ImportService {
        &self.inner.imports
    }

    pub fn push(&self) -> &PushService {
        &self.inner.push
    }

    pub fn notify(&self) -> &NotifyService {
        &self.inner.notify
    }

    pub fn uploads(&self) -> &UploadService {
        &self.inner.uploads
    }

    pub(crate) fn login_limiter(&self) -> &rate_limit::RateLimiter {
        &self.inner.login_limiter
    }
}

/// Where local processes (hooks) reach the daemon: the listen address, with an
/// unspecified IP replaced by loopback.
pub(crate) fn loopback_addr(listen: SocketAddr) -> SocketAddr {
    if listen.ip().is_unspecified() {
        let ip = if listen.is_ipv4() {
            IpAddr::from([127, 0, 0, 1])
        } else {
            IpAddr::from(Ipv6Addr::LOCALHOST)
        };
        SocketAddr::new(ip, listen.port())
    } else {
        listen
    }
}

/// `Json` whose rejections render as our JSON errors.
#[derive(axum::extract::FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct ApiJson<T>(pub T);

impl AppState {
    /// Sends `request` (its path under `/api`) to the API, as the HTTP
    /// server would without its outer layers: for a plugin view's bridge.
    pub fn downgrade(&self) -> WeakAppState {
        WeakAppState(Arc::downgrade(&self.inner))
    }

    pub(crate) async fn call_api(&self, request: axum::http::Request<axum::body::Body>) -> axum::response::Response {
        use tower::ServiceExt as _;

        let api = self.inner.api.get_or_init(|| Router::new().nest("/api", routes::api()));
        match api.clone().with_state(self.clone()).oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        }
    }
}

pub fn router(state: AppState) -> Router {
    let security_headers = [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
        (
            "content-security-policy",
            "default-src 'self'; connect-src 'self'; img-src 'self' data: blob:; \
             style-src 'self' 'unsafe-inline'; font-src 'self' data:; frame-ancestors 'none'; base-uri 'none'",
        ),
    ];
    let mut app = Router::new()
        .nest("/api", routes::api())
        .route(
            "/plugins/{id}/view/{*path}",
            axum::routing::get(routes::plugin_view_file),
        )
        .route(
            "/plugins/{id}/dev/{token}/{*path}",
            axum::routing::get(routes::plugin_dev_view_file),
        )
        .route("/plugin-sdk/{file}", axum::routing::get(routes::plugin_sdk_file))
        .fallback(web::static_handler)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            session::origin_guard,
        ));
    for (name, value) in security_headers {
        app = app.layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        ));
    }
    app.layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

pub async fn serve(config: Config, figment: &figment::Figment, store: Store) -> anyhow::Result<()> {
    let listen = config.listen;
    let quiet_after = (config.quiet_after_secs > 0).then(|| Duration::from_secs(config.quiet_after_secs));
    // A time zone that isn't one stops the start, before plugins' schedules need it.
    stithy_core::schedule::time_zone(config.time_zone.as_deref()).map_err(anyhow::Error::msg)?;
    let started = std::time::Instant::now();
    let state = AppState::new(config, figment, store.clone()).await?;
    tracing::debug!(ms = started.elapsed().as_millis(), "services started");
    state.sessions().set_prices(state.config().prices.clone());
    spawn_session_cleanup(state.clone());
    if let Err(e) = state.sessions().reconcile().await {
        tracing::warn!(error = %e, "initial session reconcile failed");
    }
    state.sessions().spawn_watchdog(quiet_after);
    let sandbox = &state.config().sandbox;
    state.sessions().set_sandbox_settings(crate::services::SandboxSettings {
        enabled: sandbox.enabled,
        required: sandbox.required,
        home_read: sandbox.home_read.clone(),
        home_write: sandbox.home_write.clone(),
        // Stithy's data, and every project: the agent's own is opened again.
        hide: std::iter::once(state.config().data_dir.clone())
            .chain(state.config().allowed_project_roots.iter().cloned())
            .collect(),
    });
    state.engine().spawn();
    state.engine().spawn_issue_listener(state.imports());
    state.engine().spawn_commands();
    state.terminals().spawn();
    state.engine().spawn_pr_watcher(
        Duration::from_secs(state.config().pr_poll_secs.max(5)),
        state.imports().webhooked(),
    );
    state
        .engine()
        .spawn_timer(Duration::from_secs(state.config().timer_secs.max(1)));
    state.assistant().spawn();
    state.notify().spawn();
    spawn_plugin_stops(&state);
    spawn_plugin_events(&state);
    held_up::spawn(&state);
    crate::services::places::spawn(state.store().clone(), state.bus(), state.tasks());
    spawn_failing_connections(&state);
    state.imports().spawn_poller();
    state
        .engine()
        .labels()
        .set_places(state.config().model_locations.clone());
    state.uploads().spawn_sweeper();
    crate::services::watcher::spawn(store.clone(), state.bus().clone());
    crate::services::collections::sync::spawn(
        state.collections().clone(),
        state.sessions().clone(),
        state.plugins().clone(),
    );
    crate::services::collections::dev::spawn_runner(state.collections().clone(), state.plugins().clone(), state.bus());

    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!(%listen, ready_ms = started.elapsed().as_millis(), "stithyd listening");
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    store.close().await;
    Ok(())
}

fn spawn_session_cleanup(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            match state
                .store()
                .auth_sessions()
                .delete_expired(stithy_core::now_unix())
                .await
            {
                Ok(0) => {}
                Ok(n) => tracing::debug!(n, "removed expired sessions"),
                Err(e) => tracing::warn!(error = %e, "session cleanup failed"),
            }
        }
    });
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    tokio::select! {
        () = ctrl_c => {},
        () = term => {},
    }
    tracing::info!("shutting down");
}

/// The admins, who hear what concerns the whole server.
async fn admins(state: &AppState) -> anyhow::Result<Vec<stithy_core::UserId>> {
    Ok(state
        .store()
        .users()
        .list()
        .await?
        .into_iter()
        .filter(|u| u.is_admin && !u.disabled && !u.service)
        .map(|u| u.id)
        .collect())
}

/// Tells the admins when a connection has failed to sync for an hour.
fn spawn_failing_connections(state: &AppState) {
    let mut failing = state.imports().subscribe_failing();
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            let f = match failing.recv().await {
                Ok(f) => f,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let to = match admins(&state).await {
                Ok(to) => to,
                Err(e) => {
                    tracing::warn!(error = %e, "listing admins for a failing connection failed");
                    continue;
                }
            };
            let need = crate::services::Need::ConnectionFailing {
                project_id: f.project_id,
                source: f.source,
                name: f.name,
                error: f.error,
                since: f.since,
                to,
            };
            if let Err(e) = state.notify().raise(need).await {
                tracing::warn!(error = %e, "telling of a failing connection failed");
            }
        }
    });
}

/// Tells plugins what a tracker's sync saw on a task's issue: `{task,
/// text, source}` (`text`: a new comment's; `source`: its connection).
fn issue_events<T: Clone + Send + 'static>(
    state: &AppState,
    mut rx: tokio::sync::broadcast::Receiver<T>,
    name: &'static str,
    split: fn(T) -> (stithy_core::TaskId, Option<String>),
) {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            let item = match rx.recv().await {
                Ok(item) => item,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(missed = n, "plugins missed issue events");
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let (task, text) = split(item);
            let Ok(task) = state.tasks().get(task).await else {
                continue;
            };
            let source = match state.store().imports().item_for_task(task.id).await {
                Ok(item) => item.map(|i| i.source_id),
                Err(e) => {
                    tracing::warn!(error = %e, "an issue's connection");
                    None
                }
            };
            let project = task.project_id;
            let payload = serde_json::json!({ "task": task, "text": text, "source": source });
            state.plugins().emit(name, Some(project), payload).await;
        }
    });
}

/// Tells long-lived plugins what happened: tasks made, changed and
/// removed, agents that ended; and hands them what is due.
pub fn spawn_plugin_events(state: &AppState) {
    use stithy_core::Event;

    state.plugins().spawn_deliveries();
    let imports = state.imports();
    issue_events(state, imports.subscribe_imported(), "issue.imported", |t| (t, None));
    issue_events(state, imports.subscribe_closed(), "issue.closed", |t| (t, None));
    issue_events(state, imports.subscribe_commented(), "issue.commented", |(t, text)| {
        (t, Some(text))
    });
    let mut events = state.bus().subscribe();
    let plugins = state.plugins().clone();
    let tasks = state.tasks().clone();
    let sessions_store = state.store().clone();
    tokio::spawn(async move {
        let mut sessions: std::collections::HashMap<stithy_core::SessionId, stithy_core::SessionState> =
            std::collections::HashMap::new();
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            match event {
                Event::Task { task } => {
                    let name = if task.created_at == task.updated_at {
                        "task.created"
                    } else {
                        "task.changed"
                    };
                    let project = task.project_id;
                    let payload = serde_json::to_value(&task).unwrap_or_default();
                    plugins.emit(name, Some(project), payload).await;
                }
                Event::TaskRemoved { project_id, task_id } => {
                    plugins
                        .emit("task.removed", Some(project_id), serde_json::json!({"task": task_id}))
                        .await;
                }
                Event::Session { session } => {
                    let before = sessions.insert(session.id, session.state);
                    if session.state == stithy_core::SessionState::Exited
                        && before.is_some_and(|b| b != stithy_core::SessionState::Exited)
                    {
                        let payload = serde_json::to_value(&session).unwrap_or_default();
                        plugins.emit("session.ended", Some(session.project_id), payload).await;
                    }
                }
                Event::QuestionAnswered {
                    project_id,
                    task_id,
                    question,
                    answer,
                    context,
                    actor,
                } => {
                    // The task with its number and title, as answers name it.
                    let task = match tasks.get(task_id).await {
                        Ok(t) => serde_json::json!({ "id": t.id, "number": t.number, "title": t.title }),
                        Err(_) => serde_json::json!({ "id": task_id }),
                    };
                    let payload = serde_json::json!({
                        "task": task, "question": question, "answer": answer, "context": context, "actor": actor,
                    });
                    plugins.emit("question.answered", Some(project_id), payload).await;
                }
                Event::UsageRecorded {
                    project_id,
                    task_id,
                    session_id,
                } => {
                    // Whose agent it was, for budgets per person; the task's number, to name it.
                    let person = sessions_store
                        .sessions()
                        .get(session_id)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|s| s.user_id);
                    let number = match task_id {
                        Some(t) => tasks.get(t).await.ok().map(|t| t.number),
                        None => None,
                    };
                    // And their name, to say whose budget it is.
                    let person_name = match person {
                        Some(u) => sessions_store
                            .users()
                            .get(u)
                            .await
                            .ok()
                            .flatten()
                            .map(|u| u.display_name.unwrap_or_else(|| u.username.to_string())),
                        None => None,
                    };
                    let payload = serde_json::json!({
                        "project": project_id, "task": task_id, "number": number, "session": session_id,
                        "person": person, "person_name": person_name,
                    });
                    plugins.emit("usage.recorded", Some(project_id), payload).await;
                }
                Event::ProjectRemoved { project_id } => {
                    let payload = serde_json::json!({ "id": project_id });
                    plugins.emit("project.removed", Some(project_id), payload).await;
                }
                Event::SessionRemoved { session_id, .. } => {
                    sessions.remove(&session_id);
                }
                _ => {}
            }
        }
    });
}

/// Runs `stithyd mcp-call` in the project's sandbox, as `author`'s account
/// (the server's without one): a server's tools, or a tool's answer.
pub(crate) async fn run_mcp(
    state: &AppState,
    project: stithy_core::ProjectId,
    author: Option<stithy_core::UserId>,
    request: crate::mcp_client::Request,
) -> Result<crate::mcp_client::Reply, String> {
    let exe = std::env::current_exe().map_err(|e| format!("finding stithyd: {e}"))?;
    let project = state.projects().project(project).await.map_err(|e| e.to_string())?;
    let runner = state
        .sessions()
        .command_runner(author)
        .await
        .map_err(|e| e.to_string())?;
    let (sandbox, _) = state
        .sessions()
        .project_sandbox(project.id, runner.as_ref())
        .await
        .map_err(|e| e.to_string())?;
    let job = stithy_core::CommandJob {
        cwd: project.path.clone(),
        command: format!("'{}' mcp-call", exe.to_string_lossy().replace('\'', "'\\''")),
        env: Vec::new(),
        stdin: serde_json::to_string(&request).map_err(|e| e.to_string())?,
        timeout_secs: 90,
        sandbox,
    };
    let out = runner.run_job(&job).await.map_err(|e| e.to_string())?;
    out.stdout
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<crate::mcp_client::Reply>(l).ok())
        .ok_or_else(|| {
            if out.timed_out {
                "the MCP server didn't answer in time".to_owned()
            } else {
                format!("calling it failed: {}", out.log.chars().take(300).collect::<String>())
            }
        })
}

/// Tells the admins when a plugin is stopped.
fn spawn_plugin_stops(state: &AppState) {
    let mut stops = state.plugins().subscribe_stops();
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            let stop = match stops.recv().await {
                Ok(stop) => stop,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let admins = match admins(&state).await {
                Ok(admins) => admins,
                Err(e) => {
                    tracing::warn!(error = %e, "listing admins for a stopped plugin failed");
                    continue;
                }
            };
            let need = crate::services::Need::PluginStopped {
                project_id: stop.project,
                harness: stop.harness,
                plugin: stop.plugin,
                name: stop.name,
                problem: stop.problem,
                at: stop.at,
                to: admins,
            };
            if let Err(e) = state.notify().raise(need).await {
                tracing::warn!(error = %e, "notifying of a stopped plugin failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use super::*;
    use crate::testing::*;

    #[tokio::test]
    async fn health_is_public() {
        let (app, _) = app().await;
        let (status, _, body) = send(&app, Request::get("/api/health").body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "ok");
    }

    #[tokio::test]
    async fn login_me_logout_flow() {
        let (app, _) = app().await;

        let (status, _, _) = send(&app, login_req("wrong password", None)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _, _) = send(&app, login_req("correct horse battery", Some("https://evil.example"))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, headers, body) =
            send(&app, login_req("correct horse battery", Some("http://localhost:7420"))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["user"]["username"], "alice");
        let csrf = body["csrf_token"].as_str().unwrap().to_owned();
        let set_cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Strict"));
        let cookie = set_cookie.split(';').next().unwrap().to_owned();

        let me = || {
            Request::get("/api/auth/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap()
        };
        let (status, _, body) = send(&app, me()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["csrf_token"], csrf.as_str());

        let logout = |csrf: Option<&str>| {
            let mut req = Request::post("/api/auth/logout").header(header::COOKIE, &cookie);
            if let Some(csrf) = csrf {
                req = req.header(session::CSRF_HEADER, csrf);
            }
            req.body(Body::empty()).unwrap()
        };
        let (status, _, _) = send(&app, logout(None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _, _) = send(&app, logout(Some(&csrf))).await;
        assert_eq!(status, StatusCode::OK);

        let (status, _, _) = send(&app, me()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn remember_me_decides_how_long_a_login_lasts() {
        let (app, store) = app().await;
        let login = |remember: bool| {
            Request::post("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "username": "alice", "password": "correct horse battery", "remember": remember })
                        .to_string(),
                ))
                .unwrap()
        };
        let lasts = |headers: &axum::http::HeaderMap| {
            let set_cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap().to_owned();
            let token = set_cookie
                .split(';')
                .next()
                .unwrap()
                .split_once('=')
                .unwrap()
                .1
                .to_owned();
            (set_cookie, crate::auth::token_hash(&token))
        };
        let now = stithy_core::now_unix();

        // Remembered: a cookie that outlives the browser, and the configured lifetime.
        let (status, headers, _) = send(&app, login(true)).await;
        assert_eq!(status, StatusCode::OK);
        let (cookie, hash) = lasts(&headers);
        assert!(cookie.contains("Max-Age="), "{cookie}");
        let (session, _) = store.auth_sessions().find_valid(&hash, now).await.unwrap().unwrap();
        assert!(session.remember && session.expires_at - now > 13 * 86_400);

        // Not remembered: a browser-session cookie, and half a day at most.
        let (status, headers, _) = send(&app, login(false)).await;
        assert_eq!(status, StatusCode::OK);
        let (cookie, hash) = lasts(&headers);
        assert!(!cookie.contains("Max-Age") && !cookie.contains("Expires"), "{cookie}");
        let (session, _) = store.auth_sessions().find_valid(&hash, now).await.unwrap().unwrap();
        // (A second may pass between taking `now` and logging in.)
        assert!(!session.remember && session.expires_at - now <= 12 * 3600 + 60);
    }

    #[tokio::test]
    async fn login_is_rate_limited() {
        let (app, _) = app().await;
        for _ in 0..10 {
            send(&app, login_req("wrong password", None)).await;
        }
        let (status, _, _) = send(&app, login_req("correct horse battery", None)).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn spa_fallback_and_api_404() {
        let (app, _) = app().await;
        let res = app
            .clone()
            .oneshot(Request::get("/board/x").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            res.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        let (status, _, _) = send(&app, Request::get("/api/nope").body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn push_routes_need_login_and_csrf() {
        let (app, _) = app().await;
        let (status, _, _) = send(&app, Request::get("/api/push/key").body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let alice = login_as(&app, "alice", "correct horse battery").await;
        let (status, body) = call(&app, &alice, "GET", "/api/push/key", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["public_key"].as_str().unwrap().len(), 87);

        let no_csrf = Request::post("/api/push/test")
            .header(header::COOKIE, &alice.cookie)
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&app, no_csrf).await.0, StatusCode::FORBIDDEN);
        // Nothing subscribed yet.
        assert_eq!(
            call(&app, &alice, "POST", "/api/push/test", None).await.0,
            StatusCode::CONFLICT
        );

        // Only push services are accepted as endpoints.
        let sub = |endpoint: &str| {
            serde_json::json!({
                "endpoint": endpoint,
                "keys": {
                    "p256dh": "BLn9b-VR0ca83knDNZ32dCHGyjJp-1riX9ZTN40MqV8K_LpQmLqxC_DoHvqvFXO_nGdAB4W9dogZb_sM-uV4JbY",
                    "auth": "_ordMnz7uTCmrpBTeUV4Bw"
                }
            })
        };
        let (status, _) = call(
            &app,
            &alice,
            "POST",
            "/api/push/subscriptions",
            Some(sub("http://127.0.0.1:1/x")),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let endpoint = "https://fcm.googleapis.com/fcm/send/abc";
        let (status, _) = call(&app, &alice, "POST", "/api/push/subscriptions", Some(sub(endpoint))).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let gone = serde_json::json!({ "endpoint": endpoint });
        let (status, _) = call(&app, &alice, "DELETE", "/api/push/subscriptions", Some(gone.clone())).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = call(&app, &alice, "DELETE", "/api/push/subscriptions", Some(gone)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
