//! A harness plugin's chat translator (`stithy:plugin/bridge`), run
//! by `stithyd acp-bridge` for one session, as long as its agent runs. The
//! component is the harness plugin's own; only its translator is used, so
//! the host interfaces it imports trap and WASI has nothing to reach (no
//! files, no network, no environment). Each call has a fuel budget: a
//! translator that loops is stopped rather than holding the agent up.
//!
//! Compiling the component takes about a second. The runner that writes it
//! next to the harness's other files compiles it once ([`warm`]) into a
//! cache beside it; a bridge finds it there by the component's hash. The
//! cache is written only outside the agent's sandbox (the sandbox sees it
//! read-only), so no agent can plant compiled code another session runs.

use std::path::Path;

use wasmtime::component::{Component, Linker, ResourceAny, ResourceTable};
use wasmtime::{Cache, CacheConfig, Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

pub use stithy_core::bridge::Said;

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "chat-bridge",
        exports: { default: async },
    });
}

/// What one line may cost the translator.
const FUEL_PER_LINE: u64 = 2_000_000_000;
/// The most memory the translator may grow to.
const MEMORY: usize = 256 << 20;

struct State {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// One session's translator.
pub struct Bridge {
    store: Store<State>,
    bindings: bindings::ChatBridge,
    translator: ResourceAny,
}

/// The engine every translator runs in; with `cache`, compiled components
/// are looked up (and kept) there. The same settings for [`warm`] and
/// [`Bridge::open`]: the cache finds a component by them too.
fn engine(cache: Option<&Path>) -> Result<Engine, String> {
    let mut c = Config::new();
    c.wasm_component_model(true).consume_fuel(true);
    // A cache that can't be opened (a folder that isn't there) only costs the compile.
    if let Some(dir) = cache {
        let mut config = CacheConfig::new();
        config.with_directory(dir);
        if let Ok(cache) = Cache::new(config) {
            c.cache(Some(cache));
        }
    }
    Engine::new(&c).map_err(|e| format!("{e:#}"))
}

/// Compiles a harness's component into `cache`, for the bridges that start
/// later to find it compiled.
pub fn warm(component: &[u8], cache: &Path) -> Result<(), String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let engine = engine(Some(cache))?;
    Component::new(&engine, component).map_err(|e| format!("its WebAssembly: {e:#}"))?;
    Ok(())
}

impl Bridge {
    /// Opens the harness's component (compiled from `cache` when it is there)
    /// and its translator with `config` (what its launch put in
    /// `LaunchSpec::bridge`).
    pub async fn open(component: &[u8], config: &str, cache: Option<&Path>) -> Result<Self, String> {
        let engine = engine(cache)?;
        let component = Component::new(&engine, component).map_err(|e| format!("its WebAssembly: {e:#}"))?;
        let mut linker: Linker<State> = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(|e| format!("{e:#}"))?;
        linker
            .define_unknown_imports_as_traps(&component)
            .map_err(|e| format!("{e:#}"))?;
        let state = State {
            wasi: WasiCtx::builder()
                .allow_tcp(false)
                .allow_udp(false)
                .allow_ip_name_lookup(false)
                .build(),
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new().memory_size(MEMORY).build(),
        };
        let mut store = Store::new(&engine, state);
        store.limiter(|s| &mut s.limits);
        store.set_fuel(FUEL_PER_LINE).map_err(|e| format!("{e:#}"))?;
        let bindings = bindings::ChatBridge::instantiate_async(&mut store, &component, &linker)
            .await
            .map_err(|e| format!("it has no chat bridge: {e:#}"))?;
        let translator = bindings
            .stithy_plugin_bridge()
            .translator()
            .call_open(&mut store, config)
            .await
            .map_err(|e| format!("{e:#}"))??;
        Ok(Self {
            store,
            bindings,
            translator,
        })
    }

    /// A line from Stithy (ACP).
    pub async fn client_said(&mut self, line: &str) -> Result<Said, String> {
        self.call(line, true).await
    }

    /// A line from the agent.
    pub async fn agent_said(&mut self, line: &str) -> Result<Said, String> {
        self.call(line, false).await
    }

    async fn call(&mut self, line: &str, client: bool) -> Result<Said, String> {
        self.store.set_fuel(FUEL_PER_LINE).map_err(|e| format!("{e:#}"))?;
        let t = self.bindings.stithy_plugin_bridge().translator();
        let said = if client {
            t.call_client_said(&mut self.store, self.translator, line).await
        } else {
            t.call_agent_said(&mut self.store, self.translator, line).await
        }
        .map_err(|e| format!("the translator failed: {e:#}"))?;
        Ok(Said {
            to_agent: said.to_agent,
            to_client: said.to_client,
        })
    }
}
