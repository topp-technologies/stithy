//! The server side of a plugin's views (world `view`): one `handle` per
//! call a view makes, with the log, and storage and HTTP as granted (the
//! daemon's block [`Services`] checks each request).

use wasmtime::component::{Component, HasSelf, Linker};

pub use crate::block::{Granted, Services};
use crate::block::{HttpRequest, Level};
use crate::{HostState, LoadError, PluginError, PluginHost, guarded};

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "view",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::stithy::plugin::{api, http, log, storage};

/// Stithy's API for one call, as the person it is for (the daemon checks
/// each request against what the plugin was allowed).
#[async_trait::async_trait]
pub trait Api: Send + Sync + 'static {
    /// The status and the JSON body; an error when it couldn't be made.
    async fn request(&self, method: String, path: String, body: Option<String>) -> Result<(u16, String), String>;
}

/// A view's call: its name, its arguments and where it comes from (JSON).
pub struct ViewCall<'a> {
    pub name: &'a str,
    pub args: &'a str,
    pub context: &'a str,
}

struct Data {
    services: Box<dyn Services>,
    api: Box<dyn Api>,
    waiting: crate::Waiting,
}

impl api::Host for Data {
    async fn request(&mut self, method: String, path: String, body: Option<String>) -> Result<api::Response, String> {
        let (status, body) = self.waiting.on(self.api.request(method, path, body)).await?;
        Ok(api::Response { status, body })
    }
}

impl log::Host for Data {
    async fn log(&mut self, level: log::Level, message: String) {
        let level = match level {
            log::Level::Debug => Level::Debug,
            log::Level::Info => Level::Info,
            log::Level::Warn => Level::Warn,
            log::Level::Error => Level::Error,
        };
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
        let request = HttpRequest {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body: request.body,
        };
        let answer = self.waiting.on(self.services.fetch(request)).await?;
        Ok(http::Response {
            status: answer.status,
            headers: answer.headers,
            body: answer.body,
        })
    }
}

/// A plugin's view handler ready to be called.
pub struct ViewHandler {
    pre: bindings::ViewPre<HostState<Data>>,
}

impl ViewHandler {
    /// Links `component` with what `granted` allows, and the API when it
    /// asks for parts of it; one that imports more fails here.
    pub fn load(host: &PluginHost, component: &Component, granted: Granted, with_api: bool) -> Result<Self, LoadError> {
        let mut linker: Linker<HostState<Data>> = host.linker()?;
        log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        if granted.storage {
            storage::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        }
        if granted.http {
            http::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        }
        if with_api {
            api::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        }
        let pre = host.prepare(&linker, component)?;
        Ok(Self {
            pre: bindings::ViewPre::new(pre).map_err(LoadError::not_granted)?,
        })
    }

    /// Answers a view's call `name` with its `args`. The outer error is the
    /// plugin failing (counts against its health), the inner one the
    /// plugin's answer that it couldn't.
    pub async fn call(
        &self,
        host: &PluginHost,
        services: Box<dyn Services>,
        api: Box<dyn Api>,
        limits: &crate::Limits,
        call: ViewCall<'_>,
    ) -> Result<Result<String, String>, PluginError> {
        let waiting = crate::Waiting::default();
        let data = Data {
            services,
            api,
            waiting: waiting.clone(),
        };
        let (mut store, guard) = host.store_waiting(data, limits, waiting);
        // Its requests may take up to 30 s each.
        let wall = limits.call_time + std::time::Duration::from_secs(60);
        guarded(&guard, wall, async {
            let plugin = self.pre.instantiate_async(&mut store).await?;
            plugin.call_handle(&mut store, call.name, call.args, call.context).await
        })
        .await
    }
}
