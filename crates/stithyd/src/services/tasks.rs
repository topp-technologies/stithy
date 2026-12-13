use std::sync::Arc;

use stithy_core::{
    DocumentId, Event, LibraryItem, LibraryItemId, OutputId, OutputKind, Project, ProjectId, ProjectWorkflow,
    SessionId, Step, Task, TaskDocument, TaskEvent, TaskEventId, TaskEventKind, TaskId, TaskOutput, TokenUsage, User,
    UserId, Workflow, WorkflowId, now_unix,
};
use stithy_store::{CommandAuthor, Store};

use super::{EventBus, ServiceError, ServiceResult};

/// The largest output an agent can add.
const MAX_OUTPUT_BYTES: usize = 5 * 1024 * 1024;

/// Document names: what agents and templates refer to (`{{doc.plan}}`).
fn valid_document_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Upper bound for one document version; plans are text, not dumps.
const MAX_DOCUMENT_BYTES: usize = 512 * 1024;

/// The tracker's view of an imported task, as it should be stored.
#[derive(Clone, Copy)]
pub(crate) struct ImportedTask<'a> {
    /// The provider, stored as the task's source.
    pub source: &'a str,
    pub key: &'a str,
    pub title: &'a str,
    pub description: &'a str,
    pub labels: &'a [String],
}

#[derive(Clone)]
pub struct TaskService {
    store: Store,
    bus: EventBus,
    places: tokio::sync::broadcast::Sender<PlaceChange>,
    signals: tokio::sync::broadcast::Sender<TaskSignal>,
    /// The server's harnesses, which a workflow's agents must be of.
    harnesses: Option<Arc<stithy_core::HarnessCatalog>>,
    /// The kinds of node there are, the plugins' too; none: the core's.
    kinds: Option<super::plugins::Catalog>,
    /// Seals the plugins' secret settings of a workflow's nodes.
    secrets: Option<super::secrets::SecretBox>,
}

/// The tokens a task's sessions used, at API prices.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
pub struct TaskUsage {
    pub total: TokenUsage,
    /// Per workflow place, in the workflow's order.
    pub by_place: Vec<PlaceUsage>,
    pub by_session: Vec<SessionUsage>,
}

#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
pub struct PlaceUsage {
    /// The state, or `state:stage`.
    pub place: String,
    pub name: String,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
pub struct SessionUsage {
    pub session_id: stithy_core::SessionId,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone)]
pub struct PlaceChange {
    /// The task where it is now.
    pub task: Task,
    /// Its state and stage before.
    pub from: (String, Option<String>),
    /// When it entered the state it left.
    pub from_since: i64,
    /// Who moved it (`user:…`, `agent:#…`, `workflow`).
    pub actor: String,
    /// Moved by hand (the task's "Move to") rather than by a workflow step.
    pub dragged: bool,
}

/// Something that held a task up, for plugins to hear (Workflow health
/// records it): the event's name, `task.feedback`'s kind, and what happened.
#[derive(Debug, Clone)]
pub struct TaskSignal {
    /// Where the task is now.
    pub task: Task,
    /// `step.failed`, `gate.refused`, `rounds.used_up`, `terminal.closed` or `task.feedback`.
    pub event: &'static str,
    /// `task.feedback`: `noted` (the person complained) or `change_request`.
    pub kind: Option<&'static str>,
    pub detail: String,
}

impl TaskService {
    pub fn new(store: Store, bus: EventBus) -> Self {
        let (places, _) = tokio::sync::broadcast::channel(256);
        let (signals, _) = tokio::sync::broadcast::channel(256);
        Self {
            store,
            bus,
            places,
            signals,
            harnesses: None,
            kinds: None,
            secrets: None,
        }
    }

    /// Checks the agents of the workflows it saves against these harnesses.
    pub fn with_harnesses(mut self, harnesses: stithy_core::HarnessCatalog) -> Self {
        self.harnesses = Some(Arc::new(harnesses));
        self
    }

    /// Checks the nodes of the workflows it saves against these kinds.
    pub fn with_kinds(mut self, kinds: super::plugins::Catalog) -> Self {
        self.kinds = Some(kinds);
        self
    }

    /// Seals the plugins' secret settings among its nodes (they're kept sealed).
    pub fn with_secrets(mut self, secrets: super::secrets::SecretBox) -> Self {
        self.secrets = Some(secrets);
        self
    }

    /// `workflow` as it's kept: its plugin nodes' secret settings sealed.
    fn sealed(&self, project: &Project, workflow: &Workflow) -> ServiceResult<Workflow> {
        let mut workflow = workflow.clone();
        if let (Some(secrets), Some(kinds)) = (&self.secrets, &self.kinds) {
            super::sealed::seal_nodes(secrets, &kinds.kinds(), project.id, &mut workflow.nodes)?;
        }
        Ok(workflow)
    }

    /// A workflow as it may be saved.
    fn check_workflow(&self, workflow: &Workflow) -> ServiceResult<()> {
        match &self.kinds {
            Some(kinds) => workflow.validate_with(&kinds.kinds()),
            None => workflow.validate(),
        }
        .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        if let Some(harnesses) = &self.harnesses {
            workflow
                .check_harnesses(harnesses)
                .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        }
        Ok(())
    }

