//! Oh My Pi (`omp`), a pi fork: launched with Stithy's omp extension, which
//! reports events and keeps omp's approval modes and its plan mode.

use std::path::{Path, PathBuf};

use serde_json::Value;
use stithy_core::{
    AccountEnv, AccountIo, AgentSignal, AgentUsage, ChatImage, ChatItem, HarnessAdapter, HarnessAsset,
    HarnessDescriptor, ImageData, LaunchMode, LaunchRequest, LaunchSpec, ModelInfo, ProgramRun, READ_ONLY_ENV,
    SandboxPaths, SessionState,
};

use crate::pi::{EXTENSION, find_session, str_field, transcript_signal};
use crate::{clip, transcript};

/// The omp extension that reports events; the runner writes it among the
/// harness's assets.
pub const OMP_EXTENSION_SOURCE: &str = include_str!("../assets/omp-stithy-extension.ts");

/// Overrides omp's agent directory for Stithy's sessions (tests).
pub const OMP_AGENT_DIR_ENV: &str = "STITHY_OMP_AGENT_DIR";
/// What omp waits on while its plan review is open: a follow-up answers it.
const PLAN_REVIEW: &str = "plan-review";

pub struct OmpAdapter;

impl OmpAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for OmpAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// omp's agent directory: Stithy's override, else `~/.omp/agent`. omp itself
/// also reads `PI_CODING_AGENT_DIR`, which is pi's; Stithy always sets it for
/// omp so a pi directory never leaks in.
pub fn agent_dir(env: &AccountEnv) -> Option<PathBuf> {
    crate::path_var(env, OMP_AGENT_DIR_ENV).or_else(|| crate::home(env).map(|h| h.join(".omp/agent")))
}

/// omp's session directory names for a working directory: under the temp
/// directory `-tmp-<rest>`, under home `-<rest>`, elsewhere `--<path>--`.
/// The account's home and temp directory, as omp runs there.
fn session_dir_names(env: &AccountEnv, cwd: &Path) -> Vec<String> {
    let encode = |p: &Path| p.to_string_lossy().replace(['/', '\\', ':'], "-");
    let relative = |prefix: &str, rest: &Path| {
        let rest = encode(rest);
        match (rest.is_empty(), prefix.ends_with('-')) {
            (true, _) => prefix.to_owned(),
            (false, true) => format!("{prefix}{rest}"),
            (false, false) => format!("{prefix}-{rest}"),
        }
    };
    let mut names = Vec::new();
    let tmp = crate::path_var(env, "TMPDIR").unwrap_or_else(|| PathBuf::from("/tmp"));
    if let Ok(rest) = cwd.strip_prefix(tmp) {
        names.push(relative("-tmp", rest));
    }
    if let Some(home) = crate::home(env)
        && let Ok(rest) = cwd.strip_prefix(&home)
    {
        names.push(relative("-", rest));
    }
    let absolute = cwd.to_string_lossy();
    names.push(format!(
        "--{}--",
        absolute.trim_start_matches('/').replace(['/', '\\', ':'], "-")
    ));
    names
}

/// Parses `omp models --json`.
fn parse_models(output: &str) -> Vec<ModelInfo> {
    let Ok(value) = serde_json::from_str::<Value>(output) else {
        return Vec::new();
    };
    value
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("kind").and_then(Value::as_str).is_none_or(|k| k == "chat"))
        .filter_map(|m| {
            let provider = m.get("provider")?.as_str()?;
            let id = m.get("id")?.as_str()?;
            let selector = m
                .get("selector")
                .and_then(Value::as_str)
                .map_or_else(|| format!("{provider}/{id}"), str::to_owned);
            Some(ModelInfo {
                id: selector,
                label: m.get("name").and_then(Value::as_str).unwrap_or(id).to_owned(),
                group: provider.to_owned(),
            })
        })
        .collect()
}

