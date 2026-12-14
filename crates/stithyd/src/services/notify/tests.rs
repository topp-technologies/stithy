use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use stithy_core::{HarnessId as HarnessKind, Question, TaskQuestion, UserId, Workflow, WorkflowProposal, WorktreeId};

use super::*;
use crate::services::email::FakeMailer;
use crate::services::workflow::tests::{HarnessId, setup};

struct Notify {
    notify: NotifyService,
    mailer: Arc<FakeMailer>,
}

fn service(h: &HarnessId) -> Notify {
    let projects = ProjectService::new(h.store.clone(), h.bus.clone(), Vec::new());
    let assistant = AssistantService::new(
        h.store.clone(),
        h.bus.clone(),
        h.sessions.clone(),
        projects.clone(),
        h.tasks.clone(),
        h.engine.clone(),
        Duration::from_secs(2),
    );
    let dir = tempfile::tempdir().unwrap().keep();
    let push = PushService::new(h.store.clone(), &dir.join("vapid.key"), None, true).unwrap();
    let mailer = Arc::new(FakeMailer::default());
    let notify = NotifyService::new(
        h.store.clone(),
        h.bus.clone(),
        projects,
        h.tasks.clone(),
        h.sessions.clone(),
        assistant,
        push,
        Some(mailer.clone()),
        Presence::new(),
        Some("https://stithy.example/"),
    );
    notify.spawn();
    Notify { notify, mailer }
}

/// Email on, sent as soon as the next look comes.
async fn emailed(n: &Notify, user: UserId, delay_min: u32) {
    let prefs = NotificationPrefs {
        email: true,
        delay_min,
        ..NotificationPrefs::default()
    };
    n.notify
        .set_prefs(user, prefs, Some("ada@example.com".into()))
        .await
        .unwrap();
}

