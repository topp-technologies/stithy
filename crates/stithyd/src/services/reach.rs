//! Who reaches what is shared with some people: one person's, everyone's, a
//! group's or one project's members (the team library, plugin collections).

use std::collections::HashSet;

use stithy_core::{ProjectId, User, UserGroupId, UserId};
use stithy_store::Store;

use super::{ServiceError, ServiceResult};

/// What a person reaches: theirs, and of what is shared what's for everyone,
/// for their groups and for their projects; an admin everything shared.
pub struct Reach {
    pub user: UserId,
    pub admin: bool,
    pub groups: HashSet<UserGroupId>,
    pub projects: HashSet<ProjectId>,
}

impl Reach {
    pub async fn of(store: &Store, user: &User) -> ServiceResult<Self> {
        Ok(Self {
            user: user.id,
            admin: user.is_admin,
            groups: store.user_groups().of_user(user.id).await?.into_iter().collect(),
            projects: store
                .projects()
                .list_for_member(user.id)
                .await?
                .into_iter()
                .map(|p| p.id)
                .collect(),
        })
    }

    /// Whether they reach something of `owner` alone, or else shared with
    /// `group` or `project`'s members (neither: everyone).
    pub fn sees(&self, owner: Option<UserId>, group: Option<UserGroupId>, project: Option<ProjectId>) -> bool {
        match owner {
            Some(owner) => owner == self.user,
            None => {
                self.admin
                    || (group.is_none_or(|g| self.groups.contains(&g))
                        && project.is_none_or(|p| self.projects.contains(&p)))
            }
        }
    }

    /// May share with `group` or `project`: one at most, a group they're in
    /// or a project they're a member of (an admin: any).
    pub fn may_share(&self, group: Option<UserGroupId>, project: Option<ProjectId>) -> ServiceResult<()> {
        match (group, project) {
            (Some(_), Some(_)) => Err(ServiceError::Invalid(
                "Share it with a group or with a project, not both.".into(),
            )),
            (Some(g), None) if !self.admin && !self.groups.contains(&g) => Err(ServiceError::Denied(
                "You can share only with a group you're in.".into(),
            )),
            (None, Some(p)) if !self.admin && !self.projects.contains(&p) => Err(ServiceError::Denied(
                "You can share only with a project you're a member of.".into(),
            )),
            _ => Ok(()),
        }
    }
}
