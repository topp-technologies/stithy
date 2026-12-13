//! Stithy's built-in WebAssembly plugins, embedded in the binary (see `build.rs`).

/// One embedded component: its crate's name (`fixture_basic`) and its bytes.
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    pub name: &'static str,
    pub wasm: &'static [u8],
    /// Its `stithy-plugin.toml` (empty for the host's test plugins).
    pub manifest: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/dist.rs"));

/// The test plugin of that name (`fixture_basic`).
#[cfg(feature = "fixtures")]
pub fn fixture(name: &str) -> Option<&'static [u8]> {
    FIXTURES.iter().find(|f| f.name == name).map(|f| f.wasm)
}
