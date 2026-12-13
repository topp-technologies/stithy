//! The trackers this server has: the tracker plugins that run (Jira, GitHub,
//! GitLab; Stithy's own and those an admin added), each an [`Importer`]
//! whose every call goes into its plugin. Filled by
//! [`PluginService`](super::plugins::PluginService), read by imports, pull
//! requests and knowledge.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use stithy_core::plugin::Permissions;
use stithy_core::{
    Checks, Credentials, ExternalComment, ExternalItem, ExternalLink, ImportSource, Importer, NewPullRequest,
    OwnedReplyTo, PullRequestActivity, ReplyTo, SitePage, TrackerInfo, WebhookDelivery, WebhookOutcome,
};
use stithy_plugin_host::block::{HttpRequest, HttpResponse, Level};
use stithy_plugin_host::tracker::{Services, Tracker};
use stithy_plugin_host::{Limits, PluginError, PluginHost};

/// What the daemon hears of a tracker or channel plugin: its log, its
/// failures (health).
pub trait TrackerWatch: Send + Sync + 'static {
    fn log(&self, level: &'static str, message: String);
    fn failed(&self, op: &str, error: &PluginError);
}

/// A tracker plugin, as an [`Importer`].
pub struct WasmTracker {
    host: Arc<PluginHost>,
    tracker: Tracker,
    limits: Limits,
    granted: Permissions,
    /// Its name, for what people read.
    name: String,
    info: TrackerInfo,
    watch: Arc<dyn TrackerWatch>,
}

/// The host of an address, `https://acme.atlassian.net/x` → `acme.atlassian.net`.
fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url.trim())
        .ok()?
        .host_str()
        .map(str::to_ascii_lowercase)
}

/// What a call of a tracker or channel may use: its log and its HTTP.
pub(super) struct Calls {
    pub(super) watch: Arc<dyn TrackerWatch>,
    pub(super) granted: Permissions,
    /// The host of the address the call is for.
    pub(super) connection: Option<String>,
}

#[async_trait::async_trait]
impl Services for Calls {
    async fn log(&self, level: Level, message: String) {
        let level = match level {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        };
        self.watch.log(level, message.chars().take(4000).collect());
    }

    async fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        super::plugins::calls::fetch(&self.granted, self.connection.as_deref(), request).await
    }
}

impl WasmTracker {
    pub fn load(
        host: Arc<PluginHost>,
        component: &stithy_plugin_host::Component,
        limits: Limits,
        granted: Permissions,
        name: String,
        info: TrackerInfo,
        watch: Arc<dyn TrackerWatch>,
    ) -> Result<Self, String> {
        let tracker = Tracker::load(&host, component).map_err(|e| e.to_string())?;
        Ok(Self {
            host,
            tracker,
            limits,
            granted,
            name,
            info,
            watch,
        })
    }

    /// Which tracker it is, from its manifest.
    pub fn info(&self) -> &TrackerInfo {
        &self.info
    }

    /// Asks the plugin `op` for the address `connection`.
    async fn call<T: DeserializeOwned>(
        &self,
        op: &str,
        connection: &str,
        request: &impl Serialize,
    ) -> anyhow::Result<T> {
        let request = serde_json::to_string(request)?;
        let services = Box::new(Calls {
            watch: self.watch.clone(),
            granted: self.granted.clone(),
            connection: host_of(connection),
        });
        match self
            .tracker
            .call(&self.host, services, &self.limits, op, &request)
            .await
        {
            Ok(Ok(answer)) => serde_json::from_str(&answer).map_err(|e| {
                anyhow::anyhow!(
                    "the plugin {} answered {op} in a way Stithy doesn't understand: {e}",
                    self.name
                )
            }),
            Ok(Err(message)) => Err(anyhow::anyhow!(message)),
            Err(error) => {
                self.watch.failed(op, &error);
                Err(anyhow::anyhow!("the plugin {} failed: {error}", self.name))
            }
        }
    }

    fn source_request(source: &ImportSource, creds: &Credentials, more: Value) -> Value {
        let mut request = json!({ "source": source, "creds": creds });
        if let (Some(request), Value::Object(more)) = (request.as_object_mut(), more) {
            request.extend(more);
        }
        request
    }

    async fn on_source<T: DeserializeOwned>(
        &self,
        op: &str,
        source: &ImportSource,
        creds: &Credentials,
        more: Value,
    ) -> anyhow::Result<T> {
        self.call(op, source.api_base(), &Self::source_request(source, creds, more))
            .await
    }
}

#[async_trait::async_trait]
impl Importer for WasmTracker {
    async fn page_check(&self, site: &str, creds: &Credentials) -> anyhow::Result<String> {
        self.call("pages.check", site, &json!({ "site": site, "creds": creds }))
            .await
    }

    async fn page(&self, site: &str, creds: &Credentials, url: &str) -> anyhow::Result<Option<SitePage>> {
        self.call("pages.page", site, &json!({ "site": site, "creds": creds, "url": url }))
            .await
    }

    async fn query(&self, query: &str) -> anyhow::Result<String> {
        self.call("query", "", &json!({ "query": query })).await
    }

    async fn address(&self, remote: &str) -> anyhow::Result<Option<String>> {
        self.call("address", "", &json!({ "remote": remote })).await
    }

    async fn repository(&self, url: &str) -> anyhow::Result<Option<String>> {
        self.call("repository", "", &json!({ "url": url })).await
    }

