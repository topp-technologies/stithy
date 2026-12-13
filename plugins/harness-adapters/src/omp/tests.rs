use crate::test_io::Now as _;
use serde_json::json;

use super::*;
use stithy_core::AccountEnv;

fn adapter() -> OmpAdapter {
    OmpAdapter::new()
}

fn request(mode: LaunchMode) -> LaunchRequest {
    let mut request = crate::test_io::request(mode, "omp");
    request.asset_dir = PathBuf::from("/data/omp");
    request.hook_command = vec![];
    request.prompt = Some("hello".into());
    request
}

fn state(state: SessionState, activity: Option<&str>) -> AgentSignal {
    AgentSignal::State {
        state,
        activity: activity.map(Into::into),
    }
}

#[test]
fn launch_modes() {
    // omp picks the id of a new session.
    let spec = crate::test_io::launch(
        &adapter(),
        &request(LaunchMode::New {
            session_id: Some("id1".into()),
        }),
    );
    assert_eq!(spec.argv, ["omp", "-e", "/data/omp/stithy-extension.ts", "--", "hello"]);
    assert_eq!(spec.harness_session_id, None);
    let spec = crate::test_io::launch(
        &adapter(),
        &request(LaunchMode::Resume {
            harness_session_id: "id1".into(),
        }),
    );
    assert_eq!(&spec.argv[3..5], ["--resume", "id1"]);
    assert_eq!(spec.harness_session_id.as_deref(), Some("id1"));
    let spec = crate::test_io::launch(
        &adapter(),
        &request(LaunchMode::Fork {
            from: "id1".into(),
            new_session_id: None,
        }),
    );
    assert_eq!(&spec.argv[3..5], ["--fork", "id1"]);
}

#[test]
fn approval_modes_and_plan_mode() {
    let mut req = request(LaunchMode::New { session_id: None });
    req.permission_mode = Some("write".into());
    let spec = crate::test_io::launch(&adapter(), &req);
    assert_eq!(&spec.argv[3..], ["--approval-mode", "write", "--", "hello"]);
    let env: std::collections::HashMap<_, _> = spec.env.into_iter().collect();
    assert_eq!(env["STITHY_OMP_MODE"], "write");
    // omp's plan mode is entered by the extension, not a flag.
    req.permission_mode = Some("plan".into());
    let spec = crate::test_io::launch(&adapter(), &req);
    assert_eq!(&spec.argv[3..], ["--", "hello"]);
    assert!(spec.env.contains(&("STITHY_OMP_MODE".into(), "plan".into())));
    assert_eq!(
        adapter()
            .interpret(&json!({"hook_event_name": "mode", "mode": "always-ask"}))
            .now(),
        [AgentSignal::PermissionMode {
            mode: "always-ask".into()
        }]
    );
    assert_eq!(
        adapter()
            .interpret(&json!({"hook_event_name": "mode", "mode": "default"}))
            .now(),
        []
    );
    assert!(OMP_EXTENSION_SOURCE.contains("STITHY_OMP_MODE"));
    assert!(OMP_EXTENSION_SOURCE.contains("cfgToolsApprovalMode"));
}

#[test]
fn its_own_agent_dir_never_pis() {
    let spec = crate::test_io::launch(&adapter(), &request(LaunchMode::New { session_id: None }));
    let dir = spec
        .env
        .iter()
        .find(|(k, _)| k == "PI_CODING_AGENT_DIR")
        .map(|(_, v)| v.clone());
    assert_eq!(dir.as_deref(), Some("/home/me/.omp/agent"));
}

