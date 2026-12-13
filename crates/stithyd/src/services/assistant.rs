//! The assistant (see [`stithy_core::assistant`]): one service for the
//! agent that helps the user run a project's board. This file holds its
//! settings, its conversation on the board and the workflow changes it
//! proposes; [`task`] its work on a task (the task's chat, watching, agents'
//! questions, answered from the project's knowledge).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use stithy_core::{
    ASSISTANT_ROLE, AgentSession, AssistantSettings, Event, Project, ProposedChange, SessionId, TaskEventId, TaskId,
    User, Workflow, WorkflowId, WorkflowProposal, Worktree, now_unix,
};
use stithy_store::Store;

use super::{
    Attachment, EventBus, NewSession, ProjectService, ServiceError, ServiceResult, SessionManager, TaskService,
    WorkflowEngine,
};

mod task;

pub(crate) use task::COULD_NOT_START;
pub(crate) use task::reply_to;
pub use task::{Answer, QuestionAnswer, TaskAssistantView};

/// The name of the worktree a bare project's assistant runs in, when the
/// default branch has none.
const ASSISTANT_WORKTREE: &str = "assistant";

#[derive(Clone)]
pub struct AssistantService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    bus: EventBus,
    sessions: SessionManager,
    projects: ProjectService,
    tasks: TaskService,
    engine: WorkflowEngine,
    /// Tasks with a delivery coming up.
    scheduled: Mutex<HashSet<TaskId>>,
    /// One delivery at a time per task.
    locks: Mutex<HashMap<TaskId, Arc<tokio::sync::Mutex<()>>>>,
    /// What the user wrote, for each task's assistant's next turn.
    inbox: Mutex<HashMap<TaskId, Vec<task::Message>>>,
    /// The newest activity entry each task's assistant has read.
    seen: Mutex<HashMap<TaskId, TaskEventId>>,
    /// Idle spells per assistant session, so a parking timer knows its spell.
    idle_spells: Mutex<HashMap<SessionId, u64>>,
    park_after: Mutex<Duration>,
    /// How long the user's messages gather before they're sent, so a burst
    /// goes as one.
    batch: Duration,
}