async fn queued(h: &HarnessId, n: usize) -> Vec<String> {
    for _ in 0..200 {
        let keys = h.store.emails().queued(h.user.id).await.unwrap();
        if keys.len() == n {
            return keys;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!(
        "never {n} queued: {:?}",
        h.store.emails().queued(h.user.id).await.unwrap()
    );
}

/// Waits until `n` needs were noted as waiting, then a little longer: the
/// notifier reads the prefs just after noting one. Moves are handled in the
/// background, so a fixed pause alone loses the race under load.
async fn handled(h: &HarnessId, n: usize) {
    for _ in 0..200 {
        if h.store.waiting_needs().due(i64::MAX).await.unwrap().len() >= n {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
}

fn sent(n: &Notify) -> Vec<crate::services::email::Mail> {
    n.mailer.sent.lock().unwrap().clone()
}

/// A minute on: what's due with a delay of 0 or 1 is.
fn later() -> i64 {
    now_unix() + 61
}

#[tokio::test]
async fn a_persons_step_is_emailed_once_unless_dealt_with() {
    let h = setup().await;
    let n = service(&h);
    h.tasks
        .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
        .await
        .unwrap();
    emailed(&n, h.user.id, 1).await;
    let a = h
        .tasks
        .create(&h.project, "Add login", "", &[], None, "t")
        .await
        .unwrap();
    let b = h
        .tasks
        .create(&h.project, "Fix logout", "", &[], None, "t")
        .await
        .unwrap();

    // Not a person's step: nothing.
    h.engine.move_task(a.id, "done", None, "user:u").await.unwrap();
    h.engine.move_task(a.id, "backlog", None, "user:u").await.unwrap();
    // Moved there by you: you know.
    h.engine.move_task(a.id, "plan_review", None, "user:u").await.unwrap();
    h.engine.move_task(a.id, "backlog", None, "user:u").await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(h.store.emails().queued(h.user.id).await.unwrap().is_empty());

    h.engine.move_task(a.id, "plan_review", None, "user:eve").await.unwrap();
    h.engine.move_task(b.id, "plan_review", None, "user:eve").await.unwrap();
    let keys = queued(&h, 2).await;
    assert_eq!(keys[0], format!("step:{}:plan_review", a.id));
    // Not due yet.
    assert_eq!(n.notify.send_due(now_unix()).await.unwrap(), 0);

    // #2 was dealt with before it was due; #1 still waits: one email, about #1.
    h.engine.move_task(b.id, "done", None, "user:u").await.unwrap();
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 1);
    let mails = sent(&n);
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, "ada@example.com");
    assert_eq!(mails[0].subject, "#1 waits for you: Plan review");
    assert!(
        mails[0]
            .text
            .contains(&format!("https://stithy.example/p/{}/tasks/{}", h.project.id, a.id)),
        "{}",
        mails[0].text
    );
    assert!(h.store.emails().queued(h.user.id).await.unwrap().is_empty());
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 0, "once");
}

#[tokio::test]
async fn an_assigned_task_tells_its_assignee_alone() {
    let h = setup().await;
    let n = service(&h);
    h.tasks
        .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
        .await
        .unwrap();
    let eve = h
        .store
        .users()
        .create(&stithy_core::Username::parse("eve").unwrap(), "h", false)
        .await
        .unwrap();
    h.store
        .members()
        .set(h.project.id, eve.id, stithy_core::ProjectRole::Member)
        .await
        .unwrap();
    emailed(&n, h.user.id, 1).await;
    emailed(&n, eve.id, 1).await;
    let a = h
        .tasks
        .create(&h.project, "Add login", "", &[], None, "t")
        .await
        .unwrap();
    let b = h
        .tasks
        .create(&h.project, "Fix logout", "", &[], None, "t")
        .await
        .unwrap();
    h.tasks.assign(&a, Some(&eve), "user:u").await.unwrap();
    assert_eq!(h.tasks.get(a.id).await.unwrap().assignee_id, Some(eve.id));

    // #1 is Eve's: she alone hears of it; #2 is nobody's: both do.
    h.engine.move_task(a.id, "plan_review", None, "user:zed").await.unwrap();
    h.engine.move_task(b.id, "plan_review", None, "user:zed").await.unwrap();
    let mine = queued(&h, 1).await;
    assert_eq!(mine, [format!("step:{}:plan_review", b.id)]);
    let mut hers = Vec::new();
    for _ in 0..200 {
        hers = h.store.emails().queued(eve.id).await.unwrap();
        if hers.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    hers.sort();
    let mut want = vec![
        format!("step:{}:plan_review", a.id),
        format!("step:{}:plan_review", b.id),
    ];
    want.sort();
    assert_eq!(hers, want);

    // Out of the project, her tasks are nobody's.
    let projects = ProjectService::new(h.store.clone(), h.bus.clone(), Vec::new());
    projects.remove_member(&h.project, eve.id).await.unwrap();
    assert_eq!(h.tasks.get(a.id).await.unwrap().assignee_id, None);
    let events = h.tasks.events(a.id).await.unwrap();
    assert!(events.iter().any(|e| e.message == "Assigned to eve"), "{events:?}");
}

#[tokio::test]
async fn needs_go_out_together_and_wait_while_you_look() {
    let h = setup().await;
    let n = service(&h);
    h.tasks
        .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
        .await
        .unwrap();
    emailed(&n, h.user.id, 0).await;
    let a = h
        .tasks
        .create(&h.project, "Add login", "", &[], None, "t")
        .await
        .unwrap();
    h.engine.move_task(a.id, "plan_review", None, "user:eve").await.unwrap();

    // A question on the task, and a proposed workflow change.
    let question = TaskQuestion {
        questions: vec![Question {
            question: "Passwords or OAuth?".into(),
            header: None,
            description: None,
            options: vec![],
            recommended: None,
            multi_select: false,
        }],
        session_id: None,
    };
    h.tasks
        .set_question(&a, Some(&question), "asks".into(), "agent:#1", None)
        .await
        .unwrap();
    let proposal = WorkflowProposal {
        workflow_id: None,
        new: false,
        workflow: Workflow::simple(),
        summary: "A stage for your review".into(),
        changes: vec![stithy_core::ProposedChange {
            what: "A review stage".into(),
            why: "People sent work back".into(),
            tasks: vec![],
        }],
        session_id: None,
        plugin: None,
        created_at: now_unix(),
    };
    h.store
        .projects()
        .set_workflow_proposal(h.project.id, Some(&proposal))
        .await
        .unwrap();
    h.bus.publish(Event::AssistantChanged {
        project_id: h.project.id,
    });
    queued(&h, 3).await;

    // While a page is in front of you, it waits.
    let mut page = n.notify.presence().page(h.user.id);
    page.set_visible(true);
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 0);
    page.set_visible(false);
    // Put off by the delay (at least a minute).
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 0);
    assert_eq!(n.notify.send_due(later() + 61).await.unwrap(), 1);
    let mail = &sent(&n)[0];
    assert_eq!(mail.subject, "3 things wait for you in Stithy");
    for part in [
        "#1 waits for you: Plan review",
        "#1 has a question for you",
        "The assistant proposes a workflow change",
        "A stage for your review",
    ] {
        assert!(mail.text.contains(part), "{part} in {}", mail.text);
    }
    assert!(
        !mail.text.contains("Passwords or OAuth"),
        "the question's words stay out"
    );
}