#[test]
fn profile_model_and_system_prompt() {
    let mut req = request(LaunchMode::New { session_id: None });
    req.model = Some("anthropic/claude-sonnet-5-5".into());
    req.system_prompt = Some("Task #3".into());
    req.profile = Some(stithy_core::ProfileSpec {
        terminal: false,
        name: "Careful".into(),
        harness: stithy_core::HarnessId::OMP,
        model: None,
        permission_mode: Some("always-ask".into()),
        thinking: Some("high".into()),
        settings: json!({}),
        args: vec!["--no-lsp".into()],
    });
    let spec = crate::test_io::launch(&adapter(), &req);
    assert_eq!(
        &spec.argv[3..],
        [
            "--model",
            "anthropic/claude-sonnet-5-5",
            "--thinking",
            "high",
            "--no-lsp",
            "--append-system-prompt",
            "Task #3",
            "--approval-mode",
            "always-ask",
            "--",
            "hello"
        ]
    );
}

#[test]
fn read_only_keeps_reading_tools() {
    let mut req = request(LaunchMode::New { session_id: None });
    req.kit = stithy_core::LaunchKit { read_only: true };
    let spec = crate::test_io::launch(&adapter(), &req);
    let joined = spec.argv.join(" ");
    assert!(!joined.contains("--plugin-dir"), "{joined}");
    // The extension takes the writing tools away (which tools a session has depends on omp's settings).
    assert!(!joined.contains("--tools"), "{joined}");
    assert!(OMP_EXTENSION_SOURCE.contains("STITHY_READ_ONLY"));
    assert!(spec.env.contains(&(READ_ONLY_ENV.into(), "1".into())));
}

#[test]
fn a_follow_up_answers_its_plan_review() {
    let a = adapter();
    assert_eq!(
        a.follow_up("plan-review", Some("Smaller steps")).now(),
        Some(json!({"choice": "refine", "feedback": "Smaller steps"}))
    );
    assert_eq!(
        a.follow_up("plan-review", None).now(),
        Some(json!({"choice": "execute"}))
    );
    // Anything else is typed.
    assert_eq!(a.follow_up("something-else", Some("hi")).now(), None);
}

#[test]
fn turns_approvals_and_plan_reviews() {
    let a = adapter();
    assert_eq!(
        a.interpret(&json!({"hook_event_name": "agent_end", "last_message": "Done."}))
            .now(),
        [
            AgentSignal::LastMessage { text: "Done.".into() },
            state(SessionState::Idle, None)
        ]
    );
    assert_eq!(
        a.interpret(&json!({"hook_event_name": "agent_end", "stop_reason": "error", "error_message": "500"}))
            .now()
            .pop()
            .unwrap(),
        state(SessionState::Waiting, Some("The model call failed: 500"))
    );
    assert_eq!(
        a.interpret(
            &json!({"hook_event_name": "agent_end", "stop_reason": "error", "error_message": "429 Too Many Requests"})
        )
        .now(),
        [
            state(SessionState::Waiting, Some("Usage limit reached")),
            AgentSignal::LimitReached { resets_at: None }
        ]
    );
    // Claude's form, so the same Allow/Deny answer it.
    assert_eq!(
        a.interpret(
            &json!({"hook_event_name": "tool_approval_requested", "tool_name": "bash", "reason": "rm -rf build"})
        )
        .now(),
        [state(SessionState::Waiting, Some("Permission: bash: rm -rf build"))]
    );
    assert_eq!(
        a.interpret(&json!({"hook_event_name": "tool_approval_resolved"})).now(),
        [state(SessionState::Working, Some("Thinking"))]
    );
    assert_eq!(
        a.interpret(&json!({"hook_event_name": "plan_review_requested", "plan": "1. Add the form"}))
            .now(),
        [
            AgentSignal::LastMessage {
                text: "1. Add the form".into()
            },
            AgentSignal::Waits {
                on: Some("plan-review".into())
            },
            state(SessionState::Idle, Some("The plan waits for your review"))
        ]
    );
    assert_eq!(
        a.interpret(&json!({"hook_event_name": "plan_review_resolved", "choice": "execute"}))
            .now(),
        [
            AgentSignal::Waits { on: None },
            state(SessionState::Working, Some("Thinking"))
        ]
    );
    assert_eq!(
        a.interpret(&json!({"hook_event_name": "session_shutdown"})).now(),
        [AgentSignal::Ended]
    );
    let start = a
        .interpret(&json!({
            "hook_event_name": "session_start",
            "session_id": "01a1",
            "session_file": "/s/x_01a1.jsonl",
            "context": {"tokens": 10, "contextWindow": 200000},
        }))
        .now();
    assert!(start.contains(&AgentSignal::SessionStarted {
        harness_session_id: "01a1".into()
    }));
    assert!(start.contains(&AgentSignal::Transcript {
        path: "/s/x_01a1.jsonl".into()
    }));
    assert!(start.iter().any(|s| matches!(s, AgentSignal::Usage(_))));
}

