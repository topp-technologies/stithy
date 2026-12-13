//! Harnesses as plugins (world `harness`): a [`WasmHarness`] is a
//! [`HarnessAdapter`] whose answers come from WebAssembly.
//!
//! The adapter's calls get the session's account as a borrowed [`AccountIo`],
//! which can't go into a store (it must be `'static`). So the plugin's
//! `account` calls are sent over a channel to the call itself, which answers
//! them with the borrowed account while the plugin runs, in the same task.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::future::Either;
use serde::de::DeserializeOwned;
use stithy_core::fence::{Fence, FencedIo};
use stithy_core::harness::ops;
use stithy_core::{
    AccountEnv, AccountIo, AgentSignal, ChatImage, ChatItem, HarnessAdapter, HarnessAsset, HarnessDescriptor,
    HookContext, ImageData, Key, LaunchRequest, LaunchSpec, ModelInfo, ModelUsage, ProgramOutput, ProgramRun,
    SandboxPaths,
};
use tokio::sync::{mpsc, oneshot};
use wasmtime::Store;
use wasmtime::component::{Component, HasSelf, Linker};

use crate::{HostState, Limits, LoadError, PluginError, PluginHost, Waiting, guarded};

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "harness",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::stithy::plugin::{account, log};

pub use bindings::stithy::plugin::log::Level;

/// What the daemon hears of a harness plugin: its log lines and its failures,
/// which count against its health.
pub trait Watch: Send + Sync + 'static {
    fn log(&self, level: Level, message: String);
    /// A call failed: `call` is the export's name (`interpret`). The adapter
    /// answers as if the harness knew nothing (no signals, no items).
    fn failed(&self, call: &str, error: &PluginError);
}

/// The plugin asking for something of the account, answered by the call.
enum Ask {
    Env(oneshot::Sender<AccountEnv>),
    Find(String, oneshot::Sender<Option<PathBuf>>),
    Run(ProgramRun, oneshot::Sender<Result<ProgramOutput, String>>),
    Read(PathBuf, u64, oneshot::Sender<Result<Option<String>, String>>),
    List(PathBuf, oneshot::Sender<Result<Vec<String>, String>>),
}

const NO_ACCOUNT: &str = "there is no account in this call";

impl Ask {
    async fn answer(self, io: Option<&dyn AccountIo>) {
        // A receiver that is gone (the call ended) needs no answer.
        match (self, io) {
            (Self::Env(reply), Some(io)) => drop(reply.send(io.env().await)),
            (Self::Env(reply), None) => drop(reply.send(AccountEnv::new())),
            (Self::Find(name, reply), Some(io)) => drop(reply.send(io.find_program(&name).await)),
            (Self::Find(_, reply), None) => drop(reply.send(None)),
            (Self::Run(run, reply), Some(io)) => {
                drop(reply.send(io.run_program(&run).await.map_err(|e| e.to_string())))
            }
            (Self::Run(_, reply), None) => drop(reply.send(Err(NO_ACCOUNT.into()))),
            (Self::Read(path, max, reply), Some(io)) => {
                drop(reply.send(io.read_file(&path, max).await.map_err(|e| e.to_string())));
            }
            (Self::Read(_, _, reply), None) => drop(reply.send(Err(NO_ACCOUNT.into()))),
            (Self::List(path, reply), Some(io)) => {
                drop(reply.send(io.list_dir(&path).await.map_err(|e| e.to_string())))
            }
            (Self::List(_, reply), None) => drop(reply.send(Err(NO_ACCOUNT.into()))),
        }
    }
}

/// The host data of one call.
pub struct Data {
    account: mpsc::UnboundedSender<Ask>,
    /// The account's time (reading files, running programs): not the plugin's own.
    waiting: Waiting,
    watch: Arc<dyn Watch>,
}

impl Data {
    async fn ask<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> Ask) -> Option<T> {
        let (reply, answer) = oneshot::channel();
        self.account.send(make(reply)).ok()?;
        self.waiting.on(answer).await.ok()
    }
}

impl log::Host for Data {
    async fn log(&mut self, level: log::Level, message: String) {
        self.watch.log(level, message);
    }
}

impl account::Host for Data {
    async fn env(&mut self) -> Vec<(String, String)> {
        self.ask(Ask::Env)
            .await
            .map(|env| env.into_iter().collect())
            .unwrap_or_default()
    }

    async fn find_program(&mut self, name: String) -> Option<String> {
        let found = self.ask(|reply| Ask::Find(name, reply)).await.flatten()?;
        Some(found.to_string_lossy().into_owned())
    }

