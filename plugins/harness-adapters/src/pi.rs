use std::path::{Path, PathBuf};

use serde_json::Value;
use stithy_core::{
    AccountEnv, AccountIo, AgentSignal, AgentUsage, ChatImage, ChatItem, HarnessAdapter, HarnessAsset,
    HarnessDescriptor, ImageData, LaunchMode, LaunchRequest, LaunchSpec, ModelInfo, ProgramRun, READ_ONLY_ENV,
    SandboxPaths, SessionState,
};

use crate::{clip, transcript};

/// The pi extension that reports events; the runner writes it among the
/// harness's assets.
/// Set for a chat: the extension asks before tools that change things, and
/// takes its mode from `/stithy-mode`.
const CHAT_ENV: &str = "STITHY_PI_CHAT";

pub const PI_EXTENSION_SOURCE: &str = include_str!("../assets/pi-stithy-extension.ts");

/// The name of Stithy's extension among the harness's assets.
pub(crate) const EXTENSION: &str = "stithy-extension.ts";

pub struct PiAdapter;

impl PiAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for PiAdapter {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn str_field(payload: &Value, key: &str) -> Option<String> {
    payload.get(key).and_then(Value::as_str).map(str::to_owned)
}

pub(crate) fn transcript_signal(payload: &Value) -> Option<AgentSignal> {
    str_field(payload, "session_file")
        .filter(|p| p.ends_with(".jsonl"))
        .map(|p| AgentSignal::Transcript { path: p.into() })
}

/// pi's agent directory (`PI_CODING_AGENT_DIR`, default `~/.pi/agent`).
pub fn agent_dir(env: &AccountEnv) -> Option<PathBuf> {
    crate::path_var(env, "PI_CODING_AGENT_DIR").or_else(|| crate::home(env).map(|h| h.join(".pi/agent")))
}

/// The conversation in `dir` whose file name ends in `_<id>.jsonl` (pi's and omp's layout).
pub(crate) async fn find_session(io: &dyn AccountIo, dir: &Path, harness_session_id: &str) -> Option<PathBuf> {
    let suffix = format!("_{harness_session_id}.jsonl");
    let names = io.list_dir(dir).await.ok()?;
    names.into_iter().find(|n| n.ends_with(&suffix)).map(|n| dir.join(n))
}

/// pi's session directory name for a working directory.
fn session_dir_name(cwd: &Path) -> String {
    let cwd = cwd.to_string_lossy();
    format!("--{}--", cwd.trim_start_matches('/').replace(['/', '\\', ':'], "-"))
}

/// Parses the table printed by `pi --list-models`.
fn parse_model_table(output: &str) -> Vec<ModelInfo> {
    output
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.split_whitespace();
            let provider = cols.next()?;
            let model = cols.next()?;
            Some(ModelInfo {
                id: format!("{provider}/{model}"),
                label: model.to_owned(),
                group: provider.to_owned(),
            })
        })
        .collect()
}

impl PiAdapter {
    /// What a hook event says about the agent's state.
    fn event_signals(event: &str, payload: &Value) -> Vec<AgentSignal> {
        let state = |state, activity: Option<String>| AgentSignal::State { state, activity };
        match event {
            "session_start" => {
                let mut signals = Vec::new();
                if let Some(id) = str_field(payload, "session_id") {
                    signals.push(AgentSignal::SessionStarted { harness_session_id: id });
                }
                signals.extend(transcript_signal(payload));
                signals.push(state(SessionState::Idle, None));
                signals
            }
            "agent_start" => {
                let mut signals: Vec<_> = transcript_signal(payload).into_iter().collect();
                signals.push(state(SessionState::Working, Some("Thinking".into())));
                signals
            }
            "ui_prompt_end" => vec![state(SessionState::Working, Some("Thinking".into()))],
            "tool_execution_start" => {
                let tool = str_field(payload, "tool_name").unwrap_or_else(|| "tool".into());
                let activity = match str_field(payload, "summary") {
                    Some(summary) => format!("{tool}: {}", clip(&summary, 80)),
                    None => tool,
                };
                vec![state(SessionState::Working, Some(activity))]
            }
            "ui_prompt_start" => vec![state(
                SessionState::Waiting,
                Some(str_field(payload, "title").map_or_else(|| "Needs your input".into(), |t| clip(&t, 100))),
            )],
            "agent_settled" => crate::pi_turn_end(payload),
            // Shutting down for a session switch is not the end of the process.
            "session_shutdown" if payload.get("reason").and_then(Value::as_str) == Some("quit") => {
                vec![AgentSignal::Ended]
            }
            _ => Vec::new(),
        }
    }
}