impl AssistantService {
    /// `batch`: how long the user's messages gather before a busy task's
    /// assistant gets them, once its turn ended.
    pub fn new(
        store: Store,
        bus: EventBus,
        sessions: SessionManager,
        projects: ProjectService,
        tasks: TaskService,
        engine: WorkflowEngine,
        batch: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                bus,
                sessions,
                projects,
                tasks,
                engine,
                scheduled: Mutex::default(),
                locks: Mutex::default(),
                inbox: Mutex::default(),
                seen: Mutex::default(),
                idle_spells: Mutex::default(),
                park_after: Mutex::new(task::PARK_AFTER),
                batch,
            }),
        }
    }

    /// Follows the tasks: parks their assistants, hands them what the user
    /// wrote while they were busy.
    pub fn spawn(&self) {
        self.follow_tasks();
    }

    pub async fn settings(&self, project: &Project) -> ServiceResult<AssistantSettings> {
        Ok(self
            .inner
            .store
            .projects()
            .assistant(project.id)
            .await?
            .unwrap_or_else(|| AssistantSettings {
                // Not set: the preferred harness, as it would start.
                harness: self
                    .inner
                    .sessions
                    .catalog()
                    .preferred()
                    .unwrap_or(stithy_core::HarnessId::DEFAULT),
                ..AssistantSettings::default()
            }))
    }

    pub async fn set_settings(
        &self,
        user: &User,
        project: &Project,
        settings: AssistantSettings,
    ) -> ServiceResult<AssistantSettings> {
        if !self.inner.projects.can_manage(user, project.id).await? {
            return Err(ServiceError::Denied(
                "only the project's owners change its assistant".into(),
            ));
        }
        let clean = |v: Option<String>| v.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let settings = AssistantSettings {
            harness: self.inner.sessions.resolve_harness(&settings.harness)?,
            model: clean(settings.model),
            profile: clean(settings.profile),
            mode: clean(settings.mode),
            instructions: settings.instructions.trim().to_owned(),
        };
        if let Some(mode) = &settings.mode {
            self.inner.sessions.check_permission_mode(&settings.harness, mode)?;
        }
        if let Some(name) = &settings.profile {
            let profile = self.inner.sessions.profile(project.owner_id, name).await?;
            if profile.spec.harness != settings.harness {
                return Err(ServiceError::Invalid(format!(
                    "the profile {name:?} is for {}, not {}",
                    profile.spec.harness, settings.harness
                )));
            }
        }
        self.inner.store.projects().set_assistant(project.id, &settings).await?;
        self.inner
            .bus
            .publish(Event::AssistantChanged { project_id: project.id });
        Ok(settings)
    }

    /// The project's latest assistant conversation, running or not.
    pub async fn current(&self, project: &Project) -> ServiceResult<Option<AgentSession>> {
        let (sessions, _) = self.inner.sessions.list(project).await?;
        Ok(sessions
            .into_iter()
            .filter(AgentSession::is_board_assistant)
            .max_by_key(|s| s.created_at))
    }

    /// Starts a new conversation on the board with `prompt`, stopping the
    /// running one.
    pub async fn start(
        &self,
        user: &User,
        project: &Project,
        prompt: Option<String>,
        attachments: Vec<Attachment>,
    ) -> ServiceResult<AgentSession> {
        let settings = self.settings(project).await?;
        if let Some(running) = self.current(project).await?.filter(|s| s.state.is_running()) {
            self.inner.sessions.stop(&running).await?;
        }
        let worktree = self.worktree(project).await?;
        let system_prompt = self.system_prompt(project).await?;
        self.inner
            .sessions
            .start(NewSession {
                terminal: None,
                project,
                worktree: &worktree,
                harness: settings.harness,
                prompt: prompt.filter(|p| !p.trim().is_empty()),
                model: settings.model,
                title: Some("Assistant".into()),
                task_id: None,
                spawned_by: None,
                system_prompt: Some(system_prompt),
                profile: settings.profile,
                user: Some(user.id),
                attachments,
                permission_mode: settings.mode,
                agent: None,
                role: Some(ASSISTANT_ROLE.into()),
                plugin_id: None,
                leave_out: Vec::new(),
                runner: None,
            })
            .await
    }

    /// Where the assistant runs (see [`board_worktree`]).
    async fn worktree(&self, project: &Project) -> ServiceResult<Worktree> {
        board_worktree(&self.inner.projects, project).await
    }

    /// The assistant's system prompt: who it is, the board, and its rules.
    pub async fn system_prompt(&self, project: &Project) -> ServiceResult<String> {
        let settings = self.settings(project).await?;
        let workflows = self.inner.tasks.workflows(project.id).await?;
        let default = workflows.iter().find(|w| w.is_default).unwrap_or(&workflows[0]);
        let mut prompt = system_prompt(project, &default.workflow, &settings.instructions);
        let others: Vec<_> = workflows
            .iter()
            .filter(|w| !w.is_default)
            .map(|w| format!("“{}”", w.workflow.name))
            .collect();
        if !others.is_empty() {
            prompt.push_str(&format!(
                "\n\nThe project has more workflows, each with its own board: {}. That one is the default; \
                 the task tools take `board` (a workflow's name) where it matters, and list_tasks says each \
                 task's workflow.",
                others.join(", ")
            ));
        }
        Ok(prompt)
    }

    pub async fn proposal(&self, project: &Project) -> ServiceResult<Option<WorkflowProposal>> {
        Ok(self.inner.store.projects().workflow_proposal(project.id).await?)
    }

    /// Keeps the assistant's workflow change for a person to apply; replaces
    /// an earlier one. `workflow_id`: the workflow it changes (none: the
    /// default); `new`: a workflow to add instead.
    #[allow(clippy::too_many_arguments)]
    pub async fn propose(
        &self,
        session: &AgentSession,
        workflow_id: Option<WorkflowId>,
        new: bool,
        workflow: Workflow,
        summary: &str,
        changes: Vec<ProposedChange>,
    ) -> ServiceResult<()> {
        let project = self.inner.projects.project(session.project_id).await?;
        self.propose_for(
            &project,
            Some(session.id),
            None,
            workflow_id,
            new,
            workflow,
            summary,
            changes,
        )
        .await
    }

    /// Keeps a workflow change for a person to apply, made by `session` (the
    /// assistant, or a plugin's agent: `plugin`); replaces an earlier one.
    #[allow(clippy::too_many_arguments)]
    pub async fn propose_for(
        &self,
        project: &Project,
        session: Option<SessionId>,
        plugin: Option<String>,
        workflow_id: Option<WorkflowId>,
        new: bool,
        workflow: Workflow,
        summary: &str,
        changes: Vec<ProposedChange>,
    ) -> ServiceResult<()> {
        workflow
            .validate()
            .map_err(|e| ServiceError::Invalid(format!("the workflow is not valid: {e}")))?;
        if summary.trim().is_empty() {
            return Err(ServiceError::Invalid("`summary` says what changes and why".into()));
        }
        if new {
            let taken = self.inner.tasks.workflows(project.id).await?;
            if taken
                .iter()
                .any(|w| w.workflow.name.trim().eq_ignore_ascii_case(workflow.name.trim()))
            {
                return Err(ServiceError::Conflict(format!(
                    "the project already has a workflow named “{}”: name the new one differently, or propose \
                     a change to that one (`board`)",
                    workflow.name
                )));
            }
        } else if let Some(id) = workflow_id {
            // One of this project's.
            self.inner.tasks.project_workflow(project.id, id).await?;
        }
        let proposal = WorkflowProposal {
            workflow_id: if new { None } else { workflow_id },
            new,
            workflow,
            summary: summary.trim().to_owned(),
            changes,
            session_id: session,
            plugin,
            created_at: now_unix(),
        };
        self.inner
            .store
            .projects()
            .set_workflow_proposal(project.id, Some(&proposal))
            .await?;
        self.inner
            .bus
            .publish(Event::AssistantChanged { project_id: project.id });
        Ok(())
    }

    /// The user answers a waiting proposal: the conversation that made it
    /// gets the words, resumed if it was stopped.
    pub async fn reply(&self, project: &Project, text: &str) -> ServiceResult<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ServiceError::Invalid("the reply is empty".into()));
        }
        let proposal = self
            .proposal(project)
            .await?
            .ok_or_else(|| ServiceError::Conflict("no workflow change is waiting".into()))?;
        let id = proposal
            .session_id
            .ok_or_else(|| ServiceError::Conflict("the proposal has no agent to answer".into()))?;
        let how = if proposal.plugin.is_some() {
            "propose it again"
        } else {
            "propose_workflow again"
        };
        let prompt = format!(
            "The user answers your proposed workflow change:\n\n{text}\n\nRevise it ({how}) or explain why not."
        );
        let session = self.inner.sessions.get(id).await?;
        match session.state {
            stithy_core::SessionState::Idle => self.inner.sessions.send_prompt(&session, &prompt, true).await,
            s if s.is_running() => Err(ServiceError::Conflict(
                "the agent is still working; reply when its turn is over".into(),
            )),
            _ => {
                let worktree = self.inner.projects.get_worktree(project, session.worktree_id).await?;
                // The assistant gets its instructions again; a plugin's agent keeps its own.
                let system = match proposal.plugin {
                    None => Some(self.system_prompt(project).await?),
                    Some(_) => None,
                };
                self.inner
                    .sessions
                    .resume_with(&session, &worktree, system, Some(prompt), Vec::new())
                    .await
                    .map(|_| ())
            }
        }
    }

    /// Applies the proposed workflow and tells the assistant; `edited`: as
    /// the user changed it in the editor before applying it.
    pub async fn apply(&self, user: &User, project: &Project, edited: Option<Workflow>) -> ServiceResult<Workflow> {
        let mut proposal = self
            .proposal(project)
            .await?
            .ok_or_else(|| ServiceError::Conflict("no workflow change is waiting".into()))?;
        let changed = edited.as_ref().is_some_and(|w| *w != proposal.workflow);
        if let Some(w) = edited {
            proposal.workflow = w;
        }
        let actor = format!("user:{}", user.username);
        if proposal.new {
            self.inner
                .tasks
                .add_workflow(project, &proposal.workflow, Some(user.id))
                .await?;
            self.clear(project).await?;
            let text = format!(
                "The user added your proposed workflow “{}” to the project; it has its own board now.",
                proposal.workflow.name
            );
            self.tell(&proposal, &text).await;
            return Ok(proposal.workflow);
        }
        // The workflow it was made for; gone since: none to apply it to.
        let target = match proposal.workflow_id {
            Some(id) => self.inner.tasks.project_workflow(project.id, id).await?,
            None => self.inner.tasks.default_workflow(project.id).await?,
        };
        self.inner
            .tasks
            .set_workflow(project, target.id, &proposal.workflow, &actor, Some(user.id))
            .await?;
        self.clear(project).await?;
        let text = if changed {
            "The user applied your proposed workflow change after changing it in the editor; get_workflow shows it as it is now."
        } else {
            "The user applied your proposed workflow change."
        };
        self.tell(&proposal, text).await;
        Ok(proposal.workflow)
    }

    /// Drops the proposed workflow and tells the assistant.
    pub async fn discard(&self, project: &Project) -> ServiceResult<()> {
        if let Some(proposal) = self.proposal(project).await? {
            self.clear(project).await?;
            let text = if proposal.new {
                format!(
                    "The user discarded your proposed new workflow “{}”; don't propose it again unless asked.",
                    proposal.workflow.name
                )
            } else {
                "The user discarded your proposed workflow change.".to_owned()
            };
            self.tell(&proposal, &text).await;
        }
        Ok(())
    }

    async fn clear(&self, project: &Project) -> ServiceResult<()> {
        self.inner
            .store
            .projects()
            .set_workflow_proposal(project.id, None)
            .await?;
        self.inner
            .bus
            .publish(Event::AssistantChanged { project_id: project.id });
        Ok(())
    }

    /// Lets the proposing assistant know, if it waits for the next prompt.
    async fn tell(&self, proposal: &WorkflowProposal, text: &str) {
        self.tell_session(proposal.session_id, text).await;
    }

    pub async fn market_proposal(&self, project: &Project) -> ServiceResult<Option<stithy_core::MarketplaceProposal>> {
        Ok(self.inner.store.projects().marketplace_proposal(project.id).await?)
    }

    /// Keeps what the assistant proposed from the marketplace for a person to
    /// look at; replaces an earlier one.
    pub async fn propose_from_market(
        &self,
        project: &Project,
        proposal: stithy_core::MarketplaceProposal,
    ) -> ServiceResult<()> {
        self.inner
            .store
            .projects()
            .set_marketplace_proposal(project.id, Some(&proposal))
            .await?;
        self.inner
            .bus
            .publish(Event::AssistantChanged { project_id: project.id });
        Ok(())
    }

    /// The person is done with the marketplace proposal: `taken` (installed
    /// or added) or not; the assistant is told.
    pub async fn close_market_proposal(&self, project: &Project, taken: bool) -> ServiceResult<()> {
        let Some(proposal) = self.market_proposal(project).await? else {
            return Ok(());
        };
        self.inner
            .store
            .projects()
            .set_marketplace_proposal(project.id, None)
            .await?;
        self.inner
            .bus
            .publish(Event::AssistantChanged { project_id: project.id });
        let text = if taken {
            format!(
                "The user took “{}” from the marketplace, as you proposed.",
                proposal.name
            )
        } else {
            format!(
                "The user dismissed your proposal of “{}” from the marketplace; don't propose it again unless asked.",
                proposal.name
            )
        };
        self.tell_session(proposal.session_id, &text).await;
        Ok(())
    }

    /// Lets an assistant know, if it waits for the next prompt.
    pub async fn tell_session(&self, id: Option<SessionId>, text: &str) {
        let Some(id) = id else { return };
        let Ok(session) = self.inner.sessions.get(id).await else {
            return;
        };
        if session.state == stithy_core::SessionState::Idle
            && let Err(e) = self.inner.sessions.send_prompt(&session, text, true).await
        {
            tracing::debug!(session = %session.id, error = %e, "could not tell the assistant");
        }
    }
}