    async fn run_program(&mut self, run: String) -> Result<String, String> {
        let run: ProgramRun = serde_json::from_str(&run).map_err(|e| format!("not a ProgramRun: {e}"))?;
        let output = self
            .ask(|reply| Ask::Run(run, reply))
            .await
            .unwrap_or_else(|| Err(NO_ACCOUNT.into()))?;
        serde_json::to_string(&output).map_err(|e| e.to_string())
    }

    async fn read_file(&mut self, path: String, max_bytes: u64) -> Result<Option<String>, String> {
        self.ask(|reply| Ask::Read(path.into(), max_bytes, reply))
            .await
            .unwrap_or_else(|| Err(NO_ACCOUNT.into()))
    }

    async fn list_dir(&mut self, path: String) -> Result<Vec<String>, String> {
        self.ask(|reply| Ask::List(path.into(), reply))
            .await
            .unwrap_or_else(|| Err(NO_ACCOUNT.into()))
    }
}

/// A harness plugin, ready to be called: what it said it is, and how to start it anew for each call.
pub struct WasmHarness {
    calls: Calls,
    descriptor: HarnessDescriptor,
    assets: Vec<HarnessAsset>,
    /// Its component, for its chat's translator.
    component: Option<Arc<[u8]>>,
    /// It exports `bridge`.
    bridges: bool,
}

/// How to call the plugin: a fresh instance per call.
struct Calls {
    host: Arc<PluginHost>,
    pre: bindings::HarnessPre<HostState<Data>>,
    limits: Limits,
    watch: Arc<dyn Watch>,
    /// What it may reach in the accounts: each of its account calls is held to it.
    fence: Fence,
}

impl WasmHarness {
    /// Keeps its component (`bytes`), which `stithyd acp-bridge` runs for its
    /// chats, if it brings a translator (the `bridge` export is optional).
    pub fn with_component(mut self, bytes: Arc<[u8]>) -> Self {
        if self.bridges {
            self.component = Some(bytes);
        }
        self
    }

    /// Links the component and asks it what it is (its descriptor and assets).
    /// Its account calls are held to `fence`.
    pub async fn load(
        host: Arc<PluginHost>,
        component: &Component,
        limits: Limits,
        fence: Fence,
        watch: Arc<dyn Watch>,
    ) -> Result<Self, LoadError> {
        let bridges = component
            .component_type()
            .exports(host.engine())
            .any(|(name, _)| name.starts_with("stithy:plugin/bridge@"));
        let mut linker: Linker<HostState<Data>> = host.linker()?;
        log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        account::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        let pre = host.prepare(&linker, component)?;
        let pre = bindings::HarnessPre::new(pre).map_err(LoadError::not_granted)?;
        let calls = Calls {
            host,
            pre,
            limits,
            watch,
            fence,
        };
        let described = calls
            .run(None, async |s, h| h.call_describe(s).await)
            .await
            .map_err(|e| LoadError::Describe(e.brief()))?;
        let descriptor = serde_json::from_str(&described)
            .map_err(|e| LoadError::Describe(format!("its description isn't a harness: {e}")))?;
        let assets = calls
            .run(None, async |s, h| h.call_assets(s).await)
            .await
            .map_err(|e| LoadError::Describe(e.brief()))?
            .into_iter()
            .map(|(name, content)| HarnessAsset { name, content })
            .collect();
        Ok(Self {
            calls,
            descriptor,
            assets,
            component: None,
            bridges,
        })
    }

    async fn ask<R>(
        &self,
        call: &str,
        io: Option<&dyn AccountIo>,
        body: impl AsyncFnOnce(&mut Store<HostState<Data>>, &bindings::Harness) -> wasmtime::Result<R>,
    ) -> Option<R> {
        self.calls.ask(call, io, body).await
    }

    fn read<T: DeserializeOwned>(&self, call: &str, json: &str) -> Option<T> {
        self.calls.read(call, json)
    }

    /// An operation through `call`, if its capability is the harness's: its
    /// answer as `T`, none when it isn't offered or failed.
    async fn op<T: DeserializeOwned>(
        &self,
        op: &str,
        io: Option<&dyn AccountIo>,
        request: &impl serde::Serialize,
    ) -> Option<T> {
        let offered = ops::capability(op).is_some_and(|c| self.descriptor.capabilities.contains(&c));
        if !offered {
            return None;
        }
        let request = serde_json::to_string(request).ok()?;
        match self
            .ask(op, io, async |s, h| h.call_call(s, op, &request).await)
            .await?
        {
            Ok(json) => self.read(op, &json),
            Err(error) => {
                self.calls
                    .watch
                    .failed(op, &PluginError::Answer(format!("{op}: {error}")));
                None
            }
        }
    }
}

