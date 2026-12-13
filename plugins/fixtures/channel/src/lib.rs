//! The test plugin for notification channels (world `channel`): posts each
//! notice, as it came, to the `url` of the person's settings, with their
//! `token` (a secret) as a bearer token; a settings' `fail` makes it answer
//! that as its error.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../../crates/plugin-host/wit", world: "channel" });

    use super::Channel;
    export!(Channel);
}

use bindings::stithy::plugin::{http, log};

struct Channel;

impl bindings::Guest for Channel {
    fn send(notice: String, settings: String) -> Result<(), String> {
        let settings: serde_json::Value = serde_json::from_str(&settings).map_err(|e| e.to_string())?;
        if let Some(why) = settings.get("fail").and_then(|f| f.as_str()) {
            return Err(why.to_owned());
        }
        let url = settings.get("url").and_then(|u| u.as_str()).unwrap_or_default();
        log::log(log::Level::Info, &format!("sending to {url}"));
        let mut headers = vec![("content-type".to_owned(), "application/json".to_owned())];
        if let Some(token) = settings.get("token").and_then(|t| t.as_str()) {
            headers.push(("authorization".into(), format!("Bearer {token}")));
        }
        let res = http::fetch(&http::Request {
            method: "POST".into(),
            url: url.to_owned(),
            headers,
            body: Some(notice.into_bytes()),
        })?;
        if res.status >= 300 {
            return Err(format!("the address answered {}", res.status));
        }
        Ok(())
    }
}
