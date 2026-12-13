//! Long-lived plugins (world `app`): one `call(op, request)` for
//! everything Stithy tells or asks them, with the host's APIs their grants
//! link: the log, storage and HTTP as other plugins have them, Stithy's API
//! as the call's person or as someone who let them act as them, their
//! tables and SQL in the server's database with a transaction, timers and
//! their own hooks. What each does is the daemon's ([`AppHost`]).

use wasmtime::component::{Component, HasSelf, Linker};

pub use crate::block::Services;
use crate::block::{HttpRequest, Level};
use crate::{HostState, LoadError, PluginError, PluginHost, guarded};

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "app",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::stithy::plugin::{
    api, config, connections, holds, hooks, http, labels, log, mail, mcp, needs, people, repository, sql, steps,
    storage, tables, timers, transaction, usage, views,
};

/// What the daemon does for an app plugin during one call, besides its log,
/// storage and HTTP ([`Services`]). Each call has its own, holding its
/// transaction.
#[async_trait::async_trait]
pub trait AppHost: Send + 'static {
    /// Stithy's API as the call's person; an error when it has none.
    async fn api(&mut self, method: String, path: String, body: Option<String>) -> Result<(u16, String), String>;
    /// Stithy's API as `person`, if they let the plugin act as them.
    async fn request_as(
        &mut self,
        person: String,
        method: String,
        path: String,
        body: Option<String>,
    ) -> Result<(u16, String), String>;
    async fn find(&mut self, table: String, query: String) -> Result<String, String>;
    async fn count(&mut self, table: String, filter: String) -> Result<u64, String>;
    async fn insert(&mut self, table: String, row: String, upsert: bool) -> Result<String, String>;
    async fn update(&mut self, table: String, filter: String, set: String) -> Result<u64, String>;
    async fn delete(&mut self, table: String, filter: String) -> Result<u64, String>;
    async fn search(&mut self, table: String, text: String, query: String) -> Result<String, String>;
    fn backend(&self) -> String;
    async fn query(&mut self, statement: String, params: String) -> Result<String, String>;
    async fn execute(&mut self, statement: String, params: String) -> Result<u64, String>;
    async fn begin(&mut self) -> Result<(), String>;
    async fn commit(&mut self) -> Result<(), String>;
    async fn rollback(&mut self);
    async fn timer_at(&mut self, name: String, at: i64, payload: String) -> Result<(), String>;
    async fn timer_every(&mut self, name: String, schedule: String, payload: String) -> Result<(), String>;
    async fn timer_cancel(&mut self, name: String);
    /// When a timer is due next.
    async fn timer_next(&mut self, name: String) -> Option<i64>;
    /// The server's time zone.
    fn time_zone(&mut self) -> String;
    /// Every running implementer's answer to the plugin's hook, by plugin id.
    async fn hook(&mut self, name: String, request: String) -> Vec<(String, Result<String, String>)>;
    /// Another plugin's answer to one of its requests.
    async fn send(&mut self, plugin: String, name: String, request: String) -> Result<String, String>;
    /// The groups a person is in.
    async fn groups(&mut self, person: String) -> Vec<String>;
    /// Whether a person manages a project.
    async fn manages(&mut self, person: String, project: String) -> bool;
    /// What the server's config says for the plugin, as JSON.
    fn config(&mut self) -> String;
    /// Tells the plugin's open views (in `project`, or all) that something changed.
    async fn views_changed(&mut self, project: Option<String>, payload: String);
    async fn issue(
        &mut self,
        project: String,
        reference: String,
        url: Option<String>,
    ) -> Result<Option<String>, String>;
    async fn page(&mut self, project: String, url: String) -> Result<Option<String>, String>;
    async fn mcp_servers(&mut self, project: String) -> Result<Vec<String>, String>;
    async fn mcp_tools(&mut self, project: String, person: Option<String>, server: String) -> Result<String, String>;
    async fn mcp_call(
        &mut self,
        project: String,
        person: Option<String>,
        server: String,
        tool: String,
        args: String,
    ) -> Result<String, String>;
    /// The most open label anything may have here.
    fn label_floor(&mut self) -> String;
    /// The most closed label a model may read.
    fn reads_up_to(&mut self, model: Option<String>) -> String;
    async fn repo_file(&mut self, project: String, rev: Option<String>, path: String)
    -> Result<Option<String>, String>;
    async fn repo_commit(&mut self, project: String, rev: Option<String>) -> Result<Option<String>, String>;
    async fn worktree(&mut self, project: String, worktree: String) -> Result<String, String>;
    async fn worktree_file(
        &mut self,
        project: String,
        worktree: String,
        path: String,
    ) -> Result<Option<String>, String>;
    async fn worktree_changes(&mut self, project: String, worktree: String) -> Result<Vec<String>, String>;
    async fn remote_head(&mut self, project: String, remote: String, branch: String) -> Result<Option<String>, String>;
    async fn remote_tags(&mut self, project: String, remote: String) -> Result<Vec<(String, String)>, String>;
    async fn checks(&mut self, project: String, branch: String) -> Result<Option<String>, String>;
    async fn step_prepare(&mut self, project: String, nodes: String) -> Result<String, String>;
    async fn step_start(
        &mut self,
        project: String,
        person: String,
        node: String,
        context: String,
    ) -> Result<String, String>;
    async fn step_fill(&mut self, project: String, text: String, context: String) -> Result<String, String>;
    async fn step_stop(&mut self, handle: String);
    async fn step_progress(&mut self, handle: String) -> Option<String>;
    async fn need_raise(&mut self, project: String, key: String, need: String) -> Result<(), String>;
    async fn need_resolve(&mut self, key: String);
    async fn hold_set(&mut self, key: String, hold: String) -> Result<(), String>;
    async fn hold_clear(&mut self, key: String);
    async fn hold_list(&mut self) -> String;
    async fn usage_sum(&mut self, filter: String) -> Result<String, String>;
    async fn mail_send(&mut self, message: String) -> Result<(), String>;
    /// The call is over: what it left open is rolled back.
    async fn finish(&mut self);
}