impl Calls {
    /// Runs one call in a fresh instance, answering its account calls with `io`.
    async fn run<R>(
        &self,
        io: Option<&dyn AccountIo>,
        body: impl AsyncFnOnce(&mut Store<HostState<Data>>, &bindings::Harness) -> wasmtime::Result<R>,
    ) -> Result<R, PluginError> {
        let (account, mut asks) = mpsc::unbounded_channel();
        let waiting = Waiting::default();
        let data = Data {
            account,
            waiting: waiting.clone(),
            watch: self.watch.clone(),
        };
        let (mut store, guard) = self.host.store_waiting(data, &self.limits, waiting);
        let fenced = io.map(|io| FencedIo::new(io, &self.fence));
        let io: Option<&dyn AccountIo> = fenced.as_ref().map(|f| f as &dyn AccountIo);
        let pre = &self.pre;
        let calling = guarded(&guard, wall(&self.limits), async {
            let harness = pre.instantiate_async(&mut store).await?;
            body(&mut store, &harness).await
        });
        let serving = async move {
            while let Some(ask) = asks.recv().await {
                ask.answer(io).await;
            }
        };
        let (calling, serving) = (std::pin::pin!(calling), std::pin::pin!(serving));
        match futures::future::select(calling, serving).await {
            Either::Left((result, _)) => result,
            // The channel closes only with the store, which the call holds.
            Either::Right(((), calling)) => calling.await,
        }
    }

    /// As [`run`](Self::run); a failure is told to the daemon and answered with nothing.
    async fn ask<R>(
        &self,
        call: &str,
        io: Option<&dyn AccountIo>,
        body: impl AsyncFnOnce(&mut Store<HostState<Data>>, &bindings::Harness) -> wasmtime::Result<R>,
    ) -> Option<R> {
        match self.run(io, body).await {
            Ok(value) => Some(value),
            Err(error) => {
                self.watch.failed(call, &error);
                None
            }
        }
    }

    /// JSON the plugin answered, as `T`; what doesn't read is a failure of the plugin.
    fn read<T: DeserializeOwned>(&self, call: &str, json: &str) -> Option<T> {
        match serde_json::from_str(json) {
            Ok(value) => Some(value),
            Err(e) => {
                self.watch.failed(call, &PluginError::Answer(format!("{call}: {e}")));
                None
            }
        }
    }
}

/// The whole call's bound: the plugin's own time and the account's (files, programs).
fn wall(limits: &Limits) -> Duration {
    limits.call_time + Duration::from_secs(60)
}

#[async_trait::async_trait]
impl HarnessAdapter for WasmHarness {
    fn descriptor(&self) -> &HarnessDescriptor {
        &self.descriptor
    }

    fn fence(&self) -> Option<&Fence> {
        Some(&self.calls.fence)
    }

    fn assets(&self) -> Vec<HarnessAsset> {
        self.assets.clone()
    }

    fn bridge_component(&self) -> Option<Arc<[u8]>> {
        self.component.clone()
    }

    async fn launch(&self, io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        let fallback = || LaunchSpec {
            bridge: None,
            argv: vec![request.program.clone()],
            env: Vec::new(),
            harness_session_id: None,
        };
        let Ok(json) = serde_json::to_string(request) else {
            return fallback();
        };
        let spec = self
            .ask("launch", Some(io), async |s, h| h.call_launch(s, &json).await)
            .await;
        let spec: Option<LaunchSpec> = spec.and_then(|json| self.read("launch", &json));
        // It starts its own program (Stithy's for `stithyd`), nothing else.
        let own = |argv0: &str| {
            argv0 == request.program || (self.calls.fence.allows_program("stithyd") && argv0 == request.stithy_exe)
        };
        match spec {
            Some(spec) if spec.argv.first().is_some_and(|p| own(p)) => spec,
            Some(spec) => {
                let program = spec.argv.first().cloned().unwrap_or_default();
                self.calls.watch.failed(
                    "launch",
                    &PluginError::Answer(format!("launch: it would start {program}, not its own program")),
                );
                fallback()
            }
            None => fallback(),
        }
    }

    async fn interpret(&self, payload: &serde_json::Value) -> Vec<AgentSignal> {
        let payload = payload.to_string();
        let json = self
            .ask("interpret", None, async |s, h| h.call_interpret(s, &payload).await)
            .await;
        json.and_then(|json| self.read("interpret", &json)).unwrap_or_default()
    }