    /// What held tasks up, as it happens.
    pub fn subscribe_signals(&self) -> tokio::sync::broadcast::Receiver<TaskSignal> {
        self.signals.subscribe()
    }

    /// Tells plugins that something held the task up where it is (see
    /// [`TaskSignal`]); a terminal's detail is the end of what it showed.
    pub fn signal(&self, task: &Task, event: &'static str, kind: Option<&'static str>, detail: &str) {
        let limit = if event == "terminal.closed" { 3000 } else { 500 };
        // Nobody listening is fine.
        let _ = self.signals.send(TaskSignal {
            task: task.clone(),
            event,
            kind,
            detail: detail.trim().chars().take(limit).collect(),
        });
    }

    /// Every move of a task to another state or stage, in order.
    pub fn subscribe_places(&self) -> tokio::sync::broadcast::Receiver<PlaceChange> {
        self.places.subscribe()
    }

    fn moved(&self, before: &Task, after: &Task, actor: &str, dragged: bool) {
        if (&before.state, &before.stage) != (&after.state, &after.stage) {
            // Nobody listening is fine.
            let _ = self.places.send(PlaceChange {
                task: after.clone(),
                from: (before.state.clone(), before.stage.clone()),
                from_since: before.state_entered_at,
                actor: actor.to_owned(),
                dragged,
            });
        }
    }

    /// The project's workflows in their order; a project without one gets
    /// the simple workflow as its default (with the project's id as its own).
    pub async fn workflows(&self, project: ProjectId) -> ServiceResult<Vec<ProjectWorkflow>> {
        let mut stored = self.store.workflows().list(project).await?;
        if stored.is_empty() {
            let json = serde_json::to_string(&Workflow::simple()).map_err(anyhow::Error::from)?;
            let first = self
                .store
                .workflows()
                .add_once(WorkflowId(project.0), project, &json, now_unix())
                .await?;
            stored.push(first);
        }
        stored.iter().map(parse_workflow).collect()
    }

    /// The project's default workflow: where tasks go when none is chosen.
    pub async fn default_workflow(&self, project: ProjectId) -> ServiceResult<ProjectWorkflow> {
        let all = self.workflows(project).await?;
        let default = all.iter().position(|w| w.is_default).unwrap_or(0);
        Ok(all.into_iter().nth(default).expect("a project has a workflow"))
    }

    /// The project's default workflow's definition.
    pub async fn workflow(&self, project: ProjectId) -> ServiceResult<Workflow> {
        Ok(self.default_workflow(project).await?.workflow)
    }

    /// The task's workflow (the project's default for a task without one).
    pub async fn task_workflow(&self, task: &Task) -> ServiceResult<ProjectWorkflow> {
        if let Some(id) = task.workflow_id
            && let Some(w) = self.store.workflows().get(id).await?
            && w.project_id == task.project_id
        {
            return parse_workflow(&w);
        }
        self.default_workflow(task.project_id).await
    }

    /// The definition of the task's workflow.
    pub async fn workflow_for(&self, task: &Task) -> ServiceResult<Workflow> {
        Ok(self.task_workflow(task).await?.workflow)
    }

    /// One of the project's workflows.
    pub async fn project_workflow(&self, project: ProjectId, id: WorkflowId) -> ServiceResult<ProjectWorkflow> {
        // Makes sure a project from before has its default.
        let all = self.workflows(project).await?;
        all.into_iter().find(|w| w.id == id).ok_or(ServiceError::NotFound)
    }

    /// One of the project's workflows by name (any case), else the default.
    pub async fn workflow_named(&self, project: ProjectId, name: Option<&str>) -> ServiceResult<ProjectWorkflow> {
        let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
            return self.default_workflow(project).await;
        };
        let all = self.workflows(project).await?;
        let names = all
            .iter()
            .map(|w| w.workflow.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        all.into_iter()
            .find(|w| w.workflow.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| ServiceError::Invalid(format!("no workflow named “{name}”; the project's are: {names}")))
    }

    /// Adds a workflow to the project, after its others. `by` saves it: its
    /// commands become theirs.
    pub async fn add_workflow(
        &self,
        project: &Project,
        workflow: &Workflow,
        by: Option<UserId>,
    ) -> ServiceResult<ProjectWorkflow> {
        self.check_workflow(workflow)?;
        let all = self.workflows(project.id).await?;
        if all.iter().any(|w| w.workflow.name.eq_ignore_ascii_case(&workflow.name)) {
            return Err(ServiceError::Conflict(format!(
                "the project already has a workflow named “{}”",
                workflow.name
            )));
        }
        let json = serde_json::to_string(&self.sealed(project, workflow)?).map_err(anyhow::Error::from)?;
        let added = self
            .store
            .workflows()
            .add(WorkflowId::new(), project.id, &json, now_unix())
            .await?;
        self.stamp_authors(added.id, workflow, by).await?;
        self.add_block_agents(project, workflow, by).await?;
        self.bus.publish(Event::WorkflowChanged { project_id: project.id });
        parse_workflow(&added)
    }

