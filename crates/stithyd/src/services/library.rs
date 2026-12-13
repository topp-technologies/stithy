//! Library agents for every project, or for one. Sessions run as them when
//! they start (see [`super::SessionManager`]); this service keeps them.

use serde::{Deserialize, Serialize};
use stithy_core::library::AgentSandbox;
use stithy_core::library::{self, LibraryItem};
use stithy_core::{AgentSpec, Event, LibraryItemId, ProjectId, User, UserId, now_unix};
use stithy_store::Store;
use ts_rs::TS;

use super::{EventBus, ProjectService, ServiceError, ServiceResult};

#[derive(Clone)]
pub struct LibraryService {
    store: Store,
    bus: EventBus,
    projects: ProjectService,
    harnesses: stithy_core::HarnessCatalog,
}

/// An agent as one user sees it.
#[derive(Debug, Serialize, TS)]
pub struct LibraryItemView {
    #[serde(flatten)]
    pub item: LibraryItem,
    /// The user may change or delete it.
    pub editable: bool,
    /// A project agent with the same name replaces this global one there.
    pub overridden: bool,
}

#[derive(Debug, Deserialize, TS)]
pub struct LibraryInput {
    pub name: String,
    #[serde(flatten)]
    pub spec: AgentSpec,
}

impl LibraryService {
    pub fn new(store: Store, bus: EventBus, projects: ProjectService, harnesses: stithy_core::HarnessCatalog) -> Self {
        Self {
            store,
            bus,
            projects,
            harnesses,
        }
    }

    /// The global agents, and the project's when given.
    pub async fn list(&self, user: &User, project: Option<ProjectId>) -> ServiceResult<Vec<LibraryItemView>> {
        let may_edit_project = match project {
            Some(id) => self.projects.can_manage(user, id).await?,
            None => false,
        };
        let items = self.store.library().list(project).await?;
        let shadowed = |i: &LibraryItem| {
            i.project_id.is_none() && items.iter().any(|o| o.project_id.is_some() && o.name == i.name)
        };
        Ok(items
            .iter()
            .map(|item| LibraryItemView {
                item: item.clone(),
                editable: match item.project_id {
                    None => user.is_admin,
                    Some(_) => may_edit_project,
                },
                overridden: shadowed(item),
            })
            .collect())
    }

    pub async fn create(
        &self,
        user: &User,
        project: Option<ProjectId>,
        input: LibraryInput,
    ) -> ServiceResult<LibraryItem> {
        self.may_edit(user, project).await?;
        let input = clean(input);
        self.check(project, &input.name, &input.spec).await?;
        let now = now_unix();
        let item = LibraryItem {
            id: LibraryItemId::new(),
            project_id: project,
            name: input.name,
            spec: input.spec,
            created_by: user.id,
            created_at: now,
            updated_at: now,
        };
        self.store.library().create(&item).await.map_err(taken)?;
        self.changed(project);
        Ok(item)
    }

    /// A new agent of the project, made by an assistant for the person it
    /// works for: only where they may change the project's agents, and always
    /// sandboxed as the project says.
    pub async fn create_for(
        &self,
        user: UserId,
        project: ProjectId,
        mut input: LibraryInput,
    ) -> ServiceResult<LibraryItem> {
        let user = self
            .store
            .users()
            .get(user)
            .await?
            .ok_or_else(|| ServiceError::Denied("nobody to make the agent for".into()))?;
        input.spec.sandbox = AgentSandbox::Inherit;
        self.create(&user, Some(project), input).await
    }

    pub async fn update(&self, user: &User, id: LibraryItemId, input: LibraryInput) -> ServiceResult<LibraryItem> {
        let old = self.get(id).await?;
        self.may_edit(user, old.project_id).await?;
        let input = clean(input);
        self.check(old.project_id, &input.name, &input.spec).await?;
        self.store
            .library()
            .update(id, &input.name, &input.spec, now_unix())
            .await
            .map_err(taken)?;
        self.changed(old.project_id);
        self.get(id).await
    }

    /// Sessions running as a deleted agent keep running; on resume they are
    /// plain sessions.
    pub async fn delete(&self, user: &User, id: LibraryItemId) -> ServiceResult<()> {
        let item = self.get(id).await?;
        self.may_edit(user, item.project_id).await?;
        self.store.library().delete(id).await?;
        self.changed(item.project_id);
        Ok(())
    }

    async fn get(&self, id: LibraryItemId) -> ServiceResult<LibraryItem> {
        self.store.library().get(id).await?.ok_or(ServiceError::NotFound)
    }

    /// Admins edit the global agents; project owners their project's.
    async fn may_edit(&self, user: &User, project: Option<ProjectId>) -> ServiceResult<()> {
        let allowed = match project {
            None => user.is_admin,
            Some(id) => self.projects.can_manage(user, id).await?,
        };
        if allowed {
            Ok(())
        } else {
            Err(ServiceError::Denied(match project {
                None => "only admins change the agents of every project".into(),
                Some(_) => "only the project's owners change its agents".into(),
            }))
        }
    }

    async fn check(&self, project: Option<ProjectId>, name: &str, agent: &AgentSpec) -> ServiceResult<()> {
        let harness = self.harnesses.require(&agent.harness).map_err(ServiceError::Invalid)?;
        library::validate(name, agent, &harness).map_err(ServiceError::Invalid)?;
        let items = self.store.library().list(project).await?;
        let missing = library::check_references(agent, &library::effective(&items, project));
        match missing.first() {
            Some(first) => Err(ServiceError::Invalid(format!("there is no {first}"))),
            None => Ok(()),
        }
    }

    fn changed(&self, project: Option<ProjectId>) {
        self.bus.publish(Event::LibraryChanged { project_id: project });
    }
}

fn clean(mut input: LibraryInput) -> LibraryInput {
    input.name = input.name.trim().to_owned();
    let agent = &mut input.spec;
    agent.subagents.retain(|n| !n.trim().is_empty());
    agent.subagents.dedup();
    for field in [&mut agent.model, &mut agent.profile, &mut agent.mode] {
        if field.as_deref().is_some_and(|v| v.trim().is_empty()) {
            *field = None;
        }
    }
    input
}

fn taken(e: stithy_store::StoreError) -> ServiceError {
    match e {
        stithy_store::StoreError::Conflict => ServiceError::Conflict("an agent with that name exists".into()),
        other => other.into(),
    }
}
