//! Plugins in the daemon: installing one from its package, what an
//! admin granted it, where it is used, its health, and calling its steps and
//! gates. The WebAssembly runs in `stithy-plugin-host`; what it may do for a
//! call is [`calls::Calls`].

pub mod app;
pub mod calls;
pub mod guide;
pub mod package;
mod removal;
pub mod rules;
pub use app::{CallFor, Webhook};

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use sha2::Digest as _;
use stithy_core::catalog::EntryKind;
use stithy_core::fence::Fence;
use stithy_core::flow::{GateVerdict, KindGroup, KindInfo};
use stithy_core::plugin::{Manifest, Permissions, PluginInfo, PluginLogLine, PluginState, PluginUse};
use stithy_core::workflow::{PluginStep, render_template};
use stithy_core::{HarnessAdapter as _, Outcome, Project, ProjectId, UserId};
use stithy_plugin_host::block::{Block, Context, Granted};
use stithy_plugin_host::harness::{Level, WasmHarness, Watch};
use stithy_plugin_host::tool::Tool;
use stithy_plugin_host::view::ViewHandler;
use stithy_plugin_host::{HostConfig, Limits, PluginError, PluginHost};
use stithy_store::{PluginSource, Store};

use super::channels::{Channels, WasmChannel};
use super::harnesses::Harnesses;
use super::sealed;
use super::secrets::SecretBox;
use super::trackers::{TrackerWatch, Trackers, WasmTracker};
use super::{ServiceError, ServiceResult};

/// Failures within [`HEALTH_WINDOW`] seconds that stop a plugin.
const FAILURES_TO_STOP: i64 = 3;
const HEALTH_WINDOW: i64 = 600;

/// The kinds of node there are: the core's and those of the plugins that run.
/// Shared with whatever checks flows when they are saved.
#[derive(Clone)]
pub struct Catalog(Arc<RwLock<Vec<KindInfo>>>);

impl Default for Catalog {
    fn default() -> Self {
        Self(Arc::new(RwLock::new(stithy_core::flow::core_kinds())))
    }
}

impl Catalog {
    pub fn kinds(&self) -> Vec<KindInfo> {
        self.0.read().map(|k| k.clone()).unwrap_or_default()
    }

    fn set(&self, kinds: Vec<KindInfo>) {
        if let Ok(mut k) = self.0.write() {
            *k = kinds;
        }
    }

    /// The group of a kind, if there is one.
    pub fn group(&self, kind: &str) -> Option<KindGroup> {
        self.0.read().ok()?.iter().find(|k| k.id == kind).map(|k| k.group)
    }
}

/// A plugin that runs: its info and its linked component.
struct Loaded {
    info: PluginInfo,
    runs: Runs,
    /// What its views call on the server, if its WebAssembly has it (`handle`).
    view: Option<ViewHandler>,
    /// A working copy someone develops: its failures stop nothing.
    dev: bool,
}

/// What a loaded plugin brings: kinds of node, or tools for agents, or
/// everything at once (a long-lived plugin).
enum Runs {
    Block(Block),
    Tools(Tool),
    App(stithy_plugin_host::app::App),
    /// Views alone, with or without a handler of their calls.
    Views,
}

impl Loaded {
    fn block(&self) -> Result<&Block, String> {
        match &self.runs {
            Runs::Block(block) => Ok(block),
            Runs::Tools(_) => Err(format!("{} brings tools, not kinds of node", self.info.manifest.name)),
            Runs::App(_) => Err(format!("{} answers by its call", self.info.manifest.name)),
            Runs::Views => Err(format!("{} brings views, not kinds of node", self.info.manifest.name)),
        }
    }
}

/// A tool a plugin offers an agent, as the agent sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginTool {
    /// What the agent calls it: `<plugin>_<tool>`, `-` as `_`.
    pub name: String,
    pub plugin: String,
    pub tool: String,
    pub description: String,
    pub input: serde_json::Value,
}

/// What an agent calls a plugin's tool.
pub fn tool_name(plugin: &str, tool: &str) -> String {
    format!("{}_{tool}", plugin.replace('-', "_"))
}

#[derive(Clone)]
pub struct PluginService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    host: Arc<PluginHost>,
    /// Where the WebAssembly is kept, by SHA-256.
    dir: PathBuf,
    loaded: RwLock<HashMap<String, Arc<Loaded>>>,
    /// The working copies people develop that run WebAssembly, for
    /// them alone in place of the installed version, by person and plugin.
    dev: RwLock<HashMap<(UserId, String), Arc<Loaded>>>,
    /// Why a working copy's WebAssembly doesn't run, by person and plugin.
    dev_problems: RwLock<HashMap<(UserId, String), String>>,
    /// Who turned each person's own plugin on, by plugin id.
    uses: RwLock<HashMap<String, Vec<PluginUse>>>,
    /// One reload of `uses` at a time: two at once could leave the older read last.
    reloading_uses: tokio::sync::Mutex<()>,
    /// One reload of the plugins at a time, for the same reason: a reload
    /// that read the list before an install could otherwise finish after it.
    reloading: tokio::sync::Mutex<()>,
    /// The harness each running harness plugin is, by plugin id.
    harness_of: RwLock<HashMap<String, stithy_core::HarnessId>>,
    catalog: Catalog,
    /// The harness plugins that run.
    harnesses: Harnesses,
    /// The tracker plugins that run.
    trackers: Trackers,
    /// The notification channel plugins that run.
    channels: Channels,
    /// Opens the secret settings of the steps and gates.
    secrets: SecretBox,
    stops: tokio::sync::broadcast::Sender<Stopped>,
    /// An organisation's rules, as a build gives them.
    rules: RwLock<Arc<dyn rules::PluginRules>>,
    /// What each plugin's `config.get` answers.
    configs: RwLock<HashMap<String, serde_json::Value>>,
    /// How the server sends e-mail, which plugins with `mail` use too.
    mailer: RwLock<Option<Arc<dyn crate::services::email::Mailer>>>,
    /// The server's time zone, as the config names it.
    zone: RwLock<Option<String>>,
    /// The catalogs plugins are installed from.
    catalogs: crate::services::catalogs::Catalogs,
    /// Stithy's API for the plugins' WebAssembly, once the routes exist.
    api: RwLock<Option<Arc<dyn app::ApiGate>>>,
    /// Wakes the deliveries when something new is to be told.
    wake: tokio::sync::Notify,
    /// Installing the default set at the start: the plugins are loaded once afterwards, not
    /// all of them again after each one (that took a fresh server seconds).
    installing_defaults: std::sync::atomic::AtomicBool,
}

/// A plugin that failed too often and was stopped.
#[derive(Debug, Clone)]
pub struct Stopped {
    /// The project of the call that failed last; none for a harness's call.
    pub project: Option<ProjectId>,
    pub plugin: String,
    pub name: String,
    /// It is a harness: agents run on it.
    pub harness: bool,
    pub problem: String,
    pub at: i64,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// For whom a plugin is used: a workflow (its steps and gates, for the
/// project), or a person (their views, their agents' tools) with their
/// groups; an agent started by nobody is `Who::person(None, …)`.
#[derive(Debug, Clone, Default)]
pub struct Who {
    workflow: bool,
    user: Option<UserId>,
    groups: Vec<stithy_core::UserGroupId>,
}

impl Who {
    /// A workflow's step or gate.
    pub fn workflow() -> Self {
        Self {
            workflow: true,
            ..Self::default()
        }
    }

    pub fn person(user: Option<UserId>, groups: Vec<stithy_core::UserGroupId>) -> Self {
        Self {
            workflow: false,
            user,
            groups,
        }
    }

    pub fn user(&self) -> Option<UserId> {
        self.user
    }
}

/// Who looks at a plugin's view, and in which project (none: its settings page).
#[derive(Debug, Clone, Copy)]
pub struct Viewer {
    pub project: Option<ProjectId>,
    pub user: UserId,
}

/// What a step or gate gets to look at.
pub struct Call<'a> {
    pub project: &'a Project,
    pub input: &'a str,
    pub output: Option<&'a str>,
    /// The template values (a task's, its documents').
    pub values: &'a HashMap<String, String>,
    /// Whom it runs for (an automation's person); none: a task's workflow.
    pub person: Option<UserId>,
}

/// What the plugins that run fill in: the kinds of node, the harnesses, the
/// trackers and the notification channels there are.
#[derive(Clone, Default)]
pub struct Registries {
    pub catalog: Catalog,
    pub harnesses: Harnesses,
    pub trackers: Trackers,
    pub channels: Channels,
}