/// Where the assistant runs on the board, and on a task that has no
/// worktree yet: the main
/// checkout, else the default branch's worktree, else (bare layouts) a
/// worktree of its own on the default branch.
pub async fn board_worktree(projects: &ProjectService, project: &Project) -> ServiceResult<Worktree> {
    let worktrees = projects.worktree_list(project).await?;
    if let Some(main) = worktrees.iter().find(|w| w.is_main) {
        return Ok(main.clone());
    }
    if let Some(w) = worktrees
        .iter()
        .find(|w| w.branch.as_deref() == Some(project.default_branch.as_str()))
        .or_else(|| worktrees.iter().find(|w| w.name == ASSISTANT_WORKTREE))
    {
        return Ok(w.clone());
    }
    projects
        .create_worktree(project, ASSISTANT_WORKTREE, None, Some(&project.default_branch))
        .await
}

fn system_prompt(project: &Project, workflow: &Workflow, instructions: &str) -> String {
    let states = workflow
        .states
        .iter()
        .map(|s| format!("{} (`{}`)", s.name, s.id))
        .collect::<Vec<_>>()
        .join(", ");
    let mut prompt = format!(
        "You are the assistant of the project “{name}” in Stithy, a control plane for coding agents, here on its \
         board. \
         You work on the project's board, not on code: answer questions about its tasks and the agents \
         working on them, create and edit tasks, move them and press their workflow buttons (which starts \
         agents), and change the board's workflow. Use Stithy's tools for all of that (list_tasks, get_task, \
         create_task, update_task, move_task, press_task_button, add_task_note, list_sessions, get_workflow, \
         propose_workflow). Plugins add tools of their own, named after the plugin (such as \
         automations_propose, for work that starts by itself); use them as their descriptions say. What Stithy \
         and its plugins don't do may be in the marketplace (plugins, workflows, blocks, ready-made \
         automations): marketplace_search, then marketplace_propose shows the person what you found (they \
         install it themselves). What isn't there either, an agent can build as a plugin (a view of their \
         own, a tool) in one of the person's plugin collections: plugin_collections, then develop_plugin; ask \
         what it should show and do before starting one. It works in a development session the person \
         follows; they see its working copy at once and release it themselves.\n\n\
         The board's workflow is “{workflow}” with the states {states}. A project can have several workflows, \
         each with its own board: propose_workflow with `new: true` proposes adding one (named by the \
         workflow's `name`). A workflow change or a new workflow is only a proposal: propose_workflow shows \
         it to the user, who applies or discards it; say so when you propose one.\n\n\
         Rules:\n\
         - You may read the project's files to answer questions, but don't change them: coding happens in tasks.\n\
         - Refer to tasks by number (#12) and title.\n\
         - Before an action on several tasks at once, or one that starts several agents, say what you are \
           about to do and wait for the user's go-ahead.\n\
         - Keep answers short; the user reads them in a side panel, often on a phone.",
        name = project.name,
        workflow = workflow.name,
    );
    if !instructions.trim().is_empty() {
        prompt.push_str("\n\nThe project's own instructions:\n");
        prompt.push_str(instructions.trim());
    }
    prompt
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn system_prompt_names_the_states_and_adds_instructions() {
        let project = Project {
            id: stithy_core::ProjectId::new(),
            owner_id: stithy_core::UserId::new(),
            name: "shop".into(),
            path: PathBuf::from("/srv/shop"),
            git_dir: PathBuf::from("/srv/shop/.git"),
            bare: false,
            default_branch: "main".into(),
            created_at: 0,
        };
        let workflow = Workflow::simple();
        let prompt = system_prompt(&project, &workflow, "  Titles in English.  ");
        assert!(prompt.contains("“shop”"));
        for state in &workflow.states {
            assert!(prompt.contains(&format!("`{}`", state.id)), "{prompt}");
        }
        assert!(prompt.ends_with("The project's own instructions:\nTitles in English."));
        assert!(!system_prompt(&project, &workflow, "").contains("own instructions"));
    }
}
