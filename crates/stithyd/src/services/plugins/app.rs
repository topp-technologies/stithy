//! Long-lived plugins in the daemon: what one call may do (its
//! tables and SQL within the granted size, timers, its hooks, Stithy's API
//! as the call's person or as someone who let it act as them), and telling
//! them what happened: events, timers and webhooks, what agents start with,
//! and other plugins' hooks.
//!
//! What is to be told is kept in `plugin_deliveries` until the plugin took
//! it: a plugin that is off or failing hears of it once it runs again.

use std::sync::Arc;

use serde_json::{Value, json};
use stithy_core::plugin::{ApiScope, PluginInfo, PluginState, TableSpec};
use stithy_core::{ProjectId, TaskId, UserId};
use stithy_plugin_host::Limits;
use stithy_plugin_host::app::AppHost;
use stithy_store::{PluginTx, Store};

use super::{PluginService, Runs, now};
use crate::services::{ServiceError, ServiceResult};

/// How deep plugins may call each other's hooks.
const MAX_HOOK_DEPTH: u8 = 3;
/// Deliveries taken at once.
const BATCH: i64 = 50;
/// After this many failed tries a delivery is given up.
const MAX_ATTEMPTS: i64 = 8;
/// Waiting for a plugin that doesn't run, before trying again.
const NOT_RUNNING_RETRY: i64 = 60;

/// Stithy's API for a plugin's WebAssembly, as a person: the routes' (it
/// makes requests to the API), given to the service once it exists.
#[async_trait::async_trait]
pub trait ApiGate: Send + Sync + 'static {
    /// The API as `user` for `plugin`, within `allowed` and what the
    /// plugin may use there; `project` binds it to one project (a view's).
    #[allow(clippy::too_many_arguments)]
    async fn request(
        &self,
        plugin: &PluginInfo,
        user: UserId,
        allowed: &[ApiScope],
        project: Option<ProjectId>,
        method: String,
        path: String,
        body: Option<String>,
    ) -> Result<(u16, String), String>;
    /// Tells `plugin`'s open views (in `project`, or all) that something changed.
    fn views_changed(&self, plugin: &str, project: Option<ProjectId>, payload: Value);
    /// An issue through the project's connections: None when the tracker
    /// says it isn't there.
    async fn issue(&self, project: ProjectId, reference: String, url: Option<String>) -> Result<Option<Value>, String>;
    /// A page from the project's pages sites: None when it is gone.
    async fn page(&self, project: ProjectId, url: String) -> Result<Option<Value>, String>;
    /// The names of the project's MCP servers.
    async fn mcp_servers(&self, project: ProjectId) -> Result<Vec<String>, String>;
    /// A server's tools, as `person`'s account.
    async fn mcp_tools(&self, project: ProjectId, person: Option<UserId>, server: String) -> Result<Value, String>;
    /// Calls a tool of the project's MCP server, as `person`'s account.
    async fn mcp_call(
        &self,
        project: ProjectId,
        person: Option<UserId>,
        server: String,
        tool: String,
        args: Value,
    ) -> Result<String, String>;
    /// The most open label anything may have here.
    fn label_floor(&self) -> String;
    /// Whether `user` owns `project` (or is an admin).
    async fn manages(&self, user: UserId, project: ProjectId) -> bool;
    /// The most closed label `model` may read.
    fn reads_up_to(&self, model: Option<&str>) -> String;
    /// A file of the project's repository at `rev` (none: the base branch).
    async fn repo_file(&self, project: ProjectId, rev: Option<String>, path: String) -> Result<Option<String>, String>;
    async fn repo_commit(&self, project: ProjectId, rev: Option<String>) -> Result<Option<String>, String>;
    /// A working copy of the project: `{path, branch, base, head}`.
    async fn worktree(&self, project: ProjectId, worktree: String) -> Result<Value, String>;
    async fn worktree_file(&self, project: ProjectId, worktree: String, path: String)
    -> Result<Option<String>, String>;
    async fn worktree_changes(&self, project: ProjectId, worktree: String) -> Result<Vec<String>, String>;
    /// What `plugin` may use as `user` without their delegation (the plugin policy).
    async fn deemed(&self, plugin: &PluginInfo, user: UserId) -> Vec<ApiScope>;
    async fn remote_head(&self, project: ProjectId, remote: String, branch: String) -> Result<Option<String>, String>;
    async fn remote_tags(&self, project: ProjectId, remote: String) -> Result<Vec<(String, String)>, String>;
    /// A branch's CI: `{head, outcome, text}`.
    async fn checks(&self, project: ProjectId, branch: String) -> Result<Option<Value>, String>;
    /// Checks a flow's steps and seals their secrets: the nodes to keep.
    async fn step_prepare(&self, project: ProjectId, nodes: Value) -> Result<Value, String>;
    /// Starts a step as `person` (allowed already): its handle.
    async fn step_start(
        &self,
        plugin: &str,
        project: ProjectId,
        person: UserId,
        node: stithy_core::Node,
        context: Value,
    ) -> Result<String, String>;
    async fn step_fill(&self, plugin: &str, project: ProjectId, text: String, context: Value)
    -> Result<String, String>;
    async fn step_stop(&self, plugin: &str, handle: String);
    async fn step_progress(&self, plugin: &str, handle: String) -> Option<String>;
    /// Tells people of the project that something needs them.
    async fn need_raise(&self, plugin: &PluginInfo, project: ProjectId, key: String, need: Value)
    -> Result<(), String>;
    async fn need_resolve(&self, plugin: &str, key: String);
    /// Pauses agents (checked already): stops those it holds that run.
    async fn hold_set(&self, hold: stithy_store::Hold) -> Result<(), String>;
    /// Lets them go on.
    async fn hold_clear(&self, plugin: &str, key: String);
}