impl PluginService {
    /// Starts the host, installs the plugins that come with Stithy and loads
    /// the plugins that run. `cache` keeps compiled WebAssembly (by default
    /// `data_dir/cache/wasmtime`).
    pub async fn start(
        store: Store,
        data_dir: &std::path::Path,
        cache: Option<PathBuf>,
        registries: Registries,
        secrets: SecretBox,
        catalogs: crate::services::catalogs::Catalogs,
    ) -> anyhow::Result<Self> {
        let Registries {
            catalog,
            harnesses,
            trackers,
            channels,
        } = registries;
        let dir = data_dir.join("plugins");
        std::fs::create_dir_all(&dir)?;
        let host = PluginHost::new(&HostConfig {
            cache_dir: Some(cache.unwrap_or_else(|| data_dir.join("cache").join("wasmtime"))),
        })?;
        let service = Self {
            inner: Arc::new(Inner {
                store,
                host: Arc::new(host),
                dir,
                loaded: RwLock::new(HashMap::new()),
                dev: RwLock::new(HashMap::new()),
                dev_problems: RwLock::new(HashMap::new()),
                uses: RwLock::new(HashMap::new()),
                reloading_uses: tokio::sync::Mutex::new(()),
                reloading: tokio::sync::Mutex::new(()),
                harness_of: RwLock::new(HashMap::new()),
                catalog,
                harnesses,
                trackers,
                channels,
                secrets,
                stops: tokio::sync::broadcast::channel(16).0,
                rules: RwLock::new(Arc::new(rules::NoRules)),
                configs: RwLock::new(HashMap::new()),
                mailer: RwLock::new(None),
                zone: RwLock::new(None),
                catalogs,
                api: RwLock::new(None),
                wake: tokio::sync::Notify::new(),
                installing_defaults: std::sync::atomic::AtomicBool::new(false),
            }),
        };
        // What a start spends its time on (RUST_LOG=stithyd=debug): loading compiles a plugin
        // whose compiled form isn't cached yet.
        let step = std::time::Instant::now();
        service.inner.catalogs.refresh().await;
        tracing::debug!(ms = step.elapsed().as_millis(), "plugins: catalogs read");
        let step = std::time::Instant::now();
        service.install_defaults().await?;
        tracing::debug!(ms = step.elapsed().as_millis(), "plugins: default set installed");
        let step = std::time::Instant::now();
        service.update_all().await;
        tracing::debug!(ms = step.elapsed().as_millis(), "plugins: updates installed");
        let step = std::time::Instant::now();
        service.reload_all().await?;
        tracing::debug!(ms = step.elapsed().as_millis(), "plugins: loaded");
        // Every few hours the catalogs are read again and updates installed.
        let checking = service.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(crate::services::catalogs::CHECK_EVERY).await;
                checking.inner.catalogs.refresh().await;
                checking.update_all().await;
            }
        });
        Ok(service)
    }

    /// The default sets of the catalogs: each plugin of one is installed
    /// once, allowed all it asks as if an admin had; one an admin removed
    /// stays removed.
    async fn install_defaults(&self) -> anyhow::Result<()> {
        use std::sync::atomic::Ordering;
        self.inner.installing_defaults.store(true, Ordering::SeqCst);
        let installed = self.install_default_set().await;
        self.inner.installing_defaults.store(false, Ordering::SeqCst);
        installed
    }

    async fn install_default_set(&self) -> anyhow::Result<()> {
        let offered = self.inner.store.plugins().defaults_offered().await?;
        for (catalog, entry) in self.inner.catalogs.entries() {
            if entry.kind != EntryKind::Plugin || !entry.default || offered.contains(&entry.id) {
                continue;
            }
            if self.inner.store.plugins().get(&entry.id).await?.is_none()
                && let Err(e) = self.install_entry(&catalog, &entry, None, "", true).await
            {
                tracing::warn!(plugin = %entry.id, "installing it from the catalog {catalog}: {e}");
                continue;
            }
            self.inner.store.plugins().offer_default(&entry.id, now()).await?;
        }
        Ok(())
    }

    /// Every entry of the catalogs, with what is installed of it and its
    /// newer version.
    pub async fn offers(&self) -> ServiceResult<Vec<stithy_core::catalog::Offer>> {
        let installed = self.inner.store.plugins().list().await?;
        let removed = self.inner.store.plugins().list_removed().await?;
        let rules = self.rules();
        Ok(self
            .inner
            .catalogs
            .entries()
            .into_iter()
            .map(|(catalog, entry)| {
                let info = (entry.kind == EntryKind::Plugin)
                    .then(|| {
                        installed.iter().find(|p| {
                            p.manifest.id == entry.id
                                && (p.owner.is_none() || p.catalog.as_deref() == Some(catalog.as_str()))
                        })
                    })
                    .flatten();
                let for_people = entry.kind == EntryKind::Plugin
                    && !crate::services::catalogs::trusted_catalog(&catalog)
                    && entry
                        .newest()
                        .and_then(|v| v.manifest.as_ref())
                        .is_some_and(|m| m.not_personal().is_none());
                let update = info.and_then(|info| update_of(info, &entry)).map(|mut u| {
                    if u.waits.is_none() {
                        u.waits = rules.holds_update(&entry.id);
                    }
                    u
                });
                stithy_core::catalog::Offer {
                    kept: entry.kind == EntryKind::Plugin && removed.iter().any(|p| p.manifest.id == entry.id),
                    added: info.is_some_and(|i| i.owner.is_some()),
                    on_for_me: false,
                    for_people,
                    catalog,
                    installed: info.map(|i| i.manifest.version.clone()),
                    update,
                    entry,
                }
            })
            .collect())
    }

    /// Installs the newer versions of plugins from catalogs that don't wait
    /// for a person (asking no more, not a major version).
    pub async fn update_all(&self) {
        let offers = match self.offers().await {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!("looking for updates: {e}");
                return;
            }
        };
        for offer in offers {
            let Some(update) = &offer.update else { continue };
            if update.skipped {
                continue;
            }
            let owned = self
                .inner
                .store
                .plugins()
                .get(&offer.entry.id)
                .await
                .ok()
                .flatten()
                .is_some_and(|i| i.owner.is_some());
            if update.waits.is_some() && !owned {
                continue;
            }
            let installed = self.inner.store.plugins().get(&offer.entry.id).await.ok().flatten();
            let Some(installed) = installed.filter(|i| i.catalog.as_deref() == Some(offer.catalog.as_str())) else {
                continue;
            };
            // A person's own, from a plugin collection: each who uses it is
            // asked again for anything more it asks.
            if let Some(owner) = installed.owner {
                match self.update_own(&offer, &update.version, owner).await {
                    Ok(()) => tracing::info!(plugin = %offer.entry.id, version = %update.version, "updated"),
                    Err(e) => tracing::warn!(plugin = %offer.entry.id, "updating to {}: {e}", update.version),
                }
                continue;
            }
            match self
                .install_entry(&offer.catalog, &offer.entry, Some(&update.version), "", false)
                .await
            {
                Ok(_) => tracing::info!(plugin = %offer.entry.id, version = %update.version, "updated"),
                Err(e) => tracing::warn!(plugin = %offer.entry.id, "updating to {}: {e}", update.version),
            }
        }
    }

    async fn update_own(&self, offer: &stithy_core::catalog::Offer, version: &str, owner: UserId) -> ServiceResult<()> {
        let owner = self
            .inner
            .store
            .users()
            .get(owner)
            .await?
            .ok_or(ServiceError::NotFound)?;
        let chosen = offer.entry.version(version).ok_or(ServiceError::NotFound)?;
        let bytes = self
            .inner
            .catalogs
            .fetch(&offer.catalog, &chosen.file, &chosen.sha256)
            .await
            .map_err(ServiceError::Invalid)?;
        self.install_own_from(&bytes, &owner, Some(&offer.catalog)).await?;
        Ok(())
    }

    /// Says "not now" to a plugin's newer version: it isn't offered again
    /// until a still newer one comes.
    pub async fn skip_update(&self, id: &str, version: &str) -> ServiceResult<()> {
        self.get(id).await?;
        self.inner.store.plugins().set_skipped(id, Some(version)).await?;
        Ok(())
    }

    pub fn catalogs(&self) -> &crate::services::catalogs::Catalogs {
        &self.inner.catalogs
    }

    /// Installs a version of a catalog's plugin (none: the newest this Stithy
    /// runs), or updates the plugin to it. `allow` grants it all it asks:
    /// the person confirmed what it asks, or it is the default set.
    pub async fn install_entry(
        &self,
        catalog: &str,
        entry: &stithy_core::catalog::CatalogEntry,
        version: Option<&str>,
        by: &str,
        allow: bool,
    ) -> ServiceResult<PluginInfo> {
        if entry.kind != EntryKind::Plugin {
            return Err(ServiceError::Invalid(format!("{} isn't a plugin", entry.name)));
        }
        let chosen = match version {
            Some(v) => entry.version(v),
            None => entry.newest(),
        }
        .ok_or_else(|| {
            ServiceError::Invalid(format!(
                "{} has no version this Stithy can run (it offers plugin interface {}.{})",
                entry.name,
                stithy_core::catalog::INTERFACE_MAJOR,
                stithy_core::catalog::INTERFACE_MINOR
            ))
        })?;
        let bytes = self
            .inner
            .catalogs
            .fetch(catalog, &chosen.file, &chosen.sha256)
            .await
            .map_err(ServiceError::Invalid)?;
        self.install_package(&bytes, PluginSource::Catalog(catalog), by, allow)
            .await
    }

    /// Installs a package, or updates the plugin of the same id to it,
    /// keeping the version it had to go back to.
    async fn install_package(
        &self,
        bytes: &[u8],
        source: PluginSource<'_>,
        by: &str,
        allow: bool,
    ) -> ServiceResult<PluginInfo> {
        let package::Package {
            manifest,
            wasm,
            view,
            sql,
            digest,
            signature,
        } = package::unpack(bytes).map_err(ServiceError::Invalid)?;
        let trusted = matches!(source, PluginSource::Catalog(c) if crate::services::catalogs::trusted_catalog(c));
        if let Err(refused) = self.admit(&manifest, &digest, signature.as_ref(), false, trusted) {
            self.record_refused(&manifest, None, by, &refused).await;
            return Err(refused);
        }
        let id = manifest.id.clone();
        let old = self.inner.store.plugins().get(&id).await?;
        if old.as_ref().is_some_and(|o| o.owner.is_some()) {
            return Err(ServiceError::Conflict(format!(
                "someone's own plugin is called “{id}”: make it everyone's, or give this one another id"
            )));
        }
        self.keep_sql(&id, &sql).await?;
        self.keep_package(&id, &manifest.version, bytes).await?;
        let info = self.add(manifest, &wasm, source, None, allow).await?;
        self.keep_view(&id, &view).await?;
        self.keep_signature(&id, &digest, signature.as_ref()).await?;
        if let Some(old) = old
            && old.manifest.version != info.manifest.version
        {
            self.inner
                .store
                .plugins()
                .set_previous(&id, Some(&old.manifest.version))
                .await?;
            self.forget_packages(&id, &[&old.manifest.version, &info.manifest.version])
                .await;
        }
        self.get(&id).await
    }

    /// Keeps a plugin's package by its version, to go back to.
    async fn keep_package(&self, id: &str, version: &str, bytes: &[u8]) -> anyhow::Result<()> {
        let dir = self.inner.dir.join("packages").join(id);
        tokio::fs::create_dir_all(&dir).await?;
        tokio::fs::write(dir.join(format!("{}.stithy", file_safe(version))), bytes).await?;
        Ok(())
    }

    /// Deletes a plugin's kept packages but these versions.
    async fn forget_packages(&self, id: &str, keep: &[&str]) {
        let dir = self.inner.dir.join("packages").join(id);
        let keep: Vec<String> = keep.iter().map(|v| format!("{}.stithy", file_safe(v))).collect();
        if let Ok(mut entries) = tokio::fs::read_dir(&dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                if !keep.iter().any(|k| *k == entry.file_name().to_string_lossy()) {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
    }

    /// Goes back to the version a plugin had before its last update.
    pub async fn go_back(&self, id: &str, by: &str) -> ServiceResult<PluginInfo> {
        let info = self.get(id).await?;
        let previous = info
            .previous
            .clone()
            .ok_or_else(|| ServiceError::Invalid(format!("{} has no earlier version kept", info.manifest.name)))?;
        let path = self
            .inner
            .dir
            .join("packages")
            .join(id)
            .join(format!("{}.stithy", file_safe(&previous)));
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|_| ServiceError::Invalid(format!("{} {previous} is no longer kept", info.manifest.name)))?;
        let source = match info.catalog.as_deref() {
            Some(c) => PluginSource::Catalog(c),
            None => PluginSource::Uploaded(by),
        };
        let back = self.install_package(&bytes, source, by, true).await?;
        // Not offered again at once: going back says "not this one".
        self.inner
            .store
            .plugins()
            .set_skipped(id, Some(&info.manifest.version))
            .await?;
        Ok(back)
    }

    /// Keeps WebAssembly by its SHA-256.
    async fn keep_wasm(&self, sha256: &str, wasm: &[u8]) -> anyhow::Result<()> {
        let path = self.wasm_path(sha256);
        if !path.exists() {
            tokio::fs::write(&path, wasm).await?;
        }
        Ok(())
    }

    /// Puts a plugin's view files in place of its old ones.
    async fn keep_view(&self, id: &str, files: &[(String, Vec<u8>)]) -> anyhow::Result<()> {
        let dir = self.view_dir(id);
        let _ = tokio::fs::remove_dir_all(&dir).await;
        for (path, bytes) in files {
            let path = dir.join(path);
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(path, bytes).await?;
        }
        Ok(())
    }

    fn view_dir(&self, id: &str) -> PathBuf {
        self.inner.dir.join("views").join(id)
    }

    /// A file of a plugin's views, by its path under `view/`, while the
    /// plugin is installed and brings views.
    pub async fn view_file(&self, id: &str, path: &str) -> ServiceResult<Vec<u8>> {
        let path = stithy_core::plugin::view_path(path).ok_or(ServiceError::NotFound)?;
        let info = self.get(id).await?;
        if info.manifest.views.is_empty() {
            return Err(ServiceError::NotFound);
        }
        tokio::fs::read(self.view_dir(&info.manifest.id).join(path))
            .await
            .map_err(|_| ServiceError::NotFound)
    }

    /// Deletes WebAssembly no plugin has any more.
    async fn forget_wasm(&self, sha256: &str) -> anyhow::Result<()> {
        let plugins = self.inner.store.plugins().list().await?;
        if !plugins.iter().any(|p| p.sha256 == sha256) {
            let _ = tokio::fs::remove_file(self.wasm_path(sha256)).await;
        }
        Ok(())
    }

    pub fn catalog(&self) -> &Catalog {
        &self.inner.catalog
    }

    fn wasm_path(&self, sha256: &str) -> PathBuf {
        self.inner.dir.join(format!("{sha256}.wasm"))
    }

    /// Loads every plugin that should run; one that doesn't load is stopped
    /// with why.
    async fn reload_all(&self) -> anyhow::Result<()> {
        let _one = self.inner.reloading.lock().await;
        let plugins = self.inner.store.plugins().list().await?;
        let mut loaded = HashMap::new();
        let mut harnesses: Vec<Arc<dyn stithy_core::HarnessAdapter>> = Vec::new();
        let mut harness_of = HashMap::new();
        let mut trackers: HashMap<String, Arc<WasmTracker>> = HashMap::new();
        let mut channels = std::collections::BTreeMap::new();
        let offered: Vec<Manifest> = self
            .inner
            .catalogs
            .entries()
            .into_iter()
            .filter_map(|(_, e)| e.newest().and_then(|v| v.manifest.clone()))
            .collect();
        // Every tracker there is a plugin for, installed or in a catalog:
        // what connections to them are called.
        let known = offered
            .iter()
            .chain(plugins.iter().map(|p| &p.manifest))
            .filter_map(|m| m.tracker.clone())
            .map(|t| (t.id.clone(), t))
            .collect();
        self.inner.trackers.set_known(known);
        for info in plugins.into_iter().filter(|p| p.state == PluginState::Running) {
            if info.manifest.channel.is_some() {
                match self.load_channel(&info) {
                    Ok(channel) => {
                        channels.insert(info.manifest.id.clone(), Arc::new(channel));
                    }
                    Err(problem) => {
                        tracing::warn!(plugin = %info.manifest.id, "channel plugin not loaded: {problem}");
                        self.inner
                            .store
                            .plugins()
                            .set_state(&info.manifest.id, PluginState::Stopped, Some(&problem), now())
                            .await?;
                    }
                }
                continue;
            }
            if let Some(tracker) = &info.manifest.tracker {
                // Two plugins can't be the same tracker: the first (by id) is.
                let loaded = if trackers.contains_key(&tracker.id) {
                    Err(format!("another plugin is already the tracker “{}”", tracker.id))
                } else {
                    self.load_tracker(&info, tracker.clone())
                        .map(|t| (tracker.id.clone(), t))
                };
                match loaded {
                    Ok((key, tracker)) => {
                        trackers.insert(key, Arc::new(tracker));
                    }
                    Err(problem) => {
                        tracing::warn!(plugin = %info.manifest.id, "tracker plugin not loaded: {problem}");
                        self.inner
                            .store
                            .plugins()
                            .set_state(&info.manifest.id, PluginState::Stopped, Some(&problem), now())
                            .await?;
                    }
                }
                continue;
            }
            if info.manifest.harness {
                let loaded = self.load_harness(&info).await.and_then(|harness| {
                    // Two plugins can't be the same harness: the first (by id) is.
                    let id = harness.descriptor().id.clone();
                    match harness_of.iter().find(|(_, h)| **h == id) {
                        Some((other, _)) => Err(format!("{other} is already the harness “{id}”")),
                        None => Ok((id, harness)),
                    }
                });
                match loaded {
                    Ok((id, harness)) => {
                        harness_of.insert(info.manifest.id.clone(), id);
                        harnesses.push(Arc::new(harness));
                    }
                    Err(problem) => {
                        tracing::warn!(plugin = %info.manifest.id, "harness plugin not loaded: {problem}");
                        self.inner
                            .store
                            .plugins()
                            .set_state(&info.manifest.id, PluginState::Stopped, Some(&problem), now())
                            .await?;
                    }
                }
                continue;
            }
            match self.load(&info).await {
                Ok((runs, view)) => {
                    loaded.insert(
                        info.manifest.id.clone(),
                        Arc::new(Loaded {
                            info,
                            runs,
                            view,
                            dev: false,
                        }),
                    );
                }
                Err(problem) => {
                    tracing::warn!(plugin = %info.manifest.id, "plugin not loaded: {problem}");
                    self.inner
                        .store
                        .plugins()
                        .set_state(&info.manifest.id, PluginState::Stopped, Some(&problem), now())
                        .await?;
                }
            }
        }
        let mut kinds = stithy_core::flow::core_kinds();
        let mut ids: Vec<&String> = loaded.keys().collect();
        ids.sort();
        for id in ids {
            kinds.extend(loaded[id].info.manifest.kind_infos());
        }
        self.inner.catalog.set(kinds);
        if let Ok(mut l) = self.inner.loaded.write() {
            *l = loaded;
        }
        self.inner.harnesses.set(harnesses);
        self.inner.trackers.set(trackers);
        self.inner.channels.set(channels);
        if let Ok(mut h) = self.inner.harness_of.write() {
            *h = harness_of;
        }
        self.reload_uses().await
    }

    /// A harness plugin: linked, held to what it was granted, and asked what it is.
    async fn load_harness(&self, info: &PluginInfo) -> Result<WasmHarness, String> {
        let bytes =
            std::fs::read(self.wasm_path(&info.sha256)).map_err(|e| format!("its WebAssembly is missing: {e}"))?;
        let component = self.inner.host.compile(&bytes).map_err(|e| e.to_string())?;
        let watch = Arc::new(HarnessWatch {
            service: Arc::downgrade(&self.inner),
            info: info.clone(),
        });
        WasmHarness::load(
            self.inner.host.clone(),
            &component,
            harness_limits(),
            Fence::of(&info.granted),
            watch,
        )
        .await
        .map(|h| h.with_component(bytes.into()))
        .map_err(|e| e.to_string())
    }

    /// A tracker plugin, held to what it was granted.
    fn load_tracker(&self, info: &PluginInfo, tracker: stithy_core::TrackerInfo) -> Result<WasmTracker, String> {
        let bytes =
            std::fs::read(self.wasm_path(&info.sha256)).map_err(|e| format!("its WebAssembly is missing: {e}"))?;
        let component = self.inner.host.compile(&bytes).map_err(|e| e.to_string())?;
        let watch = Arc::new(PluginWatch {
            service: Arc::downgrade(&self.inner),
            info: info.clone(),
        });
        WasmTracker::load(
            self.inner.host.clone(),
            &component,
            tracker_limits(),
            info.granted.clone(),
            info.manifest.name.clone(),
            tracker,
            watch,
        )
    }

    /// A notification channel plugin, held to what it was granted.
    fn load_channel(&self, info: &PluginInfo) -> Result<WasmChannel, String> {
        let bytes =
            std::fs::read(self.wasm_path(&info.sha256)).map_err(|e| format!("its WebAssembly is missing: {e}"))?;
        let component = self.inner.host.compile(&bytes).map_err(|e| e.to_string())?;
        let watch = Arc::new(PluginWatch {
            service: Arc::downgrade(&self.inner),
            info: info.clone(),
        });
        WasmChannel::load(
            self.inner.host.clone(),
            &component,
            channel_limits(),
            info.granted.clone(),
            info.manifest.name.clone(),
            info.manifest.channel.as_ref().and_then(|c| c.schema.clone()),
            watch,
        )
    }

    async fn load(&self, info: &PluginInfo) -> Result<(Runs, Option<ViewHandler>), String> {
        if info.manifest.views_only() && info.sha256 == sha256_hex(&[]) {
            return Ok((Runs::Views, None));
        }
        let bytes =
            std::fs::read(self.wasm_path(&info.sha256)).map_err(|e| format!("its WebAssembly is missing: {e}"))?;
        let component = self.inner.host.compile(&bytes).map_err(|e| e.to_string())?;
        if info.manifest.app {
            self.set_up_data(info).await?;
            let app = stithy_plugin_host::app::App::load(&self.inner.host, &component, app_links(&info.manifest))
                .map_err(|e| e.to_string())?;
            return Ok((Runs::App(app), None));
        }
        // Linked as the manifest asks (installing checked the WebAssembly uses no more);
        // what an admin didn't allow is refused call by call (`Calls`), with the reason.
        let asked = &info.manifest.permissions;
        let granted = Granted {
            storage: asked.storage_kib > 0,
            http: !asked.http.is_empty(),
        };
        if info.manifest.views_only() {
            let view = ViewHandler::load(&self.inner.host, &component, granted, !asked.api.is_empty())
                .map_err(|e| e.to_string())?;
            return Ok((Runs::Views, Some(view)));
        }
        let runs = if info.manifest.tools.is_empty() {
            Block::load(&self.inner.host, &component, granted).map(Runs::Block)
        } else {
            Tool::load(&self.inner.host, &component, granted).map(Runs::Tools)
        }
        .map_err(|e| e.to_string())?;
        // Its views' calls, if it answers them too.
        let view = if info.manifest.views.is_empty() {
            None
        } else {
            ViewHandler::load(&self.inner.host, &component, granted, !asked.api.is_empty()).ok()
        };
        Ok((runs, view))
    }

    pub async fn list(&self) -> ServiceResult<Vec<PluginInfo>> {
        let mut list = self.inner.store.plugins().list().await?;
        for info in &mut list {
            self.with_harness(info);
        }
        Ok(list)
    }

    pub async fn get(&self, id: &str) -> ServiceResult<PluginInfo> {
        let mut info = self
            .inner
            .store
            .plugins()
            .get(id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        self.with_harness(&mut info);
        Ok(info)
    }

    /// Notes the harness a running harness plugin is.
    fn with_harness(&self, info: &mut PluginInfo) {
        info.harness = self
            .inner
            .harness_of
            .read()
            .ok()
            .and_then(|h| h.get(&info.manifest.id).cloned());
    }

    /// Installs a package, or updates the plugin of the same id.
    pub async fn install(&self, package: &[u8], by: &str) -> ServiceResult<PluginInfo> {
        self.install_package(package, PluginSource::Uploaded(by), by, false)
            .await
    }

    /// Installs a working copy for everyone to try, allowed what
    /// it asks: a plugin manager tries their own.
    pub async fn install_trial(&self, package: &[u8], by: &str) -> ServiceResult<PluginInfo> {
        self.install_package(package, PluginSource::Uploaded(by), by, true)
            .await
    }

    /// Refuses a package the rules don't let in.
    fn admit(
        &self,
        manifest: &Manifest,
        digest: &[u8; 32],
        signature: Option<&[u8; 64]>,
        own: bool,
        trusted: bool,
    ) -> ServiceResult<()> {
        let offered = rules::Offered {
            manifest,
            digest: Some(digest),
            signature,
            own,
            trusted,
        };
        match self.rules().refuses(&offered) {
            Some(why) => Err(ServiceError::Invalid(format!(
                "the plugin policy doesn't allow {}: {why}",
                manifest.name
            ))),
            None => Ok(()),
        }
    }

    async fn keep_signature(&self, id: &str, digest: &[u8; 32], signature: Option<&[u8; 64]>) -> ServiceResult<()> {
        use base64::Engine as _;
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let signature = signature.map(|s| base64::engine::general_purpose::STANDARD.encode(s));
        self.inner
            .store
            .plugins()
            .set_signed(id, &hex, signature.as_deref())
            .await?;
        Ok(())
    }

    /// Records what a plugin did, when the rules say to.
    pub async fn record(&self, line: stithy_core::plugin::PluginAuditLine) {
        if !self.rules().audits() {
            return;
        }
        if let Err(e) = self.inner.store.plugins().audit(&line).await {
            tracing::warn!(plugin = ?line.plugin, "recording what a plugin did: {e}");
        }
    }

    /// Counts a read through a plugin, when the rules say to.
    pub async fn record_read(&self, plugin: &str, actor: Option<UserId>, project: Option<ProjectId>) {
        if !self.rules().audits() {
            return;
        }
        let day = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();
        if let Err(e) = self
            .inner
            .store
            .plugins()
            .audit_read(&day, plugin, actor, project)
            .await
        {
            tracing::warn!(plugin, "counting a plugin's read: {e}");
        }
    }

    async fn record_refused(&self, manifest: &Manifest, actor: Option<UserId>, by: &str, refused: &ServiceError) {
        self.record(stithy_core::plugin::PluginAuditLine {
            at: now(),
            plugin: Some(manifest.id.clone()),
            actor,
            kind: stithy_core::plugin::AuditKind::Refused,
            what: format!("Adding {} {} ({by})", manifest.name, manifest.version),
            project: None,
            result: refused.to_string(),
        })
        .await;
    }

    /// Records that `actor` changed what a plugin may do or whether it runs.
    pub async fn record_grant(&self, plugin: &str, actor: Option<UserId>, what: String) {
        self.record(stithy_core::plugin::PluginAuditLine {
            at: now(),
            plugin: Some(plugin.to_owned()),
            actor,
            kind: stithy_core::plugin::AuditKind::Grant,
            what,
            project: None,
            result: "done".into(),
        })
        .await;
    }

    /// Records that `actor` changed the plugin policy: `what` says how.
    pub async fn record_policy(&self, actor: Option<UserId>, what: String) {
        self.record(stithy_core::plugin::PluginAuditLine {
            at: now(),
            plugin: None,
            actor,
            kind: stithy_core::plugin::AuditKind::Policy,
            what,
            project: None,
            result: "done".into(),
        })
        .await;
    }

    /// The rules a build gave, or none.
    pub fn rules(&self) -> Arc<dyn rules::PluginRules> {
        self.inner
            .rules
            .read()
            .map(|r| r.clone())
            .unwrap_or_else(|_| Arc::new(rules::NoRules))
    }

    /// What plugins are told of the server's config, by plugin id, and its
    /// time zone (their schedules' and `timers.zone`).
    pub fn set_configs(&self, configs: HashMap<String, serde_json::Value>, zone: Option<String>) {
        if let Ok(mut c) = self.inner.configs.write() {
            *c = configs;
        }
        if let Ok(mut z) = self.inner.zone.write() {
            *z = zone;
        }
    }

    /// The server's time zone.
    pub fn zone(&self) -> jiff::tz::TimeZone {
        let name = self.inner.zone.read().ok().and_then(|z| z.clone());
        stithy_core::schedule::time_zone(name.as_deref()).unwrap_or_else(|_| jiff::tz::TimeZone::system())
    }

    /// A plugin's config, `{}` when none is set.
    /// How the server sends e-mail (its `[email]`), for plugins with `mail`.
    pub fn set_mailer(&self, mailer: Option<Arc<dyn crate::services::email::Mailer>>) {
        if let Ok(mut m) = self.inner.mailer.write() {
            *m = mailer;
        }
    }

    pub(crate) fn mailer(&self) -> Option<Arc<dyn crate::services::email::Mailer>> {
        self.inner.mailer.read().ok().and_then(|m| m.clone())
    }

    pub fn config_of(&self, plugin: &str) -> serde_json::Value {
        self.inner
            .configs
            .read()
            .ok()
            .and_then(|c| c.get(plugin).cloned())
            .unwrap_or_else(|| serde_json::json!({}))
    }

    /// Takes an organisation's rules: plugins they don't let run are turned
    /// off, saying why; what plugins may do is cut to them as they're used.
    pub async fn set_rules(&self, rules: Arc<dyn rules::PluginRules>) -> ServiceResult<Vec<String>> {
        let ruled = rules
            .catalogs()
            .into_iter()
            .map(|(url, key)| (crate::services::catalogs::Location::parse(&url), key))
            .collect();
        if let Ok(mut r) = self.inner.rules.write() {
            *r = rules;
        }
        // The organisation's catalogs changed: read in the background.
        if self.inner.catalogs.set_ruled(ruled) {
            let service = self.clone();
            tokio::spawn(async move {
                service.inner.catalogs.refresh().await;
                service.update_all().await;
            });
        }
        let mut off = Vec::new();
        for info in self.list().await? {
            if info.state == PluginState::Disabled {
                continue;
            }
            if let Some(why) = self.refused(&info).await? {
                let problem = format!("Turned off by the plugin policy: {why}");
                self.inner
                    .store
                    .plugins()
                    .set_state(&info.manifest.id, PluginState::Disabled, Some(&problem), now())
                    .await?;
                self.inner
                    .store
                    .plugins()
                    .log(&info.manifest.id, "warn", &problem, now())
                    .await?;
                off.push(info.manifest.id);
            }
        }
        self.reload_all().await?;
        Ok(off)
    }

    /// Why the rules don't let an installed plugin run, if they don't.
    async fn refused(&self, info: &PluginInfo) -> ServiceResult<Option<String>> {
        use base64::Engine as _;
        let (digest, signature) = self.inner.store.plugins().signed(&info.manifest.id).await?;
        let digest: Option<[u8; 32]> = digest.and_then(|h| {
            (0..h.len())
                .step_by(2)
                .map(|i| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
                .collect::<Option<Vec<u8>>>()
                .and_then(|v| v.try_into().ok())
        });
        let signature: Option<[u8; 64]> = signature.and_then(|s| {
            base64::engine::general_purpose::STANDARD
                .decode(s)
                .ok()
                .and_then(|v| v.try_into().ok())
        });
        Ok(self.rules().refuses(&rules::Offered {
            manifest: &info.manifest,
            digest: digest.as_ref(),
            signature: signature.as_ref(),
            own: info.owner.is_some(),
            trusted: info
                .catalog
                .as_deref()
                .is_some_and(crate::services::catalogs::trusted_catalog),
        }))
    }

    /// Adds a plugin of `owner`'s own, or updates theirs of the same id:
    /// only views and agent tools, seen and used by those who turn it on,
    /// each with what they allow it.
    pub async fn install_own(&self, package: &[u8], owner: &stithy_core::User) -> ServiceResult<PluginInfo> {
        self.install_own_from(package, owner, None).await
    }

    /// [`Self::install_own`], from a catalog (a plugin collection's) whose
    /// newer versions then update it.
    pub async fn install_own_from(
        &self,
        package: &[u8],
        owner: &stithy_core::User,
        catalog: Option<&str>,
    ) -> ServiceResult<PluginInfo> {
        let package::Package {
            manifest,
            wasm,
            view,
            sql: _,
            digest,
            signature,
        } = package::unpack(package).map_err(ServiceError::Invalid)?;
        if let Err(refused) = self.admit(&manifest, &digest, signature.as_ref(), true, false) {
            self.record_refused(&manifest, Some(owner.id), &format!("user:{}", owner.username), &refused)
                .await;
            return Err(refused);
        }
        if let Some(why) = manifest.not_personal() {
            return Err(ServiceError::Invalid(format!(
                "{} can't be a plugin of your own: {why}",
                manifest.name
            )));
        }
        let id = manifest.id.clone();
        if let Some(old) = self.inner.store.plugins().get(&id).await?
            && old.owner != Some(owner.id)
        {
            return Err(ServiceError::Conflict(format!(
                "another plugin is called “{id}”: give yours another id"
            )));
        }
        let by = format!("user:{}", owner.username);
        let source = match catalog {
            Some(c) => PluginSource::Catalog(c),
            None => PluginSource::Uploaded(&by),
        };
        let info = self.add(manifest, &wasm, source, Some(owner.id), false).await?;
        self.keep_view(&id, &view).await?;
        self.keep_signature(&id, &digest, signature.as_ref()).await?;
        Ok(info)
    }

    /// Turns a person's own plugin on for `user` with what they allow it
    /// (never more than it asks) and where, or changes that.
    pub async fn turn_on(
        &self,
        id: &str,
        user: UserId,
        granted: &Permissions,
        projects: Option<Vec<ProjectId>>,
    ) -> ServiceResult<PluginUse> {
        let info = self.get(id).await?;
        if info.owner.is_none() {
            return Err(ServiceError::Invalid(format!("{} is for everyone", info.manifest.name)));
        }
        let turned_on_at = self
            .uses_of(id)
            .into_iter()
            .find(|u| u.user == user)
            .map_or_else(now, |u| u.turned_on_at);
        let used = PluginUse {
            user,
            granted: self.rules().cut(&granted.within(&info.manifest.permissions), true),
            asked: info.manifest.permissions.clone(),
            projects,
            turned_on_at,
        };
        self.inner.store.plugins().turn_on(id, &used).await?;
        self.reload_uses().await?;
        Ok(used)
    }

    /// Turns a person's own plugin off for `user`; what it kept for them goes.
    pub async fn turn_off(&self, id: &str, user: UserId) -> ServiceResult<()> {
        self.inner.store.plugins().turn_off(id, user).await?;
        self.reload_uses().await?;
        Ok(())
    }

    /// Who turned a person's own plugin on, and what each allowed it.
    pub fn uses_of(&self, id: &str) -> Vec<PluginUse> {
        self.inner
            .uses
            .read()
            .ok()
            .and_then(|u| u.get(id).cloned())
            .unwrap_or_default()
    }

    /// Makes a person's own plugin everyone's: it waits for a grant.
    pub async fn make_everyones(&self, id: &str) -> ServiceResult<PluginInfo> {
        let info = self.get(id).await?;
        if info.owner.is_none() {
            return Ok(info);
        }
        self.inner.store.plugins().make_everyones(id, now()).await?;
        self.reload_all().await?;
        self.get(id).await
    }

    /// Besides the admins, who may install plugins for everyone: `user:<id>`, `group:<id>`.
    pub async fn managers(&self) -> ServiceResult<Vec<String>> {
        Ok(self.inner.store.plugins().managers().await?)
    }

    /// Adds and removes managers; what others changed meanwhile stays.
    pub async fn change_managers(&self, add: &[String], remove: &[String]) -> ServiceResult<Vec<String>> {
        check_members(add)?;
        self.inner.store.plugins().change_managers(add, remove, now()).await?;
        self.managers().await
    }

    pub async fn set_managers(&self, members: &[String]) -> ServiceResult<Vec<String>> {
        check_members(members)?;
        self.inner.store.plugins().set_managers(members, now()).await?;
        self.managers().await
    }

    async fn reload_uses(&self) -> anyhow::Result<()> {
        let _one = self.inner.reloading_uses.lock().await;
        let mut uses: HashMap<String, Vec<PluginUse>> = HashMap::new();
        for (plugin, used) in self.inner.store.plugins().all_uses().await? {
            uses.entry(plugin).or_default().push(used);
        }
        if let Ok(mut u) = self.inner.uses.write() {
            *u = uses;
        }
        Ok(())
    }

    /// The plugin as `user` uses it: a person's own with what they allowed
    /// it and where; none when they didn't turn it on. Everyone's as it is.
    pub fn as_used_by(&self, info: &PluginInfo, who: &Who) -> Option<PluginInfo> {
        let rules = self.rules();
        if info.owner.is_none() {
            // Limited to groups: only their members' views and agents.
            let in_groups = |groups: &Vec<stithy_core::UserGroupId>| groups.iter().any(|g| who.groups.contains(g));
            let mut info = (who.workflow || info.groups.as_ref().is_none_or(in_groups)).then(|| info.clone())?;
            info.granted = rules.cut(&info.granted, false);
            return Some(info);
        }
        if rules.without_own(None) {
            return None;
        }
        let user = who.user?;
        let used = self.uses_of(&info.manifest.id).into_iter().find(|u| u.user == user)?;
        let mut info = info.clone();
        info.granted = rules.cut(&used.granted, true);
        info.projects = used.projects;
        Some(info)
    }

    /// Whether `info` may be used in `project` by the rules (people's own
    /// plugins don't run in a restricted project).
    fn allowed_in(&self, info: &PluginInfo, project: ProjectId) -> bool {
        info.owner.is_none() || !self.rules().without_own(Some(project))
    }

    /// The plugin as `user` uses it, if it runs and they may.
    pub async fn used_by(&self, id: &str, user: UserId) -> ServiceResult<PluginInfo> {
        let info = self.get(id).await?;
        let who = self.who(Some(user)).await?;
        self.as_used_by(&info, &who).ok_or(ServiceError::NotFound)
    }

    /// `user` (none: an agent started by nobody) with their groups.
    pub async fn who(&self, user: Option<UserId>) -> ServiceResult<Who> {
        let groups = match user {
            Some(u) => self.inner.store.user_groups().of_user(u).await?,
            None => Vec::new(),
        };
        Ok(Who::person(user, groups))
    }

    /// Who uses an everyone's plugin's views and tools: these groups'
    /// members, or (none) everyone.
    pub async fn set_groups(
        &self,
        id: &str,
        groups: Option<Vec<stithy_core::UserGroupId>>,
    ) -> ServiceResult<PluginInfo> {
        if self.get(id).await?.owner.is_some() {
            return Err(ServiceError::Invalid(
                "a person's own plugin is used by those who turn it on".into(),
            ));
        }
        self.inner.store.plugins().set_groups(id, groups.as_deref()).await?;
        self.reload_all().await?;
        self.get(id).await
    }

    /// Checks that a plugin with kinds, tools or view calls uses no more
    /// than its manifest asks and is the world it says: kinds (the `block`
    /// world), tools (`tool`) or answering its views' calls (`view`).
    fn check_component(&self, manifest: &Manifest, component: &stithy_plugin_host::Component) -> ServiceResult<()> {
        for asked in stithy_plugin_host::block::asks(&self.inner.host, component) {
            let declared = match asked.as_str() {
                "storage" => manifest.permissions.storage_kib > 0,
                "http" => !manifest.permissions.http.is_empty(),
                "api" => !manifest.permissions.api.is_empty(),
                _ => false,
            };
            if !declared {
                return Err(ServiceError::Invalid(format!(
                    "the plugin uses {asked}, which its manifest doesn't ask for"
                )));
            }
        }
        let all = Granted {
            storage: true,
            http: true,
        };
        if manifest.views_only() {
            ViewHandler::load(&self.inner.host, component, all, true).map(|_| ())
        } else if manifest.tools.is_empty() {
            Block::load(&self.inner.host, component, all).map(|_| ())
        } else {
            Tool::load(&self.inner.host, component, all).map(|_| ())
        }
        .map_err(|e| ServiceError::Invalid(e.to_string()))
    }

    /// Checks that the WebAssembly is the plugin its manifest says (a
    /// harness, or a plugin with kinds asking for no more than its manifest)
    /// and installs it.
    async fn add(
        &self,
        manifest: Manifest,
        wasm: &[u8],
        source: PluginSource<'_>,
        owner: Option<UserId>,
        allow: bool,
    ) -> ServiceResult<PluginInfo> {
        if manifest.views_only() && wasm.is_empty() {
            return self.add_views(manifest, source, owner, allow).await;
        }
        let component = self
            .inner
            .host
            .compile(wasm)
            .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        if manifest.harness {
            self.check_harness(&manifest, &component).await?;
        } else if manifest.app {
            for asked in stithy_plugin_host::block::asks(&self.inner.host, &component) {
                let asked = asked
                    .strip_prefix("stithy:plugin/")
                    .and_then(|i| i.split('@').next())
                    .unwrap_or(&asked)
                    .to_owned();
                let declared = match asked.as_str() {
                    "storage" => manifest.permissions.storage_kib > 0,
                    "http" => !manifest.permissions.http.is_empty(),
                    "api" | "timers" | "hooks" | "config" | "people" => true,
                    "tables" => !manifest.tables.is_empty(),
                    "sql" => manifest.sql,
                    "transaction" => !manifest.tables.is_empty() || manifest.sql,
                    "views" => true,
                    "connections" => manifest.permissions.connections,
                    "mcp" => manifest.permissions.mcp,
                    "repository" => manifest.permissions.repository,
                    "steps" => manifest.permissions.steps,
                    "needs" => manifest.permissions.needs,
                    "holds" => manifest.permissions.holds,
                    "mail" => manifest.permissions.mail,
                    "usage" => manifest
                        .permissions
                        .allows_api(stithy_core::plugin::ApiScope::AgentsRead),
                    "labels" => true,
                    _ => false,
                };
                if !declared {
                    return Err(ServiceError::Invalid(format!(
                        "the plugin uses {asked}, which its manifest doesn't ask for"
                    )));
                }
            }
            stithy_plugin_host::app::App::load(&self.inner.host, &component, app_links(&manifest))
                .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        } else if manifest.channel.is_some() {
            // It is a channel (the `channel` world).
            stithy_plugin_host::channel::Channel::load(&self.inner.host, &component)
                .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        } else if let Some(tracker) = &manifest.tracker {
            // It is a tracker (the `tracker` world), and no other plugin is that tracker already.
            stithy_plugin_host::tracker::Tracker::load(&self.inner.host, &component)
                .map_err(|e| ServiceError::Invalid(e.to_string()))?;
            let others = self.inner.store.plugins().list().await?;
            if let Some(other) = others.iter().find(|p| {
                p.manifest.id != manifest.id && p.manifest.tracker.as_ref().is_some_and(|t| t.id == tracker.id)
            }) {
                return Err(ServiceError::Conflict(format!(
                    "the plugin {} is already the tracker “{}”: remove it first",
                    other.manifest.name, tracker.id
                )));
            }
        } else {
            self.check_component(&manifest, &component)?;
        }
        let sha256 = sha256_hex(wasm);
        let old = self.inner.store.plugins().get(&manifest.id).await?;
        self.keep_wasm(&sha256, wasm).await?;
        self.inner
            .store
            .plugins()
            .put(&manifest, &sha256, source, owner, allow, now())
            .await?;
        if let Some(old) = old
            && old.sha256 != sha256
        {
            self.forget_wasm(&old.sha256).await?;
        }
        self.reload_after_add().await?;
        self.get(&manifest.id).await
    }

    /// After a plugin was added: all of them loaded again, unless the start installs its
    /// default set (it loads them once when that is done).
    async fn reload_after_add(&self) -> ServiceResult<()> {
        if self.inner.installing_defaults.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(());
        }
        Ok(self.reload_all().await?)
    }

    /// A plugin of views alone: nothing to compile or keep but its manifest.
    async fn add_views(
        &self,
        manifest: Manifest,
        source: PluginSource<'_>,
        owner: Option<UserId>,
        allow: bool,
    ) -> ServiceResult<PluginInfo> {
        let sha256 = sha256_hex(&[]);
        let old = self.inner.store.plugins().get(&manifest.id).await?;
        self.inner
            .store
            .plugins()
            .put(&manifest, &sha256, source, owner, allow, now())
            .await?;
        if let Some(old) = old
            && old.sha256 != sha256
        {
            self.forget_wasm(&old.sha256).await?;
        }
        self.reload_after_add().await?;
        self.get(&manifest.id).await
    }

    /// It is a harness (the `harness` world) that says what it is, and no
    /// other plugin is that harness already.
    async fn check_harness(&self, manifest: &Manifest, component: &stithy_plugin_host::Component) -> ServiceResult<()> {
        let info = PluginInfo {
            manifest: manifest.clone(),
            granted: Permissions::default(),
            state: PluginState::NeedsGrant,
            problem: None,
            catalog: None,
            previous: None,
            skipped: None,
            projects: None,
            harness: None,
            sha256: String::new(),
            owner: None,
            groups: None,
            installed_at: 0,
            updated_at: 0,
        };
        let watch = Arc::new(HarnessWatch {
            service: std::sync::Weak::new(),
            info,
        });
        let harness = WasmHarness::load(
            self.inner.host.clone(),
            component,
            harness_limits(),
            Fence::default(),
            watch,
        )
        .await
        .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        let id = &harness.descriptor().id;
        let taken = self.inner.harness_of.read().ok().and_then(|h| {
            h.iter()
                .find(|(plugin, h)| *h == id && **plugin != manifest.id)
                .map(|(p, _)| p.clone())
        });
        match taken {
            Some(other) => Err(ServiceError::Conflict(format!(
                "the plugin {other} is already the harness “{id}”: remove it first"
            ))),
            None => Ok(()),
        }
    }

    /// Allows it what an admin ticked, never more than it asks.
    pub async fn grant(&self, id: &str, granted: &Permissions) -> ServiceResult<PluginInfo> {
        let info = self.get(id).await?;
        let granted = self.rules().cut(&granted.within(&info.manifest.permissions), false);
        self.inner.store.plugins().grant(id, &granted, now()).await?;
        self.reload_all().await?;
        self.get(id).await
    }

    /// Turns it on or off; turning a stopped one on restarts it.
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> ServiceResult<PluginInfo> {
        let info = self.get(id).await?;
        if enabled && let Some(why) = self.refused(&info).await? {
            return Err(ServiceError::Invalid(format!(
                "the plugin policy doesn't allow {}: {why}",
                info.manifest.name
            )));
        }
        let state = match (enabled, info.state) {
            (false, _) => PluginState::Disabled,
            (true, PluginState::NeedsGrant) => PluginState::NeedsGrant,
            (true, _) => PluginState::Running,
        };
        self.inner.store.plugins().set_state(id, state, None, now()).await?;
        if !enabled {
            self.let_go(id).await?;
        }
        if enabled && info.state == PluginState::Stopped {
            self.inner.store.plugins().log(id, "info", "restarted", now()).await?;
        }
        self.reload_all().await?;
        self.get(id).await
    }

    /// The projects it is used in; none: every project.
    pub async fn set_projects(&self, id: &str, projects: Option<Vec<ProjectId>>) -> ServiceResult<PluginInfo> {
        self.get(id).await?;
        self.inner.store.plugins().set_projects(id, projects.as_deref()).await?;
        self.reload_all().await?;
        self.get(id).await
    }

    /// Removes it; one that came with Stithy isn't installed again.
    pub async fn remove(&self, id: &str) -> ServiceResult<()> {
        let info = self.get(id).await?;
        self.inner.store.plugins().delete(id).await?;
        self.let_go(id).await?;
        // Its WebAssembly goes unless another plugin has the same.
        self.forget_wasm(&info.sha256).await?;
        let _ = tokio::fs::remove_dir_all(self.view_dir(id)).await;
        if info.manifest.app {
            self.forget_app(id).await?;
        }
        self.reload_all().await?;
        Ok(())
    }

    /// What it paused goes on: turned off or removed, it holds nothing.
    async fn let_go(&self, id: &str) -> ServiceResult<()> {
        if self.inner.store.holds().clear_all(id).await? > 0 {
            crate::services::holds::wake();
        }
        Ok(())
    }

    pub async fn log(&self, id: &str, limit: i64) -> ServiceResult<Vec<PluginLogLine>> {
        self.get(id).await?;
        Ok(self.inner.store.plugins().log_lines(id, limit).await?)
    }

    /// The plugin a kind belongs to, if it runs and may be used in
    /// `project` (by `user`, a person's own plugin), as they use it.
    fn plugin_for(
        &self,
        kind: &str,
        project: ProjectId,
        who: &Who,
    ) -> Result<(Arc<Loaded>, PluginInfo, String), String> {
        let (plugin, own) = kind
            .split_once('/')
            .ok_or_else(|| format!("there is no kind of node “{kind}”"))?;
        if let Some(user) = who.user
            && let Some(loaded) = self.dev_loaded(user, plugin)
        {
            let info = loaded.info.clone();
            if !self.allowed_in(&info, project) {
                return Err(format!(
                    "people's own plugins don't run in this project (the plugin policy), {} neither",
                    info.manifest.name
                ));
            }
            return Ok((loaded, info, own.to_owned()));
        }
        let loaded = self
            .inner
            .loaded
            .read()
            .ok()
            .and_then(|l| l.get(plugin).cloned())
            .ok_or_else(|| format!("the plugin “{plugin}” isn't running (Marketplace → Installed)"))?;
        let info = self
            .as_used_by(&loaded.info, who)
            .ok_or_else(|| format!("the plugin “{plugin}” isn't running (Marketplace → Installed)"))?;
        if !self.allowed_in(&info, project) {
            return Err(format!(
                "people's own plugins don't run in this project (the plugin policy), {} neither",
                info.manifest.name
            ));
        }
        if let Some(projects) = &info.projects
            && !projects.contains(&project)
        {
            return Err(format!(
                "{} isn't turned on for this project (Marketplace → Installed)",
                info.manifest.name
            ));
        }
        Ok((loaded, info, own.to_owned()))
    }

    fn context(call: &Call<'_>) -> Context {
        let mut values: Vec<(String, String)> = call.values.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        values.sort();
        Context {
            project: call.project.name.clone(),
            input: call.input.to_owned(),
            output: call.output.map(str::to_owned),
            values,
        }
    }

    /// Seals the secret settings of the plugin steps among `nodes` (an automation's).
    pub fn seal_nodes(&self, project: ProjectId, nodes: &mut [stithy_core::Node]) -> anyhow::Result<()> {
        sealed::seal_nodes(&self.inner.secrets, &self.inner.catalog.kinds(), project, nodes)
    }

    /// The node's settings as JSON, its texts filled in and its secrets opened.
    fn config(
        &self,
        step: &PluginStep,
        project: ProjectId,
        values: &HashMap<String, String>,
    ) -> Result<String, String> {
        fn fill(v: &serde_json::Value, values: &HashMap<String, String>) -> serde_json::Value {
            match v {
                serde_json::Value::String(s) => {
                    serde_json::Value::String(render_template(s, |k| values.get(k).cloned()))
                }
                serde_json::Value::Array(a) => serde_json::Value::Array(a.iter().map(|x| fill(x, values)).collect()),
                serde_json::Value::Object(o) => {
                    serde_json::Value::Object(o.iter().map(|(k, x)| (k.clone(), fill(x, values))).collect())
                }
                other => other.clone(),
            }
        }
        let filled = match fill(&serde_json::Value::Object(step.config.clone()), values) {
            serde_json::Value::Object(o) => o,
            _ => unreachable!("an object stays one"),
        };
        let opened = sealed::open(&self.inner.secrets, &sealed::step_owner(project, &step.kind), &filled)?;
        Ok(serde_json::Value::Object(opened).to_string())
    }

    /// What Stithy does for the plugin during a call, as `info` is used
    /// (a person's own: with their grant, keeping their data).
    fn calls(&self, info: &PluginInfo, user: Option<UserId>, project: Option<ProjectId>) -> Box<calls::Calls> {
        Box::new(calls::Calls {
            store: self.inner.store.clone(),
            plugin: info.manifest.id.clone(),
            user: match (&info.owner, user) {
                (Some(_), Some(user)) => user.to_string(),
                _ => String::new(),
            },
            granted: info.granted.clone(),
            audit: self.rules().audits().then_some(calls::Audit { actor: user, project }),
        })
    }

    /// Notes a failed call; the third within ten minutes stops the plugin.
    async fn failed(&self, loaded: &Loaded, project: ProjectId, error: &PluginError) {
        if loaded.dev {
            return;
        }
        Self::failed_in(&self.inner, &loaded.info, Some(project), error).await;
    }

    /// Notes a failed call of a plugin; the third within ten minutes stops it.
    async fn failed_in(inner: &Arc<Inner>, info: &PluginInfo, project: Option<ProjectId>, error: &PluginError) {
        let service = Self { inner: inner.clone() };
        let id = &info.manifest.id;
        let plugins = inner.store.plugins();
        let at = now();
        let _ = plugins.log(id, "failure", &error.to_string(), at).await;
        let failures = plugins.failures_since(id, at - HEALTH_WINDOW).await.unwrap_or(0);
        if failures >= FAILURES_TO_STOP {
            let problem = format!(
                "Stopped after failing {failures} times in 10 minutes; last: {}",
                error.brief()
            );
            tracing::warn!(plugin = %id, "{problem}");
            let _ = plugins.set_state(id, PluginState::Stopped, Some(&problem), at).await;
            let _ = service.reload_all().await;
            let _ = service.inner.stops.send(Stopped {
                project,
                plugin: id.clone(),
                name: info.manifest.name.clone(),
                harness: info.manifest.harness,
                problem,
                at,
            });
        }
    }

    /// Hears of each plugin that is stopped.
    pub fn subscribe_stops(&self) -> tokio::sync::broadcast::Receiver<Stopped> {
        self.inner.stops.subscribe()
    }

    /// The tool plugins that run for everyone, with their tools as agents see them.
    pub fn tool_groups(&self) -> Vec<stithy_core::plugin::AgentToolGroup> {
        let Ok(loaded) = self.inner.loaded.read() else {
            return Vec::new();
        };
        let mut groups: Vec<_> = loaded
            .values()
            .filter(|l| matches!(l.runs, Runs::Tools(_) | Runs::App(_)) && l.info.owner.is_none())
            .filter(|l| !l.info.manifest.tools.is_empty())
            .map(|l| stithy_core::plugin::AgentToolGroup {
                plugin: l.info.manifest.id.clone(),
                name: l.info.manifest.name.clone(),
                projects: l.info.projects.clone(),
                tools: l
                    .info
                    .manifest
                    .tools
                    .iter()
                    .map(|t| stithy_core::plugin::AgentToolEntry {
                        name: tool_name(&l.info.manifest.id, &t.name),
                        tool: t.name.clone(),
                        description: t.description.clone(),
                    })
                    .collect(),
            })
            .collect();
        groups.sort_by(|a, b| a.name.cmp(&b.name));
        groups
    }

    /// The views of the running plugins `user` sees in `project` (everyone's
    /// and those of people's own they turned on), by plugin name, each where
    /// it shows.
    pub fn views_for(&self, project: ProjectId, who: &Who) -> Vec<stithy_core::plugin::PluginView> {
        let Ok(loaded) = self.inner.loaded.read() else {
            return Vec::new();
        };
        let mut views: Vec<_> = loaded
            .values()
            .filter_map(|l| self.as_used_by(&l.info, who))
            .filter(|i| i.state == PluginState::Running && self.allowed_in(i, project))
            .filter(|i| i.projects.as_ref().is_none_or(|p| p.contains(&project)))
            .flat_map(|i| {
                i.manifest
                    .views
                    .clone()
                    .into_iter()
                    .filter(|v| v.place.in_project())
                    .map(move |v| stithy_core::plugin::PluginView {
                        plugin: i.manifest.id.clone(),
                        plugin_name: i.manifest.name.clone(),
                        version: i.manifest.version.clone(),
                        author: i.manifest.author.clone(),
                        view: v,
                        official: i.catalog.as_deref() == Some(stithy_core::catalog::OFFICIAL),
                        api: i.granted.api.clone(),
                        dev: None,
                    })
            })
            .collect();
        views.sort_by(|a, b| (&a.plugin_name, &a.view.name).cmp(&(&b.plugin_name, &b.view.name)));
        views
    }

    /// The pages outside projects (`home`) of the running plugins `who`
    /// uses, by plugin and view name.
    pub fn home_views(&self, who: &Who) -> Vec<stithy_core::plugin::PluginView> {
        let Ok(loaded) = self.inner.loaded.read() else {
            return Vec::new();
        };
        let mut views: Vec<_> = loaded
            .values()
            .filter_map(|l| self.as_used_by(&l.info, who))
            .filter(|i| i.state == PluginState::Running)
            .flat_map(|i| {
                i.manifest
                    .views
                    .clone()
                    .into_iter()
                    .filter(|v| v.place == stithy_core::plugin::ViewPlace::Home)
                    .map(move |v| stithy_core::plugin::PluginView {
                        plugin: i.manifest.id.clone(),
                        plugin_name: i.manifest.name.clone(),
                        version: i.manifest.version.clone(),
                        author: i.manifest.author.clone(),
                        view: v,
                        official: i.catalog.as_deref() == Some(stithy_core::catalog::OFFICIAL),
                        api: i.granted.api.clone(),
                        dev: None,
                    })
            })
            .collect();
        views.sort_by(|a, b| (&a.plugin_name, &a.view.name).cmp(&(&b.plugin_name, &b.view.name)));
        views
    }

    fn dev_loaded(&self, user: UserId, plugin: &str) -> Option<Arc<Loaded>> {
        self.inner
            .dev
            .read()
            .ok()
            .and_then(|d| d.get(&(user, plugin.to_owned())).cloned())
    }

    /// Runs `user`'s working copy of a plugin for them alone: its
    /// views' calls and its tools for their agents, in place of the installed
    /// version. Without WebAssembly nothing runs: its views need none.
    /// Loaded again only when it changed; why it doesn't run is kept for
    /// [`Self::dev_problem`].
    pub async fn run_dev(&self, user: UserId, manifest: Manifest, wasm: Option<Vec<u8>>) {
        let key = (user, manifest.id.clone());
        let result = self.load_dev(user, manifest, wasm).await;
        // A broken build runs nothing: not the last one that worked either.
        if result.is_err()
            && let Ok(mut d) = self.inner.dev.write()
        {
            d.remove(&key);
        }
        if let Ok(mut p) = self.inner.dev_problems.write() {
            match result {
                Ok(()) => p.remove(&key),
                Err(problem) => p.insert(key, problem),
            };
        }
    }

    async fn load_dev(&self, user: UserId, manifest: Manifest, wasm: Option<Vec<u8>>) -> Result<(), String> {
        let id = manifest.id.clone();
        let Some(wasm) = wasm.filter(|w| !w.is_empty()) else {
            self.stop_dev(user, &id);
            return if manifest.views_only() {
                Ok(())
            } else {
                Err("there is no plugin.wasm in its folder yet: build it there".into())
            };
        };
        if let Some(why) = manifest.not_personal() {
            self.stop_dev(user, &id);
            return Err(format!(
                "it runs for everyone only ({why}): try it on this server instead"
            ));
        }
        let sha256 = sha256_hex(&wasm);
        if let Some(l) = self.dev_loaded(user, &id)
            && l.info.sha256 == sha256
            && l.info.manifest == manifest
        {
            return Ok(());
        }
        let component = self.inner.host.compile(&wasm).map_err(|e| e.to_string())?;
        self.check_component(&manifest, &component).map_err(|e| e.to_string())?;
        self.keep_wasm(&sha256, &wasm).await.map_err(|e| e.to_string())?;
        let at = now();
        let info = PluginInfo {
            granted: self.rules().cut(&manifest.permissions, true),
            manifest,
            state: PluginState::Running,
            problem: None,
            catalog: None,
            previous: None,
            skipped: None,
            projects: None,
            harness: None,
            sha256: sha256.clone(),
            owner: Some(user),
            groups: None,
            installed_at: at,
            updated_at: at,
        };
        let loaded = self.load(&info).await;
        // Compiled: the file is needed no more, unless a plugin installed is it.
        let _ = self.forget_wasm(&sha256).await;
        let (runs, view) = loaded?;
        if let Ok(mut d) = self.inner.dev.write() {
            d.insert(
                (user, id),
                Arc::new(Loaded {
                    info,
                    runs,
                    view,
                    dev: true,
                }),
            );
        }
        Ok(())
    }

    /// Back to the installed version for `user`.
    pub fn stop_dev(&self, user: UserId, plugin: &str) {
        let key = (user, plugin.to_owned());
        if let Ok(mut d) = self.inner.dev.write() {
            d.remove(&key);
        }
        if let Ok(mut p) = self.inner.dev_problems.write() {
            p.remove(&key);
        }
    }

    /// Why `user`'s working copy of `plugin` doesn't run, if it doesn't.
    pub fn dev_problem(&self, user: UserId, plugin: &str) -> Option<String> {
        self.inner
            .dev_problems
            .read()
            .ok()
            .and_then(|p| p.get(&(user, plugin.to_owned())).cloned())
    }

    /// The tools of the plugins used in `project`, as the agents of `user`
    /// (who started them) see them: everyone's and those of people's own
    /// they turned on.
    pub fn tools_for(&self, project: ProjectId, who: &Who) -> Vec<PluginTool> {
        let Ok(loaded) = self.inner.loaded.read() else {
            return Vec::new();
        };
        // Their working copies, for those who develop them.
        let dev: Vec<Arc<Loaded>> = match (who.user, self.inner.dev.read()) {
            (Some(user), Ok(d)) => d
                .iter()
                .filter(|((u, _), _)| *u == user)
                .map(|(_, l)| l.clone())
                .collect(),
            _ => Vec::new(),
        };
        let mut plugins: Vec<PluginInfo> = loaded
            .values()
            .filter(|l| !dev.iter().any(|d| d.info.manifest.id == l.info.manifest.id))
            .filter(|l| matches!(l.runs, Runs::Tools(_) | Runs::App(_)))
            .filter_map(|l| self.as_used_by(&l.info, who))
            .chain(
                dev.iter()
                    .filter(|l| matches!(l.runs, Runs::Tools(_)))
                    .map(|l| l.info.clone()),
            )
            .filter(|i| self.allowed_in(i, project))
            .filter(|i| i.projects.as_ref().is_none_or(|p| p.contains(&project)))
            .collect();
        plugins.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        plugins
            .iter()
            .flat_map(|i| {
                i.manifest.tools.iter().map(|t| PluginTool {
                    name: tool_name(&i.manifest.id, &t.name),
                    plugin: i.manifest.id.clone(),
                    tool: t.name.clone(),
                    description: format!("{} (from the plugin {})", t.description, i.manifest.name),
                    input: t
                        .input
                        .clone()
                        .unwrap_or_else(|| serde_json::json!({ "type": "object", "properties": {} })),
                })
            })
            .collect()
    }

    /// Calls a plugin's tool for an agent in `project`: its answer, or what
    /// the agent is told went wrong.
    pub async fn call_tool(
        &self,
        project: ProjectId,
        user: Option<UserId>,
        tool: &PluginTool,
        args: &serde_json::Value,
        context: &serde_json::Value,
    ) -> Result<String, String> {
        let who = self.who(user).await.map_err(|e| e.to_string())?;
        let (loaded, info, _) = self.plugin_for(&format!("{}/{}", tool.plugin, tool.tool), project, &who)?;
        let answer = match &loaded.runs {
            Runs::Tools(plugin) => {
                let called = plugin
                    .call(
                        &self.inner.host,
                        self.calls(&info, user, Some(project)),
                        &Limits::default(),
                        &tool.tool,
                        &args.to_string(),
                        &context.to_string(),
                    )
                    .await;
                match called {
                    Ok(answer) => answer,
                    Err(error) => {
                        self.failed(&loaded, project, &error).await;
                        Err(format!("{}: {}", loaded.info.manifest.name, error.brief()))
                    }
                }
            }
            Runs::App(_) => {
                let request = serde_json::json!({"tool": tool.tool, "args": args, "context": context});
                let call = app::CallFor {
                    person: user,
                    project: Some(project),
                    depth: 0,
                };
                self.call_app(&tool.plugin, "tool", &request, call).await
            }
            _ => return Err(format!("{} brings no tools", loaded.info.manifest.name)),
        };
        // Each call, never its arguments (they may hold code or secrets).
        self.record(stithy_core::plugin::PluginAuditLine {
            at: now(),
            plugin: Some(tool.plugin.clone()),
            actor: user,
            kind: stithy_core::plugin::AuditKind::Tool,
            what: format!("Called {}", tool.tool),
            project: Some(project),
            result: match &answer {
                Ok(_) => "done".into(),
                Err(e) => format!("failed: {}", e.chars().take(300).collect::<String>()),
            },
        })
        .await;
        answer
    }

    /// Answers a call one of a plugin's views makes in `project` (none: its
    /// settings page): what its WebAssembly answers (`handle`), or what the
    /// view is told went wrong.
    pub async fn call_view(
        &self,
        plugin: &str,
        Viewer { project, user }: Viewer,
        name: &str,
        args: &serde_json::Value,
        context: &serde_json::Value,
        api: Box<dyn stithy_plugin_host::view::Api>,
    ) -> Result<String, String> {
        let who = self.who(Some(user)).await.map_err(|e| e.to_string())?;
        let (loaded, info) = match project {
            Some(project) => {
                let (loaded, info, _) = self.plugin_for(&format!("{plugin}/{name}"), project, &who)?;
                (loaded, info)
            }
            None if let Some(loaded) = self.dev_loaded(user, plugin) => {
                let info = loaded.info.clone();
                (loaded, info)
            }
            None => {
                let loaded = self
                    .inner
                    .loaded
                    .read()
                    .ok()
                    .and_then(|l| l.get(plugin).cloned())
                    .ok_or_else(|| format!("the plugin “{plugin}” isn't running (Marketplace → Installed)"))?;
                let info = self
                    .as_used_by(&loaded.info, &who)
                    .ok_or_else(|| format!("the plugin “{plugin}” isn't running (Marketplace → Installed)"))?;
                (loaded, info)
            }
        };
        if let Runs::App(_) = &loaded.runs {
            let request = serde_json::json!({"name": name, "args": args, "context": context});
            let call = app::CallFor {
                person: Some(user),
                project,
                depth: 0,
            };
            return self.call_app(plugin, "view", &request, call).await;
        }
        let Some(view) = &loaded.view else {
            return Err(format!("{} answers no calls of its views", loaded.info.manifest.name));
        };
        let called = view
            .call(
                &self.inner.host,
                self.calls(&info, Some(user), project),
                api,
                &Limits::default(),
                stithy_plugin_host::view::ViewCall {
                    name,
                    args: &args.to_string(),
                    context: &context.to_string(),
                },
            )
            .await;
        match called {
            Ok(answer) => answer,
            Err(error) => {
                if !loaded.dev {
                    Self::failed_in(&self.inner, &loaded.info, project, &error).await;
                }
                Err(format!("{}: {}", loaded.info.manifest.name, error.brief()))
            }
        }
    }

    /// Runs a step of a plugin's kind: how it ended and what it passes on, or
    /// why it failed (the plugin's own answer, or the plugin failing).
    pub async fn run_step(&self, step: &PluginStep, call: Call<'_>) -> Result<(Outcome, Option<String>), String> {
        let (loaded, info, kind) = self.plugin_for(&step.kind, call.project.id, &Who::workflow())?;
        let config = self.config(step, call.project.id, call.values)?;
        if let Runs::App(_) = &loaded.runs {
            let answer = self
                .call_app(
                    &info.manifest.id,
                    "run-step",
                    &app_flow_request(&kind, &config, &call),
                    app::CallFor {
                        person: call.person,
                        project: Some(call.project.id),
                        depth: 0,
                    },
                )
                .await?;
            let end: serde_json::Value = serde_json::from_str(&answer).unwrap_or_default();
            let output = end["output"].as_str().map(str::to_owned);
            return match end["outcome"].as_str() {
                Some("done") => Ok((Outcome::Done, output)),
                Some("failed") => Err(output.unwrap_or_else(|| "the step failed".into())),
                other => Err(format!(
                    "the plugin ended the step by “{}”, which it doesn't have",
                    other.unwrap_or("nothing")
                )),
            };
        }
        let ran = loaded
            .block()?
            .run_step(
                &self.inner.host,
                self.calls(&info, None, Some(call.project.id)),
                &Limits::default(),
                &kind,
                &config,
                &Self::context(&call),
            )
            .await;
        match ran {
            Ok(Ok(end)) => match end.outcome.as_str() {
                "done" => Ok((Outcome::Done, end.output)),
                "failed" => Err(end.output.unwrap_or_else(|| "the step failed".into())),
                other => Err(format!("the plugin ended the step by “{other}”, which it doesn't have")),
            },
            Ok(Err(why)) => Err(why),
            Err(error) => {
                self.failed(&loaded, call.project.id, &error).await;
                Err(format!("{}: {}", loaded.info.manifest.name, error.brief()))
            }
        }
    }

    /// Asks a gate of a plugin's kind; one that can't answer can't tell.
    pub async fn judge_gate(&self, node: &str, name: &str, step: &PluginStep, call: Call<'_>) -> GateVerdict {
        let verdict = |passed: bool, unsure: bool, reason: Option<String>| GateVerdict {
            node: node.to_owned(),
            name: name.to_owned(),
            passed,
            unsure,
            reason,
        };
        let (loaded, info, kind) = match self.plugin_for(&step.kind, call.project.id, &Who::workflow()) {
            Ok(found) => found,
            Err(why) => return verdict(false, true, Some(why)),
        };
        let config = match self.config(step, call.project.id, call.values) {
            Ok(config) => config,
            Err(why) => return verdict(false, true, Some(why)),
        };
        if let Runs::App(_) = &loaded.runs {
            let answer = self
                .call_app(
                    &info.manifest.id,
                    "judge-gate",
                    &app_flow_request(&kind, &config, &call),
                    app::CallFor {
                        person: None,
                        project: Some(call.project.id),
                        depth: 0,
                    },
                )
                .await;
            return match answer.map(|a| serde_json::from_str::<serde_json::Value>(&a).unwrap_or_default()) {
                Ok(a) => {
                    let unsure = a["unsure"].as_bool().unwrap_or(false);
                    let passed = a["passed"].as_bool().unwrap_or(false);
                    verdict(passed && !unsure, unsure, a["reason"].as_str().map(str::to_owned))
                }
                Err(why) => verdict(false, true, Some(why)),
            };
        }
        let block = match loaded.block() {
            Ok(block) => block,
            Err(why) => return verdict(false, true, Some(why)),
        };
        let judged = block
            .judge_gate(
                &self.inner.host,
                self.calls(&info, None, Some(call.project.id)),
                &Limits::default(),
                &kind,
                &config,
                &Self::context(&call),
            )
            .await;
        match judged {
            Ok(Ok(answer)) => verdict(answer.passed && !answer.unsure, answer.unsure, answer.reason),
            Ok(Err(why)) => verdict(false, true, Some(why)),
            Err(error) => {
                self.failed(&loaded, call.project.id, &error).await;
                verdict(
                    false,
                    true,
                    Some(format!("{}: {}", loaded.info.manifest.name, error.brief())),
                )
            }
        }
    }
}

/// A step's or gate's call of an app plugin: `{kind, config, context}`.
fn app_flow_request(kind: &str, config: &str, call: &Call<'_>) -> serde_json::Value {
    let context = PluginService::context(call);
    serde_json::json!({
        "kind": kind,
        "config": serde_json::from_str::<serde_json::Value>(config).unwrap_or_default(),
        "context": {
            "project": context.project,
            "project_id": call.project.id,
            "person": call.person,
            "input": context.input,
            "output": context.output,
            "values": context.values.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        },
    })
}

/// What an app plugin's manifest links (installing checked its
/// WebAssembly asks for no more; what an admin didn't allow is refused call
/// by call).
fn app_links(manifest: &Manifest) -> stithy_plugin_host::app::AppLinks {
    let asked = &manifest.permissions;
    stithy_plugin_host::app::AppLinks {
        storage: asked.storage_kib > 0,
        http: !asked.http.is_empty(),
        tables: !manifest.tables.is_empty(),
        sql: manifest.sql,
        connections: asked.connections,
        mcp: asked.mcp,
        repository: asked.repository,
        steps: asked.steps,
        needs: asked.needs,
        holds: asked.holds,
        mail: asked.mail,
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The newer version a catalog offers of an installed plugin, and whether it
/// waits for a person.
fn update_of(info: &PluginInfo, entry: &stithy_core::catalog::CatalogEntry) -> Option<stithy_core::catalog::Update> {
    use stithy_core::catalog::{Update, Wait, compare_versions, is_major_step};
    let newest = entry.newest()?;
    if info.catalog.is_none() || compare_versions(&newest.version, &info.manifest.version).is_le() {
        return None;
    }
    let asks_more = newest
        .manifest
        .as_ref()
        .is_some_and(|m| !m.permissions.asks_no_more_than(&info.manifest.permissions));
    let waits = if is_major_step(&info.manifest.version, &newest.version) {
        Some(Wait::Major)
    } else if asks_more {
        Some(Wait::AsksMore)
    } else {
        None
    };
    Some(Update {
        version: newest.version.clone(),
        waits,
        skipped: info.skipped.as_deref() == Some(newest.version.as_str()),
        notes: newest.notes.clone(),
    })
}

/// A version as part of a file name.
fn file_safe(version: &str) -> String {
    version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// What one call of a harness may use: transcripts are read whole (up to
/// 64 MiB), and parsing one takes longer than a step.
fn harness_limits() -> Limits {
    Limits {
        memory_bytes: 1 << 30,
        call_time: std::time::Duration::from_secs(30),
    }
}

/// What one call of a tracker may use: a sync reads up to 500 issues.
fn tracker_limits() -> Limits {
    Limits {
        memory_bytes: 256 << 20,
        call_time: std::time::Duration::from_secs(20),
    }
}

/// What one notice to a channel may use.
fn channel_limits() -> Limits {
    Limits {
        memory_bytes: 64 << 20,
        call_time: std::time::Duration::from_secs(10),
    }
}

/// What the daemon hears of a tracker or channel plugin: its log, its
/// failures (health).
struct PluginWatch {
    service: std::sync::Weak<Inner>,
    info: PluginInfo,
}

impl TrackerWatch for PluginWatch {
    fn log(&self, level: &'static str, message: String) {
        let Some(inner) = self.service.upgrade() else { return };
        let id = self.info.manifest.id.clone();
        tokio::spawn(async move {
            let _ = inner.store.plugins().log(&id, level, &message, now()).await;
        });
    }

    fn failed(&self, op: &str, error: &PluginError) {
        let Some(inner) = self.service.upgrade() else { return };
        tracing::warn!(plugin = %self.info.manifest.id, op, "plugin failed: {error}");
        let (info, error) = (self.info.clone(), error.clone());
        tokio::spawn(async move { PluginService::failed_in(&inner, &info, None, &error).await });
    }
}

/// What the daemon hears of a harness plugin: its log, its failures (health).
struct HarnessWatch {
    service: std::sync::Weak<Inner>,
    info: PluginInfo,
}

impl Watch for HarnessWatch {
    fn log(&self, level: Level, message: String) {
        let Some(inner) = self.service.upgrade() else { return };
        let id = self.info.manifest.id.clone();
        let level = match level {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        };
        tokio::spawn(async move {
            let _ = inner.store.plugins().log(&id, level, &message, now()).await;
        });
    }

    fn failed(&self, call: &str, error: &PluginError) {
        let Some(inner) = self.service.upgrade() else { return };
        tracing::warn!(plugin = %self.info.manifest.id, call, "harness plugin failed: {error}");
        let (info, error) = (self.info.clone(), error.clone());
        tokio::spawn(async move { PluginService::failed_in(&inner, &info, None, &error).await });
    }
}

/// What `plugin` may use as `user` without their delegation: plugins an
/// admin added (not someone's own) act as service accounts, which never sign
/// in to say so, in all they may ask for. Everyone else lets a plugin act as
/// them themselves.
pub fn deemed(plugin: &PluginInfo, user: &stithy_core::User) -> Vec<stithy_core::plugin::ApiScope> {
    if !user.service || user.disabled || plugin.owner.is_some() {
        return Vec::new();
    }
    plugin.granted.act_as.clone()
}

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod automations_tests;
#[cfg(test)]
mod budgets_tests;
#[cfg(test)]
mod knowledge_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod workflow_health_tests;

/// Managers are `user:<id>` or `group:<id>`.
fn check_members(members: &[String]) -> ServiceResult<()> {
    for member in members {
        let ok = match member.split_once(':') {
            Some(("user" | "group", id)) => uuid::Uuid::parse_str(id).is_ok(),
            _ => false,
        };
        if !ok {
            return Err(ServiceError::Invalid(format!("“{member}” isn't a person or a group")));
        }
    }
    Ok(())
}
