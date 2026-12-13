//! Tracker plugins (world `tracker`): Jira, GitHub, GitLab and the like, one
//! `call` per operation, with the log and HTTP to the hosts their grants
//! allow (the daemon's [`Services`] checks each request).

use std::time::Duration;

use wasmtime::component::{Component, HasSelf, Linker};

use crate::block::{HttpRequest, HttpResponse, Level};
use crate::{HostState, LoadError, PluginError, PluginHost, guarded};

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "tracker",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::stithy::plugin::{http, log};

/// What Stithy does for a tracker while it runs: its log and its requests.
#[async_trait::async_trait]
pub trait Services: Send + Sync + 'static {
    async fn log(&self, level: Level, message: String);
    async fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, String>;
}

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

/// A tracker plugin ready to be called.
pub struct Tracker {
    pre: bindings::TrackerPre<HostState<Data>>,
}

impl Tracker {
    /// Links `component` with the log and HTTP; one that imports more fails here.
    pub fn load(host: &PluginHost, component: &Component) -> Result<Self, LoadError> {
        let mut linker: Linker<HostState<Data>> = host.linker()?;
        log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        http::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        let pre = host.prepare(&linker, component)?;
        Ok(Self {
            pre: bindings::TrackerPre::new(pre).map_err(LoadError::not_granted)?,
        })
    }

    /// Runs `op` with its JSON request. The outer error is the plugin failing
    /// (counts against its health), the inner one the tracker's answer.
    pub async fn call(
        &self,
        host: &PluginHost,
        services: Box<dyn Services>,
        limits: &crate::Limits,
        op: &str,
        request: &str,
    ) -> Result<Result<String, String>, PluginError> {
        let waiting = crate::Waiting::default();
        let data = Data {
            services,
            waiting: waiting.clone(),
        };
        let (mut store, guard) = host.store_waiting(data, limits, waiting);
        // A sync reads up to 500 issues, page by page, each request up to 30 s.
        let wall = limits.call_time + Duration::from_secs(600);
        guarded(&guard, wall, async {
            let tracker = self.pre.instantiate_async(&mut store).await?;
            tracker.call_call(&mut store, op, request).await
        })
        .await
    }
}
