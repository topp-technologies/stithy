//! Team budgets (`plugins/budgets`): a person's limit in a
//! project and across projects. At 80% they and who manages it are told;
//! at a limit that pauses, their agents stop (a hold) until it's raised.

use std::time::Duration;

use crate::http::AppState;
use crate::testing::*;
use axum::Router;
use serde_json::{Value, json};
use stithy_core::{AgentSession, Event, HarnessId, ProjectId, Relation, SessionId, SessionState, TokenUsage, UserId};
use stithy_store::{Store, UsageRow};

struct Fixture {
    app: Router,
    store: Store,
    state: AppState,
    alice: Client,
    bob: Client,
    bob_id: UserId,
    project: ProjectId,
    worktree: String,
}

async fn fixture() -> Fixture {
    let (app, store, state) = app_and_state().await;
    crate::http::spawn_plugin_events(&state);
    let alice = login_as(&app, "alice", "correct horse battery").await; // the admin
    let (_, bob) = call(
        &app,
        &alice,
        "POST",
        "/api/users",
        Some(json!({ "username": "bob", "password": "bobs password" })),
    )
    .await;
    let bob_id: UserId = serde_json::from_value(bob["id"].clone()).unwrap();
    let (_, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    let project: ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
    let uri = format!("/api/projects/{project}/members/{bob_id}");
    call(&app, &alice, "PUT", &uri, Some(json!({ "role": "member" }))).await;
    let (_, worktrees) = call(&app, &alice, "GET", &format!("/api/projects/{project}/worktrees"), None).await;
    let bob = login_as(&app, "bob", "bobs password").await;
    Fixture {
        app,
        store,
        state,
        alice,
        bob,
        bob_id,
        project,
        worktree: worktrees[0]["id"].as_str().unwrap().to_owned(),
    }
}

impl Fixture {
    /// A call of one of its views, as `who`; in the project, or (`None`) on its page.
    async fn view(
        &self,
        who: &Client,
        project: Option<ProjectId>,
        view: &str,
        name: &str,
        args: Value,
    ) -> (bool, Value) {
        let (status, body) = call(
            &self.app,
            who,
            "POST",
            "/api/plugins/budgets/call",
            Some(json!({ "project": project, "view": view, "name": name, "args": args })),
        )
        .await;
        (status.is_success(), body)
    }

    /// A session of Bob's that looks like it runs (its terminal doesn't exist).
    async fn running(&self) -> AgentSession {
        let now = stithy_core::now_unix();
        let session = AgentSession {
            chat: false,
            id: SessionId::new(),
            project_id: self.project,
            worktree_id: serde_json::from_value(json!(self.worktree)).unwrap(),
            task_id: None,
            harness: HarnessId::CLAUDE,
            model: None,
            profile_id: None,
            user_id: Some(self.bob_id),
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

    async fn spend(&self, session: &AgentSession, usd: f64) {
        self.store
            .usage()
            .add(&UsageRow {
                user_id: session.user_id,
                project_id: self.project,
                task_id: None,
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
            task_id: None,
            session_id: session.id,
        });
    }

    async fn state_of(&self, session: &AgentSession) -> SessionState {
        self.store.sessions().get(session.id).await.unwrap().unwrap().state
    }

    async fn told(&self, key: &str) -> bool {
        self.store
            .waiting_needs()
            .has(&format!("from-plugin:budgets:{key}"))
            .await
            .unwrap()
    }

    async fn held(&self, key: &str) -> bool {
        let holds = self.store.holds().list().await.unwrap();
        holds.iter().any(|h| h.plugin == "budgets" && h.key == key)
    }
}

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
async fn a_persons_limits_in_a_project_and_across_projects() {
    let f = fixture().await;
    let (p, bob) = (f.project, f.bob_id);
    let member = format!("member:{p}:{bob}");
    let person = format!("person:{bob}");

    // The project's owner sets Bob's limit in it; Bob, a member, can't.
    let limits = json!({ "limits": [{ "person": bob, "name": "Bob", "month_usd": 1.0 }], "pause": true });
    let (ok, _) = f.view(&f.bob, Some(p), "members", "save_members", limits.clone()).await;
    assert!(!ok, "a member doesn't set limits");
    let (ok, saved) = f.view(&f.alice, Some(p), "members", "save_members", limits).await;
    assert!(ok, "{saved}");
    assert_eq!(saved["limits"][0]["month_usd"], json!(1.0));

    // 80%: told, nothing stops.
    let agent = f.running().await;
    f.spend(&agent, 0.85).await;
    until("the warning", async || f.told(&member).await).await;
    assert_eq!(f.state_of(&agent).await, SessionState::Working);

    // The limit: Bob's agents in the project stop, and the paused task's
    // dialog says why; raised, the hold goes.
    f.spend(&agent, 0.3).await;
    until("the hold", async || f.held(&member).await).await;
    until("the stop", async || f.state_of(&agent).await == SessionState::Exited).await;
    let refused = crate::services::holds::check(&f.store, p, None, Some(bob))
        .await
        .unwrap_err();
    assert!(
        refused.contains("bob reached their budget in this project"),
        "{refused}"
    );
    let (_, held) = f.view(&f.alice, Some(p), "limit", "held", json!({})).await;
    assert_eq!(held["held"][0]["person"], json!(bob));
    let (ok, _) = f
        .view(
            &f.alice,
            Some(p),
            "limit",
            "raise_member",
            json!({ "person": bob, "month_usd": 5.0 }),
        )
        .await;
    assert!(ok);
    assert!(!f.held(&member).await);
    crate::services::holds::check(&f.store, p, None, Some(bob))
        .await
        .unwrap();

    // Across projects: only an admin sets it, on the page (no project).
    let across = json!({ "person": bob, "name": "Bob", "month_usd": 2.0, "pause": true });
    let (ok, _) = f.view(&f.bob, None, "people", "save_person", across.clone()).await;
    assert!(!ok, "only admins set a person's limit across projects");
    let (ok, page) = f.view(&f.alice, None, "people", "save_person", across).await;
    assert!(ok, "{page}");
    assert_eq!(page["people"][0]["month_usd"], json!(2.0));

    // $1.15 so far; another $1 reaches it: Bob's agents everywhere stop.
    let again = f.running().await;
    f.spend(&again, 1.0).await;
    until("the hold across projects", async || f.held(&person).await).await;
    until("the stop", async || f.state_of(&again).await == SessionState::Exited).await;
    until("the notice", async || f.told(&person).await).await;

    // Bob sees his own on the page, not the others'.
    let (_, own) = f.view(&f.bob, None, "people", "people", json!({})).await;
    assert_eq!(
        (
            own["admin"].clone(),
            own["own"]["month_usd"].clone(),
            own["own"]["paused"].clone()
        ),
        (json!(false), json!(2.0), json!(true))
    );
    assert_eq!(own["people"], json!([]));

    // Removed: nothing holds him.
    let (ok, _) = f
        .view(
            &f.alice,
            None,
            "people",
            "save_person",
            json!({ "person": bob, "month_usd": null }),
        )
        .await;
    assert!(ok);
    assert!(!f.held(&person).await);
    crate::services::holds::check(&f.store, p, None, Some(bob))
        .await
        .unwrap();
}