/// What an app plugin's manifest and grants link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AppLinks {
    pub storage: bool,
    pub http: bool,
    /// It declares tables.
    pub tables: bool,
    /// It sends SQL.
    pub sql: bool,
    /// It reads through the project's connections.
    pub connections: bool,
    /// It calls the project's MCP servers.
    pub mcp: bool,
    /// It reads the projects' repositories.
    pub repository: bool,
    /// It runs steps of the catalog.
    pub steps: bool,
    /// It tells people what needs them.
    pub needs: bool,
    /// It pauses agents.
    pub holds: bool,
    /// It sends e-mail.
    pub mail: bool,
}

struct Data {
    services: Box<dyn Services>,
    host: Box<dyn AppHost>,
    waiting: crate::Waiting,
}

impl log::Host for Data {
    async fn log(&mut self, level: log::Level, message: String) {
        let level = match level {
            log::Level::Debug => Level::Debug,
            log::Level::Info => Level::Info,
            log::Level::Warn => Level::Warn,
            log::Level::Error => Level::Error,
        };
        self.services.log(level, message).await;
    }
}

impl storage::Host for Data {
    async fn get(&mut self, key: String) -> Option<Vec<u8>> {
        self.waiting.on(self.services.storage_get(key)).await
    }
    async fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        self.waiting.on(self.services.storage_set(key, value)).await
    }
    async fn delete(&mut self, key: String) {
        self.waiting.on(self.services.storage_delete(key)).await;
    }
}

impl http::Host for Data {
    async fn fetch(&mut self, request: http::Request) -> Result<http::Response, String> {
        let request = HttpRequest {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body: request.body,
        };
        let answer = self.waiting.on(self.services.fetch(request)).await?;
        Ok(http::Response {
            status: answer.status,
            headers: answer.headers,
            body: answer.body,
        })
    }
}

impl api::Host for Data {
    async fn request(&mut self, method: String, path: String, body: Option<String>) -> Result<api::Response, String> {
        let (status, body) = self.waiting.on(self.host.api(method, path, body)).await?;
        Ok(api::Response { status, body })
    }
}

impl people::Host for Data {
    async fn request_as(
        &mut self,
        person: String,
        method: String,
        path: String,
        body: Option<String>,
    ) -> Result<people::Response, String> {
        let (status, body) = self
            .waiting
            .on(self.host.request_as(person, method, path, body))
            .await?;
        Ok(people::Response { status, body })
    }

    async fn groups(&mut self, person: String) -> Vec<String> {
        self.waiting.on(self.host.groups(person)).await
    }

    async fn manages(&mut self, person: String, project: String) -> bool {
        self.waiting.on(self.host.manages(person, project)).await
    }
}

impl tables::Host for Data {
    async fn find(&mut self, table: String, query: String) -> Result<String, String> {
        self.waiting.on(self.host.find(table, query)).await
    }
    async fn count(&mut self, table: String, filter: String) -> Result<u64, String> {
        self.waiting.on(self.host.count(table, filter)).await
    }
    async fn insert(&mut self, table: String, row: String) -> Result<String, String> {
        self.waiting.on(self.host.insert(table, row, false)).await
    }
    async fn upsert(&mut self, table: String, row: String) -> Result<String, String> {
        self.waiting.on(self.host.insert(table, row, true)).await
    }
    async fn update(&mut self, table: String, filter: String, set: String) -> Result<u64, String> {
        self.waiting.on(self.host.update(table, filter, set)).await
    }
    async fn delete(&mut self, table: String, filter: String) -> Result<u64, String> {
        self.waiting.on(self.host.delete(table, filter)).await
    }
    async fn search(&mut self, table: String, text: String, query: String) -> Result<String, String> {
        self.waiting.on(self.host.search(table, text, query)).await
    }
}

