//! Budgets, the plugin that comes with Stithy (`plugins/budgets`), in the
//! daemon: from what agents use it tells at 80% and at a limit, and pauses
//! agents (a hold) until a task is allowed more, the limit is raised or the
//! month turns.

use std::time::Duration;

use axum::Router;
use serde_json::{Value, json};
use stithy_core::{AgentSession, Event, HarnessId, ProjectId, Relation, SessionId, SessionState, TaskId, TokenUsage};
use stithy_store::{Store, UsageRow};

use crate::http::AppState;
use crate::testing::*;

struct Fixture {
    app: Router,
    store: Store,
    state: AppState,
    alice: Client,
    project: ProjectId,
    worktree: String,
    task: TaskId,
}

async fn fixture() -> Fixture {
    let (app, store, state) = app_and_state().await;
    // What `serve` starts: the core's events for plugins.
    crate::http::spawn_plugin_events(&state);
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let project: ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
    let (_, worktrees) = call(&app, &alice, "GET", &format!("/api/projects/{project}/worktrees"), None).await;
    let (_, task) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/projects/{project}/tasks"),
        Some(json!({ "title": "Costly task" })),
    )
    .await;
    Fixture {
        app,
        store,
        state,
        alice,
        project,
        worktree: worktrees[0]["id"].as_str().unwrap().to_owned(),
        task: serde_json::from_value(task["id"].clone()).unwrap(),
    }
}

impl Fixture {
    /// A call of one of its views, as Alice (who owns the project).
    async fn view(&self, view: &str, name: &str, args: Value) -> Value {
        let (status, body) = call(
            &self.app,
            &self.alice,
            "POST",
            "/api/plugins/budgets/call",
            Some(json!({ "project": self.project, "task": self.task, "view": view, "name": name, "args": args })),
        )
        .await;
        assert!(status.is_success(), "{status}: {body}");
        body
    }

    async fn limits(&self, month: Option<f64>, task: Option<f64>, pause: bool) -> Value {
        self.view(
            "settings",
            "save",
            json!({ "month_usd": month, "task_usd": task, "pause": pause }),
        )
        .await
    }