/// Who and where a call is for.
#[derive(Debug, Clone, Copy, Default)]
pub struct CallFor {
    /// The person looking or the agent's: the API acts as them.
    pub person: Option<UserId>,
    pub project: Option<ProjectId>,
    /// How many hooks deep the call is.
    pub depth: u8,
}

/// One call of an app plugin: what the host does for it.
struct AppCall {
    service: PluginService,
    info: PluginInfo,
    store: Store,
    tx: PluginTx,
    call: CallFor,
    /// Its size was checked in this call, and it is within it.
    room_checked: bool,
}

impl AppCall {
    fn table(&self, name: &str) -> Result<TableSpec, String> {
        self.info
            .manifest
            .tables
            .iter()
            .find(|t| t.name == name)
            .cloned()
            .ok_or_else(|| format!("the plugin declares no table “{name}”"))
    }

    fn plugin(&self) -> &str {
        &self.info.manifest.id
    }

    /// Before a write: refuses one when the plugin's tables are over the
    /// size it was granted.
    async fn room(&mut self) -> Result<(), String> {
        if self.room_checked {
            return Ok(());
        }
        let limit = u64::from(self.info.granted.database_kib) * 1024;
        let used = self
            .store
            .plugin_data()
            .size(self.plugin())
            .await
            .map_err(|e| e.to_string())?;
        if used > limit {
            return Err(format!(
                "the plugin may keep {} KiB in the database and keeps more already",
                self.info.granted.database_kib
            ));
        }
        self.room_checked = true;
        Ok(())
    }

    /// A project the plugin is used in, by its id.
    fn project(&self, project: &str) -> Result<ProjectId, String> {
        let id: ProjectId = ProjectId(
            project
                .parse()
                .map_err(|_| format!("“{project}” isn't a project's id"))?,
        );
        if self.info.projects.as_ref().is_some_and(|p| !p.contains(&id)) {
            return Err(format!("{} isn't used in that project", self.info.manifest.name));
        }
        Ok(id)
    }

    /// A project whose repository it may read.
    fn repository(&self, project: &str) -> Result<ProjectId, String> {
        if !self.info.granted.repository {
            return Err(format!(
                "{} wasn't allowed to read repositories",
                self.info.manifest.name
            ));
        }
        self.project(project)
    }

    /// A project whose MCP servers it may call.
    fn mcp(&self, project: &str) -> Result<ProjectId, String> {
        if !self.info.granted.mcp {
            return Err(format!(
                "{} wasn't allowed to call MCP servers",
                self.info.manifest.name
            ));
        }
        self.project(project)
    }

    /// What it may use as `user` without them looking: what they let it
    /// (and what the build deems they did), within what it may ask for.
    /// (Holds no borrow of the call, whose transaction isn't `Sync`.)
    fn let_it(&self, user: UserId) -> impl Future<Output = Result<Vec<ApiScope>, String>> + Send + 'static {
        let (store, gate, info) = (self.store.clone(), self.gate(), self.info.clone());
        async move { let_it(store, gate?, info, user).await }
    }

    /// Whether it may use `scope` as `user`: the person of the call, within
    /// its grant; anyone else, as they let it.
    fn may_as(&self, user: UserId, scope: ApiScope) -> impl Future<Output = Result<bool, String>> + Send + 'static {
        let looking = self.call.person == Some(user) && self.info.granted.allows_api(scope);
        let scopes = self.let_it(user);
        async move {
            if looking {
                return Ok(true);
            }
            Ok(scopes.await?.iter().any(|s| *s == scope || s.reads() == scope))
        }
    }

    fn steps(&self) -> Result<(), String> {
        if self.info.granted.steps {
            Ok(())
        } else {
            Err(format!("{} wasn't allowed to run steps", self.info.manifest.name))
        }
    }

    fn person(person: Option<String>) -> Result<Option<UserId>, String> {
        person
            .map(|p| p.parse().map(UserId).map_err(|_| format!("“{p}” isn't someone's id")))
            .transpose()
    }

    fn gate(&self) -> Result<Arc<dyn ApiGate>, String> {
        self.service
            .inner
            .api
            .read()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| "Stithy's API isn't ready".to_owned())
    }
}

async fn let_it(store: Store, gate: Arc<dyn ApiGate>, info: PluginInfo, user: UserId) -> Result<Vec<ApiScope>, String> {
    let mut scopes = store
        .plugin_deliveries()
        .delegation(&info.manifest.id, user)
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    scopes.extend(gate.deemed(&info, user).await);
    scopes.retain(|s| info.granted.allows_act_as(*s));
    scopes.dedup();
    Ok(scopes)
}

fn json_of(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))
}

#[async_trait::async_trait]
impl AppHost for AppCall {
    async fn api(&mut self, method: String, path: String, body: Option<String>) -> Result<(u16, String), String> {
        let person = self
            .call
            .person
            .ok_or("no one is looking: act as someone who let the plugin (people.request-as)")?;
        let allowed = self.info.granted.api.clone();
        self.gate()?
            .request(&self.info, person, &allowed, self.call.project, method, path, body)
            .await
    }

    async fn request_as(
        &mut self,
        person: String,
        method: String,
        path: String,
        body: Option<String>,
    ) -> Result<(u16, String), String> {
        let user = UserId(person.parse().map_err(|_| format!("“{person}” isn't someone's id"))?);
        // The person the call is for: within its grant, as `api` is.
        let allowed = if self.call.person == Some(user) {
            self.info.granted.api.clone()
        } else {
            self.let_it(user).await?
        };
        if allowed.is_empty() {
            return Err(format!(
                "that person didn't let {} act as them",
                self.info.manifest.name
            ));
        }
        self.gate()?
            .request(&self.info, user, &allowed, None, method, path, body)
            .await
    }

    async fn find(&mut self, table: String, query: String) -> Result<String, String> {
        let table = self.table(&table)?;
        let rows = self
            .store
            .plugin_data()
            .find(&mut self.tx, &self.info.manifest.id, &table, &json_of(&query)?)
            .await?;
        Ok(Value::Array(rows).to_string())
    }