#[async_trait::async_trait]
impl HarnessAdapter for PiAdapter {
    fn descriptor(&self) -> &HarnessDescriptor {
        &crate::descriptors::PI
    }

    fn chat_bridge(&self, _config: &str) -> Result<Box<dyn stithy_core::bridge::ChatBridge>, String> {
        Ok(Box::new(crate::pi_chat::PiChat::new()))
    }

    fn assets(&self) -> Vec<HarnessAsset> {
        vec![HarnessAsset {
            name: EXTENSION.into(),
            content: PI_EXTENSION_SOURCE.into(),
        }]
    }

    async fn launch(&self, _io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        // pi's instrumentation is an extension that posts to the daemon itself,
        // so `hook_command` is not needed. As a chat it speaks RPC through
        // Stithy's translator; the prompt comes over the conversation.
        let mut argv = vec![request.program.clone()];
        if request.chat {
            argv.extend(["--mode".into(), "rpc".into()]);
        }
        argv.extend([
            "-e".into(),
            request.asset_dir.join(EXTENSION).to_string_lossy().into_owned(),
        ]);
        let harness_session_id = match &request.mode {
            LaunchMode::New { session_id } => {
                if let Some(id) = session_id {
                    argv.extend(["--session-id".into(), id.clone()]);
                }
                session_id.clone()
            }
            LaunchMode::Resume { harness_session_id } => {
                argv.extend(["--session".into(), harness_session_id.clone()]);
                Some(harness_session_id.clone())
            }
            // pi picks the fork's id; it arrives with the session_start event.
            LaunchMode::Fork { from, .. } => {
                argv.extend(["--fork".into(), from.clone()]);
                None
            }
        };
        if let Some(model) = &request.model {
            argv.extend(["--model".into(), model.clone()]);
        }
        if let Some(profile) = &request.profile {
            if let Some(level) = &profile.thinking {
                argv.extend(["--thinking".into(), level.clone()]);
            }
            argv.extend(profile.args.iter().cloned());
        }
        if let Some(system) = request.system_prompt.as_ref().filter(|p| !p.trim().is_empty()) {
            argv.extend(["--append-system-prompt".into(), system.clone()]);
        }
        if request.kit.read_only {
            argv.extend(["--exclude-tools".into(), "edit,write".into()]);
        }
        if let Some(prompt) = request.prompt.as_ref().filter(|p| !p.trim().is_empty()) {
            argv.extend(["--".into(), prompt.clone()]);
        }
        // The extension keeps the mode; it starts in this one. In a chat
        // Stithy sets it over the conversation, and the extension asks first.
        let profile_mode = request.profile.as_ref().and_then(|p| p.permission_mode.clone());
        let mut env: Vec<(String, String)> = if request.chat {
            vec![(CHAT_ENV.to_owned(), "1".to_owned())]
        } else {
            request
                .permission_mode
                .clone()
                .or(profile_mode)
                .map(|mode| ("STITHY_PI_MODE".to_owned(), mode))
                .into_iter()
                .collect()
        };
        if request.kit.read_only {
            env.push((READ_ONLY_ENV.to_owned(), "1".to_owned()));
        }
        LaunchSpec {
            bridge: request.chat.then(|| "pi".to_owned()),
            argv,
            env,
            harness_session_id,
        }
    }

