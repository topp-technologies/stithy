//! The test plugin for agent tools (world `tool`). `echo` answers its `text`,
//! `where` the context it was called in, `count` counts its calls in storage,
//! `fetch` gets its `url`, `fail` answers an error, `trap` crashes.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../../crates/plugin-host/wit", world: "tool" });

    use super::Tools;
    export!(Tools);
}

use bindings::stithy::plugin::{http, log, storage};

struct Tools;

fn field(args: &str, key: &str) -> String {
    serde_json::from_str::<serde_json::Value>(args)
        .ok()
        .and_then(|v| v.get(key).and_then(|x| x.as_str()).map(str::to_owned))
        .unwrap_or_default()
}

impl bindings::Guest for Tools {
    fn call(tool: String, args: String, context: String) -> Result<String, String> {
        match tool.as_str() {
            "echo" => {
                log::log(log::Level::Info, "echo");
                Ok(field(&args, "text"))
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
            "fetch" => {
                let res = http::fetch(&http::Request {
                    method: "GET".into(),
                    url: field(&args, "url"),
                    headers: Vec::new(),
                    body: None,
                })?;
                Ok(format!("{} {}", res.status, String::from_utf8_lossy(&res.body)))
            }
            "fail" => Err("the deploy service said no".into()),
            "trap" => panic!("a tool crashed"),
            other => Err(format!("no tool {other}")),
        }
    }
}