    /// Makes `id` the workflow tasks go to when none is chosen.
    pub async fn set_default_workflow(&self, project: &Project, id: WorkflowId) -> ServiceResult<()> {
        let old = self.default_workflow(project.id).await?;
        self.project_workflow(project.id, id).await?;
        // Tasks that followed the old default stay in it.
        self.store.workflows().pin_unassigned(project.id, old.id).await?;
        self.store.workflows().set_default(project.id, id).await?;
        self.bus.publish(Event::WorkflowChanged { project_id: project.id });
        Ok(())
    }

    pub async fn reorder_workflows(&self, project: &Project, ids: &[WorkflowId]) -> ServiceResult<()> {
        self.store.workflows().reorder(project.id, ids).await?;
        self.bus.publish(Event::WorkflowChanged { project_id: project.id });
        Ok(())
    }

    /// Deletes a workflow that isn't the default; its tasks switch to `move_to`.
    pub async fn delete_workflow(
        &self,
        project: &Project,
        id: WorkflowId,
        move_to: WorkflowId,
        actor: &str,
    ) -> ServiceResult<()> {
        let gone = self.project_workflow(project.id, id).await?;
        if gone.is_default {
            return Err(ServiceError::Invalid(
                "the default workflow can't be deleted; make another the default first".into(),
            ));
        }
        if move_to == id {
            return Err(ServiceError::Invalid("its tasks need another workflow to go to".into()));
        }
        self.project_workflow(project.id, move_to).await?;
        for task in self.store.tasks().list_for_project(project.id).await? {
            if self.task_workflow(&task).await?.id == id {
                self.switch_workflow(&task, move_to, actor).await?;
            }
        }
        self.store.workflows().delete(id).await?;
        self.bus.publish(Event::WorkflowChanged { project_id: project.id });
        Ok(())
    }

