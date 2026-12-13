//! Notification channel plugins (world `channel`): Slack, Matrix, a pager.
//! Each person who turns one on gets what push shows them there too, sent
//! with their own settings for it.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};
use stithy_core::plugin::Permissions;
use stithy_plugin_host::channel::Channel;
use stithy_plugin_host::{Limits, PluginHost};

use super::notify::Notice;
use super::trackers::{Calls, TrackerWatch};

/// A channel plugin that runs.
pub struct WasmChannel {
    host: Arc<PluginHost>,
    channel: Channel,
    limits: Limits,
    granted: Permissions,
    /// Its name, for what people read.
    pub name: String,
    /// What a person fills in to use it.
    pub schema: Option<Value>,
    watch: Arc<dyn TrackerWatch>,
}

impl WasmChannel {
    pub fn load(
        host: Arc<PluginHost>,
        component: &stithy_plugin_host::Component,
        limits: Limits,
        granted: Permissions,
        name: String,
        schema: Option<Value>,
        watch: Arc<dyn TrackerWatch>,
    ) -> Result<Self, String> {
        let channel = Channel::load(&host, component).map_err(|e| e.to_string())?;
        Ok(Self {
            host,
            channel,
            limits,
            granted,
            name,
            schema,
            watch,
        })
    }

    /// Sends `notice` with a person's `settings` for the channel.
    pub async fn send(&self, notice: &Notice, settings: &Value) -> anyhow::Result<()> {
        let services = Box::new(Calls {
            watch: self.watch.clone(),
            granted: self.granted.clone(),
            connection: None,
        });
        let notice = json!({
            "title": notice.title,
            "body": notice.body,
            "url": notice.url,
            "tag": notice.tag,
            "urgent": notice.urgent,
        });
        match self
            .channel
            .send(
                &self.host,
                services,
                &self.limits,
                &notice.to_string(),
                &settings.to_string(),
            )
            .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(message)) => Err(anyhow::anyhow!(message)),
            Err(error) => {
                self.watch.failed("send", &error);
                Err(anyhow::anyhow!("the plugin {} failed: {error}", self.name))
            }
        }
    }
}

/// The channel plugins that run, by their plugin's id.
#[derive(Clone, Default)]
pub struct Channels(Arc<RwLock<BTreeMap<String, Arc<WasmChannel>>>>);

impl Channels {
    pub fn get(&self, id: &str) -> Option<Arc<WasmChannel>> {
        self.0.read().ok()?.get(id).cloned()
    }

    /// Every channel that runs, by id.
    pub fn all(&self) -> Vec<(String, Arc<WasmChannel>)> {
        self.0
            .read()
            .map(|m| m.iter().map(|(id, c)| (id.clone(), c.clone())).collect())
            .unwrap_or_default()
    }

    /// The channels that run now.
    pub fn set(&self, channels: BTreeMap<String, Arc<WasmChannel>>) {
        if let Ok(mut map) = self.0.write() {
            *map = channels;
        }
    }
}