    async fn count(&mut self, table: String, filter: String) -> Result<u64, String> {
        let table = self.table(&table)?;
        let filter = json_of(&filter)?;
        let plugin = self.info.manifest.id.clone();
        self.store
            .plugin_data()
            .count(&mut self.tx, &plugin, &table, &filter)
            .await
    }

    async fn insert(&mut self, table: String, row: String, upsert: bool) -> Result<String, String> {
        let table = self.table(&table)?;
        self.room().await?;
        let row = json_of(&row)?;
        let plugin = self.info.manifest.id.clone();
        self.store
            .plugin_data()
            .insert(&mut self.tx, &plugin, &table, &row, upsert)
            .await
    }

    async fn update(&mut self, table: String, filter: String, set: String) -> Result<u64, String> {
        let table = self.table(&table)?;
        self.room().await?;
        let (filter, set) = (json_of(&filter)?, json_of(&set)?);
        let plugin = self.info.manifest.id.clone();
        self.store
            .plugin_data()
            .update(&mut self.tx, &plugin, &table, &filter, &set)
            .await
    }

    async fn delete(&mut self, table: String, filter: String) -> Result<u64, String> {
        let table = self.table(&table)?;
        let filter = json_of(&filter)?;
        let plugin = self.info.manifest.id.clone();
        self.store
            .plugin_data()
            .delete(&mut self.tx, &plugin, &table, &filter)
            .await
    }

    async fn search(&mut self, table: String, text: String, query: String) -> Result<String, String> {
        let table = self.table(&table)?;
        let query = json_of(&query)?;
        let plugin = self.info.manifest.id.clone();
        let rows = self
            .store
            .plugin_data()
            .search(&mut self.tx, &plugin, &table, &text, &query)
            .await?;
        Ok(Value::Array(rows).to_string())
    }

    fn backend(&self) -> String {
        match self.store.plugin_data().backend() {
            stithy_store::Backend::Sqlite => "sqlite".into(),
            stithy_store::Backend::Postgres => "postgres".into(),
        }
    }

    async fn query(&mut self, statement: String, params: String) -> Result<String, String> {
        let params: Vec<Value> = serde_json::from_str(&params).map_err(|_| "the parameters are a JSON list")?;
        let plugin = self.info.manifest.id.clone();
        let rows = self
            .store
            .plugin_data()
            .query(&mut self.tx, &plugin, &statement, &params)
            .await?;
        Ok(Value::Array(rows).to_string())
    }

    async fn execute(&mut self, statement: String, params: String) -> Result<u64, String> {
        let params: Vec<Value> = serde_json::from_str(&params).map_err(|_| "the parameters are a JSON list")?;
        self.room().await?;
        let plugin = self.info.manifest.id.clone();
        self.store
            .plugin_data()
            .execute(&mut self.tx, &plugin, &statement, &params)
            .await
    }

    async fn begin(&mut self) -> Result<(), String> {
        self.store.plugin_data().begin(&mut self.tx).await
    }

    async fn commit(&mut self) -> Result<(), String> {
        self.store.plugin_data().commit(&mut self.tx).await
    }

    async fn rollback(&mut self) {
        self.store.plugin_data().rollback(&mut self.tx).await;
    }

    async fn timer_at(&mut self, name: String, at: i64, payload: String) -> Result<(), String> {
        timer_name(&name)?;
        self.store
            .plugin_deliveries()
            .set_timer(self.plugin(), &name, &payload, at, None)
            .await
            .map_err(|e| e.to_string())?;
        self.service.inner.wake.notify_one();
        Ok(())
    }

    async fn timer_every(&mut self, name: String, schedule: String, payload: String) -> Result<(), String> {
        timer_name(&name)?;
        let due = next_time(&schedule, self.service.zone())?;
        self.store
            .plugin_deliveries()
            .set_timer(self.plugin(), &name, &payload, due, Some(&schedule))
            .await
            .map_err(|e| e.to_string())?;
        self.service.inner.wake.notify_one();
        Ok(())
    }

    async fn timer_cancel(&mut self, name: String) {
        let _ = self.store.plugin_deliveries().cancel_timer(self.plugin(), &name).await;
    }

    async fn hook(&mut self, name: String, request: String) -> Vec<(String, Result<String, String>)> {
        if !self.info.manifest.hooks.iter().any(|h| h.name == name) {
            return vec![(
                self.plugin().to_owned(),
                Err(format!("the plugin offers no hook “{name}”")),
            )];
        }
        let request = serde_json::from_str(&request).unwrap_or(Value::String(request));
        self.service
            .hook(&self.info.manifest.id, &name, &request, self.call)
            .await
    }

    async fn send(&mut self, plugin: String, name: String, request: String) -> Result<String, String> {
        if !self
            .info
            .manifest
            .sends
            .iter()
            .any(|u| u.plugin == plugin && u.request == name)
        {
            return Err(format!(
                "{} doesn't say it sends {plugin}'s request “{name}” (`[[sends]]`)",
                self.info.manifest.name
            ));
        }
        let request = serde_json::from_str(&request).unwrap_or(Value::String(request));
        self.service
            .request(&self.info.manifest.id, &plugin, &name, &request, self.call)
            .await
    }

    async fn groups(&mut self, person: String) -> Vec<String> {
        if !self.info.granted.allows_api(ApiScope::PeopleRead) {
            return Vec::new();
        }
        let Ok(id) = person.parse() else {
            return Vec::new();
        };
        match self.store.user_groups().of_user(UserId(id)).await {
            Ok(groups) => groups.into_iter().map(|g| g.to_string()).collect(),
            Err(e) => {
                tracing::warn!(plugin = %self.plugin(), "a person's groups: {e}");
                Vec::new()
            }
        }
    }

