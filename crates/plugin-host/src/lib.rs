//! Runs Stithy's WebAssembly plugins: one wasmtime engine for the daemon,
//! a fresh store per call with a memory cap and a deadline, and every failure of a
//! plugin (a trap, running out of time or memory, a panic in a host function)
//! turned into a [`PluginError`] instead of taking the daemon down.
//!
//! What a plugin may call is decided by what is linked: a [`Linker`] gets only the
//! host interfaces its grants allow, so a component that imports anything else
//! fails when it is prepared ([`PluginHost::prepare`]).

/// The version of the `stithy:plugin` WIT package (`wit/plugin.wit`) this
/// host offers; a component built against another one can't be linked.
pub const WIT_VERSION: &str = "0.1.0";

pub mod app;
pub mod block;
pub mod bridge;
pub mod channel;
mod error;
pub mod harness;
mod limits;
pub mod tool;
pub mod tracker;
pub mod view;

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::FutureExt as _;
pub use wasmtime::component::Component;
use wasmtime::component::{InstancePre, Linker, ResourceTable};
use wasmtime::{Cache, CacheConfig, Config, Engine, OptLevel, Store, UpdateDeadline};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

pub use error::{LoadError, PluginError};
use limits::Limiter;
pub use limits::Limits;

/// How often the engine's epoch advances: the granularity of deadlines, and how
/// often a busy plugin yields to the async runtime.
const EPOCH_TICK: Duration = Duration::from_millis(10);

/// Settings for the [`PluginHost`].
#[derive(Debug, Clone, Default)]
pub struct HostConfig {
    /// Where compiled components are cached between runs; none: compile every time.
    pub cache_dir: Option<PathBuf>,
}

/// The daemon's one wasmtime engine and the ticker that drives its deadlines.
/// Dropping it stops the ticker.
pub struct PluginHost {
    engine: Engine,
    stop: Arc<AtomicBool>,
}