#[tokio::test]
async fn what_you_turned_off_isnt_sent_and_the_queue_outlives_a_restart() {
    let h = setup().await;
    let n = service(&h);
    h.tasks
        .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
        .await
        .unwrap();
    let mut prefs = NotificationPrefs {
        email: true,
        delay_min: 0,
        ..NotificationPrefs::default()
    };
    prefs.kinds.persons_step = false;
    n.notify
        .set_prefs(h.user.id, prefs.clone(), Some("ada@example.com".into()))
        .await
        .unwrap();
    let a = h
        .tasks
        .create(&h.project, "Add login", "", &[], None, "t")
        .await
        .unwrap();
    h.engine.move_task(a.id, "plan_review", None, "user:eve").await.unwrap();
    handled(&h, 1).await;
    assert!(h.store.emails().queued(h.user.id).await.unwrap().is_empty());

    // Email needs an address; turning email off empties the queue.
    prefs.kinds.persons_step = true;
    assert!(n.notify.set_prefs(h.user.id, prefs.clone(), None).await.is_err());
    assert!(
        n.notify
            .set_prefs(h.user.id, prefs.clone(), Some("not an address".into()))
            .await
            .is_err()
    );
    n.notify
        .set_prefs(h.user.id, prefs.clone(), Some("ada@example.com".into()))
        .await
        .unwrap();
    let b = h
        .tasks
        .create(&h.project, "Fix logout", "", &[], None, "t")
        .await
        .unwrap();
    h.engine.move_task(b.id, "plan_review", None, "user:eve").await.unwrap();
    queued(&h, 1).await;

    // A relay that's down: tried again later.
    n.mailer.fail.store(true, Ordering::SeqCst);
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 0);
    n.mailer.fail.store(false, Ordering::SeqCst);
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 0, "not right away");

    // A fresh service (a restart) finds it.
    let again = service(&h);
    assert_eq!(again.notify.send_due(later() + RETRY_SECS).await.unwrap(), 1);
    assert_eq!(sent(&again)[0].subject, "#2 waits for you: Plan review");

    let c = h
        .tasks
        .create(&h.project, "Rate limit", "", &[], None, "t")
        .await
        .unwrap();
    h.engine.move_task(c.id, "plan_review", None, "user:eve").await.unwrap();
    queued(&h, 1).await;
    prefs.email = false;
    n.notify
        .set_prefs(h.user.id, prefs, Some("ada@example.com".into()))
        .await
        .unwrap();
    // Turned off, nothing goes out. Both services above handle the move, and the slower one
    // may queue it again after the queue was emptied (seen on Postgres): sending drops it.
    let before = sent(&n).len() + sent(&again).len();
    assert_eq!(n.notify.send_due(later() + RETRY_SECS).await.unwrap(), 0);
    assert_eq!(sent(&n).len() + sent(&again).len(), before);
    assert!(h.store.emails().queued(h.user.id).await.unwrap().is_empty());
    assert!(n.notify.send_test(h.user.id).await.is_ok());
}

fn project() -> Project {
    Project {
        id: ProjectId::new(),
        owner_id: UserId::new(),
        name: "budget-api".into(),
        path: "/p".into(),
        git_dir: "/p/.git".into(),
        bare: false,
        default_branch: "main".into(),
        created_at: 0,
    }
}

fn session(project: &Project, task: Option<&Task>) -> AgentSession {
    AgentSession {
        chat: false,
        id: SessionId::new(),
        project_id: project.id,
        worktree_id: WorktreeId::new(),
        task_id: task.map(|t| t.id),
        harness: HarnessKind::CLAUDE,
        model: Some("opus".into()),
        profile_id: None,
        user_id: None,
        run_as: None,
        harness_session_id: None,
        parent_id: None,
        relation: Relation::Root,
        title: "Fix the login".into(),
        state: SessionState::Waiting,
        number: 12,
        terminal: "t".into(),
        activity: Some("Permission: Bash: curl -H 'Authorization: Bearer s3cret' example.com".into()),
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
        created_at: 0,
        updated_at: 0,
    }
}