    /// A session that looks like it runs (its terminal doesn't exist).
    async fn running(&self, task: Option<TaskId>) -> AgentSession {
        let now = stithy_core::now_unix();
        let session = AgentSession {
            chat: false,
            id: SessionId::new(),
            project_id: self.project,
            worktree_id: serde_json::from_value(json!(self.worktree)).unwrap(),
            task_id: task,
            harness: HarnessId::CLAUDE,
            model: None,
            profile_id: None,
            user_id: None,
            run_as: None,
            harness_session_id: None,
            parent_id: None,
            relation: Relation::Root,
            title: "s".into(),
            state: SessionState::Working,
            number: 0,
            terminal: format!("stithy-none-{}", SessionId::new()),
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
        self.store.sessions().create(&session, "hook").await.unwrap()
    }

    /// `usd` spent by a session, now, as a reading would record it.
    async fn spend(&self, session: &AgentSession, usd: f64) {
        self.store
            .usage()
            .add(&UsageRow {
                user_id: session.user_id,
                project_id: self.project,
                task_id: session.task_id,
                session_id: session.id,
                place: None,
                model: "claude-haiku-5-5".into(),
                usage: TokenUsage {
                    input: 1000,
                    cost_usd: usd,
                    ..TokenUsage::default()
                },
                at: stithy_core::now_unix(),
            })
            .await
            .unwrap();
        self.state.bus().publish(Event::UsageRecorded {
            project_id: self.project,
            task_id: session.task_id,
            session_id: session.id,
        });
    }

    async fn state_of(&self, session: &AgentSession) -> SessionState {
        self.store.sessions().get(session.id).await.unwrap().unwrap().state
    }

    /// Whether its need of `key` waits for people.
    async fn told(&self, key: &str) -> bool {
        self.store
            .waiting_needs()
            .has(&format!("from-plugin:budgets:{key}"))
            .await
            .unwrap()
    }

    async fn holds(&self) -> Vec<String> {
        let holds = self.store.holds().list().await.unwrap();
        holds
            .into_iter()
            .filter(|h| h.plugin == "budgets")
            .map(|h| h.key)
            .collect()
    }
}

/// Waits for the plugin to get to `what`.
async fn until<F: AsyncFn() -> bool>(what: &str, done: F) {
    for _ in 0..250 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn a_task_pauses_at_its_limit_until_allowed_more() {
    let f = fixture().await;
    let saved = f.limits(None, Some(1.0), true).await;
    assert_eq!(
        (saved["task_usd"].clone(), saved["can_manage"].clone()),
        (json!(1.0), json!(true))
    );
    let agent = f.running(Some(f.task)).await;
    let other = f.running(None).await;
    let key = format!("task:{}", f.task);

    // 80%: told, nothing stops.
    f.spend(&agent, 0.85).await;
    until("the warning", async || f.told(&key).await).await;
    assert_eq!(f.state_of(&agent).await, SessionState::Working);

    // The limit: its agents stop and new ones are refused; others go on.
    f.spend(&agent, 0.2).await;
    until("the stop", async || f.state_of(&agent).await == SessionState::Exited).await;
    // Kept to go on, and noted on the task (after it stopped).
    until("the note", async || {
        let (_, events) = call(&f.app, &f.alice, "GET", &format!("/api/tasks/{}/events", f.task), None).await;
        events.to_string().contains("paused: #1 reached its budget")
    })
    .await;
    assert_eq!(f.state_of(&other).await, SessionState::Working);
    assert_eq!(f.holds().await, std::slice::from_ref(&key));
    let refused = f
        .state
        .sessions()
        .check_usage(f.project, Some(f.task), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("#1 reached its budget ($1.05 of $1.00)"), "{refused}");
    f.state.sessions().check_usage(f.project, None, None).await.unwrap();
    let (_, holds) = call(&f.app, &f.alice, "GET", &format!("/api/tasks/{}/holds", f.task), None).await;
    assert_eq!(holds[0]["action"], json!({"label": "Allow more", "view": "allow"}));
    let budget = f.view("task", "task", json!({})).await;
    assert_eq!(
        (budget["paused"].clone(), budget["limit_usd"].clone()),
        (json!(true), json!(1.0))
    );

    // Allowing more lets it run again.
    let budget = f
        .view("allow", "allow", json!({ "task": f.task, "limit_usd": 2.0 }))
        .await;
    assert_eq!(
        (budget["paused"].clone(), budget["own_limit"].clone()),
        (json!(false), json!(true))
    );
    assert!(f.holds().await.is_empty());
    f.state
        .sessions()
        .check_usage(f.project, Some(f.task), None)
        .await
        .unwrap();
    assert!(!f.told(&key).await, "under its limit again: nothing to tell");
    // Going on takes it off the list (here it can't resume: it never
    // reported a conversation).
    crate::services::holds::go_on(&f.state).await.unwrap();
    assert!(f.store.held_stops().list().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_month_limit_stops_every_agent_until_raised() {
    let f = fixture().await;
    f.limits(Some(1.0), None, true).await;
    let agent = f.running(Some(f.task)).await;
    let assistant = f.running(None).await;
    f.spend(&assistant, 1.5).await;
    until("the stops", async || {
        f.state_of(&agent).await == SessionState::Exited && f.state_of(&assistant).await == SessionState::Exited
    })
    .await;
    // Nothing starts, the assistant neither.
    let (status, refused) = call(
        &f.app,
        &f.alice,
        "POST",
        &format!("/api/projects/{}/sessions", f.project),
        Some(json!({ "worktree_id": f.worktree, "harness": "claude" })),
    )
    .await;
    assert_eq!(status.as_u16(), 403, "{refused}");
    assert!(refused.to_string().contains("reached this month's budget"), "{refused}");
    let view = f.view("settings", "project", json!({})).await;
    assert_eq!(view["paused"], true);
    assert!((view["month_spent_usd"].as_f64().unwrap() - 1.5).abs() < 1e-9);
    assert!(f.told(&format!("month:{}", f.project)).await);
    // Raising the limit lifts it.
    f.limits(Some(5.0), None, true).await;
    f.state
        .sessions()
        .check_usage(f.project, Some(f.task), None)
        .await
        .unwrap();
    assert!(f.holds().await.is_empty());
}

#[tokio::test]
async fn without_pause_it_only_tells_and_turned_off_it_holds_nothing() {
    let f = fixture().await;
    f.limits(Some(1.0), Some(1.0), false).await;
    let agent = f.running(Some(f.task)).await;
    f.spend(&agent, 3.0).await;
    until("the notices", async || {
        f.told(&format!("task:{}", f.task)).await && f.told(&format!("month:{}", f.project)).await
    })
    .await;
    assert_eq!(f.state_of(&agent).await, SessionState::Working);
    assert!(f.holds().await.is_empty());

    // Paused now, then the plugin turned off: nothing holds the agents.
    f.limits(Some(1.0), Some(1.0), true).await;
    assert_eq!(f.holds().await.len(), 2);
    f.state.plugins().set_enabled("budgets", false).await.unwrap();
    assert!(f.holds().await.is_empty());
    f.state
        .sessions()
        .check_usage(f.project, Some(f.task), None)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_limit_is_an_amount_above_nothing() {
    let f = fixture().await;
    let (status, body) = call(
        &f.app,
        &f.alice,
        "POST",
        "/api/plugins/budgets/call",
        Some(json!({ "project": f.project, "view": "settings", "name": "save", "args": { "month_usd": 0.0 } })),
    )
    .await;
    assert_eq!(status.as_u16(), 422, "{body}");
    assert!(body["message"].as_str().unwrap().contains("must be above $0"), "{body}");
}