    async fn interpret(&self, payload: &Value) -> Vec<AgentSignal> {
        let Some(event) = payload.get("hook_event_name").and_then(Value::as_str) else {
            return Vec::new();
        };
        // The extension reports the mode with each event.
        let mut signals: Vec<_> = str_field(payload, "mode")
            .filter(|mode| crate::descriptors::PI.has_mode(mode))
            .map(|mode| AgentSignal::PermissionMode { mode })
            .into_iter()
            .collect();
        // And how full the context is.
        if let Some(context) = payload.get("context").filter(|c| c.is_object()) {
            signals.push(AgentSignal::Usage(AgentUsage {
                context_tokens: context.get("tokens").and_then(Value::as_f64).map(|t| t as i64),
                context_window: context.get("contextWindow").and_then(Value::as_f64).map(|w| w as i64),
                limits: Vec::new(),
            }));
        }
        signals.extend(Self::event_signals(event, payload));
        signals
    }

    /// Its agent directory (config, sessions, logins), and Claude Code's
    /// files: the popular pi-claude-bridge extension runs Claude Code for
    /// Anthropic's models, which needs its login and writes its sessions there.
    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        let env = io.env().await;
        let mut write: Vec<PathBuf> = agent_dir(&env).into_iter().collect();
        write.extend(crate::claude::config_paths(&env));
        SandboxPaths {
            write,
            // pi compiles each extension on start (jiti) and Node its code;
            // without these caches, many extensions take minutes to start.
            kept_tmp: vec!["jiti".into(), "node-compile-cache".into()],
            ..SandboxPaths::default()
        }
    }

    async fn models(&self, io: &dyn AccountIo) -> Vec<ModelInfo> {
        let Some(program) = io.find_program("pi").await else {
            return Vec::new();
        };
        let run = ProgramRun {
            program,
            args: vec!["--list-models".into()],
            env: Vec::new(),
            timeout_secs: 30,
            ..Default::default()
        };
        match io.run_program(&run).await {
            Ok(out) if out.success() => parse_model_table(&out.stdout),
            _ => Vec::new(),
        }
    }

    async fn default_transcript(&self, io: &dyn AccountIo, cwd: &Path, harness_session_id: &str) -> Option<PathBuf> {
        let dir = agent_dir(&io.env().await)?.join("sessions").join(session_dir_name(cwd));
        find_session(io, &dir, harness_session_id).await
    }

    async fn parse_transcript(&self, content: &str) -> Vec<ChatItem> {
        transcript::parse_pi(content)
    }

    async fn transcript_image(&self, content: &str, image: &ChatImage) -> Option<ImageData> {
        transcript::pi_image(content, image)
    }

    async fn transcript_model(&self, content: &str) -> Option<String> {
        transcript::pi_model(content)
    }

    async fn transcript_usage(&self, content: &str) -> Vec<stithy_core::ModelUsage> {
        crate::usage::pi(content, false)
    }
}

#[cfg(test)]
mod tests {
    use crate::test_io::Now as _;
    use serde_json::json;

    use super::*;

    fn adapter() -> PiAdapter {
        PiAdapter::new()
    }

    fn request(mode: LaunchMode) -> LaunchRequest {
        let mut request = crate::test_io::request(mode, "pi");
        request.asset_dir = PathBuf::from("/data/pi");
        request.hook_command = vec![];
        request.prompt = Some("hello".into());
        request
    }

    #[test]
    fn launch_modes() {
        let spec = crate::test_io::launch(
            &adapter(),
            &request(LaunchMode::New {
                session_id: Some("id1".into()),
            }),
        );
        assert_eq!(
            spec.argv,
            [
                "pi",
                "-e",
                "/data/pi/stithy-extension.ts",
                "--session-id",
                "id1",
                "--",
                "hello"
            ]
        );
        let spec = crate::test_io::launch(
            &adapter(),
            &request(LaunchMode::Resume {
                harness_session_id: "id1".into(),
            }),
        );
        assert_eq!(&spec.argv[3..5], ["--session", "id1"]);
        let spec = crate::test_io::launch(
            &adapter(),
            &request(LaunchMode::Fork {
                from: "id1".into(),
                new_session_id: None,
            }),
        );
        assert_eq!(&spec.argv[3..5], ["--fork", "id1"]);
        assert_eq!(spec.harness_session_id, None);
    }

