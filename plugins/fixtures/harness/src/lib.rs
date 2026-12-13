//! The test harness plugin (world `harness`). It is `fixture`, run as
//! `fixture-agent`; a hook `{"say": …}` is its last message, `{"crash": true}`
//! crashes; `launch` reads `~/.fixture/flags` from the account and passes the
//! account's `HOME`; `models` runs `fixture-agent --models`.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../../crates/plugin-host/wit", world: "harness-with-bridge" });

    use super::Fixture;
    export!(Fixture);
}

use bindings::stithy::plugin::{account, log};
use stithy_core::{
    AgentSignal, Capability, ChatItem, HarnessDescriptor, HarnessId, LaunchRequest, LaunchSpec, ModeSwitch, ModelInfo,
    ProgramOutput, ProgramRun, SandboxPaths,
};

struct Fixture;

fn json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn home() -> String {
    account::env()
        .into_iter()
        .find(|(k, _)| k == "HOME")
        .map(|(_, v)| v)
        .unwrap_or_default()
}

impl bindings::Guest for Fixture {
    fn describe() -> String {
        json(&HarnessDescriptor {
            id: HarnessId::new("fixture").unwrap_or(HarnessId::DEMO),
            name: "Fixture agent".into(),
            short_name: "Fixture".into(),
            program: "fixture-agent".into(),
            modes: Vec::new(),
            mode_switch: ModeSwitch::default(),
            mode_aliases: Default::default(),
            plan_mode: None,
            thinking_label: "Thinking".into(),
            thinking_levels: Vec::new(),
            flags: Vec::new(),
            settings: false,
            asks_natively: false,
            permission_prompts: false,
            pastes_images: false,
            tutorial_only: false,
            transport: Default::default(),
            chat: false,
            chat_modes: Vec::new(),
            caveat: None,
            capabilities: vec![
                Capability::Screen,
                Capability::Transcripts,
                Capability::Subagents,
                Capability::Hooks,
            ],
            order: None,
        })
    }

    fn assets() -> Vec<(String, String)> {
        vec![("fixture.ts".into(), "export {};\n".into())]
    }

    fn launch(request: String) -> String {
        let request: LaunchRequest = match serde_json::from_str(&request) {
            Ok(r) => r,
            Err(e) => return format!("not a request: {e}"),
        };
        let home = home();
        let flags = account::read_file(&format!("{home}/.fixture/flags"), 1024)
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut argv = vec![request.program];
        argv.extend(flags.split_whitespace().map(str::to_owned));
        log::log(log::Level::Info, "launching");
        json(&LaunchSpec {
            bridge: None,
            argv,
            env: vec![("FIXTURE_HOME".into(), home)],
            harness_session_id: None,
        })
    }

    fn interpret(payload: String) -> String {
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap_or_default();
        if payload.get("crash").is_some() {
            panic!("asked to crash");
        }
        let signals: Vec<AgentSignal> = payload
            .get("say")
            .and_then(|s| s.as_str())
            .map(|text| AgentSignal::LastMessage { text: text.to_owned() })
            .into_iter()
            .collect();
        json(&signals)
    }

    fn models() -> String {
        let run = ProgramRun {
            program: "fixture-agent".into(),
            args: vec!["--models".into()],
            env: Vec::new(),
            timeout_secs: 5,
            ..Default::default()
        };
        let out: Option<ProgramOutput> = account::run_program(&json(&run))
            .ok()
            .and_then(|o| serde_json::from_str(&o).ok());
        let models: Vec<ModelInfo> = out
            .map(|o| o.stdout)
            .unwrap_or_default()
            .lines()
            .map(|id| ModelInfo {
                id: id.into(),
                label: id.into(),
                group: "Fixture".into(),
            })
            .collect();
        json(&models)
    }

    fn sandbox_paths() -> String {
        json(&SandboxPaths::default())
    }

    fn call(op: String, request: String) -> Result<String, String> {
        let q: serde_json::Value = serde_json::from_str(&request).map_err(|e| e.to_string())?;
        let text = |key: &str| q.get(key).and_then(|v| v.as_str()).unwrap_or_default().to_owned();
        Ok(match op.as_str() {
            "screen.permission_mode" => json(&text("screen").contains("plan mode").then_some("plan")),
            "screen.startup_question" => json(
                &text("screen")
                    .contains("trust?")
                    .then_some("Asks whether to trust the folder"),
            ),
            "screen.trust_answer" => json(&text("screen").contains("trust?").then_some(["enter"])),
            "transcripts.default" => json(&format!(
                "{}/.fixture/{}/{}.jsonl",
                home(),
                text("cwd").replace('/', "-"),
                text("conversation")
            )),
            "transcripts.parse" => {
                let items: Vec<ChatItem> = text("content")
                    .lines()
                    .map(|line| ChatItem::Assistant {
                        text: line.to_owned(),
                        ts: None,
                    })
                    .collect();
                json(&items)
            }
            "transcripts.image" => "null".into(),
            "transcripts.model" => json(&text("content").lines().next()),
            "transcripts.usage" => "[]".into(),
            "subagents.list" => {
                let transcript = text("transcript");
                let dir = transcript.trim_end_matches(".jsonl");
                let found: Vec<String> = account::list_dir(dir)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|name| format!("{dir}/{name}"))
                    .collect();
                json(&found)
            }
            "subagents.find" => json(&format!(
                "{}/{}.jsonl",
                text("transcript").trim_end_matches(".jsonl"),
                text("agent_id")
            )),
            "subagents.link" => json(&q.get("items")),
            "hooks.reply" => match q.get("asked").and_then(|a| a.as_str()) {
                Some(reason) => json(&serde_json::json!({ "decision": "block", "reason": reason })),
                None => "null".into(),
            },
            // It answers, but doesn't list `waits`: Stithy never asks.
            "waits.follow_up" => json(&serde_json::json!({ "answer": q.get("text") })),
            _ => return Err(format!("{op}: not an operation of the fixture")),
        })
    }
}

/// Its chat's translator: what Stithy says goes to the agent as it is, and
/// the agent's lines come back counted (`{"n": 1, "line": …}`); opened with
/// "none" it has none.
struct Passing(std::cell::Cell<u64>);

impl bindings::exports::stithy::plugin::bridge::Guest for Fixture {
    type Translator = Passing;
}

impl bindings::exports::stithy::plugin::bridge::GuestTranslator for Passing {
    fn open(config: String) -> Result<bindings::exports::stithy::plugin::bridge::Translator, String> {
        if config == "none" {
            return Err("no bridge".into());
        }
        Ok(bindings::exports::stithy::plugin::bridge::Translator::new(Passing(
            std::cell::Cell::new(0),
        )))
    }

    fn client_said(&self, line: String) -> bindings::exports::stithy::plugin::bridge::Said {
        bindings::exports::stithy::plugin::bridge::Said {
            to_agent: vec![line],
            to_client: Vec::new(),
        }
    }

    fn agent_said(&self, line: String) -> bindings::exports::stithy::plugin::bridge::Said {
        self.0.set(self.0.get() + 1);
        bindings::exports::stithy::plugin::bridge::Said {
            to_agent: Vec::new(),
            to_client: vec![json(&serde_json::json!({ "n": self.0.get(), "line": line }))],
        }
    }
}