impl OmpAdapter {
    /// omp as a chat: it speaks ACP itself (`--mode acp`). The
    /// conversation brings the prompt, the MCP servers, resuming and forking;
    /// the model goes on the command line, which is all omp takes it from.
    /// Without Stithy's extension: omp asks over ACP, and Stithy answers as
    /// the session's mode says and turns down what a read-only agent may not do.
    async fn launch_chat(io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        let mut argv = vec![request.program.clone(), "--mode".into(), "acp".into()];
        if let Some(model) = &request.model {
            argv.extend(["--model".into(), model.clone()]);
        }
        if let Some(profile) = &request.profile {
            argv.extend(profile.args.iter().cloned());
        }
        let mut env = Vec::new();
        if let Some(dir) = agent_dir(&io.env().await) {
            env.push(("PI_CODING_AGENT_DIR".to_owned(), dir.to_string_lossy().into_owned()));
        }
        LaunchSpec {
            bridge: None,
            argv,
            env,
            harness_session_id: None,
        }
    }

    /// What an event of the extension says about the agent's state.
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
            "tool_execution_start" => {
                let tool = str_field(payload, "tool_name").unwrap_or_else(|| "tool".into());
                let activity = match str_field(payload, "summary") {
                    Some(summary) => format!("{tool}: {}", clip(&summary, 80)),
                    None => tool,
                };
                vec![state(SessionState::Working, Some(activity))]
            }
            // Asked like Claude Code's permission prompts, so the same Allow/Deny answer it.
            "tool_approval_requested" => {
                let tool = str_field(payload, "tool_name").unwrap_or_else(|| "a tool".into());
                let activity = match str_field(payload, "reason") {
                    Some(reason) => format!("Permission: {tool}: {}", clip(&reason, 80)),
                    None => format!("Permission: {tool}"),
                };
                vec![state(SessionState::Waiting, Some(activity))]
            }
            "tool_approval_resolved" => {
                vec![state(SessionState::Working, Some("Thinking".into()))]
            }
            "plan_review_resolved" => vec![
                AgentSignal::Waits { on: None },
                state(SessionState::Working, Some("Thinking".into())),
            ],
            // The plan is the turn's answer, and the turn ends with it: a
            // workflow's "Agent finished" takes the plan, and Stithy's
            // Approve or Request changes answer the review.
            "plan_review_requested" => {
                let mut signals = Vec::new();
                if let Some(plan) = str_field(payload, "plan").filter(|t| !t.trim().is_empty()) {
                    signals.push(AgentSignal::LastMessage { text: plan });
                }
                signals.push(AgentSignal::Waits {
                    on: Some(PLAN_REVIEW.into()),
                });
                signals.push(state(SessionState::Idle, Some("The plan waits for your review".into())));
                signals
            }
            "agent_end" => crate::pi_turn_end(payload),
            "session_shutdown" => vec![AgentSignal::Ended],
            _ => Vec::new(),
        }
    }
}

#[async_trait::async_trait]
impl HarnessAdapter for OmpAdapter {
    fn descriptor(&self) -> &HarnessDescriptor {
        &crate::descriptors::OMP
    }

    fn assets(&self) -> Vec<HarnessAsset> {
        vec![HarnessAsset {
            name: EXTENSION.into(),
            content: OMP_EXTENSION_SOURCE.into(),
        }]
    }

    /// While its plan review is open, what is sent answers it (the extension
    /// takes it): words revise the plan; a workflow carrying on approves it,
    /// and omp builds from the plan itself.
    async fn follow_up(&self, waits_on: &str, text: Option<&str>) -> Option<Value> {
        if waits_on != PLAN_REVIEW {
            return None;
        }
        Some(match text {
            Some(feedback) => serde_json::json!({"choice": "refine", "feedback": feedback}),
            None => serde_json::json!({"choice": "execute"}),
        })
    }