impl sql::Host for Data {
    async fn backend(&mut self) -> String {
        self.host.backend()
    }
    async fn query(&mut self, statement: String, params: String) -> Result<String, String> {
        self.waiting.on(self.host.query(statement, params)).await
    }
    async fn execute(&mut self, statement: String, params: String) -> Result<u64, String> {
        self.waiting.on(self.host.execute(statement, params)).await
    }
}

impl transaction::Host for Data {
    async fn begin(&mut self) -> Result<(), String> {
        self.waiting.on(self.host.begin()).await
    }
    async fn commit(&mut self) -> Result<(), String> {
        self.waiting.on(self.host.commit()).await
    }
    async fn rollback(&mut self) {
        self.waiting.on(self.host.rollback()).await;
    }
}

impl timers::Host for Data {
    async fn at(&mut self, name: String, at: i64, payload: String) -> Result<(), String> {
        self.waiting.on(self.host.timer_at(name, at, payload)).await
    }
    async fn every(&mut self, name: String, schedule: String, payload: String) -> Result<(), String> {
        self.waiting.on(self.host.timer_every(name, schedule, payload)).await
    }
    async fn cancel(&mut self, name: String) {
        self.waiting.on(self.host.timer_cancel(name)).await;
    }
    async fn next(&mut self, name: String) -> Option<i64> {
        self.waiting.on(self.host.timer_next(name)).await
    }
    async fn zone(&mut self) -> String {
        self.host.time_zone()
    }
}

impl hooks::Host for Data {
    async fn call(&mut self, name: String, request: String) -> Vec<hooks::Answer> {
        self.waiting
            .on(self.host.hook(name, request))
            .await
            .into_iter()
            .map(|(plugin, answer)| hooks::Answer { plugin, answer })
            .collect()
    }

    async fn send(&mut self, plugin: String, name: String, request: String) -> Result<String, String> {
        self.waiting.on(self.host.send(plugin, name, request)).await
    }
}

impl config::Host for Data {
    async fn get(&mut self) -> String {
        self.host.config()
    }
}

impl views::Host for Data {
    async fn changed(&mut self, project: Option<String>, payload: String) {
        self.host.views_changed(project, payload).await;
    }
}

impl connections::Host for Data {
    async fn issue(
        &mut self,
        project: String,
        reference: String,
        url: Option<String>,
    ) -> Result<Option<String>, String> {
        self.waiting.on(self.host.issue(project, reference, url)).await
    }
    async fn page(&mut self, project: String, url: String) -> Result<Option<String>, String> {
        self.waiting.on(self.host.page(project, url)).await
    }
}

impl mcp::Host for Data {
    async fn servers(&mut self, project: String) -> Result<Vec<String>, String> {
        self.waiting.on(self.host.mcp_servers(project)).await
    }
    async fn tools(&mut self, project: String, person: Option<String>, server: String) -> Result<String, String> {
        self.waiting.on(self.host.mcp_tools(project, person, server)).await
    }
    async fn call(
        &mut self,
        project: String,
        person: Option<String>,
        server: String,
        tool: String,
        args: String,
    ) -> Result<String, String> {
        self.waiting
            .on(self.host.mcp_call(project, person, server, tool, args))
            .await
    }
}

impl labels::Host for Data {
    async fn floor(&mut self) -> String {
        self.host.label_floor()
    }
    async fn reads_up_to(&mut self, model: Option<String>) -> String {
        self.host.reads_up_to(model)
    }
}

impl repository::Host for Data {
    async fn file(&mut self, project: String, rev: Option<String>, path: String) -> Result<Option<String>, String> {
        self.waiting.on(self.host.repo_file(project, rev, path)).await
    }
    async fn commit(&mut self, project: String, rev: Option<String>) -> Result<Option<String>, String> {
        self.waiting.on(self.host.repo_commit(project, rev)).await
    }
    async fn worktree(&mut self, project: String, worktree: String) -> Result<String, String> {
        self.waiting.on(self.host.worktree(project, worktree)).await
    }
    async fn worktree_file(
        &mut self,
        project: String,
        worktree: String,
        path: String,
    ) -> Result<Option<String>, String> {
        self.waiting.on(self.host.worktree_file(project, worktree, path)).await
    }
    async fn changes(&mut self, project: String, worktree: String) -> Result<Vec<String>, String> {
        self.waiting.on(self.host.worktree_changes(project, worktree)).await
    }
    async fn remote_head(&mut self, project: String, remote: String, branch: String) -> Result<Option<String>, String> {
        self.waiting.on(self.host.remote_head(project, remote, branch)).await
    }
    async fn remote_tags(&mut self, project: String, remote: String) -> Result<Vec<(String, String)>, String> {
        self.waiting.on(self.host.remote_tags(project, remote)).await
    }
    async fn checks(&mut self, project: String, branch: String) -> Result<Option<String>, String> {
        self.waiting.on(self.host.checks(project, branch)).await
    }
}