    async fn manages(&mut self, person: String, project: String) -> bool {
        if !self.info.granted.allows_api(ApiScope::PeopleRead) {
            return false;
        }
        let (Ok(user), Ok(project)) = (person.parse(), self.project(&project)) else {
            return false;
        };
        match self.gate() {
            Ok(gate) => gate.manages(UserId(user), project).await,
            Err(_) => false,
        }
    }

    fn config(&mut self) -> String {
        self.service.config_of(&self.info.manifest.id).to_string()
    }

    async fn mail_send(&mut self, message: String) -> Result<(), String> {
        if !self.info.granted.mail {
            return Err("the plugin may not send e-mail".into());
        }
        let Some(mailer) = self.service.mailer() else {
            return Err("this server sends no e-mail: an admin adds an [email] section to its config".into());
        };
        let message: Value = serde_json::from_str(&message).map_err(|e| format!("the e-mail isn't JSON: {e}"))?;
        let field = |k: &str| message.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        let to = stithy_core::clean_email(&field("to"))
            .ok_or_else(|| format!("{:?} is not an e-mail address", field("to")))?;
        let (subject, text) = (field("subject"), field("text"));
        if subject.trim().is_empty() {
            return Err("an e-mail needs a subject".into());
        }
        let html = match message.get("html").and_then(Value::as_str) {
            Some(html) => html.to_owned(),
            None => format!(
                "<pre style=\"font-family:system-ui,sans-serif;white-space:pre-wrap\">{}</pre>",
                crate::services::email::escape(&text)
            ),
        };
        let mail = crate::services::email::Mail {
            to,
            subject,
            text,
            html,
        };
        mailer
            .send(&mail)
            .await
            .map_err(|e| format!("the e-mail didn't go out: {e:#}"))
    }

    async fn views_changed(&mut self, project: Option<String>, payload: String) {
        let project = project.and_then(|p| self.project(&p).ok());
        let payload = serde_json::from_str(&payload).unwrap_or(Value::String(payload));
        if let Ok(gate) = self.gate() {
            gate.views_changed(&self.info.manifest.id, project, payload);
        }
    }

    async fn issue(
        &mut self,
        project: String,
        reference: String,
        url: Option<String>,
    ) -> Result<Option<String>, String> {
        if !self.info.granted.connections {
            return Err(format!(
                "{} wasn't allowed to read through connections",
                self.info.manifest.name
            ));
        }
        let project = self.project(&project)?;
        Ok(self
            .gate()?
            .issue(project, reference, url)
            .await?
            .map(|v| v.to_string()))
    }

    async fn page(&mut self, project: String, url: String) -> Result<Option<String>, String> {
        if !self.info.granted.connections {
            return Err(format!(
                "{} wasn't allowed to read through connections",
                self.info.manifest.name
            ));
        }
        let project = self.project(&project)?;
        Ok(self.gate()?.page(project, url).await?.map(|v| v.to_string()))
    }

    async fn mcp_servers(&mut self, project: String) -> Result<Vec<String>, String> {
        let project = self.mcp(&project)?;
        self.gate()?.mcp_servers(project).await
    }

    async fn mcp_tools(&mut self, project: String, person: Option<String>, server: String) -> Result<String, String> {
        let project = self.mcp(&project)?;
        let person = Self::person(person)?;
        Ok(self.gate()?.mcp_tools(project, person, server).await?.to_string())
    }

    fn label_floor(&mut self) -> String {
        self.gate().map_or_else(|_| "public".to_owned(), |g| g.label_floor())
    }

    fn reads_up_to(&mut self, model: Option<String>) -> String {
        self.gate()
            .map_or_else(|_| "internal".to_owned(), |g| g.reads_up_to(model.as_deref()))
    }

    async fn repo_file(
        &mut self,
        project: String,
        rev: Option<String>,
        path: String,
    ) -> Result<Option<String>, String> {
        let project = self.repository(&project)?;
        self.gate()?.repo_file(project, rev, path).await
    }

    async fn repo_commit(&mut self, project: String, rev: Option<String>) -> Result<Option<String>, String> {
        let project = self.repository(&project)?;
        self.gate()?.repo_commit(project, rev).await
    }

    async fn worktree(&mut self, project: String, worktree: String) -> Result<String, String> {
        let project = self.repository(&project)?;
        Ok(self.gate()?.worktree(project, worktree).await?.to_string())
    }

    async fn worktree_file(
        &mut self,
        project: String,
        worktree: String,
        path: String,
    ) -> Result<Option<String>, String> {
        let project = self.repository(&project)?;
        self.gate()?.worktree_file(project, worktree, path).await
    }

    async fn worktree_changes(&mut self, project: String, worktree: String) -> Result<Vec<String>, String> {
        let project = self.repository(&project)?;
        self.gate()?.worktree_changes(project, worktree).await
    }

    async fn mcp_call(
        &mut self,
        project: String,
        person: Option<String>,
        server: String,
        tool: String,
        args: String,
    ) -> Result<String, String> {
        if !self.info.granted.mcp {
            return Err(format!(
                "{} wasn't allowed to call MCP servers",
                self.info.manifest.name
            ));
        }
        let project = self.project(&project)?;
        let person = Self::person(person)?;
        let args = json_of(&args)?;
        self.gate()?.mcp_call(project, person, server, tool, args).await
    }

    async fn timer_next(&mut self, name: String) -> Option<i64> {
        let timers = self.store.plugin_deliveries().timers(self.plugin()).await.ok()?;
        timers.into_iter().find(|t| t.name == name).map(|t| t.due_at)
    }

    fn time_zone(&mut self) -> String {
        let zone = self.service.zone();
        zone.iana_name().map_or_else(|| "UTC".to_owned(), str::to_owned)
    }

    async fn remote_head(&mut self, project: String, remote: String, branch: String) -> Result<Option<String>, String> {
        let project = self.repository(&project)?;
        self.gate()?.remote_head(project, remote, branch).await
    }

