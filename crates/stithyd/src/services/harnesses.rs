//! The harnesses this server has: the harness plugins that run (Stithy's own
//! and those an admin added), as adapters and as what they are. Filled by
//! [`PluginService`](super::plugins::PluginService), read by sessions. What
//! agents that speak ACP said they offer ([`LearnedHarness`]) stands in for
//! the modes and models their harness names.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use stithy_core::{HarnessAdapter, HarnessCatalog, HarnessDescriptor, HarnessId, LearnedHarness, ModelInfo};

#[derive(Clone, Default)]
pub struct Harnesses {
    adapters: Arc<RwLock<HashMap<HarnessId, Arc<dyn HarnessAdapter>>>>,
    catalog: HarnessCatalog,
    /// The server's choice for agents nothing names a harness for (`default_harness`).
    preferred: Arc<RwLock<Option<HarnessId>>>,
    /// The plugins' adapters, as last set.
    plugins: Arc<RwLock<Vec<Arc<dyn HarnessAdapter>>>>,
    /// The ACP agents an admin added ([`super::acp_agents`]).
    configured: Arc<RwLock<Vec<Arc<dyn HarnessAdapter>>>>,
    learned: Arc<RwLock<HashMap<HarnessId, LearnedHarness>>>,
    /// The ACP agents asked what they offer since the daemon started.
    asked: Arc<std::sync::Mutex<std::collections::HashSet<HarnessId>>>,
}

/// The server's choice first, then by the harnesses' own order; others by name.
fn rank(d: &HarnessDescriptor, preferred: Option<&HarnessId>) -> (u8, u32) {
    if preferred == Some(&d.id) {
        return (0, 0);
    }
    d.order.map_or((2, 0), |o| (1, o))
}

impl Harnesses {
    /// What the harnesses are, shared: it follows the plugins that run.
    pub fn catalog(&self) -> &HarnessCatalog {
        &self.catalog
    }

    pub fn get(&self, id: &HarnessId) -> Option<Arc<dyn HarnessAdapter>> {
        self.adapters.read().ok()?.get(id).cloned()
    }

    pub fn all(&self) -> Vec<Arc<dyn HarnessAdapter>> {
        self.adapters
            .read()
            .map(|a| a.values().cloned().collect())
            .unwrap_or_default()
    }

    /// The harness agents run in when nothing names one, ahead of the others.
    pub fn set_preferred(&self, harness: Option<HarnessId>) {
        if let Ok(mut p) = self.preferred.write() {
            *p = harness;
        }
    }

    /// The harnesses that run now.
    pub fn set(&self, adapters: Vec<Arc<dyn HarnessAdapter>>) {
        if let Ok(mut p) = self.plugins.write() {
            *p = adapters;
        }
        self.rebuild();
    }

    /// The ACP agents an admin added; a plugin's harness of the same id wins.
    pub fn set_configured(&self, adapters: Vec<Arc<dyn HarnessAdapter>>) {
        if let Ok(mut c) = self.configured.write() {
            *c = adapters;
        }
        self.rebuild();
    }

    /// What an ACP agent said it offers; whether it differs from what was known.
    pub fn learn(&self, harness: &HarnessId, learned: LearnedHarness) -> bool {
        let Ok(mut map) = self.learned.write() else {
            return false;
        };
        if map.get(harness) == Some(&learned) {
            return false;
        }
        map.insert(harness.clone(), learned);
        drop(map);
        self.rebuild();
        true
    }

    /// Whether to ask the harness's agent what it offers: once, and not
    /// when it already said.
    pub fn first_ask(&self, harness: &HarnessId) -> bool {
        let known = self.learned.read().is_ok_and(|l| l.contains_key(harness));
        !known && self.asked.lock().is_ok_and(|mut a| a.insert(harness.clone()))
    }

    /// The agent's own plan mode, as it last said.
    pub fn agent_plan_mode(&self, harness: &HarnessId) -> Option<String> {
        self.learned
            .read()
            .ok()?
            .get(harness)?
            .agent_plan_mode()
            .map(str::to_owned)
    }

    /// The models the harness's agent said it has, if it said any.
    pub fn learned_models(&self, harness: &HarnessId) -> Vec<ModelInfo> {
        self.learned
            .read()
            .ok()
            .and_then(|m| m.get(harness).map(|l| l.models.clone()))
            .unwrap_or_default()
    }

    /// The id of the agent's config option of a category, as it last said.
    pub fn learned_option_id(&self, harness: &HarnessId, category: &str) -> Option<String> {
        self.learned
            .read()
            .ok()?
            .get(harness)?
            .option_ids
            .get(category)
            .cloned()
    }

    fn rebuild(&self) {
        let mut adapters: Vec<_> = self.plugins.read().map(|p| p.clone()).unwrap_or_default();
        for c in self.configured.read().map(|c| c.clone()).unwrap_or_default() {
            if !adapters.iter().any(|a| a.descriptor().id == c.descriptor().id) {
                adapters.push(c);
            }
        }
        let preferred = self.preferred.read().ok().and_then(|p| p.clone());
        let learned = self.learned.read().map(|l| l.clone()).unwrap_or_default();
        let mut descriptors: Vec<_> = adapters
            .iter()
            .map(|a| {
                let mut d = a.descriptor().clone();
                let id = d.id.clone();
                stithy_core::fit_acp(&mut d, learned.get(&id));
                d
            })
            .collect();
        descriptors.sort_by(|a, b| {
            rank(a, preferred.as_ref())
                .cmp(&rank(b, preferred.as_ref()))
                .then_with(|| a.name.cmp(&b.name))
        });
        if let Ok(mut map) = self.adapters.write() {
            *map = adapters.into_iter().map(|a| (a.descriptor().id.clone(), a)).collect();
        }
        self.catalog.set(descriptors);
    }
}
