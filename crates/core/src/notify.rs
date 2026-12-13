//! What a person is told about, and how: when an agent or the workflow needs
//! them, by Web Push and by email.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ProjectId;

/// What a person hears about one project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ProjectNotify {
    /// Everything their settings ask for.
    #[default]
    Everything,
    /// Only what's theirs: their tasks, their agents, what's addressed to them.
    Mine,
    /// Nothing.
    Nothing,
}

/// A moment someone may want to hear about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NeedKind {
    /// An agent asks for permission or has a question.
    AgentAsks,
    /// A task reached a place where a person decides (your review, a plan to
    /// approve, comments to triage), or its review ran out of rounds.
    PersonsStep,
    /// A workflow change the assistant proposed waits for a decision.
    Proposal,
    /// An agent has shown no progress for a while. Push only.
    AgentQuiet,
    /// A task's agent finished its turn. Push only.
    TaskReady,
    /// A plugin says something needs you: an automation's run failed or
    /// waits for your approval, a budget is nearly used up, say.
    PluginAsks,
    /// A plugin failed too often and was stopped. Admins only.
    Plugin,
    /// A project's connection to a tracker has failed to sync for an hour. Admins only.
    Connection,
}

impl NeedKind {
    /// Worth an email: someone has to act, not just look.
    pub fn by_email(self) -> bool {
        matches!(
            self,
            Self::AgentAsks | Self::PersonsStep | Self::Proposal | Self::PluginAsks | Self::Plugin | Self::Connection
        )
    }
}

/// Which moments a person hears about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct NeedKinds {
    pub agent_asks: bool,
    pub persons_step: bool,
    pub proposal: bool,
    pub agent_quiet: bool,
    pub task_ready: bool,
    pub plugin_asks: bool,
    pub plugin: bool,
    pub connection: bool,
}

impl Default for NeedKinds {
    fn default() -> Self {
        Self {
            agent_asks: true,
            persons_step: true,
            proposal: true,
            agent_quiet: true,
            task_ready: true,
            plugin_asks: true,
            plugin: true,
            connection: true,
        }
    }
}

impl NeedKinds {
    pub fn wants(&self, kind: NeedKind) -> bool {
        match kind {
            NeedKind::AgentAsks => self.agent_asks,
            NeedKind::PersonsStep => self.persons_step,
            NeedKind::Proposal => self.proposal,
            NeedKind::AgentQuiet => self.agent_quiet,
            NeedKind::TaskReady => self.task_ready,
            NeedKind::PluginAsks => self.plugin_asks,
            NeedKind::Plugin => self.plugin,
            NeedKind::Connection => self.connection,
        }
    }
}

/// A person's notification settings (stored as a preference).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct NotificationPrefs {
    /// What push and email tell about.
    pub kinds: NeedKinds,
    /// Send emails (to the account's address).
    pub email: bool,
    /// How long something waits before it's emailed; dealt with by then, it isn't.
    pub delay_min: u32,
    /// No email while a Stithy page is open in front of you.
    pub skip_when_present: bool,
    /// Projects heard about less than everything; the rest: everything.
    pub projects: BTreeMap<ProjectId, ProjectNotify>,
    /// Notification channel plugins, by the plugin's id.
    pub channels: BTreeMap<String, ChannelPrefs>,
}

/// A person's use of a notification channel plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ChannelPrefs {
    pub on: bool,
    /// What it tells them about.
    pub kinds: NeedKinds,
    /// What they filled in, by the channel's schema (where to send).
    #[ts(type = "Record<string, unknown>")]
    pub settings: serde_json::Value,
}

impl Default for ChannelPrefs {
    fn default() -> Self {
        Self {
            on: false,
            kinds: NeedKinds::default(),
            settings: serde_json::Value::Object(serde_json::Map::new()),
        }
    }
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            kinds: NeedKinds::default(),
            email: false,
            delay_min: 10,
            skip_when_present: true,
            projects: BTreeMap::new(),
            channels: BTreeMap::new(),
        }
    }
}

impl NotificationPrefs {
    pub const PREF: &'static str = "notifications";
    pub const MAX_DELAY_MIN: u32 = 24 * 60;

    /// What they hear about a project.
    pub fn project(&self, project: ProjectId) -> ProjectNotify {
        self.projects.get(&project).copied().unwrap_or_default()
    }

    /// Whether this moment goes out by email.
    pub fn emails(&self, kind: NeedKind) -> bool {
        self.email && kind.by_email() && self.kinds.wants(kind)
    }
}

/// Checks an email address loosely: one `@`, something on each side, a dot
/// in the domain, no spaces or angle brackets. Returns it trimmed.
pub fn clean_email(raw: &str) -> Option<String> {
    let email = raw.trim();
    let (local, domain) = email.split_once('@')?;
    let ok = !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && email.len() <= 254
        && !email
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';'));
    ok.then(|| email.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_goes_only_for_what_needs_acting_on() {
        let mut prefs = NotificationPrefs::default();
        assert!(!prefs.emails(NeedKind::AgentAsks), "off unless turned on");
        prefs.email = true;
        assert!(prefs.emails(NeedKind::AgentAsks));
        assert!(prefs.emails(NeedKind::Proposal));
        assert!(prefs.emails(NeedKind::PluginAsks));
        assert!(!prefs.emails(NeedKind::AgentQuiet));
        assert!(!prefs.emails(NeedKind::TaskReady));
        prefs.kinds.persons_step = false;
        assert!(!prefs.emails(NeedKind::PersonsStep));
        // Saved before a field existed: the default fills in.
        let old: NotificationPrefs = serde_json::from_str(r#"{"email":true}"#).unwrap();
        assert_eq!((old.delay_min, old.kinds.agent_asks), (10, true));
    }

    #[test]
    fn email_addresses_are_checked_loosely() {
        assert_eq!(clean_email(" ada@example.com ").as_deref(), Some("ada@example.com"));
        assert!(clean_email("ada@localhost").is_none());
        assert!(clean_email("ada").is_none());
        assert!(clean_email("@example.com").is_none());
        assert!(clean_email("a b@example.com").is_none());
        assert!(clean_email("ada@example.com, eve@example.com").is_none());
        assert!(clean_email("Ada <ada@example.com>").is_none());
    }
}