    async fn remote_tags(&mut self, project: String, remote: String) -> Result<Vec<(String, String)>, String> {
        let project = self.repository(&project)?;
        self.gate()?.remote_tags(project, remote).await
    }

    async fn checks(&mut self, project: String, branch: String) -> Result<Option<String>, String> {
        let project = self.repository(&project)?;
        Ok(self.gate()?.checks(project, branch).await?.map(|c| c.to_string()))
    }

    async fn step_prepare(&mut self, project: String, nodes: String) -> Result<String, String> {
        self.steps()?;
        let project = self.project(&project)?;
        Ok(self.gate()?.step_prepare(project, json_of(&nodes)?).await?.to_string())
    }

    async fn step_start(
        &mut self,
        project: String,
        person: String,
        node: String,
        context: String,
    ) -> Result<String, String> {
        self.steps()?;
        let project = self.project(&project)?;
        let user = UserId(person.parse().map_err(|_| format!("“{person}” isn't someone's id"))?);
        let node: stithy_core::Node = serde_json::from_str(&node).map_err(|e| format!("the step isn't one: {e}"))?;
        let scope = crate::services::steps::scope_of(&node.step)?;
        if !self.may_as(user, scope).await? {
            return Err(format!(
                "that person didn't let {} {} as them",
                self.info.manifest.name,
                scope.as_str()
            ));
        }
        let plugin = self.info.manifest.id.clone();
        self.gate()?
            .step_start(&plugin, project, user, node, json_of(&context)?)
            .await
    }

    async fn step_fill(&mut self, project: String, text: String, context: String) -> Result<String, String> {
        self.steps()?;
        let project = self.project(&project)?;
        let plugin = self.info.manifest.id.clone();
        self.gate()?.step_fill(&plugin, project, text, json_of(&context)?).await
    }

    async fn step_stop(&mut self, handle: String) {
        if self.steps().is_ok()
            && let Ok(gate) = self.gate()
        {
            gate.step_stop(self.plugin(), handle).await;
        }
    }

    async fn step_progress(&mut self, handle: String) -> Option<String> {
        self.steps().ok()?;
        self.gate().ok()?.step_progress(self.plugin(), handle).await
    }

    async fn need_raise(&mut self, project: String, key: String, need: String) -> Result<(), String> {
        if !self.info.granted.needs {
            return Err(format!(
                "{} wasn't allowed to tell people what needs them",
                self.info.manifest.name
            ));
        }
        let project = self.project(&project)?;
        self.gate()?.need_raise(&self.info, project, key, json_of(&need)?).await
    }

    async fn need_resolve(&mut self, key: String) {
        if self.info.granted.needs
            && let Ok(gate) = self.gate()
        {
            gate.need_resolve(self.plugin(), key).await;
        }
    }

    async fn hold_set(&mut self, key: String, hold: String) -> Result<(), String> {
        if !self.info.granted.holds {
            return Err(format!("{} wasn't allowed to pause agents", self.info.manifest.name));
        }
        if key.is_empty() || key.len() > 200 {
            return Err("a hold's key is 1 to 200 characters".into());
        }
        let hold = json_of(&hold)?;
        let text = |k: &str| {
            hold.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
        };
        let reason = text("reason").ok_or("a hold says why (`reason`)")?.to_owned();
        let project = text("project").map(|p| self.project(p)).transpose()?;
        let task = match text("task") {
            Some(t) => {
                let task = TaskId(t.parse().map_err(|_| format!("“{t}” isn't a task's id"))?);
                let of = self
                    .store
                    .tasks()
                    .get(task)
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or("there is no such task")?
                    .project_id;
                if project.is_some_and(|p| p != of) {
                    return Err("the task isn't the project's".into());
                }
                self.project(&of.to_string())?;
                Some(task)
            }
            None => None,
        };
        let person = Self::person(text("person").map(str::to_owned))?;
        if project.is_none() && task.is_none() {
            if person.is_none() {
                return Err("a hold is of a project, a task or a person".into());
            }
            if self.info.projects.is_some() {
                return Err(format!(
                    "{} isn't used in every project: it holds a person's agents in a project",
                    self.info.manifest.name
                ));
            }
        }
        let action = match hold.get("action").filter(|a| !a.is_null()) {
            Some(a) => {
                let action: stithy_store::HoldAction = serde_json::from_value(a.clone())
                    .map_err(|e| format!("a hold's action is {{label, view}}: {e}"))?;
                if !self.info.manifest.views.iter().any(|v| v.id == action.view) {
                    return Err(format!("the plugin has no view “{}”", action.view));
                }
                Some(action)
            }
            None => None,
        };
        self.gate()?
            .hold_set(stithy_store::Hold {
                plugin: self.plugin().to_owned(),
                key,
                project_id: project,
                task_id: task,
                user_id: person,
                reason,
                action,
                set_at: stithy_core::now_unix(),
            })
            .await
    }

    async fn hold_clear(&mut self, key: String) {
        if self.info.granted.holds
            && let Ok(gate) = self.gate()
        {
            gate.hold_clear(self.plugin(), key).await;
        }
    }

    async fn hold_list(&mut self) -> String {
        let holds = self.store.holds().list().await.unwrap_or_default();
        let own: Vec<Value> = holds
            .into_iter()
            .filter(|h| h.plugin == self.plugin())
            .map(|h| {
                serde_json::json!({
                    "key": h.key, "project": h.project_id, "task": h.task_id, "person": h.user_id,
                    "reason": h.reason, "action": h.action, "set_at": h.set_at,
                })
            })
            .collect();
        Value::Array(own).to_string()
    }