    /// Moves the task to another of its project's workflows: to that one's
    /// first state, running none of its buttons. Its agents and worktree stay.
    pub async fn switch_workflow(&self, task: &Task, to: WorkflowId, actor: &str) -> ServiceResult<Task> {
        let from = self.task_workflow(task).await?;
        let target = self.project_workflow(task.project_id, to).await?;
        if from.id == target.id {
            return Ok(task.clone());
        }
        let now = now_unix();
        let workflow = &target.workflow;
        self.store.workflows().assign(task.id, Some(target.id), now).await?;
        self.store
            .tasks()
            .set_state(
                task.id,
                &workflow.initial,
                workflow.first_stage(&workflow.initial),
                None,
                now,
            )
            .await?;
        let state = workflow
            .state(&workflow.initial)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| workflow.initial.clone());
        self.log(
            task,
            TaskEventKind::Moved,
            format!("Switched to the {} workflow, in {state}", workflow.name),
            actor,
            None,
        )
        .await?;
        self.publish(task.id).await?;
        self.get(task.id).await
    }

    /// Replaces the project's default workflow, as its owner: its new
    /// commands are theirs and run on their runner.
    pub async fn set_default_definition(
        &self,
        project: &Project,
        workflow: &Workflow,
        actor: &str,
    ) -> ServiceResult<()> {
        let id = self.default_workflow(project.id).await?.id;
        self.set_workflow(project, id, workflow, actor, Some(project.owner_id))
            .await
    }

    /// Replaces one of the project's workflows. Its tasks in states that no
    /// longer exist move to the new initial state. `by` saves it: the
    /// commands they changed or added become theirs.
    pub async fn set_workflow(
        &self,
        project: &Project,
        id: WorkflowId,
        workflow: &Workflow,
        actor: &str,
        by: Option<UserId>,
    ) -> ServiceResult<()> {
        self.check_workflow(workflow)?;
        let all = self.workflows(project.id).await?;
        if !all.iter().any(|w| w.id == id) {
            return Err(ServiceError::NotFound);
        }
        if all
            .iter()
            .any(|w| w.id != id && w.workflow.name.eq_ignore_ascii_case(&workflow.name))
        {
            return Err(ServiceError::Conflict(format!(
                "the project already has a workflow named “{}”",
                workflow.name
            )));
        }
        let json = serde_json::to_string(&self.sealed(project, workflow)?).map_err(anyhow::Error::from)?;
        let now = now_unix();
        self.store.workflows().set_definition(id, &json, now).await?;
        self.stamp_authors(id, workflow, by).await?;
        self.add_block_agents(project, workflow, by).await?;
        for task in self.store.tasks().list_for_project(project.id).await? {
            if self.task_workflow(&task).await?.id != id {
                continue;
            }
            if workflow.state(&task.state).is_some() {
                // A stage that no longer exists: the state's first.
                let stages = &workflow.state(&task.state).expect("a state").stages;
                let kept = task.stage.as_ref().is_some_and(|s| stages.iter().any(|x| &x.id == s));
                if !kept && (task.stage.is_some() || !stages.is_empty()) {
                    let first = workflow.first_stage(&task.state);
                    self.store.tasks().set_stage(task.id, first, now).await?;
                }
            } else {
                self.store
                    .tasks()
                    .set_state(
                        task.id,
                        &workflow.initial,
                        workflow.first_stage(&workflow.initial),
                        None,
                        now,
                    )
                    .await?;
                self.log(
                    &task,
                    TaskEventKind::Moved,
                    format!("Moved to {} (workflow changed)", workflow.initial),
                    actor,
                    None,
                )
                .await?;
                self.publish(task.id).await?;
            }
        }
        self.bus.publish(Event::WorkflowChanged { project_id: project.id });
        Ok(())
    }

    /// Notes who wrote the workflow's commands: a command kept as it was
    /// keeps its author, a new or changed one is `by`'s (none: nobody's,
    /// so it doesn't run where agents may run only on people's runners until someone saves it).
    /// Adds the agents the workflow's blocks start by name (the AI review's
    /// `code-reviewer`) to the project's library when it has none of that
    /// name: the review would otherwise fail when a task gets there.
    async fn add_block_agents(&self, project: &Project, workflow: &Workflow, by: Option<UserId>) -> ServiceResult<()> {
        let named: Vec<&str> = workflow
            .nodes
            .iter()
            .filter_map(|n| match &n.step {
                Step::StartSession { agent, .. } | Step::Decide { agent, .. } => agent.as_deref(),
                _ => None,
            })
            .collect();
        let missing: Vec<_> = stithy_core::library::block_agents()
            .into_iter()
            .filter(|(name, _)| named.contains(name))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let items = self.store.library().list(Some(project.id)).await?;
        let have = stithy_core::library::effective(&items, Some(project.id));
        let now = now_unix();
        let mut added = false;
        for (name, spec) in missing {
            if have.iter().any(|i| i.name == name) {
                continue;
            }
            let item = LibraryItem {
                id: LibraryItemId::new(),
                project_id: Some(project.id),
                name: name.to_owned(),
                spec,
                created_by: by.unwrap_or(project.owner_id),
                created_at: now,
                updated_at: now,
            };
            self.store.library().create(&item).await?;
            added = true;
        }
        if added {
            self.bus.publish(Event::LibraryChanged {
                project_id: Some(project.id),
            });
        }
        Ok(())
    }

    async fn stamp_authors(&self, id: WorkflowId, workflow: &Workflow, by: Option<UserId>) -> ServiceResult<()> {
        let authors = self.store.command_authors();
        let old = authors.for_workflow(id).await?;
        let new = workflow
            .commands()
            .filter_map(|(node, command)| {
                let kept = old.get(node).filter(|a| a.command == command).map(|a| a.user);
                kept.or(by).map(|user| {
                    (
                        node.to_owned(),
                        CommandAuthor {
                            command: command.to_owned(),
                            user,
                        },
                    )
                })
            })
            .collect();
        if new != old {
            authors.replace(id, &new).await?;
        }
        Ok(())
    }

    /// Who wrote the command `node` of the workflow `id` runs, if it is
    /// still what they wrote.
    pub async fn command_author(&self, id: WorkflowId, node: &str, command: &str) -> ServiceResult<Option<UserId>> {
        Ok(self
            .store
            .command_authors()
            .for_workflow(id)
            .await?
            .remove(node)
            .filter(|a| a.command == command)
            .map(|a| a.user))
    }

    pub async fn list(&self, project: ProjectId) -> ServiceResult<Vec<Task>> {
        Ok(self.store.tasks().list_for_project(project).await?)
    }

    pub async fn get(&self, id: TaskId) -> ServiceResult<Task> {
        self.store.tasks().get(id).await?.ok_or(ServiceError::NotFound)
    }

    pub async fn create(
        &self,
        project: &Project,
        title: &str,
        description: &str,
        labels: &[String],
        workflow: Option<WorkflowId>,
        actor: &str,
    ) -> ServiceResult<Task> {
        let title = check_title(title)?;
        let labels = check_labels(labels)?;
        let workflow = match workflow {
            Some(id) => self.project_workflow(project.id, id).await?,
            None => self.default_workflow(project.id).await?,
        };
        let initial = workflow.workflow.initial.clone();
        let task = self
            .insert(project, &workflow, title, description, labels, &initial, "manual", None)
            .await?;
        self.log(&task, TaskEventKind::Created, "Created".into(), actor, None)
            .await?;
        self.bus.publish(Event::Task { task: task.clone() });
        Ok(task)
    }

    /// Creates a task split off `parent`: in the parent's workflow, in its
    /// first column.
    pub async fn create_sub(
        &self,
        project: &Project,
        parent: &Task,
        title: &str,
        description: &str,
        labels: &[String],
        actor: &str,
    ) -> ServiceResult<Task> {
        if parent.project_id != project.id {
            return Err(ServiceError::Invalid("the parent task is in another project".into()));
        }
        let title = check_title(title)?;
        let labels = check_labels(labels)?;
        let workflow = self.task_workflow(parent).await?;
        let initial = workflow.workflow.initial.clone();
        let task = self
            .insert(project, &workflow, title, description, labels, &initial, "manual", None)
            .await?;
        self.store.tasks().set_parent(task.id, parent.id).await?;
        let task = self.get(task.id).await?;
        self.log(
            &task,
            TaskEventKind::Created,
            format!("Split off #{}", parent.number),
            actor,
            None,
        )
        .await?;
        self.bus.publish(Event::Task { task: task.clone() });
        Ok(task)
    }

    /// The tasks split off `task`, by number.
    pub async fn sub_tasks(&self, task: TaskId) -> ServiceResult<Vec<Task>> {
        Ok(self.store.tasks().sub_tasks(task).await?)
    }

    /// Creates a task for an item of an issue tracker. The caller records the
    /// import and links the ticket, then publishes the task.
    pub(crate) async fn create_imported(
        &self,
        project: &Project,
        item: ImportedTask<'_>,
        workflow: &ProjectWorkflow,
        state: &str,
        actor: &str,
    ) -> ServiceResult<Task> {
        let task = self
            .insert(
                project,
                workflow,
                item.title.to_owned(),
                item.description,
                item.labels.to_vec(),
                state,
                item.source,
                Some(item.key),
            )
            .await?;
        self.log(
            &task,
            TaskEventKind::Created,
            format!("Imported from {}", item.key),
            actor,
            None,
        )
        .await?;
        Ok(task)
    }

    /// Applies changes a sync brought in (already merged with local edits).
    pub(crate) async fn apply_upstream(&self, task: &Task, item: ImportedTask<'_>, actor: &str) -> ServiceResult<()> {
        let now = now_unix();
        let mut changed = Vec::new();
        if item.title != task.title {
            changed.push("title");
        }
        if item.description != task.description {
            changed.push("description");
        }
        if !changed.is_empty() {
            self.store
                .tasks()
                .update_text(task.id, item.title, item.description, now)
                .await?;
        }
        if item.labels != task.labels {
            self.store.tasks().set_labels(task.id, item.labels, now).await?;
            changed.push("labels");
        }
        if task.external_ref.as_deref() != Some(item.key) {
            self.store
                .tasks()
                .set_import(task.id, item.source, item.key, now)
                .await?;
        }
        if !changed.is_empty() {
            self.log(
                task,
                TaskEventKind::Edited,
                format!("Updated the {} from {}", changed.join(" and "), item.key),
                actor,
                None,
            )
            .await?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert(
        &self,
        project: &Project,
        workflow: &ProjectWorkflow,
        title: String,
        description: &str,
        labels: Vec<String>,
        state: &str,
        source: &str,
        external_ref: Option<&str>,
    ) -> ServiceResult<Task> {
        let now = now_unix();
        let stage = workflow.workflow.first_stage(state).map(str::to_owned);
        Ok(self
            .store
            .tasks()
            .create(&Task {
                id: TaskId::new(),
                project_id: project.id,
                // Always its own: it stays when the project's default changes.
                workflow_id: Some(workflow.id),
                assignee_id: None,
                number: 0,
                title,
                description: description.to_owned(),
                labels,
                state: state.to_owned(),
                state_entered_at: now,
                stage,
                position: 0.0,
                worktree_id: None,
                branch: None,
                source: source.to_owned(),
                external_ref: external_ref.map(str::to_owned),
                links: Vec::new(),
                question: None,
                parent_id: None,
                created_at: now,
                updated_at: now,
            })
            .await?)
    }

    pub async fn update(
        &self,
        task: &Task,
        title: Option<&str>,
        description: Option<&str>,
        labels: Option<&[String]>,
        actor: &str,
    ) -> ServiceResult<Task> {
        let now = now_unix();
        if title.is_some() || description.is_some() {
            let title = match title {
                Some(t) => check_title(t)?,
                None => task.title.clone(),
            };
            let description = description.unwrap_or(&task.description);
            let renamed = title != task.title;
            let described = description != task.description;
            if renamed || described {
                self.store
                    .tasks()
                    .update_text(task.id, &title, description, now)
                    .await?;
                // What changed, for the timeline; saving it unchanged isn't an edit.
                let message = match (renamed, described) {
                    (true, true) => format!("Renamed the task to “{title}” and edited its description"),
                    (true, false) => format!("Renamed the task to “{title}”"),
                    _ => "Edited the description".to_owned(),
                };
                self.log(task, TaskEventKind::Edited, message, actor, None).await?;
            }
        }
        if let Some(labels) = labels {
            let labels = check_labels(labels)?;
            if labels != task.labels {
                self.store.tasks().set_labels(task.id, &labels, now).await?;
                let message = if labels.is_empty() {
                    "Removed the labels".to_owned()
                } else {
                    format!("Labels: {}", labels.join(", "))
                };
                self.log(task, TaskEventKind::Edited, message, actor, None).await?;
            }
        }
        self.publish(task.id).await
    }

    /// Takes the label off every task of the project that has it (in any
    /// case); returns how many had it. Each task's timeline says so.
    pub async fn remove_label(&self, project: ProjectId, label: &str, actor: &str) -> ServiceResult<usize> {
        let label = label.trim();
        if label.is_empty() {
            return Err(ServiceError::Invalid("which label?".into()));
        }
        let mut count = 0;
        for task in self.store.tasks().list_for_project(project).await? {
            if !task.labels.iter().any(|l| l.eq_ignore_ascii_case(label)) {
                continue;
            }
            let kept: Vec<String> = task
                .labels
                .iter()
                .filter(|l| !l.eq_ignore_ascii_case(label))
                .cloned()
                .collect();
            self.update(&task, None, None, Some(&kept), actor).await?;
            count += 1;
        }
        Ok(count)
    }

    /// Assigns the task to `user`, or to nobody. The caller checks that
    /// `user` is one of the project's people.
    pub async fn assign(&self, task: &Task, user: Option<&User>, actor: &str) -> ServiceResult<Task> {
        self.assign_as(task, user, actor, None).await
    }

    /// Assigns as the tracker's `key` has it (a sync), which the timeline names.
    pub(crate) async fn assign_as(
        &self,
        task: &Task,
        user: Option<&User>,
        actor: &str,
        key: Option<&str>,
    ) -> ServiceResult<Task> {
        let id = user.map(|u| u.id);
        if id == task.assignee_id {
            return Ok(task.clone());
        }
        self.store.tasks().set_assignee(task.id, id, now_unix()).await?;
        let mut message = match user {
            Some(u) if actor == format!("user:{}", u.username) => "Took the task".to_owned(),
            Some(u) => format!(
                "Assigned to {}",
                u.display_name.as_deref().unwrap_or(u.username.as_str())
            ),
            None => "Unassigned".to_owned(),
        };
        if let Some(key) = key {
            message.push_str(&format!(" (as on {key})"));
        }
        self.log(task, TaskEventKind::Edited, message, actor, None).await?;
        self.publish(task.id).await
    }

    /// Moves without pressing a button (a move by hand, the backlog's reordering).
    pub async fn move_to(&self, task: &Task, state: &str, position: Option<f64>, actor: &str) -> ServiceResult<Task> {
        let workflow = self.workflow_for(task).await?;
        let target = workflow
            .state(state)
            .ok_or_else(|| ServiceError::Invalid(format!("unknown state {state:?}")))?;
        if state != task.state && !workflow.free_moves {
            return Err(ServiceError::Invalid(
                "this workflow only allows moving tasks with its buttons".into(),
            ));
        }
        self.store
            .tasks()
            .set_state(task.id, state, workflow.first_stage(state), position, now_unix())
            .await?;
        if state != task.state {
            self.log(
                task,
                TaskEventKind::Moved,
                format!("Moved to {}", target.name),
                actor,
                None,
            )
            .await?;
        }
        let moved = self.publish(task.id).await?;
        self.moved(task, &moved, actor, true);
        Ok(moved)
    }

    /// Records a state change made by a workflow step: into `stage`, else
    /// the state's first.
    pub(crate) async fn enter_state(
        &self,
        task: &Task,
        state: &str,
        stage: Option<&str>,
        actor: &str,
    ) -> ServiceResult<Task> {
        let workflow = self.workflow_for(task).await?;
        let stage = stage.or_else(|| workflow.first_stage(state));
        self.store
            .tasks()
            .set_state(task.id, state, stage, None, now_unix())
            .await?;
        let moved = self.publish(task.id).await?;
        self.moved(task, &moved, actor, false);
        Ok(moved)
    }

    /// Records a stage change within the task's state, made by a workflow step.
    pub(crate) async fn enter_stage(&self, task: &Task, stage: &str, actor: &str) -> ServiceResult<Task> {
        self.store.tasks().set_stage(task.id, Some(stage), now_unix()).await?;
        let moved = self.publish(task.id).await?;
        self.moved(task, &moved, actor, false);
        Ok(moved)
    }

    pub(crate) async fn set_worktree(
        &self,
        task: &Task,
        worktree: Option<stithy_core::WorktreeId>,
        branch: Option<&str>,
    ) -> ServiceResult<Task> {
        self.store
            .tasks()
            .set_worktree(task.id, worktree, branch, now_unix())
            .await?;
        self.publish(task.id).await
    }

    pub async fn delete(&self, task: &Task) -> ServiceResult<()> {
        self.store.tasks().delete(task.id).await?;
        let path = format!("/p/{}/tasks/{}", task.project_id, task.id);
        self.store.notifications().unlink(&path).await?;
        self.bus.publish(Event::TaskRemoved {
            project_id: task.project_id,
            task_id: task.id,
        });
        Ok(())
    }

    /// Adds a version of an agent's output (a log, a picture, a file) named
    /// `name`. Its kind follows from `file_name` and the bytes unless `kind`
    /// says which.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_output(
        &self,
        task: &Task,
        name: &str,
        kind: Option<OutputKind>,
        file_name: &str,
        bytes: Vec<u8>,
        author: &str,
        session: Option<SessionId>,
    ) -> ServiceResult<TaskOutput> {
        use base64::Engine as _;
        if !valid_document_name(name) {
            return Err(ServiceError::Invalid(
                "output names are 1–40 characters of a-z, 0-9, _ or -".into(),
            ));
        }
        if bytes.len() > MAX_OUTPUT_BYTES {
            return Err(ServiceError::Invalid("the output is too large (max 5 MB)".into()));
        }
        let ext = file_name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        let picture = match ext.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "gif" => Some("image/gif"),
            "webp" => Some("image/webp"),
            _ => None,
        };
        let text = (!stithy_git::review::is_binary(&bytes))
            .then(|| String::from_utf8(bytes.clone()).ok())
            .flatten();
        let kind = match kind {
            Some(k) => k,
            None if picture.is_some() => OutputKind::Image,
            // Text named like a log is one; other text (data, CSV, JSON) is a file.
            None if text.is_some() && matches!(ext.as_str(), "" | "log" | "txt" | "out") => OutputKind::Log,
            None => OutputKind::File,
        };
        let (media_type, data) = match kind {
            OutputKind::Image => match picture {
                Some(t) => (t, base64::engine::general_purpose::STANDARD.encode(&bytes)),
                None => {
                    return Err(ServiceError::Invalid("pictures are png, jpg, gif or webp files".into()));
                }
            },
            OutputKind::Log => match text {
                Some(t) => ("text/plain", t),
                None => return Err(ServiceError::Invalid("a log is text (UTF-8)".into())),
            },
            OutputKind::File => (
                "application/octet-stream",
                base64::engine::general_purpose::STANDARD.encode(&bytes),
            ),
        };
        let output = self
            .store
            .outputs()
            .add(
                &TaskOutput {
                    id: OutputId::new(),
                    task_id: task.id,
                    name: name.to_owned(),
                    version: 0,
                    kind,
                    media_type: media_type.to_owned(),
                    file_name: super::uploads::clean_name(file_name),
                    size: bytes.len() as i64,
                    author: author.to_owned(),
                    session_id: session,
                    created_at: now_unix(),
                },
                &data,
            )
            .await?;
        self.bus.publish(Event::TaskDocument {
            project_id: task.project_id,
            task_id: task.id,
            name: output.name.clone(),
            version: output.version,
        });
        Ok(output)
    }

    /// Deletes one version of an output.
    pub async fn delete_output(&self, task: &Task, id: OutputId) -> ServiceResult<()> {
        let (output, _) = self
            .store
            .outputs()
            .get(task.id, id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        self.store.outputs().delete(task.id, id).await?;
        self.bus.publish(Event::TaskDocument {
            project_id: task.project_id,
            task_id: task.id,
            name: output.name,
            version: output.version,
        });
        Ok(())
    }

    pub async fn set_document(
        &self,
        task: &Task,
        name: &str,
        content: &str,
        author: &str,
        session: Option<SessionId>,
    ) -> ServiceResult<TaskDocument> {
        if !valid_document_name(name) {
            return Err(ServiceError::Invalid(
                "document names are 1–40 characters of a-z, 0-9, _ or -".into(),
            ));
        }
        if content.len() > MAX_DOCUMENT_BYTES {
            return Err(ServiceError::Invalid("document is too large (max 512 KiB)".into()));
        }
        let doc = self
            .store
            .tasks()
            .add_document(&TaskDocument {
                id: DocumentId::new(),
                task_id: task.id,
                name: name.to_owned(),
                version: 0,
                content: content.to_owned(),
                author: author.to_owned(),
                created_at: now_unix(),
            })
            .await?;
        self.log(
            task,
            TaskEventKind::Document,
            format!("Saved {name} v{}", doc.version),
            author,
            session,
        )
        .await?;
        self.bus.publish(Event::TaskDocument {
            project_id: task.project_id,
            task_id: task.id,
            name: doc.name.clone(),
            version: doc.version,
        });
        Ok(doc)
    }

    pub async fn document(
        &self,
        task: TaskId,
        name: &str,
        version: Option<i64>,
    ) -> ServiceResult<Option<TaskDocument>> {
        Ok(match version {
            Some(v) => self.store.tasks().document_version(task, name, v).await?,
            None => self.store.tasks().latest_document(task, name).await?,
        })
    }

    pub async fn documents(&self, task: TaskId) -> ServiceResult<Vec<TaskDocument>> {
        Ok(self.store.tasks().latest_documents(task).await?)
    }

    pub async fn events(&self, task: TaskId) -> ServiceResult<Vec<TaskEvent>> {
        Ok(self.store.tasks().events(task, 200).await?)
    }

    /// What each of the project's tasks used, over its whole life.
    pub async fn usage_by_task(
        &self,
        project: ProjectId,
    ) -> ServiceResult<std::collections::HashMap<TaskId, TokenUsage>> {
        Ok(self
            .store
            .usage()
            .by_task(project)
            .await?
            .into_iter()
            .map(|s| (s.key, s.usage))
            .collect())
    }

    /// The tokens a task's sessions used: in all, per place and per session.
    pub async fn usage(&self, task: &Task) -> ServiceResult<TaskUsage> {
        let workflow = self.workflow_for(task).await?;
        let usage = self.store.usage();
        let mut total = TokenUsage::default();
        let mut by_place: Vec<(usize, usize, PlaceUsage)> = usage
            .task_by_place(task.id)
            .await?
            .into_iter()
            .map(|s| {
                total.add(&s.usage);
                let place = s.key.unwrap_or_default();
                let (state, stage) = place
                    .split_once(':')
                    .map_or((place.as_str(), None), |(a, b)| (a, Some(b)));
                // In the workflow's order; places it no longer has go last.
                let column = workflow.states.iter().position(|s| s.id == state);
                let step = column
                    .and_then(|c| {
                        workflow.states[c]
                            .stages
                            .iter()
                            .position(|x| Some(x.id.as_str()) == stage)
                    })
                    .map_or(0, |i| i + 1);
                let usage = PlaceUsage {
                    name: workflow.place_name(state, stage),
                    place: place.clone(),
                    usage: s.usage,
                };
                (column.unwrap_or(usize::MAX), step, usage)
            })
            .collect();
        by_place.sort_by_key(|(column, step, _)| (*column, *step));
        let by_place = by_place.into_iter().map(|(_, _, p)| p).collect();
        let by_session = usage
            .task_by_session(task.id)
            .await?
            .into_iter()
            .map(|s| SessionUsage {
                session_id: s.key,
                usage: s.usage,
            })
            .collect();
        Ok(TaskUsage {
            total,
            by_place,
            by_session,
        })
    }

    pub async fn add_note(
        &self,
        task: &Task,
        text: &str,
        actor: &str,
        session: Option<SessionId>,
    ) -> ServiceResult<()> {
        let text = text.trim();
        if text.is_empty() || text.len() > 20_000 {
            return Err(ServiceError::Invalid("a note needs 1–20000 characters".into()));
        }
        self.log(task, TaskEventKind::Note, text.to_owned(), actor, session)
            .await
    }

    pub(crate) async fn log(
        &self,
        task: &Task,
        kind: TaskEventKind,
        message: String,
        actor: &str,
        session: Option<SessionId>,
    ) -> ServiceResult<()> {
        let event = TaskEvent {
            id: TaskEventId::new(),
            task_id: task.id,
            kind,
            message,
            actor: actor.to_owned(),
            session_id: session,
            created_at: now_unix(),
        };
        self.store.tasks().add_event(&event).await?;
        self.bus.publish(Event::TaskActivity {
            project_id: task.project_id,
            event,
        });
        Ok(())
    }

    /// Sets or clears what one of the task's agents asks the user, and logs
    /// `message` as a question event.
    pub(crate) async fn set_question(
        &self,
        task: &Task,
        question: Option<&stithy_core::TaskQuestion>,
        message: String,
        actor: &str,
        session: Option<SessionId>,
    ) -> ServiceResult<Task> {
        self.store.tasks().set_question(task.id, question, now_unix()).await?;
        self.log(task, TaskEventKind::Question, message, actor, session).await?;
        self.publish(task.id).await
    }

    /// The comments on the issue the task was imported from, oldest first.
    pub async fn tracker_comments(&self, id: TaskId) -> ServiceResult<Vec<stithy_core::TaskComment>> {
        Ok(self.store.imports().comments(id).await?)
    }

    /// Runs of the workflow's own commands for the task, oldest first.
    pub async fn command_runs(&self, id: TaskId) -> ServiceResult<Vec<stithy_core::CommandRun>> {
        Ok(self.store.command_runs().list_for_task(id).await?)
    }

    /// The terminals people opened on the task, oldest first.
    pub async fn terminals(&self, id: TaskId) -> ServiceResult<Vec<stithy_core::TaskTerminal>> {
        Ok(self.store.task_terminals().list_for_task(id).await?)
    }

    pub(crate) async fn publish(&self, id: TaskId) -> ServiceResult<Task> {
        let task = self.get(id).await?;
        self.bus.publish(Event::Task { task: task.clone() });
        Ok(task)
    }
}

