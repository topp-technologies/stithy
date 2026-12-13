//! Plugin collections: git repositories of plugins, one folder each,
//! that Stithy keeps in step with their remote by itself.

use std::collections::HashSet;

use serde::Serialize;
use ts_rs::TS;

use crate::{PluginCollectionId, ProjectId, UserGroupId, UserId};

/// The role of a session that develops a plugin.
pub const PLUGIN_DEV_ROLE: &str = "plugin-dev";

/// A collection as Stithy keeps it. Its repository is the folder of a
/// project nobody sees as one (`project_id`): its worktrees and sessions are
/// that project's.
#[derive(Debug, Clone, Serialize, TS)]
pub struct PluginCollection {
    pub id: PluginCollectionId,
    pub name: String,
    /// The project its repository is the folder of: its sessions are that
    /// project's.
    pub project_id: ProjectId,
    /// Where it is pushed to and fetched from; none: on this server alone.
    pub remote: Option<String>,
    /// Who it is for: one person, else everyone (neither of the others), a
    /// group, or one project's members.
    pub owner_id: Option<UserId>,
    pub group_id: Option<UserGroupId>,
    pub scope_project_id: Option<ProjectId>,
    pub created_by: Option<UserId>,
    /// The deploy key's public half (`ssh-ed25519 …`), to add on the remote.
    pub deploy_key: String,
    /// The remote takes pushes with the deploy key (a read-only key: the
    /// plugins can be installed, not developed).
    pub writable: bool,
    pub created_at: i64,
}

impl PluginCollection {
    /// Whether someone in `groups` and a member of `projects` may see and use
    /// it: theirs, or shared where they are (an admin: every shared one).
    pub fn reaches(
        &self,
        user: UserId,
        admin: bool,
        groups: &HashSet<UserGroupId>,
        projects: &HashSet<ProjectId>,
    ) -> bool {
        match self.owner_id {
            Some(owner) => owner == user,
            None => {
                admin
                    || (self.group_id.is_none_or(|g| groups.contains(&g))
                        && self.scope_project_id.is_none_or(|p| projects.contains(&p)))
            }
        }
    }
}

/// A plugin someone develops: they see its working copy, in their worktree
/// for it, instead of the version installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDev {
    pub user_id: UserId,
    pub plugin_id: String,
    pub collection_id: PluginCollectionId,
    pub worktree_id: crate::WorktreeId,
    /// Names its view files (`/plugins/<id>/dev/<token>/…`), which are
    /// served without a session, like an installed plugin's.
    pub token: String,
    pub created_at: i64,
}

/// A working copy installed for everyone to try a plugin only the server
/// can run, installed again whenever it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginTrial {
    pub plugin_id: String,
    pub user_id: UserId,
    pub collection_id: PluginCollectionId,
    pub worktree_id: crate::WorktreeId,
    /// Why the last install failed.
    pub problem: Option<String>,
    pub created_at: i64,
}