    async fn usage_sum(&mut self, filter: String) -> Result<String, String> {
        if !self.info.granted.allows_api(ApiScope::AgentsRead) {
            return Err(format!(
                "{} wasn't allowed to read what agents did (agents.read)",
                self.info.manifest.name
            ));
        }
        let filter = json_of(&filter)?;
        let text = |k: &str| filter.get(k).and_then(Value::as_str).filter(|t| !t.is_empty());
        let since = filter.get("since").and_then(Value::as_i64).unwrap_or(0);
        let project = text("project").map(|p| self.project(p)).transpose()?;
        let person = Self::person(text("person").map(str::to_owned))?;
        let usage = self.store.usage();
        let sum = if let Some(t) = text("task") {
            let task = TaskId(t.parse().map_err(|_| format!("“{t}” isn't a task's id"))?);
            let of = self
                .store
                .tasks()
                .get(task)
                .await
                .map_err(|e| e.to_string())?
                .ok_or("there is no such task")?;
            self.project(&of.project_id.to_string())?;
            usage.task_total(task).await
        } else if let Some(user) = person {
            if project.is_none() && self.info.projects.is_some() {
                return Err(format!("{} isn't used in every project", self.info.manifest.name));
            }
            usage.user_total(user, project, since).await
        } else if let Some(project) = project {
            usage.project_total(project, since).await
        } else {
            return Err("a sum is of a project, a task or a person".into());
        }
        .map_err(|e| e.to_string())?;
        Ok(serde_json::to_string(&sum).unwrap_or_default())
    }

    async fn finish(&mut self) {
        // Not committed: rolled back.
        self.store.plugin_data().rollback(&mut self.tx).await;
    }
}

fn timer_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 100 {
        return Err("a timer's name is 1 to 100 characters".into());
    }
    Ok(())
}

/// When a schedule is due next, in the server's time zone.
fn next_time(schedule: &str, tz: jiff::tz::TimeZone) -> Result<i64, String> {
    let schedule = stithy_core::schedule::Schedule::parse(schedule)?;
    let now = jiff::Timestamp::now().to_zoned(tz);
    schedule
        .next_after(&now)
        .map(|z| z.timestamp().as_second())
        .ok_or_else(|| "the schedule is never due".to_owned())
}

impl PluginService {
    /// Gives the service Stithy's API, for its plugins' WebAssembly.
    pub fn set_api(&self, gate: Arc<dyn ApiGate>) {
        if let Ok(mut g) = self.inner.api.write() {
            *g = Some(gate);
        }
    }

    /// The app plugin `id` if it runs.
    fn app(&self, id: &str) -> Option<Arc<super::Loaded>> {
        self.inner
            .loaded
            .read()
            .ok()?
            .get(id)
            .filter(|l| matches!(l.runs, Runs::App(_)))
            .cloned()
    }

    /// Calls the running app plugin `id` with `op`: its answer, or why not.
    pub async fn call_app(&self, id: &str, op: &str, request: &Value, call: CallFor) -> Result<String, String> {
        let loaded = self
            .app(id)
            .ok_or_else(|| format!("the plugin “{id}” isn't running (Marketplace → Installed)"))?;
        let Runs::App(app) = &loaded.runs else {
            return Err(format!("{} isn't a long-lived plugin", loaded.info.manifest.name));
        };
        if let (Some(projects), Some(project)) = (&loaded.info.projects, call.project)
            && !projects.contains(&project)
        {
            return Err(format!(
                "{} isn't turned on for this project (Marketplace → Installed)",
                loaded.info.manifest.name
            ));
        }
        let host = AppCall {
            service: self.clone(),
            info: loaded.info.clone(),
            store: self.inner.store.clone(),
            tx: PluginTx::default(),
            call,
            room_checked: false,
        };
        let called = app
            .call(
                &self.inner.host,
                self.calls(&loaded.info, call.person, call.project),
                Box::new(host),
                &Limits::default(),
                op,
                &request.to_string(),
            )
            .await;
        match called {
            Ok(answer) => answer,
            Err(error) => {
                Self::failed_in(&self.inner, &loaded.info, call.project, &error).await;
                Err(format!("{}: {}", loaded.info.manifest.name, error.brief()))
            }
        }
    }

    /// Asks every running plugin that implements `plugin`'s hook `name`.
    pub async fn hook(
        &self,
        plugin: &str,
        name: &str,
        request: &Value,
        call: CallFor,
    ) -> Vec<(String, Result<String, String>)> {
        if call.depth >= MAX_HOOK_DEPTH {
            return vec![(plugin.to_owned(), Err("hooks call each other too deep".into()))];
        }
        let implementers: Vec<String> = {
            let Ok(loaded) = self.inner.loaded.read() else {
                return Vec::new();
            };
            let mut ids: Vec<String> = loaded
                .values()
                .filter(|l| matches!(l.runs, Runs::App(_)))
                .filter(|l| {
                    l.info
                        .manifest
                        .implements
                        .iter()
                        .any(|h| h.plugin == plugin && h.hook == name)
                })
                .map(|l| l.info.manifest.id.clone())
                .collect();
            ids.sort();
            ids
        };
        let mut answers = Vec::new();
        for id in implementers {
            let request = json!({"plugin": plugin, "hook": name, "request": request});
            let deeper = CallFor {
                depth: call.depth + 1,
                ..call
            };
            let answer = self.call_app(&id, "hook", &request, deeper).await;
            answers.push((id, answer));
        }
        answers
    }

    /// Sends `plugin` its request `name` from `from`, as the same person:
    /// its `request` op answers.
    pub async fn request(
        &self,
        from: &str,
        plugin: &str,
        name: &str,
        request: &Value,
        call: CallFor,
    ) -> Result<String, String> {
        if call.depth >= MAX_HOOK_DEPTH {
            return Err("plugins call each other too deep".into());
        }
        let offers = {
            let loaded = self
                .inner
                .loaded
                .read()
                .map_err(|_| "the plugins are busy".to_owned())?;
            loaded
                .get(plugin)
                .filter(|l| matches!(l.runs, Runs::App(_)))
                .is_some_and(|l| l.info.manifest.requests.iter().any(|r| r.name == name))
        };
        if !offers {
            return Err(format!("{plugin} isn't running, or takes no request “{name}”"));
        }
        let person = call.person.map(|p| p.to_string());
        let body = json!({"from": from, "name": name, "request": request, "person": person});
        let deeper = CallFor {
            depth: call.depth + 1,
            ..call
        };
        self.call_app(plugin, "request", &body, deeper).await
    }

