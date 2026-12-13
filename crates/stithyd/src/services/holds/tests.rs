//! Holds: what they refuse, stop and note, and agents going on once they go.

use axum::Router;
use axum::http::StatusCode;
use serde_json::json;
use stithy_core::{AgentSession, HarnessId, ProjectId, Relation, SessionId, SessionState, TaskId, UserId};
use stithy_store::Store;

use super::*;

use crate::http::AppState;
use crate::services::ServiceError;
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
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (status, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id: ProjectId = serde_json::from_value(project["id"].clone()).unwrap();
    let (_, worktrees) = call(
        &app,
        &alice,
        "GET",
        &format!("/api/projects/{project_id}/worktrees"),
        None,
    )
    .await;
    let (status, task) = call(
        &app,
        &alice,
        "POST",
        &format!("/api/projects/{project_id}/tasks"),
        Some(json!({ "title": "Held task" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    Fixture {
        app,
        store,
        state,
        alice,
        project: project_id,
        worktree: worktrees[0]["id"].as_str().unwrap().to_owned(),
        task: serde_json::from_value(task["id"].clone()).unwrap(),
    }
}

impl Fixture {
    /// A session that looks like it runs (its terminal doesn't exist).
    async fn running(&self, task: Option<TaskId>) -> AgentSession {
        self.running_for(task, None).await
    }

    /// A running session of `user`'s.
    async fn running_for(&self, task: Option<TaskId>, user: Option<UserId>) -> AgentSession {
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
            user_id: user,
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

    /// What the core lets start now, as a session's start checks it.
    async fn allowed(&self, task: Option<TaskId>) -> Result<(), ServiceError> {
        self.state.sessions().check_usage(self.project, task, None).await
    }

    async fn state_of(&self, session: &AgentSession) -> SessionState {
        self.store.sessions().get(session.id).await.unwrap().unwrap().state
    }
}

impl Fixture {
    fn hold(&self, key: &str, task: Option<TaskId>, user: Option<UserId>) -> Hold {
        Hold {
            plugin: "budgets".into(),
            key: key.into(),
            project_id: Some(self.project),
            task_id: task,
            user_id: user,
            reason: format!("{key} reached its budget."),
            action: Some(HoldAction {
                label: "Allow more".into(),
                view: "allow".into(),
            }),
            set_at: stithy_core::now_unix(),
        }
    }
}

#[tokio::test]
async fn a_task_hold_stops_its_agents_notes_it_and_refuses_new_ones() {
    let f = fixture().await;
    let agent = f.running(Some(f.task)).await;
    let other = f.running(None).await;
    set(&f.state, f.hold("task", Some(f.task), None)).await.unwrap();

    assert_eq!(f.state_of(&agent).await, SessionState::Exited);
    assert_eq!(f.state_of(&other).await, SessionState::Working);
    let stopped = f.store.held_stops().list().await.unwrap();
    assert_eq!(stopped.iter().map(|s| s.0).collect::<Vec<_>>(), [agent.id]);
    let refused = f.allowed(Some(f.task)).await.unwrap_err().to_string();
    assert!(refused.contains("task reached its budget"), "{refused}");
    f.allowed(None).await.unwrap();
    let (_, events) = call(&f.app, &f.alice, "GET", &format!("/api/tasks/{}/events", f.task), None).await;
    assert!(
        events.to_string().contains("paused: task reached its budget"),
        "{events}"
    );

    // The task's page says why, with what to do about it.
    let (status, holds) = call(&f.app, &f.alice, "GET", &format!("/api/tasks/{}/holds", f.task), None).await;
    assert_eq!(status, StatusCode::OK, "{holds}");
    assert_eq!(
        holds,
        json!([{"plugin": "budgets", "reason": "task reached its budget.", "action": {"label": "Allow more", "view": "allow"}}])
    );
    let (_, session) = call(&f.app, &f.alice, "GET", &format!("/api/sessions/{}", agent.id), None).await;
    assert_eq!(session["held"], "task reached its budget.");

    // While it holds, the stopped agent waits.
    go_on(&f.state).await.unwrap();
    assert_eq!(f.store.held_stops().list().await.unwrap().len(), 1);

    // Cleared: it may run again; going on takes it off the list (here it
    // can't resume: it never reported a conversation).
    clear(&f.state, "budgets", "task").await.unwrap();
    f.allowed(Some(f.task)).await.unwrap();
    go_on(&f.state).await.unwrap();
    assert!(f.store.held_stops().list().await.unwrap().is_empty());
    let (_, holds) = call(&f.app, &f.alice, "GET", &format!("/api/tasks/{}/holds", f.task), None).await;
    assert_eq!(holds, json!([]));
}

#[tokio::test]
async fn a_project_hold_stops_every_agent_and_a_persons_only_theirs() {
    let f = fixture().await;
    let alice: UserId = f
        .store
        .users()
        .list()
        .await
        .unwrap()
        .iter()
        .find(|u| u.username.to_string() == "alice")
        .unwrap()
        .id;
    let mine = f.running_for(Some(f.task), Some(alice)).await;
    let nobodys = f.running(None).await;

    set(&f.state, f.hold("person", None, Some(alice))).await.unwrap();
    assert_eq!(f.state_of(&mine).await, SessionState::Exited);
    assert_eq!(f.state_of(&nobodys).await, SessionState::Working);
    assert!(
        f.state
            .sessions()
            .check_usage(f.project, None, Some(alice))
            .await
            .is_err()
    );
    f.allowed(None).await.unwrap();

    set(&f.state, f.hold("month", None, None)).await.unwrap();
    assert_eq!(f.state_of(&nobodys).await, SessionState::Exited);
    // Nothing starts.
    let (status, refused) = call(
        &f.app,
        &f.alice,
        "POST",
        &format!("/api/projects/{}/sessions", f.project),
        Some(json!({ "worktree_id": f.worktree, "harness": "claude" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert!(refused.to_string().contains("reached its budget"), "{refused}");

    // A plugin turned off holds nothing.
    assert_eq!(f.store.holds().clear_all("budgets").await.unwrap(), 2);
    f.allowed(Some(f.task)).await.unwrap();
}

#[test]
fn a_hold_holds_what_it_names() {
    let (p, q) = (ProjectId::new(), ProjectId::new());
    let (t, u) = (TaskId::new(), UserId::new());
    let hold = |project, task, user| Hold {
        plugin: "x".into(),
        key: "k".into(),
        project_id: project,
        task_id: task,
        user_id: user,
        reason: "r".into(),
        action: None,
        set_at: 0,
    };
    assert!(hold(Some(p), None, None).holds(p, Some(t), Some(u)));
    assert!(!hold(Some(p), None, None).holds(q, None, None));
    assert!(hold(None, Some(t), None).holds(p, Some(t), None));
    assert!(!hold(None, Some(t), None).holds(p, None, None));
    assert!(hold(None, None, Some(u)).holds(q, None, Some(u)));
    assert!(!hold(None, None, Some(u)).holds(q, None, None));
    assert!(hold(Some(p), None, Some(u)).holds(p, Some(t), Some(u)));
    assert!(!hold(Some(p), None, Some(u)).holds(q, Some(t), Some(u)));
    assert!(!hold(None, None, None).holds(p, None, None));
}
