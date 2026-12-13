//! Makes a harness plugin (world `harness`) of a [`HarnessAdapter`]:
//!
//! ```ignore
//! stithy_harness_sdk::harness!(MyAdapter::new());
//! ```
//!
//! The adapter sees the session's account as an [`AccountIo`] ([`Account`]),
//! whose calls are the plugin's `account` imports: they answer at once, so the
//! adapter's futures never wait and each export runs its call to the end.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use serde::Serialize;
use serde::de::DeserializeOwned;
use stithy_core::{AccountEnv, AccountIo, HarnessAdapter, ProgramOutput, ProgramRun, RunnerError, RunnerResult};

#[allow(unsafe_code)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../../crates/plugin-host/wit",
        world: "harness-with-bridge",
        pub_export_macro: true,
        default_bindings_module: "stithy_harness_sdk::bindings",
    });
}

use bindings::stithy::plugin::{account, log};

pub use bindings::export;
pub use stithy_core;

/// Writes to the plugin's log (its page in the marketplace → Log).
pub fn log_info(message: &str) {
    log::log(log::Level::Info, message);
}

/// The session's account, through the plugin's imports.
pub struct Account;

#[async_trait::async_trait]
impl AccountIo for Account {
    async fn env(&self) -> AccountEnv {
        account::env().into_iter().collect()
    }

    async fn find_program(&self, name: &str) -> Option<PathBuf> {
        account::find_program(name).map(PathBuf::from)
    }

    async fn run_program(&self, run: &ProgramRun) -> RunnerResult<ProgramOutput> {
        let run = serde_json::to_string(run).map_err(|e| RunnerError::Invalid(e.to_string()))?;
        let output = account::run_program(&run).map_err(RunnerError::Invalid)?;
        serde_json::from_str(&output).map_err(|e| RunnerError::Invalid(e.to_string()))
    }

    async fn read_file(&self, path: &Path, max_bytes: u64) -> RunnerResult<Option<String>> {
        account::read_file(&path.to_string_lossy(), max_bytes).map_err(RunnerError::Invalid)
    }

    async fn list_dir(&self, path: &Path) -> RunnerResult<Vec<String>> {
        account::list_dir(&path.to_string_lossy()).map_err(RunnerError::Invalid)
    }
}

/// Runs a future that never waits (the account answers at once) to its end.
pub fn now<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
    }
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|e| panic!("the answer doesn't serialize: {e}"))
}

fn parse<T: DeserializeOwned>(what: &str, text: &str) -> T {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not {what}: {e}"))
}

/// The exports, each answering with `adapter`: what [`harness!`] forwards to.
pub mod answer {
    use super::*;