    /// Tells the plugins allowed to hear of `name` (in `project`, if it is
    /// a project's) what happened.
    pub async fn emit(&self, name: &str, project: Option<ProjectId>, payload: Value) {
        let listeners: Vec<String> = {
            let Ok(loaded) = self.inner.loaded.read() else {
                return;
            };
            loaded
                .values()
                .filter(|l| matches!(l.runs, Runs::App(_)))
                .filter(|l| l.info.granted.events.iter().any(|e| e == name))
                .filter(|l| match (&l.info.projects, project) {
                    (Some(projects), Some(p)) => projects.contains(&p),
                    _ => true,
                })
                .map(|l| l.info.manifest.id.clone())
                .collect()
        };
        if listeners.is_empty() {
            return;
        }
        let event = json!({"name": name, "project": project, "payload": payload}).to_string();
        for id in listeners {
            if let Err(e) = self
                .inner
                .store
                .plugin_deliveries()
                .event(&id, name, &event, now())
                .await
            {
                tracing::warn!(plugin = %id, "keeping an event for a plugin: {e}");
            }
        }
        self.inner.wake.notify_one();
    }

    /// Tells `plugin` how a step it started ended (op `step-ended`), kept
    /// until it heard it.
    pub async fn tell_step(&self, plugin: &str, handle: &str, payload: Value) {
        if let Err(e) = self
            .inner
            .store
            .plugin_deliveries()
            .step(plugin, handle, &payload.to_string(), now())
            .await
        {
            tracing::warn!(plugin, "keeping a step's end for a plugin: {e}");
        }
        self.inner.wake.notify_one();
    }

