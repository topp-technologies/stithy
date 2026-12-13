//! An organisation's rules for plugins, as a build gives them: which
//! plugins may be added and run, the most they may be allowed, where
//! people's own don't run, and whether what plugins do is recorded. The
//! core has none (`NoRules`); the service asks whatever rules it was given.

use stithy_core::ProjectId;
use stithy_core::plugin::{Manifest, Permissions};

/// A plugin to check: when it is added, turned on, or the rules change.
pub struct Offered<'a> {
    pub manifest: &'a Manifest,
    /// What its package's signature signs, and the signature.
    pub digest: Option<&'a [u8; 32]>,
    pub signature: Option<&'a [u8; 64]>,
    /// A person's own plugin.
    pub own: bool,
    /// It comes from a catalog the server trusts (the official one, the
    /// local copy, one the config names).
    pub trusted: bool,
}

pub trait PluginRules: Send + Sync {
    /// Why it may not be added or run; none: it may.
    fn refuses(&self, offered: &Offered<'_>) -> Option<String>;
    /// The most of `granted` it may be allowed (a person's own: `own`).
    fn cut(&self, granted: &Permissions, own: bool) -> Permissions;
    /// People's own plugins don't run in `project` (none: anywhere at all).
    fn without_own(&self, project: Option<ProjectId>) -> bool;
    /// What plugins do is recorded (the audit).
    fn audits(&self) -> bool;
    /// Catalogs the organisation adds (an address, and the key it is signed by).
    fn catalogs(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// Why a newer version of plugin `id` waits for a person, though it would
    /// be installed by itself (pinned, each update approved); none: it doesn't.
    fn holds_update(&self, _id: &str) -> Option<stithy_core::catalog::Wait> {
        None
    }
}

/// The core's: no rules, nothing recorded.
pub struct NoRules;

impl PluginRules for NoRules {
    fn refuses(&self, _: &Offered<'_>) -> Option<String> {
        None
    }
    fn cut(&self, granted: &Permissions, _: bool) -> Permissions {
        granted.clone()
    }
    fn without_own(&self, _: Option<ProjectId>) -> bool {
        false
    }
    fn audits(&self) -> bool {
        false
    }
}
