//! The plugin host's test plugin (world `fixture`). Its input picks what it does:
//! `trap` crashes, `spin` never returns, `alloc` asks for a GiB, `panic-host` makes
//! the host function it calls panic; anything else is logged and echoed.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../../crates/plugin-host/wit", world: "fixture" });

    use super::Fixture;
    export!(Fixture);
}

use bindings::stithy::plugin::{log, probe};

struct Fixture;

impl bindings::Guest for Fixture {
    fn run(input: String) -> Result<String, String> {
        match input.as_str() {
            "trap" => panic!("asked to trap"),
            "spin" => loop {
                std::hint::black_box(());
            },
            "alloc" => {
                let big = vec![1u8; 1 << 30];
                Ok(std::hint::black_box(big).len().to_string())
            }
            "panic-host" => Ok(probe::poke(true)),
            "fail" => Err("asked to fail".to_owned()),
            other => {
                log::log(log::Level::Info, other);
                Ok(format!("echo: {other}"))
            }
        }
    }
}