impl PluginHost {
    pub fn new(config: &HostConfig) -> Result<Self, LoadError> {
        let mut c = Config::new();
        c.wasm_component_model(true)
            .epoch_interruption(true)
            .cranelift_opt_level(OptLevel::Speed)
            .parallel_compilation(true);
        if let Some(dir) = &config.cache_dir {
            let mut cache = CacheConfig::new();
            cache.with_directory(dir);
            c.cache(Some(Cache::new(cache).map_err(LoadError::engine)?));
        }
        let engine = Engine::new(&c).map_err(LoadError::engine)?;
        // A thread of its own: a plugin spinning on a runtime's only thread would
        // otherwise also stop the clock that is meant to stop it.
        let stop = Arc::new(AtomicBool::new(false));
        let (ticking, stopped) = (engine.clone(), stop.clone());
        std::thread::Builder::new()
            .name("plugin-epoch".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    std::thread::sleep(EPOCH_TICK);
                    ticking.increment_epoch();
                }
            })
            .map_err(LoadError::engine)?;
        Ok(Self { engine, stop })
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Compiles a component (from the cache when it was compiled before).
    pub fn compile(&self, bytes: &[u8]) -> Result<Component, LoadError> {
        Component::new(&self.engine, bytes).map_err(LoadError::compile)
    }

    /// The interfaces a component imports, e.g. `stithy:plugin/log@0.1.0`: what it
    /// asks to be allowed to call.
    pub fn imports(&self, component: &Component) -> Vec<String> {
        component
            .component_type()
            .imports(&self.engine)
            .map(|(name, _)| name.to_owned())
            .collect()
    }

    /// A linker with WASI's basics (clocks, random, empty stdio; no files, no
    /// network, no environment). Callers add the host interfaces a plugin is granted.
    pub fn linker<D: Send + 'static>(&self) -> Result<Linker<HostState<D>>, LoadError> {
        let mut linker = Linker::new(&self.engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(LoadError::engine)?;
        Ok(linker)
    }

    /// Checks that everything a component imports is in the linker, ready to be
    /// instantiated per call. An import that wasn't granted fails here.
    pub fn prepare<D: Send + 'static>(
        &self,
        linker: &Linker<HostState<D>>,
        component: &Component,
    ) -> Result<InstancePre<HostState<D>>, LoadError> {
        // Built against another version of Stithy's interfaces: say so, not "not allowed".
        if let Some(other) = self.imports(component).iter().find_map(|i| {
            let version = i.strip_prefix("stithy:plugin/")?.split_once('@')?.1;
            (version != WIT_VERSION).then(|| version.to_owned())
        }) {
            return Err(LoadError::OtherInterface(other));
        }
        linker.instantiate_pre(component).map_err(LoadError::not_granted)
    }

    /// A store for one call: `data` for the host functions, the memory cap, and a
    /// deadline counted from now.
    pub fn store<D: Send + 'static>(&self, data: D, limits: &Limits) -> (Store<HostState<D>>, Guard) {
        self.store_waiting(data, limits, Waiting::default())
    }

    /// As [`store`](Self::store); the time `waiting` counts (the host working
    /// for the plugin, as on its HTTP requests) isn't the plugin's own.
    pub fn store_waiting<D: Send + 'static>(
        &self,
        data: D,
        limits: &Limits,
        waiting: Waiting,
    ) -> (Store<HostState<D>>, Guard) {
        let guard = Guard::default();
        let wasi = WasiCtx::builder()
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .build();
        let state = HostState {
            wasi,
            table: ResourceTable::new(),
            limiter: Limiter::new(limits, guard.out_of_memory.clone()),
            data,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limiter);
        store.set_epoch_deadline(1);
        let started = Instant::now();
        let deadline = limits.call_time;
        let timed_out = guard.timed_out.clone();
        store.epoch_deadline_callback(move |_| {
            if started.elapsed().saturating_sub(waiting.total()) >= deadline {
                timed_out.store(true, Ordering::Relaxed);
                Ok(UpdateDeadline::Interrupt)
            } else {
                Ok(UpdateDeadline::Yield(1))
            }
        });
        (store, guard)
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What a store holds: WASI's context and the host data of the plugin's kind.
pub struct HostState<D> {
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: Limiter,
    pub data: D,
}

impl<D: Send> WasiView for HostState<D> {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// Time the host spent working for a plugin during one call, which isn't
/// counted against the plugin's own time.
#[derive(Debug, Clone, Default)]
pub struct Waiting(Arc<std::sync::atomic::AtomicU64>);

impl Waiting {
    /// Runs `work`, its time counted as waiting.
    pub async fn on<T>(&self, work: impl std::future::Future<Output = T>) -> T {
        let started = Instant::now();
        let out = work.await;
        let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.0.fetch_add(nanos, Ordering::Relaxed);
        out
    }

    pub fn total(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::Relaxed))
    }
}

/// Tells why a call stopped: set by the deadline and the memory cap.
#[derive(Debug, Clone, Default)]
pub struct Guard {
    timed_out: Arc<AtomicBool>,
    out_of_memory: Arc<AtomicBool>,
}

/// Runs one call into a plugin (`call` borrows the store from [`PluginHost::store`])
/// and turns whatever goes wrong into a [`PluginError`]. `wall` bounds the whole
/// call, time spent in host functions included; the store's deadline only counts
/// while WebAssembly runs.
pub async fn guarded<R>(
    guard: &Guard,
    wall: Duration,
    call: impl Future<Output = wasmtime::Result<R>>,
) -> Result<R, PluginError> {
    match tokio::time::timeout(wall, AssertUnwindSafe(call).catch_unwind()).await {
        Err(_) => Err(PluginError::Timeout),
        Ok(Err(panic)) => Err(PluginError::HostPanic(panic_message(panic.as_ref()))),
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(Ok(Err(error))) => Err(if guard.out_of_memory.load(Ordering::Relaxed) {
            PluginError::OutOfMemory
        } else if guard.timed_out.load(Ordering::Relaxed) {
            PluginError::Timeout
        } else {
            PluginError::Trap(format!("{error:#}"))
        }),
    }
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = panic.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = panic.downcast_ref::<String>() {
        s.clone()
    } else {
        "a host function panicked".to_owned()
    }
}

#[cfg(test)]
mod tests;
