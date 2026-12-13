use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ProjectId, UserId, WorktreeId};

/// A git repository the user added.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Project {
    pub id: ProjectId,
    pub owner_id: UserId,
    pub name: String,
    /// The project folder: the main working tree of a normal repository, or the
    /// folder holding a bare repository and its worktrees.
    pub path: PathBuf,
    /// The shared git directory (`<path>/.git`, or e.g. `<path>/.bare`).
    pub git_dir: PathBuf,
    /// Bare layout: no main working tree, all checkouts are linked worktrees.
    pub bare: bool,
    pub default_branch: String,
    pub created_at: i64,
}

/// A git worktree of a project. The main working tree is a worktree too
/// (`is_main`), so sessions always run in exactly one worktree.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Worktree {
    pub id: WorktreeId,
    pub project_id: ProjectId,
    pub name: String,
    pub path: PathBuf,
    /// None for a detached HEAD.
    pub branch: Option<String>,
    pub base_ref: Option<String>,
    pub is_main: bool,
    pub created_at: i64,
}

/// A user's role in a project. Owners (and admins) also manage members and can
/// remove the project; everything else is open to every member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ProjectRole {
    Owner,
    Member,
}

impl ProjectRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Member => "member",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "owner" => Some(Self::Owner),
            "member" => Some(Self::Member),
            _ => None,
        }
    }
}