    pub fn describe(a: &dyn HarnessAdapter) -> String {
        json(a.descriptor())
    }
    pub fn assets(a: &dyn HarnessAdapter) -> Vec<(String, String)> {
        a.assets().into_iter().map(|x| (x.name, x.content)).collect()
    }
    pub fn launch(a: &dyn HarnessAdapter, request: String) -> String {
        json(&now(a.launch(&Account, &parse("a LaunchRequest", &request))))
    }
    pub fn interpret(a: &dyn HarnessAdapter, payload: String) -> String {
        json(&now(a.interpret(&parse("JSON", &payload))))
    }
    pub fn models(a: &dyn HarnessAdapter) -> String {
        json(&now(a.models(&Account)))
    }
    pub fn sandbox_paths(a: &dyn HarnessAdapter) -> String {
        json(&now(a.sandbox_paths(&Account)))
    }
    /// An operation (`stithy_core::harness::ops`) answered with the adapter's
    /// method for it; an unknown one is an error.
    pub fn call(a: &dyn HarnessAdapter, op: String, request: String) -> Result<String, String> {
        use stithy_core::harness::ops;

        fn req<T: DeserializeOwned>(op: &str, request: &str) -> Result<T, String> {
            serde_json::from_str(request).map_err(|e| format!("{op}: {e}"))
        }
        let r = request.as_str();
        Ok(match op.as_str() {
            ops::SCREEN_PERMISSION_MODE => json(&now(a.permission_mode_on_screen(&req::<ops::Screen>(&op, r)?.screen))),
            ops::SCREEN_STARTUP_QUESTION => json(&now(a.startup_question(&req::<ops::Screen>(&op, r)?.screen))),
            ops::SCREEN_TRUST_ANSWER => json(&now(a.trust_answer(&req::<ops::Screen>(&op, r)?.screen))),
            ops::TRANSCRIPTS_DEFAULT => {
                let q: ops::DefaultTranscript = req(&op, r)?;
                json(&now(a.default_transcript(&Account, &q.cwd, &q.conversation)))
            }
            ops::TRANSCRIPTS_PARSE => json(&now(a.parse_transcript(&req::<ops::Content>(&op, r)?.content))),
            ops::TRANSCRIPTS_IMAGE => {
                let q: ops::Image = req(&op, r)?;
                json(&now(a.transcript_image(&q.content, &q.image)))
            }
            ops::TRANSCRIPTS_MODEL => json(&now(a.transcript_model(&req::<ops::Content>(&op, r)?.content))),
            ops::TRANSCRIPTS_USAGE => json(&now(a.transcript_usage(&req::<ops::Content>(&op, r)?.content))),
            ops::SUBAGENTS_LIST => {
                let q: ops::Transcript = req(&op, r)?;
                json(&now(a.subagent_transcripts(&Account, &q.transcript)))
            }
            ops::SUBAGENTS_FIND => {
                let q: ops::Subagent = req(&op, r)?;
                json(&now(a.subagent_transcript(&q.transcript, &q.agent_id)))
            }
            ops::SUBAGENTS_LINK => {
                let mut q: ops::Link = req(&op, r)?;
                now(a.link_subagents(&Account, &q.transcript, &mut q.items));
                json(&q.items)
            }
            ops::HOOKS_REPLY => json(&now(a.hook_reply(&req(&op, r)?))),
            ops::WAITS_FOLLOW_UP => {
                let q: ops::FollowUp = req(&op, r)?;
                json(&now(a.follow_up(&q.waits_on, q.text.as_deref())))
            }
            _ => return Err(format!("{op}: not an operation of this harness")),
        })
    }
    pub fn said(said: stithy_core::bridge::Said) -> crate::bindings::exports::stithy::plugin::bridge::Said {
        crate::bindings::exports::stithy::plugin::bridge::Said {
            to_agent: said.to_agent,
            to_client: said.to_client,
        }
    }
}

/// Exports `adapter` (an expression making a [`HarnessAdapter`]) as this crate's harness plugin.
#[macro_export]
macro_rules! harness {
    ($adapter:expr) => {
        struct Plugin;

        fn adapter() -> &'static dyn $crate::stithy_core::HarnessAdapter {
            static ADAPTER: ::std::sync::LazyLock<::std::boxed::Box<dyn $crate::stithy_core::HarnessAdapter>> =
                ::std::sync::LazyLock::new(|| ::std::boxed::Box::new($adapter));
            &**ADAPTER
        }

        impl $crate::bindings::Guest for Plugin {
            fn describe() -> String {
                $crate::answer::describe(adapter())
            }
            fn assets() -> Vec<(String, String)> {
                $crate::answer::assets(adapter())
            }
            fn launch(request: String) -> String {
                $crate::answer::launch(adapter(), request)
            }
            fn interpret(payload: String) -> String {
                $crate::answer::interpret(adapter(), payload)
            }
            fn models() -> String {
                $crate::answer::models(adapter())
            }
            fn sandbox_paths() -> String {
                $crate::answer::sandbox_paths(adapter())
            }
            fn call(op: String, request: String) -> Result<String, String> {
                $crate::answer::call(adapter(), op, request)
            }
        }

        /// The chat's translator, the adapter's own.
        struct PluginTranslator(::std::cell::RefCell<::std::boxed::Box<dyn $crate::stithy_core::bridge::ChatBridge>>);

        impl $crate::bindings::exports::stithy::plugin::bridge::Guest for Plugin {
            type Translator = PluginTranslator;
        }

        impl $crate::bindings::exports::stithy::plugin::bridge::GuestTranslator for PluginTranslator {
            fn open(config: String) -> Result<$crate::bindings::exports::stithy::plugin::bridge::Translator, String> {
                let bridge = adapter().chat_bridge(&config)?;
                Ok($crate::bindings::exports::stithy::plugin::bridge::Translator::new(PluginTranslator(
                    ::std::cell::RefCell::new(bridge),
                )))
            }
            fn client_said(&self, line: String) -> $crate::bindings::exports::stithy::plugin::bridge::Said {
                $crate::answer::said(self.0.borrow_mut().client_said(&line))
            }
            fn agent_said(&self, line: String) -> $crate::bindings::exports::stithy::plugin::bridge::Said {
                $crate::answer::said(self.0.borrow_mut().agent_said(&line))
            }
        }

        $crate::export!(Plugin with_types_in $crate::bindings);
    };
}