    async fn models(&self, io: &dyn AccountIo) -> Vec<ModelInfo> {
        let json = self.ask("models", Some(io), async |s, h| h.call_models(s).await).await;
        json.and_then(|json| self.read("models", &json)).unwrap_or_default()
    }

    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        let json = self
            .ask("sandbox-paths", Some(io), async |s, h| h.call_sandbox_paths(s).await)
            .await;
        let paths = json
            .and_then(|json| self.read("sandbox-paths", &json))
            .unwrap_or_default();
        self.calls.fence.sandbox_paths(&io.env().await, paths)
    }

    async fn permission_mode_on_screen(&self, screen: &str) -> Option<String> {
        let request = ops::Screen { screen: screen.into() };
        self.op(ops::SCREEN_PERMISSION_MODE, None, &request).await.flatten()
    }

    async fn default_transcript(&self, io: &dyn AccountIo, cwd: &Path, harness_session_id: &str) -> Option<PathBuf> {
        let request = ops::DefaultTranscript {
            cwd: cwd.to_owned(),
            conversation: harness_session_id.into(),
        };
        self.op(ops::TRANSCRIPTS_DEFAULT, Some(io), &request).await.flatten()
    }

    async fn parse_transcript(&self, content: &str) -> Vec<ChatItem> {
        let request = ops::Content {
            content: content.into(),
        };
        self.op(ops::TRANSCRIPTS_PARSE, None, &request)
            .await
            .unwrap_or_default()
    }

    async fn transcript_image(&self, content: &str, image: &ChatImage) -> Option<ImageData> {
        let request = ops::Image {
            content: content.into(),
            image: image.clone(),
        };
        self.op(ops::TRANSCRIPTS_IMAGE, None, &request).await.flatten()
    }

    async fn transcript_model(&self, content: &str) -> Option<String> {
        let request = ops::Content {
            content: content.into(),
        };
        self.op(ops::TRANSCRIPTS_MODEL, None, &request).await.flatten()
    }

    async fn transcript_usage(&self, content: &str) -> Vec<ModelUsage> {
        let request = ops::Content {
            content: content.into(),
        };
        self.op(ops::TRANSCRIPTS_USAGE, None, &request)
            .await
            .unwrap_or_default()
    }

    async fn subagent_transcripts(&self, io: &dyn AccountIo, transcript: &Path) -> Vec<PathBuf> {
        let request = ops::Transcript {
            transcript: transcript.to_owned(),
        };
        self.op(ops::SUBAGENTS_LIST, Some(io), &request)
            .await
            .unwrap_or_default()
    }

    async fn subagent_transcript(&self, transcript: &Path, agent_id: &str) -> Option<PathBuf> {
        let request = ops::Subagent {
            transcript: transcript.to_owned(),
            agent_id: agent_id.into(),
        };
        self.op(ops::SUBAGENTS_FIND, None, &request).await.flatten()
    }

    async fn startup_question(&self, screen: &str) -> Option<String> {
        let request = ops::Screen { screen: screen.into() };
        self.op(ops::SCREEN_STARTUP_QUESTION, None, &request).await.flatten()
    }

    async fn trust_answer(&self, screen: &str) -> Option<Vec<Key>> {
        let request = ops::Screen { screen: screen.into() };
        self.op(ops::SCREEN_TRUST_ANSWER, None, &request).await.flatten()
    }

    async fn link_subagents(&self, io: &dyn AccountIo, transcript: &Path, items: &mut [ChatItem]) {
        let request = ops::Link {
            transcript: transcript.to_owned(),
            items: items.to_vec(),
        };
        let Some(linked) = self.op::<Vec<ChatItem>>(ops::SUBAGENTS_LINK, Some(io), &request).await else {
            return;
        };
        // The same items, in the same order: anything else isn't taken.
        if linked.len() == items.len() {
            for (item, new) in items.iter_mut().zip(linked) {
                *item = new;
            }
        } else {
            self.calls.watch.failed(
                ops::SUBAGENTS_LINK,
                &PluginError::Answer(format!(
                    "{}: it answered a different number of items",
                    ops::SUBAGENTS_LINK
                )),
            );
        }
    }

    async fn hook_reply(&self, hook: &HookContext) -> Option<serde_json::Value> {
        self.op::<Option<serde_json::Value>>(ops::HOOKS_REPLY, None, hook)
            .await
            .flatten()
            .filter(|v| !v.is_null())
    }

    async fn follow_up(&self, waits_on: &str, text: Option<&str>) -> Option<serde_json::Value> {
        let request = ops::FollowUp {
            waits_on: waits_on.into(),
            text: text.map(str::to_owned),
        };
        self.op::<Option<serde_json::Value>>(ops::WAITS_FOLLOW_UP, None, &request)
            .await
            .flatten()
            .filter(|v| !v.is_null())
    }
}