    /// Hands what is due to the plugins, as long as the daemon runs.
    pub fn spawn_deliveries(&self) {
        let inner = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = inner.upgrade() else {
                    return;
                };
                let service = PluginService { inner };
                let wait = service.deliver_due().await;
                let wake = service.inner.clone();
                drop(service);
                let _ = tokio::time::timeout(wait, wake.wake.notified()).await;
            }
        });
    }

    /// Delivers what is due now; how long until something is due next.
    pub async fn deliver_due(&self) -> std::time::Duration {
        let deliveries = self.inner.store.plugin_deliveries();
        let due = match deliveries.due(now(), BATCH).await {
            Ok(due) => due,
            Err(e) => {
                tracing::warn!("reading what plugins are to be told: {e}");
                return std::time::Duration::from_secs(30);
            }
        };
        let full = due.len() as i64 == BATCH;
        for delivery in due {
            let Some(loaded) = self.app(&delivery.plugin) else {
                // Off or stopped: told once it runs again; removed: forgotten.
                match self.inner.store.plugins().get(&delivery.plugin).await {
                    Ok(Some(info)) if info.state != PluginState::NeedsGrant || delivery.kind == "timer" => {
                        // Waiting isn't a failed try.
                        let _ = deliveries.again_at(&delivery.id, now() + NOT_RUNNING_RETRY).await;
                    }
                    _ => {
                        let _ = deliveries.done(&delivery.id).await;
                    }
                }
                continue;
            };
            let payload: Value = serde_json::from_str(&delivery.payload).unwrap_or(Value::Null);
            let (op, request, project) = match delivery.kind.as_str() {
                "timer" => ("timer", json!({"name": delivery.name, "payload": payload}), None),
                "step" => {
                    let project = payload["project"].as_str().and_then(|p| p.parse().ok());
                    ("step-ended", payload, project)
                }
                _ => {
                    let project = payload["project"].as_str().and_then(|p| p.parse().ok());
                    // An event no longer allowed isn't told.
                    if !loaded.info.granted.events.contains(&delivery.name) {
                        let _ = deliveries.done(&delivery.id).await;
                        continue;
                    }
                    ("event", payload, project)
                }
            };
            let call = CallFor {
                person: None,
                project,
                depth: 0,
            };
            match self.call_app(&delivery.plugin, op, &request, call).await {
                Ok(_) => match delivery.schedule.as_deref().map(|s| next_time(s, self.zone())) {
                    Some(Ok(next)) => {
                        let _ = deliveries.again_at(&delivery.id, next).await;
                    }
                    _ => {
                        let _ = deliveries.done(&delivery.id).await;
                    }
                },
                Err(why) if delivery.attempts + 1 >= MAX_ATTEMPTS => {
                    let what = format!("gave up telling it of {} “{}”: {why}", delivery.kind, delivery.name);
                    let _ = self
                        .inner
                        .store
                        .plugins()
                        .log(&delivery.plugin, "warn", &what, now())
                        .await;
                    match delivery.schedule.as_deref().map(|s| next_time(s, self.zone())) {
                        Some(Ok(next)) => {
                            let _ = deliveries.again_at(&delivery.id, next).await;
                        }
                        _ => {
                            let _ = deliveries.done(&delivery.id).await;
                        }
                    }
                }
                Err(why) => {
                    let backoff = 30i64 << delivery.attempts.min(7);
                    let _ = deliveries.failed(&delivery.id, &why, now() + backoff.min(3600)).await;
                }
            }
        }
        if full {
            return std::time::Duration::ZERO;
        }
        match deliveries.next_due().await {
            Ok(Some(at)) => std::time::Duration::from_secs(u64::try_from((at - now()).clamp(0, 300)).unwrap_or(0)),
            _ => std::time::Duration::from_secs(300),
        }
    }

    /// A request to the plugin's webhook `name`: its answer (status,
    /// headers, body).
    pub async fn webhook(
        &self,
        id: &str,
        name: &str,
        request: Webhook,
    ) -> ServiceResult<(u16, Vec<(String, String)>, String)> {
        let loaded = self.app(id).ok_or(ServiceError::NotFound)?;
        if !loaded.info.granted.webhooks.iter().any(|w| w == name) {
            return Err(ServiceError::NotFound);
        }
        let request = json!({
            "name": name, "method": request.method, "path": request.path, "query": request.query,
            "headers": request.headers, "body": request.body,
        });
        let answer = self
            .call_app(id, "webhook", &request, CallFor::default())
            .await
            .map_err(ServiceError::Invalid)?;
        let answer: Value = serde_json::from_str(&answer).unwrap_or(Value::String(answer));
        let status = answer["status"]
            .as_u64()
            .and_then(|s| u16::try_from(s).ok())
            .filter(|s| (200..600).contains(s))
            .unwrap_or(200);
        let headers = answer["headers"]
            .as_object()
            .map(|h| {
                h.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        let body = match &answer["body"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        Ok((status, headers, body))
    }

    /// What the plugins allowed to add to an agent's start add, each in a
    /// paragraph of its own; a plugin that fails adds nothing.
    pub async fn agent_context(&self, request: &AgentStart<'_>) -> String {
        let ids: Vec<String> = {
            let Ok(loaded) = self.inner.loaded.read() else {
                return String::new();
            };
            let mut ids: Vec<String> = loaded
                .values()
                .filter(|l| matches!(l.runs, Runs::App(_)) && l.info.granted.agent_context)
                .filter(|l| l.info.projects.as_ref().is_none_or(|p| p.contains(&request.project)))
                .map(|l| l.info.manifest.id.clone())
                .collect();
            ids.sort();
            ids
        };
        let mut parts = Vec::new();
        for id in ids {
            let asked = json!({
                "project": request.project,
                "task": request.task.map(|t| json!({
                    "id": t.id,
                    "number": t.number,
                    "title": t.title,
                    "description": t.description,
                    "labels": t.labels,
                })),
                "person": request.person,
                "model": request.model,
                "max_label": request.max_label,
            });
            let call = CallFor {
                person: request.person,
                project: Some(request.project),
                depth: 0,
            };
            match self.call_app(&id, "agent-context", &asked, call).await {
                Ok(text) if !text.trim().is_empty() => parts.push(text.trim().to_owned()),
                Ok(_) => {}
                Err(why) => tracing::debug!(plugin = %id, "adding to an agent's start: {why}"),
            }
        }
        parts.join("\n\n")
    }

    /// `user` lets the plugin act as them in `scopes`, as far as it may
    /// (none: they take it back).
    pub async fn delegate(&self, id: &str, user: UserId, scopes: &[ApiScope]) -> ServiceResult<Vec<ApiScope>> {
        let info = self.get(id).await?;
        let scopes: Vec<ApiScope> = scopes
            .iter()
            .copied()
            .filter(|s| info.granted.allows_act_as(*s))
            .collect();
        let deliveries = self.inner.store.plugin_deliveries();
        if scopes.is_empty() {
            deliveries.revoke(id, user).await?;
        } else {
            deliveries.delegate(id, user, &scopes, now()).await?;
        }
        Ok(scopes)
    }

    /// The plugins `user` lets act as them.
    pub async fn delegations_of(&self, user: UserId) -> ServiceResult<Vec<(String, Vec<ApiScope>, i64)>> {
        Ok(self.inner.store.plugin_deliveries().delegations_of(user).await?)
    }

    /// Makes an app plugin's tables and runs its SQL migrations, before it loads.
    pub(super) async fn set_up_data(&self, info: &PluginInfo) -> Result<(), String> {
        let data = self.inner.store.plugin_data();
        if !info.manifest.tables.is_empty() {
            data.set_up(&info.manifest.id, &info.manifest.tables).await?;
        }
        if info.manifest.sql {
            let backend = match data.backend() {
                stithy_store::Backend::Sqlite => "sqlite",
                stithy_store::Backend::Postgres => "postgres",
            };
            let dir = self.sql_dir(&info.manifest.id).join(backend);
            let mut migrations = Vec::new();
            if let Ok(mut entries) = tokio::fs::read_dir(&dir).await {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if let Ok(sql) = tokio::fs::read_to_string(entry.path()).await {
                        migrations.push((name, sql));
                    }
                }
            }
            data.migrate(&info.manifest.id, &migrations).await?;
        }
        Ok(())
    }

    pub(super) fn sql_dir(&self, id: &str) -> std::path::PathBuf {
        self.inner.dir.join("sql").join(id)
    }

    /// Puts a plugin's SQL migrations in place of its old ones.
    pub(super) async fn keep_sql(&self, id: &str, files: &[(String, Vec<u8>)]) -> anyhow::Result<()> {
        let dir = self.sql_dir(id);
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

    /// What goes with a removed app plugin: its tables, its SQL, what it
    /// was still to be told and who let it act as them.
    pub(super) async fn forget_app(&self, id: &str) -> anyhow::Result<()> {
        self.inner.store.plugin_data().drop_all(id).await?;
        self.inner.store.plugin_deliveries().forget(id).await?;
        let _ = tokio::fs::remove_dir_all(self.sql_dir(id)).await;
        Ok(())
    }
}

/// What an agent's start is asked for (`agent-context`).
#[derive(Debug, Clone)]
pub struct AgentStart<'a> {
    pub project: ProjectId,
    pub task: Option<&'a stithy_core::Task>,
    pub person: Option<UserId>,
    pub model: Option<&'a str>,
    /// The most sensitive label the model may read.
    pub max_label: Option<String>,
}

/// A request to one of a plugin's webhooks.
#[derive(Debug, Default)]
pub struct Webhook {
    pub method: String,
    /// What follows the webhook's name in the path (`/hooks/run/<this>`).
    pub path: String,
    /// The query's parameters.
    pub query: serde_json::Map<String, Value>,
    pub headers: Vec<(String, String)>,
    pub body: String,
}
