//! Tool plugins (world `tool`): tools for coding agents, one `call` per use,
//! with the log, and storage and HTTP as granted (the daemon's block
//! [`Services`] checks each request).

use wasmtime::component::{Component, HasSelf, Linker};

pub use crate::block::{Granted, Services};
use crate::block::{HttpRequest, Level};
use crate::{HostState, LoadError, PluginError, PluginHost, guarded};

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "tool",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::stithy::plugin::{http, log, storage};

struct Data {
    services: Box<dyn Services>,
    waiting: crate::Waiting,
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

/// A tool plugin ready to be called.
pub struct Tool {
    pre: bindings::ToolPre<HostState<Data>>,
}

impl Tool {
    /// Links `component` with what `granted` allows; one that imports more fails here.
    pub fn load(host: &PluginHost, component: &Component, granted: Granted) -> Result<Self, LoadError> {
        let mut linker: Linker<HostState<Data>> = host.linker()?;
        log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        if granted.storage {
            storage::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        }
        if granted.http {
            http::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        }
        let pre = host.prepare(&linker, component)?;
        Ok(Self {
            pre: bindings::ToolPre::new(pre).map_err(LoadError::not_granted)?,
        })
    }

    /// Calls the plugin's tool `tool` with the agent's `args`. The outer error
    /// is the plugin failing (counts against its health), the inner one the
    /// tool's answer that it couldn't.
    pub async fn call(
        &self,
        host: &PluginHost,
        services: Box<dyn Services>,
        limits: &crate::Limits,
        tool: &str,
        args: &str,
        context: &str,
    ) -> Result<Result<String, String>, PluginError> {
        let waiting = crate::Waiting::default();
        let data = Data {
            services,
            waiting: waiting.clone(),
        };
        let (mut store, guard) = host.store_waiting(data, limits, waiting);
        // Its requests may take up to 30 s each.
        let wall = limits.call_time + std::time::Duration::from_secs(60);
        guarded(&guard, wall, async {
            let plugin = self.pre.instantiate_async(&mut store).await?;
            plugin.call_call(&mut store, tool, args, context).await
        })
        .await
    }
}