    async fn launch(&self, io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        if request.chat {
            return Self::launch_chat(io, request).await;
        }
        let mut argv = vec![
            request.program.clone(),
            "-e".into(),
            request.asset_dir.join(EXTENSION).to_string_lossy().into_owned(),
        ];
        // omp picks new sessions' ids; they arrive with the session_start event.
        let harness_session_id = match &request.mode {
            LaunchMode::New { .. } => None,
            LaunchMode::Resume { harness_session_id } => {
                argv.extend(["--resume".into(), harness_session_id.clone()]);
                Some(harness_session_id.clone())
            }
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
        let profile_mode = request.profile.as_ref().and_then(|p| p.permission_mode.clone());
        let mode = request.permission_mode.clone().or(profile_mode);
        // An approval mode from the start; plan mode the extension enters.
        if let Some(approval) = mode.as_deref().filter(|m| *m != "plan" && *m != "omp-plan") {
            argv.extend(["--approval-mode".into(), approval.to_owned()]);
        }
        if let Some(prompt) = request.prompt.as_ref().filter(|p| !p.trim().is_empty()) {
            argv.extend(["--".into(), prompt.clone()]);
        }
        let mut env = Vec::new();
        if let Some(dir) = agent_dir(&io.env().await) {
            env.push(("PI_CODING_AGENT_DIR".to_owned(), dir.to_string_lossy().into_owned()));
        }
        if let Some(mode) = mode {
            env.push(("STITHY_OMP_MODE".to_owned(), mode));
        }
        if request.kit.read_only {
            env.push((READ_ONLY_ENV.to_owned(), "1".to_owned()));
        }
        LaunchSpec {
            bridge: None,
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
            .filter(|mode| crate::descriptors::OMP.has_mode(mode))
            .map(|mode| AgentSignal::PermissionMode { mode })
            .into_iter()
            .collect();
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

    /// Its agent directory (config, sessions, logins), and Stithy's extension.
    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        let env = io.env().await;
        let mut write: Vec<PathBuf> = agent_dir(&env).into_iter().collect();
        // Logs, daemons and the install id live next to the agent directory.
        if let Some(home) = crate::home(&env) {
            write.push(home.join(".omp"));
        }
        SandboxPaths {
            write,
            ..SandboxPaths::default()
        }
    }

    async fn models(&self, io: &dyn AccountIo) -> Vec<ModelInfo> {
        let Some(program) = io.find_program("omp").await else {
            return Vec::new();
        };
        let env: Vec<(String, String)> = agent_dir(&io.env().await)
            .map(|dir| ("PI_CODING_AGENT_DIR".to_owned(), dir.to_string_lossy().into_owned()))
            .into_iter()
            .collect();
        let run = ProgramRun {
            program,
            args: vec!["models".into(), "--json".into()],
            env,
            timeout_secs: 30,
            ..Default::default()
        };
        match io.run_program(&run).await {
            Ok(out) if out.success() => parse_models(&out.stdout),
            _ => Vec::new(),
        }
    }

    async fn default_transcript(&self, io: &dyn AccountIo, cwd: &Path, harness_session_id: &str) -> Option<PathBuf> {
        let env = io.env().await;
        let sessions = agent_dir(&env)?.join("sessions");
        for name in session_dir_names(&env, cwd) {
            if let Some(found) = find_session(io, &sessions.join(name), harness_session_id).await {
                return Some(found);
            }
        }
        None
    }

    async fn parse_transcript(&self, content: &str) -> Vec<ChatItem> {
        transcript::parse_pi(content)
    }

    async fn transcript_image(&self, content: &str, image: &ChatImage) -> Option<ImageData> {
        transcript::pi_image(content, image)
    }

    async fn transcript_model(&self, content: &str) -> Option<String> {
        transcript::omp_model(content)
    }

    async fn transcript_usage(&self, content: &str) -> Vec<stithy_core::ModelUsage> {
        crate::usage::pi(content, true)
    }
}

#[cfg(test)]
mod tests;