    #[test]
    fn as_a_chat_it_speaks_rpc_behind_its_translator() {
        let mut req = request(LaunchMode::Resume {
            harness_session_id: "id1".into(),
        });
        req.chat = true;
        req.prompt = None;
        req.permission_mode = Some("plan".into());
        let spec = crate::test_io::launch(&adapter(), &req);
        assert_eq!(
            spec.argv,
            [
                "pi",
                "--mode",
                "rpc",
                "-e",
                "/data/pi/stithy-extension.ts",
                "--session",
                "id1"
            ]
        );
        assert_eq!(spec.bridge.as_deref(), Some("pi"));
        // The mode comes over the conversation.
        assert_eq!(spec.env, [(CHAT_ENV.to_owned(), "1".to_owned())]);
        assert!(adapter().chat_bridge("pi").is_ok());
    }

    #[test]
    fn system_prompt_and_last_message() {
        let mut req = request(LaunchMode::New { session_id: None });
        req.system_prompt = Some("Task #3".into());
        let spec = crate::test_io::launch(&adapter(), &req);
        assert_eq!(&spec.argv[3..], ["--append-system-prompt", "Task #3", "--", "hello"]);
        assert_eq!(
            adapter()
                .interpret(&json!({"hook_event_name": "agent_settled", "last_message": "Done."}))
                .now(),
            vec![
                AgentSignal::LastMessage { text: "Done.".into() },
                AgentSignal::State {
                    state: SessionState::Idle,
                    activity: None
                }
            ]
        );
    }

    #[test]
    fn launch_with_profile() {
        let mut req = request(LaunchMode::New { session_id: None });
        req.model = Some("openrouter/x/y".into());
        req.profile = Some(stithy_core::ProfileSpec {
            terminal: false,
            name: "Cheap".into(),
            harness: stithy_core::HarnessId::PI,
            model: Some("openrouter/x/y".into()),
            permission_mode: None,
            thinking: Some("low".into()),
            settings: json!({}),
            args: vec!["--tools".into(), "read,grep".into(), "--no-skills".into()],
        });
        let spec = crate::test_io::launch(&adapter(), &req);
        assert_eq!(
            &spec.argv[3..],
            [
                "--model",
                "openrouter/x/y",
                "--thinking",
                "low",
                "--tools",
                "read,grep",
                "--no-skills",
                "--",
                "hello"
            ]
        );
    }

    #[test]
    fn turns_that_end_badly() {
        let waiting = |activity: &str| AgentSignal::State {
            state: SessionState::Waiting,
            activity: Some(activity.into()),
        };
        let settled = |extra: serde_json::Value| {
            let mut payload = json!({"hook_event_name": "agent_settled", "last_message": "Let me"});
            payload
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            adapter().interpret(&payload).now().pop().unwrap()
        };
        assert_eq!(
            settled(json!({"stop_reason": "length"})),
            waiting("Cut off at the model's output limit")
        );
        assert_eq!(
            settled(json!({"stop_reason": "error", "error_message": "400 bad request"})),
            waiting("The model call failed: 400 bad request")
        );
        assert_eq!(
            settled(json!({"stop_reason": "error", "error_message": "429 rate limited"})),
            AgentSignal::LimitReached { resets_at: None }
        );
        assert_eq!(
            settled(json!({})),
            AgentSignal::State {
                state: SessionState::Idle,
                activity: None
            }
        );
    }