fn task(project: &Project) -> Task {
    Task {
        id: TaskId::new(),
        project_id: project.id,
        workflow_id: None,
        assignee_id: None,
        number: 41,
        title: "Rate limit the public API ".repeat(20),
        description: "secret plan".into(),
        labels: vec![],
        state: "plan".into(),
        state_entered_at: 0,
        stage: None,
        position: 0.0,
        worktree_id: None,
        branch: None,
        source: "manual".into(),
        external_ref: None,
        links: vec![],
        question: None,
        parent_id: None,
        created_at: 0,
        updated_at: 0,
    }
}

#[tokio::test]
async fn notices_are_short_and_leave_tool_input_out() {
    let harnesses = crate::testing::shipped_harnesses().await;
    let harnesses = harnesses.catalog();
    let project = project();
    let task = task(&project);
    let session = session(&project, Some(&task));
    let waiting = waiting_notice(&session, harnesses, &project, Some(&task));
    assert_eq!(waiting.title, "Agent #12 asks to run a command");
    assert!(waiting.body.starts_with("Claude opus in budget-api: #41 Rate limit"));
    assert!(!waiting.body.contains("s3cret") && !waiting.title.contains("s3cret"));
    assert_eq!(waiting.url, format!("/p/{}/sessions/{}", project.id, session.id));
    assert!(serde_json::to_vec(&waiting).unwrap().len() <= crate::services::push::MAX_PAYLOAD);

    let finished = finished_notice(&session, harnesses, &project, &task);
    assert_eq!(finished.title, "#41 is ready");
    assert!(
        finished
            .body
            .ends_with("· agent #12 (Claude opus) finished in budget-api")
    );
    assert_eq!(finished.tag, waiting.tag);
    assert_eq!(finished.url, format!("/p/{}/tasks/{}", project.id, task.id));
    assert!(!serde_json::to_string(&finished).unwrap().contains("secret plan"));

    let mut plain = session.clone();
    plain.activity = Some("Needs your input".into());
    assert_eq!(
        waiting_notice(&plain, harnesses, &project, None).title,
        "Agent #12 needs you"
    );
    assert!(
        waiting_notice(&plain, harnesses, &project, None)
            .body
            .ends_with(": Fix the login")
    );
    assert_eq!(
        asks_for(Some("Permission: Edit: src/a.rs")).as_deref(),
        Some("edit files")
    );
    assert_eq!(asks_for(Some("Permission: a tool")).as_deref(), Some("use a tool"));
}

#[test]
fn sessions_need_you_when_waiting_quiet_or_done_with_a_task() {
    let project = project();
    let task = task(&project);
    let mut s = session(&project, Some(&task));
    let kind = |s: &AgentSession, from| session_need(s, from).map(|n| n.kind());
    assert_eq!(kind(&s, SessionState::Working), Some(NeedKind::AgentAsks));
    assert_eq!(kind(&s, SessionState::Waiting), None);
    s.state = SessionState::Idle;
    assert_eq!(kind(&s, SessionState::Working), Some(NeedKind::TaskReady));
    assert_eq!(kind(&s, SessionState::Starting), None);
    s.relation = Relation::Spawned;
    assert_eq!(kind(&s, SessionState::Working), None);
    s.relation = Relation::Root;
    s.task_id = None;
    assert_eq!(kind(&s, SessionState::Working), None);
    s.state = SessionState::Working;
    assert_eq!(kind(&s, SessionState::Working), None);
    s.quiet_since = Some(1);
    assert_eq!(kind(&s, SessionState::Working), Some(NeedKind::AgentQuiet));
    assert_eq!(kind(&s, SessionState::Idle), None);
}

#[tokio::test]
async fn the_same_need_is_announced_once_a_minute() {
    let h = setup().await;
    let n = service(&h);
    assert!(n.notify.first_in_a_while("asks:1"));
    assert!(!n.notify.first_in_a_while("asks:1"));
    assert!(n.notify.first_in_a_while("ready:1"));
}

