//! Notification channel plugins (world `channel`): one `send` per notice,
//! with the log and HTTP to the hosts their grants allow (the daemon's
//! [`Services`] checks each request).

use std::time::Duration;

use wasmtime::component::{Component, HasSelf, Linker};

use crate::block::{HttpRequest, Level};
pub use crate::tracker::Services;
use crate::{HostState, LoadError, PluginError, PluginHost, guarded};

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "channel",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::stithy::plugin::{http, log};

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

/// A channel plugin ready to send.
pub struct Channel {
    pre: bindings::ChannelPre<HostState<Data>>,
}

impl Channel {
    /// Links `component` with the log and HTTP; one that imports more fails here.
    pub fn load(host: &PluginHost, component: &Component) -> Result<Self, LoadError> {
        let mut linker: Linker<HostState<Data>> = host.linker()?;
        log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        http::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(LoadError::engine)?;
        let pre = host.prepare(&linker, component)?;
        Ok(Self {
            pre: bindings::ChannelPre::new(pre).map_err(LoadError::not_granted)?,
        })
    }

    /// Sends `notice` with the person's `settings`. The outer error is the
    /// plugin failing (counts against its health), the inner one the
    /// channel's answer.
    pub async fn send(
        &self,
        host: &PluginHost,
        services: Box<dyn Services>,
        limits: &crate::Limits,
        notice: &str,
        settings: &str,
    ) -> Result<Result<(), String>, PluginError> {
        let waiting = crate::Waiting::default();
        let data = Data {
            services,
            waiting: waiting.clone(),
        };
        let (mut store, guard) = host.store_waiting(data, limits, waiting);
        // A request may take up to 30 s.
        let wall = limits.call_time + Duration::from_secs(40);
        guarded(&guard, wall, async {
            let channel = self.pre.instantiate_async(&mut store).await?;
            channel.call_send(&mut store, notice, settings).await
        })
        .await
    }
}
