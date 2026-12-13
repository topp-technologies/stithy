//! The test plugin for kinds of node (world `block`). Steps: `echo` passes on
//! its `message`, `count` counts its runs in storage, `fetch` gets its `url`,
//! `fail` fails, `trap` crashes. Gate `has_text`: its `text` isn't empty.

#[allow(unsafe_code, clippy::too_many_arguments)]
mod bindings {
    wit_bindgen::generate!({ path: "../../../crates/plugin-host/wit", world: "block" });

    use super::Block;
    export!(Block);
}

use bindings::stithy::plugin::flow::{Context, GateAnswer, StepEnd};
use bindings::stithy::plugin::{http, log, storage};

struct Block;

fn field(config: &str, key: &str) -> String {
    serde_json::from_str::<serde_json::Value>(config)
        .ok()
        .and_then(|v| v.get(key).and_then(|x| x.as_str()).map(str::to_owned))
        .unwrap_or_default()
}

fn done(output: String) -> Result<StepEnd, String> {
    Ok(StepEnd {
        outcome: "done".into(),
        output: Some(output),
    })
}

impl bindings::Guest for Block {
    fn run_step(kind: String, config: String, context: Context) -> Result<StepEnd, String> {
        match kind.as_str() {
            "echo" => {
                log::log(log::Level::Info, &format!("echo in {}", context.project));
                done(field(&config, "message"))
            }
            "count" => {
                let n = storage::get("n")
                    .and_then(|b| String::from_utf8(b).ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
                    + 1;
                storage::set("n", n.to_string().as_bytes())?;
                done(n.to_string())
            }
            "fetch" => {
                let res = http::fetch(&http::Request {
                    method: "GET".into(),
                    url: field(&config, "url"),
                    headers: Vec::new(),
                    body: None,
                })?;
                done(format!("{} {}", res.status, String::from_utf8_lossy(&res.body)))
            }
            "fail" => Err("asked to fail".into()),
            "trap" => panic!("asked to trap"),
            other => Err(format!("no kind {other}")),
        }
    }

    fn judge_gate(kind: String, config: String, _context: Context) -> Result<GateAnswer, String> {
        match kind.as_str() {
            "has_text" => {
                let text = field(&config, "text");
                Ok(GateAnswer {
                    passed: !text.trim().is_empty(),
                    unsure: false,
                    reason: text.trim().is_empty().then(|| "the text is empty".to_owned()),
                })
            }
            other => Err(format!("no gate {other}")),
        }
    }
}