pub(crate) fn check_title(title: &str) -> ServiceResult<String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 300 {
        return Err(ServiceError::Invalid("title must be 1–300 characters".into()));
    }
    Ok(title.to_owned())
}

/// Trimmed, without duplicates (ignoring case), in the given order.
pub(crate) fn check_labels(labels: &[String]) -> ServiceResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for label in labels {
        let label = label.trim();
        if label.is_empty() {
            continue;
        }
        if label.chars().count() > 60 {
            return Err(ServiceError::Invalid("a label can have at most 60 characters".into()));
        }
        if !out.iter().any(|l| l.eq_ignore_ascii_case(label)) {
            out.push(label.to_owned());
        }
    }
    if out.len() > 30 {
        return Err(ServiceError::Invalid("a task can have at most 30 labels".into()));
    }
    Ok(out)
}

/// URL/branch-friendly form of a task title, for worktree names.
pub fn task_slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 30 {
            break;
        }
    }
    slug.trim_end_matches('-').to_owned()
}

fn parse_workflow(stored: &stithy_store::StoredWorkflow) -> ServiceResult<ProjectWorkflow> {
    let workflow = serde_json::from_str(&stored.definition)
        .map_err(|e| ServiceError::Internal(anyhow::anyhow!("stored workflow is invalid: {e}")))?;
    Ok(ProjectWorkflow {
        id: stored.id,
        is_default: stored.is_default,
        workflow,
    })
}