    async fn link(&self, url: &str) -> anyhow::Result<Option<(stithy_core::LinkKind, String)>> {
        self.call("link", "", &json!({ "url": url })).await
    }

    async fn issue(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        reference: &str,
        url: Option<&str>,
        alone: bool,
    ) -> anyhow::Result<Option<Option<ExternalItem>>> {
        #[derive(serde::Deserialize)]
        struct Found {
            found: Option<ExternalItem>,
        }
        let found: Option<Found> = self
            .on_source(
                "issue",
                source,
                creds,
                json!({ "reference": reference, "url": url, "alone": alone }),
            )
            .await?;
        Ok(found.map(|f| f.found))
    }

    async fn check(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<String> {
        self.on_source("check", source, creds, Value::Null).await
    }

    async fn fetch(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<Vec<ExternalItem>> {
        self.on_source("fetch", source, creds, Value::Null).await
    }

    async fn items(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        ids: &[String],
    ) -> anyhow::Result<Vec<ExternalItem>> {
        self.on_source("items", source, creds, json!({ "ids": ids })).await
    }

    async fn comments(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        item: &ExternalItem,
    ) -> anyhow::Result<Vec<ExternalComment>> {
        self.on_source("comments", source, creds, json!({ "item": item })).await
    }

    async fn set_status(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        external_id: &str,
        status: &str,
    ) -> anyhow::Result<()> {
        self.on_source(
            "set_status",
            source,
            creds,
            json!({ "external_id": external_id, "status": status }),
        )
        .await
    }

    async fn pull_requests(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        branch: &str,
    ) -> anyhow::Result<Vec<ExternalLink>> {
        self.on_source("pull_requests", source, creds, json!({ "branch": branch }))
            .await
    }

    async fn pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<ExternalLink>> {
        self.on_source("pull_request", source, creds, json!({ "number": number }))
            .await
    }

    async fn open_pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        pr: &NewPullRequest,
    ) -> anyhow::Result<ExternalLink> {
        self.on_source("open_pull_request", source, creds, json!({ "pr": pr }))
            .await
    }

    async fn pull_request_activity(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<PullRequestActivity>> {
        self.on_source("pull_request_activity", source, creds, json!({ "number": number }))
            .await
    }

    async fn commit_checks(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        sha: &str,
    ) -> anyhow::Result<Option<Checks>> {
        self.on_source("commit_checks", source, creds, json!({ "sha": sha }))
            .await
    }

    async fn reply(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
        to: ReplyTo<'_>,
        body: &str,
    ) -> anyhow::Result<String> {
        let to = OwnedReplyTo {
            external_id: to.external_id.to_owned(),
            thread: to.thread.map(str::to_owned),
            author: to.author.to_owned(),
            body: to.body.to_owned(),
        };
        self.on_source(
            "reply",
            source,
            creds,
            json!({ "number": number, "to": to, "body": body }),
        )
        .await
    }

    async fn webhook(
        &self,
        source: &ImportSource,
        secret: &str,
        delivery: &WebhookDelivery,
    ) -> anyhow::Result<WebhookOutcome> {
        // No credentials: reading a delivery fetches nothing.
        self.call(
            "webhook",
            source.api_base(),
            &json!({ "source": source, "secret": secret, "delivery": delivery }),
        )
        .await
    }
}

/// The tracker plugins that run, by the tracker each is (`jira`,
/// `jira-server`…), and every tracker there is a plugin for: installed,
/// on or not, or coming with this build.
#[derive(Clone, Default)]
pub struct Trackers {
    running: Arc<RwLock<HashMap<String, Arc<WasmTracker>>>>,
    known: Arc<RwLock<HashMap<String, TrackerInfo>>>,
}

impl Trackers {
    pub fn get(&self, tracker: &str) -> Option<Arc<WasmTracker>> {
        self.running.read().ok()?.get(tracker).cloned()
    }

    /// The trackers that run now.
    pub fn set(&self, trackers: HashMap<String, Arc<WasmTracker>>) {
        if let Ok(mut map) = self.running.write() {
            *map = trackers;
        }
    }

    /// The trackers that run, by their label.
    pub fn running(&self) -> Vec<Arc<WasmTracker>> {
        let mut all: Vec<_> = self
            .running
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        all.sort_by(|a, b| a.info.label.cmp(&b.info.label));
        all
    }

    /// What a tracker is called: its plugin's label while there is one, else its id.
    pub fn label(&self, tracker: &str) -> String {
        self.get(tracker)
            .map(|t| t.info.label.clone())
            .or_else(|| self.known.read().ok()?.get(tracker).map(|i| i.label.clone()))
            .unwrap_or_else(|| tracker.to_owned())
    }

    /// Every tracker there is a plugin for, by label.
    pub fn known(&self) -> Vec<TrackerInfo> {
        let mut all: Vec<_> = self
            .known
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        all.sort_by(|a, b| a.label.cmp(&b.label));
        all
    }

    /// The tracker as its plugin describes it, while there is one.
    pub fn info(&self, tracker: &str) -> Option<TrackerInfo> {
        self.get(tracker)
            .map(|t| t.info.clone())
            .or_else(|| self.known.read().ok()?.get(tracker).cloned())
    }

    pub fn set_known(&self, trackers: HashMap<String, TrackerInfo>) {
        if let Ok(mut s) = self.known.write() {
            *s = trackers;
        }
    }
}
