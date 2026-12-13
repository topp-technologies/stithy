//! Plugins that bring kinds of node (world `block`): their steps and gates,
//! with the host functions their grants allow.

use std::time::Duration;

use wasmtime::component::{Component, HasSelf, Linker};

use crate::{HostState, LoadError, PluginError, PluginHost, guarded};

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "block",
        imports: { default: async },
        exports: { default: async },
    });
}

pub use bindings::stithy::plugin::flow::{Context, GateAnswer, StepEnd};
pub use bindings::stithy::plugin::http::{Request as HttpRequest, Response as HttpResponse};
pub use bindings::stithy::plugin::log::Level;
use bindings::stithy::plugin::{http, log, storage};

/// What Stithy does for a plugin while it runs: its log, its storage, its
/// requests. The daemon's; one per call.
#[async_trait::async_trait]
pub trait Services: Send + Sync + 'static {
    async fn log(&self, level: Level, message: String);
    async fn storage_get(&self, key: String) -> Option<Vec<u8>>;
    async fn storage_set(&self, key: String, value: Vec<u8>) -> Result<(), String>;
    async fn storage_delete(&self, key: String);
    async fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, String>;
}

/// The host data of one call.
pub struct Data {
    services: Box<dyn Services>,
    /// The host's time on the plugin's requests and storage: not the plugin's own.
    waiting: crate::Waiting,
}

impl log::Host for Data {
    async fn log(&mut self, level: log::Level, message: String) {
        self.services.log(level, message).await;
    }
}

impl storage::Host for Data {
    async fn get(&mut self, key: String) -> Option<Vec<u8>> {
        self.waiting.on(self.services.storage_get(key)).await
    }
    async fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        self.waiting.on(self.services.storage_set(key, value)).await
    }
    async fn delete(&mut self, key: String) {
        self.waiting.on(self.services.storage_delete(key)).await;
    }
}

impl http::Host for Data {
    async fn fetch(&mut self, request: http::Request) -> Result<http::Response, String> {
        self.waiting.on(self.services.fetch(request)).await
    }
}

impl bindings::stithy::plugin::flow::Host for Data {}

/// What a plugin was allowed besides its log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Granted {
    pub storage: bool,
    pub http: bool,
}

/// The host interfaces a component imports, by what granting them is called:
/// `storage`, `http`. Anything else it imports (but the log and WASI) is
/// returned as is, and can't be granted.
pub fn asks(host: &PluginHost, component: &Component) -> Vec<String> {
    host.imports(component)
        .into_iter()
        .filter(|i| {
            !i.starts_with("wasi:") && !i.starts_with("stithy:plugin/log@") && !i.starts_with("stithy:plugin/flow@")
        })
        .map(|i| {
            if i.starts_with("stithy:plugin/storage@") {
                "storage".to_owned()
            } else if i.starts_with("stithy:plugin/http@") {
                "http".to_owned()
            } else if i.starts_with("stithy:plugin/api@") {
                "api".to_owned()
            } else {
                i
            }
        })
        .collect()
}

/// A block plugin ready to be called: compiled and linked with its grants.
pub struct Block {
    pre: bindings::BlockPre<HostState<Data>>,
}

impl Block {
    /// Links `component` with what `granted` allows; one that imports more
    /// fails here.
    pub fn load(host: &PluginHost, component: &Component, granted: Granted) -> Result<Self, LoadError> {
        let mut linker: Linker<HostState<Data>> = host.linker()?;
        log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        bindings::stithy::plugin::flow::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data)
            .map_err(LoadError::engine)?;
        if granted.storage {
            storage::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        }
        if granted.http {
            http::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        }
        let pre = host.prepare(&linker, component)?;
        Ok(Self {
            pre: bindings::BlockPre::new(pre).map_err(LoadError::not_granted)?,
        })
    }

    /// Runs a step of the plugin's `kind`. The outer error is the plugin
    /// failing (counts against its health), the inner one the step failing.
    pub async fn run_step(
        &self,
        host: &PluginHost,
        services: Box<dyn Services>,
        limits: &crate::Limits,
        kind: &str,
        config: &str,
        context: &Context,
    ) -> Result<Result<StepEnd, String>, PluginError> {
        let waiting = crate::Waiting::default();
        let data = Data {
            services,
            waiting: waiting.clone(),
        };
        let (mut store, guard) = host.store_waiting(data, limits, waiting);
        guarded(&guard, wall(limits), async {
            let block = self.pre.instantiate_async(&mut store).await?;
            block.call_run_step(&mut store, kind, config, context).await
        })
        .await
    }

    /// Asks a gate of the plugin's `kind`.
    pub async fn judge_gate(
        &self,
        host: &PluginHost,
        services: Box<dyn Services>,
        limits: &crate::Limits,
        kind: &str,
        config: &str,
        context: &Context,
    ) -> Result<Result<GateAnswer, String>, PluginError> {
        let waiting = crate::Waiting::default();
        let data = Data {
            services,
            waiting: waiting.clone(),
        };
        let (mut store, guard) = host.store_waiting(data, limits, waiting);
        guarded(&guard, wall(limits), async {
            let block = self.pre.instantiate_async(&mut store).await?;
            block.call_judge_gate(&mut store, kind, config, context).await
        })
        .await
    }
}

/// The whole call's bound: the plugin's own time and its requests' (each up to 30 s).
fn wall(limits: &crate::Limits) -> Duration {
    limits.call_time + Duration::from_secs(60)
}
