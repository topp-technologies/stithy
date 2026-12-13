//! Makes a tracker plugin (world `tracker`) of an [`Importer`]:
//!
//! ```ignore
//! stithy_tracker_sdk::tracker!(|http| stithy_trackers::GitHub::new(http));
//! ```
//!
//! The importer's requests go through the plugin's `http` import, which
//! answers at once, so its futures never wait and each call runs to the end.

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

pub use stithy_core::Importer;
use stithy_trackers::http::{Answer, Client, Request, Transport};
pub use stithy_trackers::{self, dispatch};

#[allow(unsafe_code)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../../crates/plugin-host/wit",
        world: "tracker",
        pub_export_macro: true,
        default_bindings_module: "stithy_tracker_sdk::bindings",
    });
}

use bindings::stithy::plugin::http;

pub use bindings::export;

/// Requests through the host, to the hosts the plugin was granted.
struct Host;

impl Transport for Host {
    fn fetch(&self, request: Request) -> Result<Answer, String> {
        let answer = http::fetch(&http::Request {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body: request.body,
        })?;
        Ok(Answer {
            status: answer.status,
            headers: answer.headers,
            body: answer.body,
        })
    }
}

/// The client whose requests the host makes.
pub fn client() -> Client {
    Client::new(Arc::new(Host))
}

/// Runs a future that never waits (the host answers at once) to its end.
pub fn now<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
    }
}

/// Exports `call` for the importer `make` builds from the host's client.
#[macro_export]
macro_rules! tracker {
    ($make:expr) => {
        struct Tracker;

        impl $crate::bindings::Guest for Tracker {
            fn call(op: String, request: String) -> Result<String, String> {
                let http = $crate::client();
                let make: fn($crate::stithy_trackers::Client) -> _ = $make;
                let tracker = make(http);
                $crate::now($crate::dispatch(&tracker, &op, &request))
            }
        }

        $crate::export!(Tracker);
    };
}
