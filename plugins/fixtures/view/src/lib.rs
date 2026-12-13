//! The test plugin for a view's server side (world `view`). `echo` answers
//! its arguments, `where` the context it was called in, `count` counts its
//! calls in storage, `board` reads the project's board through Stithy's API
//! (its status and number of tasks), `make` creates the task titled `args`,
//! `fail` answers an error, `trap` crashes.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../../crates/plugin-host/wit", world: "view" });

    use super::Handler;
    export!(Handler);
}

use bindings::stithy::plugin::{api, log, storage};

fn project(context: &str) -> String {
    serde_json::from_str::<serde_json::Value>(context)
        .ok()
        .and_then(|c| c["project"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

struct Handler;

impl bindings::Guest for Handler {
    fn handle(name: String, args: String, context: String) -> Result<String, String> {
        match name.as_str() {
            "echo" => {
                log::log(log::Level::Info, "echo");
                Ok(args)
            }
            "where" => Ok(context),
            "count" => {
                let n = storage::get("n")
                    .and_then(|b| String::from_utf8(b).ok())
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0)
                    + 1;
                storage::set("n", n.to_string().as_bytes())?;
                Ok(n.to_string())
            }
            "board" => {
                let res = api::request("GET", &format!("/projects/{}/board", project(&context)), None)?;
                let tasks = serde_json::from_str::<serde_json::Value>(&res.body)
                    .ok()
                    .and_then(|b| b["tasks"].as_array().map(Vec::len))
                    .unwrap_or(0);
                Ok(format!("{{\"status\":{},\"tasks\":{tasks}}}", res.status))
            }
            "make" => {
                let body = format!("{{\"title\":{args}}}");
                let res = api::request("POST", &format!("/projects/{}/tasks", project(&context)), Some(&body))?;
                Ok(format!(
                    "{{\"status\":{},\"body\":{}}}",
                    res.status,
                    serde_json::to_string(&res.body).unwrap_or_default()
                ))
            }
            "fail" => Err("the forecast service said no".into()),
            "trap" => panic!("a view handler crashed"),
            other => Err(format!("no call {other}")),
        }
    }
}