#[test]
fn session_dirs_follow_omp() {
    // The account's home and temp directory, not the daemon's.
    let env = AccountEnv::from([("HOME".to_owned(), "/home/me".to_owned())]);
    let names = session_dir_names(&env, Path::new("/home/me/Projects/stithy"));
    assert!(names.contains(&"-Projects-stithy".to_owned()), "{names:?}");
    assert!(session_dir_names(&env, Path::new("/home/me")).contains(&"-".to_owned()));
    assert!(session_dir_names(&env, Path::new("/tmp/a/b")).contains(&"-tmp-a-b".to_owned()));
    let elsewhere = AccountEnv::from([("TMPDIR".to_owned(), "/var/tmp".to_owned())]);
    assert!(session_dir_names(&elsewhere, Path::new("/var/tmp/a")).contains(&"-tmp-a".to_owned()));
    assert_eq!(
        session_dir_names(&env, Path::new("/srv/x")).last().unwrap(),
        "--srv-x--"
    );
}

#[test]
fn models_from_json() {
    let json = r#"{"models":[
        {"provider":"anthropic","kind":"chat","id":"claude-sonnet-5-5","selector":"anthropic/claude-sonnet-5-5","name":"Claude Sonnet 5.5"},
        {"provider":"openai","kind":"embedding","id":"e","name":"E"},
        {"provider":"openrouter","id":"x/y"}
    ]}"#;
    let models = parse_models(json);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "anthropic/claude-sonnet-5-5");
    assert_eq!(models[0].label, "Claude Sonnet 5.5");
    assert_eq!(models[0].group, "anthropic");
    assert_eq!(models[1].id, "openrouter/x/y");
    assert!(parse_models("not json").is_empty());
}

#[test]
fn reads_an_omp_transcript() {
    let content = include_str!("../../tests/fixtures/omp-session.jsonl");
    let items = adapter().parse_transcript(content).now();
    assert!(items.iter().any(|i| matches!(i, ChatItem::User { .. })), "{items:?}");
    assert!(
        items
            .iter()
            .any(|i| matches!(i, ChatItem::Assistant { text, .. } if text == "There are 12 files in src.")),
        "{items:?}"
    );
    assert!(items.iter().any(|i| matches!(i, ChatItem::Tool { .. })), "{items:?}");
    assert_eq!(
        adapter().transcript_model(content).now().as_deref(),
        Some("anthropic/claude-haiku-4-5")
    );
}

#[test]
fn as_a_chat_it_speaks_acp_and_the_conversation_brings_the_rest() {
    let mut req = request(LaunchMode::Resume {
        harness_session_id: "id1".into(),
    });
    req.chat = true;
    req.model = Some("fake/fake-model".into());
    req.permission_mode = Some("yolo".into());
    req.kit = stithy_core::LaunchKit { read_only: true };
    let spec = crate::test_io::launch(&adapter(), &req);
    // No prompt, resume, mode or extension on the command line: Stithy says
    // those over ACP and answers its permission requests.
    assert_eq!(spec.argv, ["omp", "--mode", "acp", "--model", "fake/fake-model"]);
    assert_eq!(spec.harness_session_id, None);
    assert!(spec.env.iter().all(|(k, _)| k != READ_ONLY_ENV));
}