    #[test]
    fn context_use() {
        let signals = adapter()
            .interpret(&json!({
                "hook_event_name": "progress",
                "context": {"tokens": 8466, "contextWindow": 200000, "percent": 4.2},
            }))
            .now();
        assert_eq!(
            signals,
            [AgentSignal::Usage(AgentUsage {
                context_tokens: Some(8466),
                context_window: Some(200000),
                limits: Vec::new(),
            })]
        );
        assert!(PI_EXTENSION_SOURCE.contains("getContextUsage"));
    }

    #[test]
    fn modes() {
        let mut req = request(LaunchMode::New { session_id: None });
        assert!(crate::test_io::launch(&adapter(), &req).env.is_empty());
        req.permission_mode = Some("plan".into());
        assert_eq!(
            crate::test_io::launch(&adapter(), &req).env,
            [("STITHY_PI_MODE".to_owned(), "plan".to_owned())]
        );
        assert_eq!(
            adapter()
                .interpret(&json!({"hook_event_name": "mode", "mode": "plan"}))
                .now(),
            [AgentSignal::PermissionMode { mode: "plan".into() }]
        );
        assert_eq!(
            adapter()
                .interpret(&json!({"hook_event_name": "mode", "mode": "yolo"}))
                .now(),
            []
        );
        assert!(PI_EXTENSION_SOURCE.contains("STITHY_PI_MODE"));
    }

    #[test]
    fn interprets_events() {
        let a = adapter();
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "tool_execution_start", "tool_name": "bash", "summary": "ls -la"}))
                .now(),
            vec![AgentSignal::State {
                state: SessionState::Working,
                activity: Some("bash: ls -la".into())
            }]
        );
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "session_shutdown", "reason": "fork"}))
                .now(),
            vec![]
        );
        assert_eq!(
            a.interpret(&json!({"hook_event_name": "session_shutdown", "reason": "quit"}))
                .now(),
            vec![AgentSignal::Ended]
        );
    }

    #[test]
    fn models_and_paths() {
        let table = "provider    model     context\nopenrouter  ~x/y-latest  1M\nanthropic   claude-opus-4  200K\n";
        let models = parse_model_table(table);
        assert_eq!(models.len(), 2);
        assert_eq!(models[1].id, "anthropic/claude-opus-4");
        assert_eq!(models[1].group, "anthropic");
        assert_eq!(session_dir_name(Path::new("/home/me/x")), "--home-me-x--");
        assert!(
            adapter()
                .interpret(&json!({"hook_event_name": "session_start", "session_file": "/s/a_1.jsonl"}))
                .now()
                .contains(&AgentSignal::Transcript {
                    path: "/s/a_1.jsonl".into()
                })
        );
    }

    #[test]
    fn sandbox_keeps_compile_caches_and_opens_claude_code() {
        let io = crate::test_io::TestIo::home("/home/me");
        let paths = crate::test_io::block(adapter().sandbox_paths(&io));
        assert_eq!(paths.kept_tmp, ["jiti", "node-compile-cache"]);
        assert!(paths.write.contains(&PathBuf::from("/home/me/.pi/agent")));
        // For pi-claude-bridge, which runs Claude Code.
        assert!(
            paths.write.contains(&PathBuf::from("/home/me/.claude")),
            "{:?}",
            paths.write
        );
    }

    #[test]
    fn extension_source_is_bundled() {
        assert!(PI_EXTENSION_SOURCE.contains("STITHY_HOOK_URL"));
    }

    #[test]
    fn launch_with_library_kit() {
        let mut req = request(LaunchMode::New { session_id: None });
        req.kit = stithy_core::LaunchKit { read_only: true };
        let spec = crate::test_io::launch(&adapter(), &req);
        let joined = spec.argv.join(" ");
        assert!(joined.contains("--exclude-tools edit,write"), "{joined}");
        let env: std::collections::HashMap<_, _> = spec.env.into_iter().collect();
        assert_eq!(env.get(READ_ONLY_ENV).map(String::as_str), Some("1"));
        assert!(!env.contains_key("STITHY_PI_MCP"));
    }
}
