use serde_json::json;

use super::*;
use crate::services::workflow::tests::{HarnessId, setup};
use crate::services::{Origin, ProjectService};

fn service(h: &HarnessId) -> AssistantService {
    let projects = ProjectService::new(h.store.clone(), h.bus.clone(), Vec::new());
    let s = AssistantService::new(
        h.store.clone(),
        h.bus.clone(),
        h.sessions.clone(),
        projects,
        h.tasks.clone(),
        h.engine.clone(),
        Duration::from_millis(10),
    );
    s.spawn();
    s
}

/// The default workflow, and instructions for the project's assistant.
async fn instructed(h: &HarnessId, assistant: &AssistantService) {
    let workflow = Workflow::plan_build_review();
    h.tasks
        .set_default_definition(&h.project, &workflow, "t")
        .await
        .unwrap();
    let settings = AssistantSettings {
        instructions: "Mind the tests.".into(),
        ..AssistantSettings::default()
    };
    assistant.set_settings(&h.user, &h.project, settings).await.unwrap();
}

/// Waits up to 15 s: on a loaded test database (Postgres, every test at once) 4 s weren't always enough.
async fn eventually<T>(what: &str, mut probe: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..750 {
        if let Some(v) = probe().await {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never happened: {what}");
}

async fn worker(h: &HarnessId, task: TaskId) -> AgentSession {
    eventually("the planner starts", async || {
        h.sessions
            .list_for_task(task)
            .await
            .unwrap()
            .into_iter()
            .find(|s| !s.is_task_assistant())
    })
    .await
}

async fn started(h: &HarnessId, title: &str) -> (Task, AgentSession) {
    let task = h.tasks.create(&h.project, title, "", &[], None, "t").await.unwrap();
    h.engine
        .press(task.id, "start", None, None, "user:u", Origin::User)
        .await
        .unwrap();
    let planner = worker(h, task.id).await;
    (h.tasks.get(task.id).await.unwrap(), planner)
}

async fn turn(h: &HarnessId, session: &AgentSession, reply: &str) {
    h.agent_turn(session, reply).await;
}

fn sent(h: &HarnessId) -> String {
    h.host.sent.lock().unwrap().join("\n")
}

/// How the session's terminal was started (it may come a moment after the session).
async fn launched(h: &HarnessId, session: &AgentSession) -> String {
    eventually("the terminal starts", async || {
        h.host
            .created
            .lock()
            .unwrap()
            .iter()
            .find(|(name, _)| *name == session.terminal)
            .map(|(_, args)| args.join(" "))
    })
    .await
}

fn question(text: &str, options: &[&str], recommended: Option<usize>) -> TaskQuestion {
    TaskQuestion::new(vec![Question {
        question: text.into(),
        header: None,
        description: None,
        options: options
            .iter()
            .map(|l| stithy_core::QuestionOption {
                label: (*l).into(),
                description: None,
            })
            .collect(),
        recommended,
        multi_select: false,
    }])
}

fn pick(options: &[usize]) -> QuestionAnswer {
    QuestionAnswer {
        options: options.to_vec(),
        text: None,
    }
}

#[tokio::test]
async fn the_chat_starts_on_a_message_and_resumes_when_parked() {
    let h = setup().await;
    let assistant = service(&h);
    // No parking while it converses: on a busy runner 80 ms idle passed before the answer
    // below reached it. The delay is taken when a turn ends, so it is short for the last one.
    assistant.park_after(Duration::from_secs(60));
    // A task gets its assistant only when the user writes.
    let task = h
        .tasks
        .create(&h.project, "Add login", "", &[], None, "t")
        .await
        .unwrap();
    assert!(assistant.task_view(&task).await.unwrap().session.is_none());
    assert!(assistant.task_message(&task, "  ", Vec::new()).await.is_err());

    let view = assistant
        .task_message(&task, "Where are we?", Vec::new())
        .await
        .unwrap();
    let own = view.session.expect("started");
    assert!(own.is_task_assistant());
    let launch = launched(&h, &own).await;
    assert!(launch.contains("the assistant on task #1"), "{launch}");
    assert!(!launch.contains("Stithy also wakes you"), "{launch}");
    assert!(launch.contains("[Stithy] Task #1 is in Backlog"), "{launch}");
    assert!(launch.contains("The user writes:"), "{launch}");
    assert!(launch.contains("Where are we?"), "{launch}");
    // Claude says it's ready before the first prompt runs: that ends no turn.
    h.hook(
        &own,
        serde_json::json!({"hook_event_name": "SessionStart", "session_id": "h"}),
    )
    .await;
    eventually("idle", async || {
        (h.sessions.get(own.id).await.unwrap().state == SessionState::Idle).then_some(())
    })
    .await;
    // Then the first prompt runs.
    h.hook(
        &own,
        serde_json::json!({"hook_event_name": "UserPromptSubmit", "session_id": "h"}),
    )
    .await;
    eventually("working", async || {
        (h.sessions.get(own.id).await.unwrap().state == SessionState::Working).then_some(())
    })
    .await;

    // Still on its turn: the next message waits for it.
    let view = assistant
        .task_message(&task, "And what's next?", Vec::new())
        .await
        .unwrap();
    assert_eq!(view.queued, 1);
    turn(&h, &own, "In Backlog; nothing started.").await;
    eventually("the queued message goes", async || {
        Some(sent(&h)).filter(|s| s.contains("And what's next?"))
    })
    .await;
    assert_eq!(assistant.task_view(&task).await.unwrap().queued, 0);
    turn(&h, &own, "Start it with Start.").await;

    // Its own question: the user's answer reaches it as their word.
    assistant
        .ask(&own, question("Start it now?", &["Yes", "Later"], None))
        .await
        .unwrap();
    let task = h.tasks.get(task.id).await.unwrap();
    assistant
        .answer(
            &h.user,
            &task,
            Answer {
                answers: vec![pick(&[0])],
            },
        )
        .await
        .unwrap();
    eventually("the answer reaches it", async || {
        Some(sent(&h)).filter(|s| s.contains("The user answered your question “Start it now?”: Yes"))
    })
    .await;
    assistant.park_after(Duration::from_millis(80));
    turn(&h, &own, "Started.").await;

    // Idle a while: parked, and the next message resumes the same conversation.
    eventually("the assistant is parked", async || {
        (!h.sessions.get(own.id).await.unwrap().state.is_running()).then_some(())
    })
    .await;
    let view = assistant.task_message(&task, "Rename it", Vec::new()).await.unwrap();
    assert_eq!(view.session.map(|s| s.id), Some(own.id));
    let resumed = eventually("it resumes", async || {
        h.host
            .created
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(_, args)| args.iter().any(|a| a == "--resume"))
            .map(|(_, args)| args.join(" "))
    })
    .await;
    assert!(resumed.contains("Rename it"), "{resumed}");

    // A new conversation is a new session.
    let fresh = assistant.new_task_conversation(&task).await.unwrap().session.unwrap();
    assert_ne!(fresh.id, own.id);
}

#[tokio::test]
async fn an_agents_questions_go_straight_to_the_user() {
    let h = setup().await;
    let assistant = service(&h);
    instructed(&h, &assistant).await;
    let (_, planner) = started(&h, "Add login").await;
    let task = assistant
        .ask(&planner, question("Which database?", &[], None))
        .await
        .unwrap();
    assert_eq!(task.question.unwrap().session_id, Some(planner.id));
    assert!(
        assistant.task_session(task.id).await.unwrap().is_none(),
        "no assistant started"
    );
    assert!(
        assistant
            .ask(&planner, question("A to E?", &["A", "B", "C", "D", "E"], None))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn claude_codes_own_questions_go_on_the_task() {
    let h = setup().await;
    let assistant = service(&h);
    instructed(&h, &assistant).await;
    let (_, planner) = started(&h, "Monthly report").await;
    let input = json!({"questions": [
        {"question": "Which months?", "header": "Months", "multiSelect": false,
         "options": [{"label": "Every month (Recommended)"}, {"label": "Only months with rows"}]},
        {"question": "Which outputs?", "header": "Outputs", "multiSelect": true,
         "options": [{"label": "Table"}, {"label": "CSV"}, {"label": "Chart"}]}
    ]});
    let (session, questions) = h
        .hook(
            &planner,
            json!({"hook_event_name": "PreToolUse", "tool_name": "AskUserQuestion", "tool_input": input}),
        )
        .await
        .expect("taken over");
    let told = assistant.take_over(&session, questions).await.unwrap().unwrap();
    assert!(told.contains("end your turn now"), "{told}");
    let task = h.tasks.get(planner.task_id.unwrap()).await.unwrap();
    let asked = task.question.clone().unwrap();
    assert_eq!(asked.questions.len(), 2);
    assert_eq!(asked.questions[0].recommended, Some(0));
    assert_eq!(asked.questions[0].options[0].label, "Every month");
    assert!(asked.questions[1].multi_select);

    // Ending its turn asking isn't the plan being ready.
    turn(&h, &planner, "Asked the user.").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.tasks.get(task.id).await.unwrap().state, "planning");

    // A reply for every question (skipped ones empty); one option unless several are allowed.
    let answer = |answers: Vec<QuestionAnswer>| Answer { answers };
    assert!(
        assistant
            .answer(&h.user, &task, answer(vec![pick(&[0])]))
            .await
            .is_err()
    );
    assert!(
        assistant
            .answer(&h.user, &task, answer(vec![pick(&[0, 1]), pick(&[0])]))
            .await
            .is_err()
    );
    let mut heard = h.bus.subscribe();
    let own = QuestionAnswer {
        options: vec![0, 2],
        text: Some("chart as SVG".into()),
    };
    assistant
        .answer(&h.user, &task, answer(vec![pick(&[]), own]))
        .await
        .unwrap();
    let sent = sent(&h);
    assert!(sent.contains("The user answered your questions:"), "{sent}");
    assert!(sent.contains("- “Which months?” → no answer"), "{sent}");
    assert!(
        sent.contains("Where they gave no answer, go on as you see fit."),
        "{sent}"
    );
    assert!(
        sent.contains("- “Which outputs?” → Table, Chart — chart as SVG"),
        "{sent}"
    );
    // A skipped question settles nothing.
    let heard: Vec<String> = answered(&mut heard).into_iter().map(|(q, _)| q).collect();
    assert_eq!(heard, ["Which outputs?"]);
    // The turn the answers start is.
    turn(&h, &planner, "Here is the plan.").await;
    eventually("the plan is ready", async || {
        (h.tasks.get(task.id).await.unwrap().state == "plan_review").then_some(())
    })
    .await;

    // Outside a task the terminal asks, as usual.
    let plain = AgentSession {
        task_id: None,
        ..planner
    };
    assert_eq!(assistant.take_over(&plain, Vec::new()).await.unwrap(), None);
}

/// The questions answered since last asked, with their answers.
fn answered(heard: &mut tokio::sync::broadcast::Receiver<stithy_core::Event>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Ok(event) = heard.try_recv() {
        if let stithy_core::Event::QuestionAnswered { question, answer, .. } = event {
            out.push((question, answer));
        }
    }
    out
}