#[tokio::test]
async fn a_hold_refuses_agents_and_a_plugins_need_goes_as_the_cores() {
    let h = setup().await;
    let n = service(&h);
    emailed(&n, h.user.id, 1).await;
    let task = h
        .tasks
        .create(&h.project, "Add login", "", &[], None, "t")
        .await
        .unwrap();
    // A plugin (Budgets) holds the project's agents.
    h.store
        .holds()
        .set(&stithy_store::Hold {
            plugin: "budgets".into(),
            key: "month".into(),
            project_id: Some(h.project.id),
            task_id: None,
            user_id: None,
            reason: "The project reached this month's budget ($5.02 of $5.00).".into(),
            action: None,
            set_at: now_unix(),
        })
        .await
        .unwrap();

    // Agents don't start, with the reason.
    let projects = ProjectService::new(h.store.clone(), h.bus.clone(), Vec::new());
    let assistant = AssistantService::new(
        h.store.clone(),
        h.bus.clone(),
        h.sessions.clone(),
        projects,
        h.tasks.clone(),
        h.engine.clone(),
        Duration::from_secs(2),
    );
    let refused = assistant
        .start(&h.user, &h.project, Some("hi".into()), Vec::new())
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("reached this month's budget"), "{refused}");

    // Its need names no one: those Stithy's own needs go to hear of it, by email too.
    let need = |key: &str, task_id| Need::FromPlugin {
        project_id: h.project.id,
        plugin: "budgets".into(),
        key: key.into(),
        title: "#1 paused: budget reached".into(),
        text: "$5.02 of $5.00".into(),
        link: format!("/p/{}/t/1", h.project.id),
        task_id,
        to: Vec::new(),
    };
    assert_eq!(
        n.notify.recipients(&need("task", Some(task.id))).await.unwrap(),
        [h.user.id]
    );
    n.notify.raise(need("task", Some(task.id))).await.unwrap();
    queued(&h, 1).await;
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 1);
    assert_eq!(sent(&n)[0].subject, "#1 paused: budget reached");

    // Resolved before it was due: no email.
    n.notify.raise(need("month", None)).await.unwrap();
    queued(&h, 1).await;
    n.notify.resolve_from_plugin("budgets", "month").await.unwrap();
    assert_eq!(n.notify.send_due(later()).await.unwrap(), 0);
}

#[tokio::test]
async fn a_project_heard_about_less_tells_less() {
    let h = setup().await;
    let n = service(&h);
    h.tasks
        .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
        .await
        .unwrap();
    emailed(&n, h.user.id, 1).await;
    let set = async |choice: ProjectNotify| {
        let mut prefs = n.notify.prefs(h.user.id).await.unwrap();
        prefs.projects.insert(h.project.id, choice);
        n.notify
            .set_prefs(h.user.id, prefs, Some("ada@example.com".into()))
            .await
            .unwrap();
    };
    let a = h
        .tasks
        .create(&h.project, "Add login", "", &[], None, "t")
        .await
        .unwrap();

    // Nothing: not even what waits for you is queued, but it's kept for escalation.
    set(ProjectNotify::Nothing).await;
    h.engine.move_task(a.id, "plan_review", None, "user:eve").await.unwrap();
    handled(&h, 1).await;
    assert!(h.store.emails().queued(h.user.id).await.unwrap().is_empty());
    let waiting = h.store.waiting_needs().due(now_unix()).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].key, format!("step:{}:plan_review", a.id));

    // Only mine: an unassigned task isn't; once it's yours, it is.
    set(ProjectNotify::Mine).await;
    let b = h
        .tasks
        .create(&h.project, "Fix logout", "", &[], None, "t")
        .await
        .unwrap();
    h.engine.move_task(b.id, "plan_review", None, "user:eve").await.unwrap();
    handled(&h, 2).await;
    assert!(h.store.emails().queued(h.user.id).await.unwrap().is_empty());
    let c = h.tasks.create(&h.project, "Mine", "", &[], None, "t").await.unwrap();
    h.store
        .tasks()
        .set_assignee(c.id, Some(h.user.id), now_unix())
        .await
        .unwrap();
    h.engine.move_task(c.id, "plan_review", None, "user:eve").await.unwrap();
    let keys = queued(&h, 1).await;
    assert_eq!(keys[0], format!("step:{}:plan_review", c.id));
}