impl steps::Host for Data {
    async fn prepare(&mut self, project: String, nodes: String) -> Result<String, String> {
        self.waiting.on(self.host.step_prepare(project, nodes)).await
    }
    async fn start(
        &mut self,
        project: String,
        person: String,
        node: String,
        context: String,
    ) -> Result<String, String> {
        self.waiting
            .on(self.host.step_start(project, person, node, context))
            .await
    }
    async fn fill(&mut self, project: String, text: String, context: String) -> Result<String, String> {
        self.waiting.on(self.host.step_fill(project, text, context)).await
    }
    async fn stop(&mut self, handle: String) {
        self.waiting.on(self.host.step_stop(handle)).await;
    }
    async fn progress(&mut self, handle: String) -> Option<String> {
        self.waiting.on(self.host.step_progress(handle)).await
    }
}

impl needs::Host for Data {
    async fn raise(&mut self, project: String, key: String, need: String) -> Result<(), String> {
        self.waiting.on(self.host.need_raise(project, key, need)).await
    }
    async fn resolve(&mut self, key: String) {
        self.waiting.on(self.host.need_resolve(key)).await;
    }
}

impl holds::Host for Data {
    async fn set(&mut self, key: String, hold: String) -> Result<(), String> {
        self.waiting.on(self.host.hold_set(key, hold)).await
    }
    async fn clear(&mut self, key: String) {
        self.waiting.on(self.host.hold_clear(key)).await;
    }
    async fn mine(&mut self) -> String {
        self.waiting.on(self.host.hold_list()).await
    }
}

impl mail::Host for Data {
    async fn send(&mut self, message: String) -> Result<(), String> {
        self.waiting.on(self.host.mail_send(message)).await
    }
}

impl usage::Host for Data {
    async fn sum(&mut self, filter: String) -> Result<String, String> {
        self.waiting.on(self.host.usage_sum(filter)).await
    }
}

/// An app plugin ready to be called.
pub struct App {
    pre: bindings::AppPre<HostState<Data>>,
}

impl App {
    /// Links `component` with what `links` allow; one that imports more
    /// fails here.
    pub fn load(host: &PluginHost, component: &Component, links: AppLinks) -> Result<Self, LoadError> {
        let mut linker: Linker<HostState<Data>> = host.linker()?;
        let e = LoadError::engine;
        log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        api::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        timers::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        hooks::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        config::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        // Acting as someone needs their delegation, checked on each call; a person's groups need people.read.
        people::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        views::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        if links.connections {
            connections::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.mcp {
            mcp::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.repository {
            repository::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        labels::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        if links.steps {
            steps::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.needs {
            needs::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.holds {
            holds::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.mail {
            mail::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        usage::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        if links.storage {
            storage::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.http {
            http::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.tables {
            tables::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.sql {
            sql::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        if links.tables || links.sql {
            transaction::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).map_err(e)?;
        }
        let pre = host.prepare(&linker, component)?;
        Ok(Self {
            pre: bindings::AppPre::new(pre).map_err(LoadError::not_granted)?,
        })
    }

    /// Calls the plugin with `op` and its JSON `request`. The outer error
    /// is the plugin failing (counts against its health), the inner one
    /// its own answer that it couldn't.
    pub async fn call(
        &self,
        host: &PluginHost,
        services: Box<dyn Services>,
        app: Box<dyn AppHost>,
        limits: &crate::Limits,
        op: &str,
        request: &str,
    ) -> Result<Result<String, String>, PluginError> {
        let waiting = crate::Waiting::default();
        let data = Data {
            services,
            host: app,
            waiting: waiting.clone(),
        };
        let (mut store, guard) = host.store_waiting(data, limits, waiting);
        // Its requests and queries may take a while each.
        let wall = limits.call_time + std::time::Duration::from_secs(120);
        let answer = guarded(&guard, wall, async {
            let plugin = self.pre.instantiate_async(&mut store).await?;
            plugin.call_call(&mut store, op, request).await
        })
        .await;
        store.data_mut().data.host.finish().await;
        answer
    }
}
