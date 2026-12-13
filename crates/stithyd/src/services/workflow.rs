//! Runs workflow chains: when a button is pressed (by the user, a drag on the
//! board, or an agent through its Stithy tools), when agents report events (an
//! agent finished its turn, needs the user, ...), or when a task enters a state.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use stithy_core::{
    ANY_STATE, AgentSession, Choice, DECIDER_ROLE, Event, FlowRunId, FlowStepId, HarnessId, Node, Outcome, Project,
    ProjectId, Relation, RoundId, SessionId, SessionState, Step, Task, TaskButton, TaskEvent, TaskEventKind, TaskId,
    TaskRound, Trigger, UserId, Verdict, Workflow, Worktree, WorktreeId,
    condition::{Test, passes},
    now_unix,
    workflow::render_template,
};
use stithy_store::{Store, StoredStep, TaskRun};
use tokio::sync::broadcast;
use ts_rs::TS;

use super::{
    Attachment, EventBus, NewSession, OpenRequest, ProjectService, PullRequestService, ServiceError, ServiceResult,
    SessionManager, SessionTransition, TaskService, UploadService, review, slugify, task_slug,
};

#[path = "commands.rs"]
pub(crate) mod commands;
pub use commands::took;

#[derive(Clone)]
pub struct WorkflowEngine {
    inner: Arc<Inner>,
}

struct Inner {
    tasks: TaskService,
    sessions: SessionManager,
    projects: ProjectService,
    uploads: UploadService,
    prs: PullRequestService,
    store: Store,
    bus: EventBus,
    /// One chain at a time per task.
    locks: Mutex<HashMap<TaskId, Arc<tokio::sync::Mutex<()>>>>,
    /// How often a "send a prompt" node with `at_most` sent to a session.
    sent: Mutex<HashMap<(SessionId, String), u32>>,
    /// The commands running in the background, to stop them.
    commands: Mutex<HashMap<stithy_core::CommandRunId, (TaskId, tokio::task::AbortHandle)>>,
    labels: super::labels::LabelService,
    /// The server's time zone, for `{{now}}` and `{{date}}`.
    zone: std::sync::RwLock<jiff::tz::TimeZone>,
    /// Plugins' steps and gates; set once the daemon started them.
    plugins: std::sync::OnceLock<super::plugins::PluginService>,
}

/// Which agent to start: harness, and optionally a model and a profile (by id or name).
#[derive(Debug, Clone)]
pub struct AgentChoice {
    pub harness: HarnessId,
    pub model: Option<String>,
    pub profile: Option<String>,
    /// The mode to start in (Claude Code's permission modes, pi's default or plan).
    pub permission_mode: Option<String>,
    /// A library agent; its harness wins.
    pub agent: Option<String>,
    /// Its part in the task's workflow, e.g. `builder` or `reviewer`.
    pub role: Option<String>,
    /// Plugin tools it doesn't get (the step's choice).
    pub leave_out: Vec<String>,
}

/// What the user changed about the agents a button press starts, over the
/// workflow's "Start an agent" steps. Empty fields keep the step's value.
#[derive(Debug, Clone, Default, Deserialize, TS)]
pub struct AgentOverride {
    #[serde(default)]
    #[ts(optional)]
    pub harness: Option<HarnessId>,
    #[serde(default)]
    #[ts(optional)]
    pub model: Option<String>,
    /// A profile name.
    #[serde(default)]
    #[ts(optional)]
    pub profile: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub mode: Option<String>,
    /// A library agent; an empty one starts none.
    #[serde(default)]
    #[ts(optional)]
    pub agent: Option<String>,
}

impl AgentOverride {
    /// The agent a "Start an agent" step starts with these changes. Another
    /// harness drops the step's model, profile and library agent (they belong
    /// to its harness) and maps its mode.
    #[allow(clippy::too_many_arguments, reason = "a step's agent fields, each on its own")]
    fn apply(
        &self,
        harnesses: &stithy_core::HarnessCatalog,
        harness: &HarnessId,
        model: Option<&String>,
        profile: Option<&String>,
        mode: Option<&String>,
        agent: Option<&String>,
        role: Option<&String>,
    ) -> AgentChoice {
        let set = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let chosen = self.harness.clone().unwrap_or_else(|| harness.clone());
        let same = chosen == *harness;
        let mode = set(&self.mode).or_else(|| {
            let fit = harnesses.get(&chosen)?;
            mode.and_then(|m| fit.mode_for(m)).map(str::to_owned)
        });
        AgentChoice {
            harness: chosen,
            model: set(&self.model).or_else(|| model.filter(|_| same).cloned()),
            profile: set(&self.profile).or_else(|| profile.filter(|_| same).cloned()),
            permission_mode: mode,
            agent: match &self.agent {
                Some(chosen) => set(&Some(chosen.clone())),
                None => agent.filter(|_| same).cloned(),
            },
            role: role.cloned(),
            leave_out: Vec::new(),
        }
    }
}

/// Where a task's work happens. Either way the task gets its own branch.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum WorktreeChoice {
    /// A new worktree, created when work starts.
    New {
        #[serde(default)]
        #[ts(optional)]
        branch: Option<String>,
    },
    /// Check out the task's branch in an existing worktree that no other task holds.
    Existing {
        worktree_id: WorktreeId,
        #[serde(default)]
        #[ts(optional)]
        branch: Option<String>,
    },
}

/// Folder and branch name for a task's own worktree, e.g. `task-3-fix-login`.
pub fn task_worktree_name(task: &Task) -> String {
    slugify(&format!("task-{}-{}", task.number, task_slug(&task.title)))
}

/// Runs `work` apart from whoever awaits it, so it isn't cut off half-way
/// when they stop waiting (an HTTP request whose client went away).
async fn to_the_end<T: Send + 'static>(
    work: impl std::future::Future<Output = ServiceResult<T>> + Send + 'static,
) -> ServiceResult<T> {
    tokio::spawn(work)
        .await
        .map_err(|e| ServiceError::Internal(anyhow::anyhow!("the workflow's work stopped: {e}")))?
}

/// Who pressed a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    User,
    Agent,
}

/// How an If decided, for the task's activity: "{{output}} contains “ok”: yes",
/// or by its name ("“Tests green?”: no").
fn decision(node: &Node, went: &Outcome) -> String {
    if let Outcome::Choice(name) = went {
        let way = node
            .step
            .choices()
            .iter()
            .find(|c| &c.name == name)
            .map_or_else(|| name.clone(), Choice::title);
        return format!("“{}” decided: {way}", command_name(node));
    }
    let what = match (&node.label, &node.step) {
        (Some(name), _) if !name.trim().is_empty() => format!("“{name}”"),
        (_, Step::If { value, test, pattern }) => {
            // In words, not the template: "the output contains “fine”".
            let value = value
                .replace("{{output}}", "the output")
                .replace("{{ output }}", "the output")
                .replace("{{input}}", "the input")
                .replace("{{ input }}", "the input");
            match test {
                Test::Empty => format!("{value} is empty"),
                Test::Contains => format!("{value} contains “{pattern}”"),
                Test::Matches => format!("{value} matches “{pattern}”"),
            }
        }
        _ => node.step.describe().to_owned(),
    };
    format!("{what}: {}", went.words())
}

/// The decisions on the way, as the end of an activity line: " (… : yes)".
fn because(decided: &[String]) -> String {
    if decided.is_empty() {
        String::new()
    } else {
        format!(" ({})", decided.join("; "))
    }
}

/// What a "Run a command" node is called in the task's activity and its log:
/// its name, else what it is.
/// What a deciding agent is asked: the step's prompt, the ways it can take,
/// where to look and how to answer.
fn decide_prompt(asked: &str, choices: &[Choice], branch: Option<&str>) -> String {
    let ways: String = choices
        .iter()
        .map(|c| match c.when.trim() {
            "" => format!("- `{}`\n", c.name),
            when => format!("- `{}`: {when}\n", c.name),
        })
        .collect();
    let changes = match branch {
        Some(b) => format!(
            "The task's changes are on branch `{b}` in your working directory: `git status`, `git diff` and \
             `git log` against the branch it started from show them."
        ),
        None => "Look at the working directory (`git status`, `git diff`) for what changed.".to_owned(),
    };
    format!(
        "{}\n\nYou decide how the task's workflow goes on; you don't change anything. Take one of these \
         ways:\n\n{ways}\n{changes} `get_task` gives the task and its documents.\n\nCall `choose` once with \
         the way and a sentence on why, then end your turn.",
        asked.trim_end()
    )
}

/// The way a script's output names: its first line that isn't blank.
fn script_choice(choices: &[Choice], output: &str) -> Result<String, String> {
    let word = output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    match choices.iter().find(|c| c.name == word) {
        Some(c) => Ok(c.name.clone()),
        None if word.is_empty() => Err("the script named no way".to_owned()),
        None => Err(format!(
            "the script named “{word}”, which isn't one of its ways ({})",
            choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
        )),
    }
}

pub(super) fn command_name(node: &Node) -> &str {
    node.label
        .as_deref()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| node.step.describe())
}

impl WorkflowEngine {
    /// The server's time zone, for templates' `{{now}}` and `{{date}}`.
    pub fn set_time_zone(&self, zone: jiff::tz::TimeZone) {
        *self.inner.zone.write().expect("zone") = zone;
    }

    /// Lets chains run plugins' steps and moves ask their gates.
    pub fn set_plugins(&self, plugins: super::plugins::PluginService) {
        let _ = self.inner.plugins.set(plugins);
    }

    fn plugins(&self) -> Result<&super::plugins::PluginService, String> {
        self.inner
            .plugins
            .get()
            .ok_or_else(|| "plugins aren't running".to_owned())
    }

    pub fn new(
        tasks: TaskService,
        sessions: SessionManager,
        projects: ProjectService,
        uploads: UploadService,
        prs: PullRequestService,
        store: Store,
        bus: EventBus,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                tasks,
                sessions,
                projects,
                uploads,
                prs,
                store,
                bus,
                locks: Mutex::new(HashMap::new()),
                sent: Mutex::new(HashMap::new()),
                zone: std::sync::RwLock::new(jiff::tz::TimeZone::system()),
                commands: Mutex::new(HashMap::new()),
                labels: super::labels::LabelService::default(),
                plugins: std::sync::OnceLock::new(),
            }),
        }
    }

    /// A task's review rounds, oldest first, with their line comments.
    pub async fn rounds(&self, task: TaskId) -> ServiceResult<Vec<RoundView>> {
        let mut out = Vec::new();
        for round in self.inner.store.rounds().list_for_task(task).await? {
            let comments = self.inner.store.reviews().list_for_round(round.id).await?;
            out.push(RoundView { round, comments });
        }
        Ok(out)
    }

    /// Waits until no chain runs for the task, e.g. until the work of the
    /// state it just entered has started.
    pub async fn settled(&self, task: TaskId) {
        let lock = self.lock(task);
        let _done = lock.lock().await;
    }

    fn lock(&self, task: TaskId) -> Arc<tokio::sync::Mutex<()>> {
        self.inner.locks.lock().unwrap().entry(task).or_default().clone()
    }

    /// Worktrees held by tasks other than `except`. Tasks in the workflow's
    /// last state (done) have released theirs.
    pub async fn held_worktrees(
        &self,
        project: ProjectId,
        except: Option<TaskId>,
    ) -> ServiceResult<HashMap<WorktreeId, Task>> {
        let mut held = Vec::new();
        for t in self.inner.tasks.list(project).await? {
            // Done is each workflow's last state.
            let workflow = self.inner.tasks.workflow_for(&t).await?;
            let done = workflow.states.last().map(|s| s.id.as_str());
            if Some(t.id) != except && Some(t.state.as_str()) != done {
                held.push(t);
            }
        }
        Ok(held.into_iter().filter_map(|t| t.worktree_id.map(|w| (w, t))).collect())
    }

    async fn branch_name(&self, project: &Project, task: &Task, wanted: Option<String>) -> ServiceResult<String> {
        let branch = wanted
            .map(|b| b.trim().to_owned())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| task_worktree_name(task));
        self.inner.projects.check_branch(project, &branch).await?;
        Ok(branch)
    }

    /// Chooses where the task's work happens (task page, new task dialog).
    pub async fn set_task_worktree(&self, task_id: TaskId, choice: WorktreeChoice, actor: &str) -> ServiceResult<Task> {
        let lock = self.lock(task_id);
        let _guard = lock.lock().await;
        let task = self.inner.tasks.get(task_id).await?;
        let project = self.inner.projects.project(task.project_id).await?;
        let running = self
            .inner
            .sessions
            .list_for_task(task.id)
            .await?
            .iter()
            .any(|s| s.state.is_running());
        let busy = || ServiceError::Conflict("stop the task's sessions before changing its worktree".into());
        match choice {
            WorktreeChoice::New { branch } => {
                if running && task.worktree_id.is_some() {
                    return Err(busy());
                }
                let branch = self.branch_name(&project, &task, branch).await?;
                let task = self.inner.tasks.set_worktree(&task, None, Some(&branch)).await?;
                self.inner
                    .tasks
                    .log(
                        &task,
                        TaskEventKind::Edited,
                        format!("Will work on branch {branch} in a new worktree"),
                        actor,
                        None,
                    )
                    .await?;
                Ok(task)
            }
            WorktreeChoice::Existing { worktree_id, branch } => {
                let worktree = self.inner.projects.get_worktree(&project, worktree_id).await?;
                if task.worktree_id == Some(worktree.id) && branch.is_none() {
                    return Ok(task);
                }
                if running {
                    return Err(busy());
                }
                if let Some(holder) = self.held_worktrees(project.id, Some(task.id)).await?.get(&worktree.id) {
                    return Err(ServiceError::Conflict(format!(
                        "{} is used by task #{}",
                        worktree.name, holder.number
                    )));
                }
                let branch = self.branch_name(&project, &task, branch).await?;
                if worktree.branch.as_deref() != Some(branch.as_str()) {
                    if self.inner.sessions.running_in_worktree(worktree.id).await? {
                        return Err(ServiceError::Conflict(format!(
                            "a session is running in {}; stop it first",
                            worktree.name
                        )));
                    }
                    // Git would carry uncommitted work over into the task's branch.
                    let status = stithy_git::status(&worktree.path).await?;
                    if status.changed + status.untracked + status.conflicted > 0 {
                        return Err(ServiceError::Conflict(format!(
                            "{} has uncommitted changes; commit, stash or remove them first",
                            worktree.name
                        )));
                    }
                    stithy_git::switch_branch(&worktree.path, &branch, &project.default_branch).await?;
                    self.inner.projects.sync_worktrees(&project).await?;
                }
                let task = self
                    .inner
                    .tasks
                    .set_worktree(&task, Some(worktree.id), Some(&branch))
                    .await?;
                self.inner
                    .tasks
                    .log(
                        &task,
                        TaskEventKind::Edited,
                        format!("Works in {} on branch {branch}", worktree.name),
                        actor,
                        None,
                    )
                    .await?;
                Ok(task)
            }
        }
    }

    /// The task's worktree, creating a new one (with the task's branch) if it
    /// has none. `name` is the folder name to use for a new one.
    async fn ensure_task_worktree(
        &self,
        task: &Task,
        name: Option<String>,
        base: Option<&str>,
    ) -> ServiceResult<(Task, Worktree)> {
        // The caller's copy may predate a worktree choice.
        let task = &self.inner.tasks.get(task.id).await?;
        let project = self.inner.projects.project(task.project_id).await?;
        let worktrees = self.inner.projects.worktree_list(&project).await?;
        if let Some(wt) = task.worktree_id.and_then(|id| worktrees.iter().find(|w| w.id == id)) {
            return Ok((task.clone(), wt.clone()));
        }
        let name = name.unwrap_or_else(|| task_worktree_name(task));
        let wanted = slugify(&name);
        let branch = task.branch.clone().unwrap_or_else(|| task_worktree_name(task));
        let held = self.held_worktrees(project.id, Some(task.id)).await?;
        // A sub-task starts from its parent's work, when the parent has any.
        let parent_branch = match (base, task.parent_id) {
            (None, Some(parent)) => self
                .inner
                .store
                .tasks()
                .get(parent)
                .await?
                .filter(|p| p.worktree_id.is_some())
                .and_then(|p| p.branch),
            _ => None,
        };
        let base = base.or(parent_branch.as_deref());
        let worktree = match worktrees.iter().find(|w| w.name == wanted && !held.contains_key(&w.id)) {
            Some(existing) => existing.clone(),
            None => {
                self.inner
                    .projects
                    .create_worktree(&project, &name, Some(&branch), base)
                    .await?
            }
        };
        let branch = worktree.branch.clone().unwrap_or(branch);
        let task = self
            .inner
            .tasks
            .set_worktree(task, Some(worktree.id), Some(&branch))
            .await?;
        Ok((task, worktree))
    }

    /// Buttons of the task's current state.
    pub async fn available(&self, task: &Task) -> ServiceResult<Vec<TaskButton>> {
        let workflow = self.inner.tasks.workflow_for(task).await?;
        Ok(workflow.buttons(&task.state, task.stage.as_deref()))
    }

    ///
    /// Once begun, a press runs to its end, with the chains of the state the
    /// task arrives in, even when whoever pressed goes away meanwhile (a page
    /// left, a connection dropped): cut off between moving the task and
    /// starting its work, the task would stand in the new state with nothing
    /// done there.
    pub async fn press(
        &self,
        task_id: TaskId,
        button_id: &str,
        input: Option<String>,
        overrides: Option<AgentOverride>,
        actor: &str,
        origin: Origin,
    ) -> ServiceResult<Task> {
        self.press_with(task_id, button_id, input, overrides, actor, origin, false)
            .await
    }

    /// The same, and with `past_gates` (a project owner's "Move anyway") the
    /// move it makes goes past gates that refuse.
    #[allow(clippy::too_many_arguments)]
    pub async fn press_with(
        &self,
        task_id: TaskId,
        button_id: &str,
        input: Option<String>,
        overrides: Option<AgentOverride>,
        actor: &str,
        origin: Origin,
        past_gates: bool,
    ) -> ServiceResult<Task> {
        let engine = self.clone();
        let (button_id, actor) = (button_id.to_owned(), actor.to_owned());
        to_the_end(async move {
            engine
                .press_now(task_id, &button_id, input, overrides, &actor, origin, past_gates)
                .await
        })
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn press_now(
        &self,
        task_id: TaskId,
        button_id: &str,
        input: Option<String>,
        overrides: Option<AgentOverride>,
        actor: &str,
        origin: Origin,
        past_gates: bool,
    ) -> ServiceResult<Task> {
        let lock = self.lock(task_id);
        let _guard = lock.lock().await;
        let task = self.inner.tasks.get(task_id).await?;
        let workflow = self.inner.tasks.workflow_for(&task).await?;
        let button = workflow
            .node(button_id)
            .filter(|n| matches!(n.step, Step::Button { .. }))
            .ok_or_else(|| ServiceError::Invalid(format!("unknown button {button_id:?}")))?;
        let Step::Button { input: spec, by } = &button.step else {
            unreachable!()
        };
        let label = button.label.as_deref().unwrap_or_default();
        if button.state != ANY_STATE && button.state != task.state {
            return Err(ServiceError::Conflict(format!(
                "“{label}” does not apply to a task in {}",
                state_name(&workflow, &task.state)
            )));
        }
        if !button.stages.is_empty() && !task.stage.as_ref().is_some_and(|s| button.stages.contains(s)) {
            return Err(ServiceError::Conflict(format!(
                "“{label}” does not apply while the task is in {}",
                workflow.place_name(&task.state, task.stage.as_deref())
            )));
        }
        // Each presses only its own buttons: an agent's verdict isn't a person's to give.
        if (origin == Origin::Agent && !by.agents()) || (origin == Origin::User && !by.people()) {
            return Err(ServiceError::Forbidden);
        }
        // A reviewer agent approves once it closed every thread it opened.
        let approves = workflow.chain(button_id).iter().any(|n| {
            matches!(
                n.step,
                Step::RecordRound {
                    verdict: Verdict::Approved,
                    ..
                }
            )
        });
        if origin == Origin::Agent && approves {
            let open = self.open_reviewer_threads(&task).await?;
            if !open.is_empty() {
                let line = |c: &&stithy_core::ReviewComment| {
                    format!(
                        "- {} {}:{}: {}",
                        c.id,
                        c.path,
                        c.line,
                        c.body.lines().next().unwrap_or_default()
                    )
                };
                let (sent, unsent): (Vec<_>, Vec<_>) = open.iter().partition(|c| c.sent_at.is_some());
                let mut text = String::from("Your review threads are still open.");
                if !unsent.is_empty() {
                    text.push_str(&format!(
                        "\nThe builder hasn't got these yet:\n{}\nPress \"request_changes\" with your review: they go \
                         to the builder with it, and it answers each (\"wont_fix\" for what is only a suggestion).",
                        unsent.iter().map(line).collect::<Vec<_>>().join("\n")
                    ));
                }
                if !sent.is_empty() {
                    text.push_str(&format!(
                        "\nThe builder had these:\n{}\nResolve each that was dealt with (resolve_review_comment), or \
                         press \"request_changes\" for the rest.",
                        sent.iter().map(line).collect::<Vec<_>>().join("\n")
                    ));
                }
                return Err(ServiceError::Conflict(text));
            }
        }
        let input = input.map(|i| i.trim().to_owned()).filter(|i| !i.is_empty());
        if spec.as_ref().is_some_and(|spec| spec.required) && input.is_none() {
            return Err(ServiceError::Invalid(format!("“{label}” needs input")));
        }
        let project = self.inner.projects.project(task.project_id).await?;
        let before = Place::of(&task);
        let carry = Carry {
            input,
            output: None,
            agent: overrides.unwrap_or_default(),
            round: None,
            past_gates,
        };
        let (task, carry) = self
            .run_chain(&project, &workflow, task, button, Outcome::Done, carry, actor, None)
            .await?;
        self.settle(&project, &workflow, task, &before, carry, actor).await
    }

    /// The task's open threads that its reviewer agents wrote.
    async fn open_reviewer_threads(&self, task: &Task) -> ServiceResult<Vec<stithy_core::ReviewComment>> {
        let Some(worktree) = task.worktree_id else {
            return Ok(Vec::new());
        };
        let reviewers: Vec<SessionId> = self
            .inner
            .sessions
            .list_for_task(task.id)
            .await?
            .into_iter()
            .filter(review::is_reviewer)
            .map(|s| s.id)
            .collect();
        Ok(self
            .inner
            .store
            .reviews()
            .list_for_worktree(worktree)
            .await?
            .into_iter()
            .filter(|c| c.is_open() && c.author_session_id.is_some_and(|a| reviewers.contains(&a)))
            .collect())
    }

    /// Moves a task without a button (a move by hand); the new state's
    /// "task entered" chains run, to their end as a press's do.
    pub async fn move_task(
        &self,
        task_id: TaskId,
        state: &str,
        position: Option<f64>,
        actor: &str,
    ) -> ServiceResult<Task> {
        self.move_task_with(task_id, state, position, actor, false).await
    }

    /// The same, and with `past_gates` (a project owner's "Move anyway")
    /// past gates that refuse.
    pub async fn move_task_with(
        &self,
        task_id: TaskId,
        state: &str,
        position: Option<f64>,
        actor: &str,
        past_gates: bool,
    ) -> ServiceResult<Task> {
        let engine = self.clone();
        let (state, actor) = (state.to_owned(), actor.to_owned());
        to_the_end(async move { engine.move_now(task_id, &state, position, &actor, past_gates).await }).await
    }

    async fn move_now(
        &self,
        task_id: TaskId,
        state: &str,
        position: Option<f64>,
        actor: &str,
        past_gates: bool,
    ) -> ServiceResult<Task> {
        let lock = self.lock(task_id);
        let _guard = lock.lock().await;
        let task = self.inner.tasks.get(task_id).await?;
        let before = Place::of(&task);
        let workflow = self.inner.tasks.workflow_for(&task).await?;
        let project = self.inner.projects.project(task.project_id).await?;
        // A workflow without free moves refuses the move itself (in move_to).
        if workflow.free_moves {
            self.pass_gates(&project, &workflow, &task, state, actor, past_gates, None)
                .await?;
        }
        let task = self.inner.tasks.move_to(&task, state, position, actor).await?;
        self.settle(&project, &workflow, task, &before, Carry::default(), actor)
            .await
    }

    /// Asks the gates of `to` before the task enters it: all must say yes.
    /// A move back (to an earlier state) and one within the state skip them.
    /// On a refusal the timeline says so (as `label`'s, in a chain) and Health
    /// counts it; with `past_gates` a project owner moves it anyway, noted.
    #[allow(clippy::too_many_arguments)]
    async fn pass_gates(
        &self,
        project: &Project,
        workflow: &Workflow,
        task: &Task,
        to: &str,
        actor: &str,
        past_gates: bool,
        label: Option<&str>,
    ) -> ServiceResult<()> {
        if to == task.state {
            return Ok(());
        }
        let index = |id: &str| workflow.states.iter().position(|s| s.id == id);
        if let (Some(from), Some(target)) = (index(&task.state), index(to))
            && target < from
        {
            return Ok(());
        }
        let plugin_gate = |step: &Step| matches!(step, Step::Plugin(p) if self.inner.plugins.get().is_some_and(|x| x.catalog().group(&p.kind) == Some(stithy_core::flow::KindGroup::Gate)));
        let gates: Vec<&Node> = workflow
            .nodes
            .iter()
            .filter(|n| n.state == to && (n.step.is_gate() || plugin_gate(&n.step)))
            .collect();
        if gates.is_empty() {
            return Ok(());
        }
        let values = self.gate_values(project, task).await?;
        let ctx = super::flows::gates::GateCtx {
            imports: self.inner.prs.imports(),
            project,
            task,
            values: &values,
        };
        let mut verdicts = Vec::new();
        for gate in gates {
            verdicts.push(match (&gate.step, self.inner.plugins.get()) {
                (Step::Plugin(step), Some(plugins)) => {
                    let call = super::plugins::Call {
                        project,
                        input: "",
                        output: None,
                        values: &values,
                        person: None,
                    };
                    plugins
                        .judge_gate(&gate.id, &stithy_core::flow::name(gate), step, call)
                        .await
                }
                _ => super::flows::gates::judge(gate, &ctx).await,
            });
        }
        if verdicts.iter().all(|v| v.passed) {
            return Ok(());
        }
        let can_force = match self.inner.sessions.actor_user(actor).await? {
            Some(user) => match self.inner.store.users().get(user).await? {
                Some(user) => self.inner.projects.manages(&user, project.id).await?,
                None => false,
            },
            None => false,
        };
        let refusal = stithy_core::flow::MoveRefusal {
            from: state_name(workflow, &task.state),
            to: state_name(workflow, to),
            to_state: to.to_owned(),
            gates: verdicts,
            can_force,
        };
        let said: Vec<String> = refusal
            .gates
            .iter()
            .filter(|g| !g.passed)
            .map(|g| match &g.reason {
                Some(why) => format!("{}: {why}", g.name),
                None => format!("{} said no", g.name),
            })
            .collect();
        let what = label.map_or_else(String::new, |l| format!("{l}: "));
        if past_gates && can_force {
            let message = format!("{what}moved to {} past its gates\n\n{}", refusal.to, said.join("\n"));
            self.inner
                .tasks
                .log(task, TaskEventKind::Gate, message, actor, None)
                .await?;
            return Ok(());
        }
        let message = format!("{what}not moved to {}\n\n{}", refusal.to, said.join("\n"));
        self.inner
            .tasks
            .log(task, TaskEventKind::Gate, message, actor, None)
            .await?;
        self.inner.tasks.signal(
            task,
            "gate.refused",
            None,
            &format!("{}'s gates refused it", refusal.to),
        );
        Err(ServiceError::Refused(Box::new(refusal)))
    }

    /// What a gate's templates can use: every flow's values and the task's
    /// documents.
    async fn gate_values(&self, project: &Project, task: &Task) -> ServiceResult<HashMap<String, String>> {
        let zone = self.inner.zone.read().expect("zone").clone();
        let mut values = super::flows::FlowVars {
            input: "",
            output: None,
            project,
            task: Some(task),
            zone: &zone,
        }
        .values();
        for doc in self.inner.tasks.documents(task.id).await? {
            values.insert(format!("doc.{}", doc.name), doc.content);
        }
        Ok(values)
    }

    /// Runs the chains of every `trigger` node of the task's state; for an
    /// agent's event, `role` is the agent's.
    async fn fire(&self, task_id: TaskId, trigger: Trigger, role: Option<&str>) -> ServiceResult<()> {
        self.fire_matching(task_id, trigger, role, None, |_| true)
            .await
            .map(|_| ())
    }

    /// Fires the triggers that also pass `matches`; returns those that ran.
    async fn fire_matching(
        &self,
        task_id: TaskId,
        trigger: Trigger,
        role: Option<&str>,
        input: Option<String>,
        matches: impl Fn(&Node) -> bool,
    ) -> ServiceResult<Vec<Node>> {
        let lock = self.lock(task_id);
        let _guard = lock.lock().await;
        let mut task = self.inner.tasks.get(task_id).await?;
        let workflow = self.inner.tasks.workflow_for(&task).await?;
        let nodes: Vec<_> = workflow
            .triggers_at(&task.state, task.stage.as_deref(), trigger, role)
            .into_iter()
            .filter(|n| matches(n))
            .collect();
        if nodes.is_empty() {
            return Ok(Vec::new());
        }
        let project = self.inner.projects.project(task.project_id).await?;
        let before = Place::of(&task);
        let mut carry = Carry::default();
        let mut ran = Vec::new();
        for node in nodes {
            // An earlier chain moved the task on.
            if Place::of(&task) != before {
                break;
            }
            ran.push(node.clone());
            let start = Carry {
                input: input.clone(),
                ..Carry::default()
            };
            (task, carry) = self
                .run_chain(&project, &workflow, task, node, Outcome::Done, start, "workflow", None)
                .await?;
        }
        self.settle(&project, &workflow, task, &before, carry, "workflow")
            .await?;
        Ok(ran)
    }

    /// Goes on after a step the chain waited for has ended (a command, an
    /// agent's turn): along its edges for `outcome`, with what it passed on
    /// as `{{output}}` and the chain's `input` of then. Not when the task has
    /// left the step's state meanwhile, or the workflow no longer has it.
    pub(super) async fn after_step(
        &self,
        task_id: TaskId,
        at: StepAt,
        outcome: Outcome,
        output: String,
    ) -> ServiceResult<()> {
        let lock = self.lock(task_id);
        let _guard = lock.lock().await;
        let flows = self.inner.store.flow_runs();
        let Some(flow_run) = flows.get(at.run).await? else {
            return Ok(());
        };
        let task = self.inner.tasks.get(task_id).await?;
        let workflow = self.inner.tasks.workflow_for(&task).await?;
        let node = workflow.node(&at.node);
        // A script's decision: the way its output names.
        let (outcome, output) = match (node.map(|n| &n.step), outcome) {
            (Some(Step::DecideByScript { choices, .. }), Outcome::Done) => match script_choice(choices, &output) {
                Ok(way) => (Outcome::Choice(way), output),
                Err(why) => (Outcome::Failed, why),
            },
            (_, outcome) => (outcome, output),
        };
        let error = (outcome == Outcome::Failed).then_some(output.as_str());
        // Ended meanwhile (another caller took it): nothing more to do here.
        if !flows
            .end_step(at.step, outcome.as_str(), Some(&output), error, now_unix())
            .await?
        {
            return Ok(());
        }
        let Some(node) = node else {
            return self.end_run_if_done(flow_run.id, None).await;
        };
        let input = flow_run.input.clone();
        let follows = workflow.edges.iter().any(|e| e.from == node.id && e.on == outcome);
        let here = node.state == ANY_STATE || node.state == task.state;
        // Failed with nothing to go on by: the task is held up there, as a failing step's is.
        if outcome == Outcome::Failed && !follows && here {
            let name = command_name(node);
            self.inner
                .tasks
                .signal(&task, "step.failed", None, &format!("“{name}” failed"));
        }
        if !follows || !here {
            return self.end_run_if_done(flow_run.id, None).await;
        }
        let project = self.inner.projects.project(task.project_id).await?;
        let before = Place::of(&task);
        let carry = Carry {
            input,
            output: Some(output),
            ..Carry::default()
        };
        let (task, carry) = self
            .run_chain(
                &project,
                &workflow,
                task,
                node,
                outcome,
                carry,
                "workflow",
                Some(flow_run.id),
            )
            .await?;
        self.settle(&project, &workflow, task, &before, carry, "workflow")
            .await?;
        Ok(())
    }

    /// A deciding agent's turn ended: by the way it chose (and it's stopped),
    /// else once more asked to choose, then "if it fails".
    async fn decided(
        &self,
        session: &AgentSession,
        ended: Outcome,
        output: String,
    ) -> ServiceResult<Option<(Outcome, String)>> {
        if ended == Outcome::Failed {
            if session.state.is_running() {
                self.inner.sessions.stop(session).await?;
            }
            return Ok(Some((ended, output)));
        }
        if let Some((way, why)) = self.inner.sessions.choice(session.id).await? {
            self.inner.sessions.stop(session).await?;
            return Ok(Some((Outcome::Choice(way), why)));
        }
        let reminded = {
            let mut sent = self.inner.sent.lock().expect("lock");
            let count = sent.entry((session.id, "$choose".to_owned())).or_default();
            *count += 1;
            *count > 1
        };
        if reminded {
            self.inner.sessions.stop(session).await?;
            return Ok(Some((Outcome::Failed, "The agent didn't choose a way".to_owned())));
        }
        self.inner
            .sessions
            .send_prompt_with(
                session,
                "You haven't chosen yet: call `choose` with one of the ways and why, then end your turn.",
                true,
                &[],
            )
            .await?;
        Ok(None)
    }

    /// Runs the "task entered" chains after the task moved from `before` (to
    /// another state or stage), again for every further move they make (up
    /// to a limit, against loops). They go on with what the move brought
    /// along (`carry`) and as `actor`.
    async fn settle(
        &self,
        project: &Project,
        workflow: &Workflow,
        task: Task,
        before: &Place,
        carry: Carry,
        actor: &str,
    ) -> ServiceResult<Task> {
        self.follow_entered(project, workflow, task, before, carry, actor).await
    }

    async fn follow_entered(
        &self,
        project: &Project,
        workflow: &Workflow,
        mut task: Task,
        before: &Place,
        mut carry: Carry,
        actor: &str,
    ) -> ServiceResult<Task> {
        let mut last = before.clone();
        for _ in 0..MAX_ENTERED_CHAINS {
            if Place::of(&task) == last {
                return Ok(task);
            }
            let from = std::mem::replace(&mut last, Place::of(&task));
            let mut next = carry.clone();
            for node in workflow.entered(&last.state, last.stage.as_deref(), &from.state, from.stage.as_deref()) {
                if Place::of(&task) != last {
                    break;
                }
                let id = task.id;
                match self
                    .run_chain(project, workflow, task, node, Outcome::Done, carry.clone(), actor, None)
                    .await
                {
                    Ok((t, c)) => (task, next) = (t, c),
                    // Its move on was refused: the task entered rightly and
                    // stays (the timeline says why).
                    Err(ServiceError::Refused(_)) => return self.inner.tasks.get(id).await,
                    Err(e) => {
                        // Like a failing button: the task stays where it was.
                        self.move_back(workflow, id, &last, &from, actor).await?;
                        return Err(e);
                    }
                }
            }
            carry = next;
        }
        tracing::warn!(task = %task.id, "workflow: stopped following state changes, they seem to loop");
        Ok(task)
    }

    /// After the chain the task entered `place` with failed: back to `from`,
    /// unless it has moved on since.
    async fn move_back(
        &self,
        workflow: &Workflow,
        id: TaskId,
        place: &Place,
        from: &Place,
        actor: &str,
    ) -> ServiceResult<()> {
        let task = self.inner.tasks.get(id).await?;
        if Place::of(&task) != *place {
            return Ok(());
        }
        let task = if from.state == place.state {
            match &from.stage {
                Some(stage) => self.inner.tasks.enter_stage(&task, stage, "workflow").await?,
                None => return Ok(()),
            }
        } else {
            self.inner
                .tasks
                .enter_state(&task, &from.state, from.stage.as_deref(), "workflow")
                .await?
        };
        let message = format!(
            "Back to {}: {} couldn't start the work",
            workflow.place_name(&from.state, from.stage.as_deref()),
            workflow.place_name(&place.state, place.stage.as_deref())
        );
        self.inner
            .tasks
            .log(&task, TaskEventKind::Transition, message, actor, None)
            .await?;
        Ok(())
    }

    /// Moves the running chain's task to `stage` of its state, and logs it.
    async fn enter_stage(&self, workflow: &Workflow, run: &mut Run<'_>, label: &str, stage: &str) -> ServiceResult<()> {
        if run.task.stage.as_deref() == Some(stage) {
            return Ok(());
        }
        let message = format!(
            "{label}: {} → {}",
            workflow.place_name(&run.task.state, run.task.stage.as_deref()),
            workflow.place_name(&run.task.state, Some(stage))
        );
        run.task = self.inner.tasks.enter_stage(&run.task, stage, run.actor).await?;
        self.inner
            .tasks
            .log(&run.task, TaskEventKind::Transition, message, run.actor, None)
            .await?;
        Ok(())
    }

    /// Runs the chain `trigger` starts, ended as `outcome` (a trigger fires
    /// as done; a command goes on as it ended): the nodes reachable from it,
    /// in order, each when an edge into it goes on by how its node ended. A
    /// failing step goes on by its "if it fails" edges, else stops the
    /// chain; steps before it stay done. Returns the task and what goes on
    /// to the chains of the state it moved to.
    #[allow(clippy::too_many_arguments)]
    /// Runs what follows `trigger` (which ended by `outcome`) as a run of the
    /// task's workflow: a new one, or the one a waiting step `continues`.
    #[allow(clippy::too_many_arguments)]
    async fn run_chain(
        &self,
        project: &Project,
        workflow: &Workflow,
        task: Task,
        trigger: &Node,
        outcome: Outcome,
        carry: Carry,
        actor: &str,
        continues: Option<FlowRunId>,
    ) -> ServiceResult<(Task, Carry)> {
        let label = chain_label(workflow, trigger, &outcome);
        let flow_run = match continues {
            Some(id) => id,
            None => {
                let id = FlowRunId::new();
                self.inner
                    .store
                    .flow_runs()
                    .start(&TaskRun {
                        id,
                        task_id: task.id,
                        cause: label.clone(),
                        state: "running".into(),
                        started_at: now_unix(),
                        ended_at: None,
                        error: None,
                        input: carry.input.clone(),
                        trigger_node: trigger.id.clone(),
                    })
                    .await?;
                id
            }
        };
        match self
            .run_nodes(project, workflow, task, trigger, outcome, carry, actor, flow_run, label)
            .await
        {
            Ok(done) => {
                self.end_run_if_done(flow_run, None).await?;
                Ok(done)
            }
            Err(e) => {
                self.end_run_if_done(flow_run, Some(&error_text(&e))).await?;
                Err(e)
            }
        }
    }

    /// Ends the run once none of its steps waits any more; failed with `error`.
    async fn end_run_if_done(&self, run: FlowRunId, error: Option<&str>) -> ServiceResult<()> {
        let flows = self.inner.store.flow_runs();
        if error.is_none() && flows.running_steps(run).await? > 0 {
            return Ok(());
        }
        let state = if error.is_some() { "failed" } else { "succeeded" };
        flows.end(run, state, error, now_unix()).await?;
        Ok(())
    }

    /// Notes a step of the run: ended by `outcome`, or still running (`None`).
    async fn note_step(
        &self,
        run: FlowRunId,
        node: &Node,
        outcome: Option<&Outcome>,
        output: Option<&str>,
        error: Option<&str>,
    ) -> ServiceResult<FlowStepId> {
        let id = FlowStepId::new();
        let now = now_unix();
        self.inner
            .store
            .flow_runs()
            .add_step(&StoredStep {
                id,
                run_id: run,
                node_id: node.id.clone(),
                state: outcome.map_or("running", Outcome::as_str).to_owned(),
                started_at: now,
                ended_at: outcome.map(|_| now),
                task_id: None,
                session_id: None,
                output: output.map(str::to_owned),
                log: None,
                error: error.map(str::to_owned),
                cost_nanos: None,
            })
            .await?;
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_nodes(
        &self,
        project: &Project,
        workflow: &Workflow,
        task: Task,
        trigger: &Node,
        outcome: Outcome,
        carry: Carry,
        actor: &str,
        flow_run: FlowRunId,
        label: String,
    ) -> ServiceResult<(Task, Carry)> {
        let on_behalf = self.inner.sessions.actor_user(actor).await?;
        let mut run = Run {
            engine: self,
            project,
            task,
            output: carry.output.or_else(|| carry.input.clone()),
            input: carry.input,
            agent: carry.agent,
            on_behalf,
            actor,
            round: carry.round,
            flow_run,
            step: None,
            past_gates: carry.past_gates,
        };
        let (mut moved, mut acted) = (false, false);
        // The activity shows the input once, with the button that took it, or
        // with "Agent failed" the agent's reason: one entry, not a note apart.
        let own_input = matches!(trigger.step, Step::Button { .. } | Step::AgentFailed { .. });
        // How each node that ran ended; a node runs when an edge into it goes on.
        let mut ended: HashMap<&str, Outcome> = HashMap::from([(trigger.id.as_str(), outcome)]);
        let mut decided: Vec<String> = Vec::new();
        for node in workflow.chain(&trigger.id) {
            let reached = workflow
                .edges
                .iter()
                .any(|e| e.to == node.id && ended.get(e.from.as_str()) == Some(&e.on));
            if !reached {
                continue;
            }
            if let Step::SetStage { stage } = &node.step {
                self.enter_stage(workflow, &mut run, &label, stage).await?;
                self.note_step(flow_run, node, Some(&Outcome::Done), None, None).await?;
                moved = true;
                ended.insert(&node.id, Outcome::Done);
                continue;
            }
            if !matches!(node.step, Step::MoveTo { .. }) {
                run.step = Some(self.note_step(flow_run, node, None, None, None).await?);
            }
            let handover = match &node.step {
                Step::MoveTo { to, stage } => Some((to.clone(), stage.clone())),
                _ => match run.execute(node).await {
                    Ok(Flow::Continue) => {
                        run.end_step(&Outcome::Done, None).await?;
                        acted = true;
                        ended.insert(&node.id, Outcome::Done);
                        None
                    }
                    Ok(Flow::Went(went)) => {
                        run.end_step(&went, None).await?;
                        // Why the task went where it did: the activity says how each If decided.
                        decided.push(decision(node, &went));
                        ended.insert(&node.id, went);
                        None
                    }
                    // What follows goes on when it ends: the step stays running.
                    Ok(Flow::Waits) => {
                        acted = true;
                        None
                    }
                    Ok(Flow::HandOver(to, stage)) => {
                        run.end_step(&Outcome::Done, None).await?;
                        acted = true;
                        Some((to, stage))
                    }
                    Err(e) => {
                        run.end_step(&Outcome::Failed, Some(&error_text(&e))).await?;
                        let step = node.label.as_deref().unwrap_or(node.step.describe());
                        let mut message = format!("“{label}” failed at {step}: {}", error_text(&e));
                        let goes_on = workflow
                            .edges
                            .iter()
                            .any(|x| x.from == node.id && x.on == Outcome::Failed);
                        if goes_on {
                            message.push_str(" (going on by “If it fails”)");
                        }
                        self.inner
                            .tasks
                            .log(&run.task, TaskEventKind::ActionFailed, message, actor, None)
                            .await?;
                        if !goes_on {
                            return Err(e);
                        }
                        // What went wrong is what it passes on.
                        run.output = Some(error_text(&e));
                        ended.insert(&node.id, Outcome::Failed);
                        acted = true;
                        continue;
                    }
                },
            };
            if let Some((to, stage)) = handover {
                let stop = !matches!(node.step, Step::MoveTo { .. });
                if to == run.task.state {
                    if let Some(stage) = stage {
                        self.enter_stage(workflow, &mut run, &label, &stage).await?;
                        moved = true;
                    }
                    if stop {
                        break;
                    }
                    continue;
                }
                // The gates of where it goes: a refusal fails the step, and
                // the chain goes on by "If it fails" where it has one.
                let past_gates = std::mem::take(&mut run.past_gates);
                if let Err(e) = self
                    .pass_gates(project, workflow, &run.task, &to, actor, past_gates, Some(&label))
                    .await
                {
                    let refused = matches!(e, ServiceError::Refused(_));
                    let goes_on = refused
                        && workflow
                            .edges
                            .iter()
                            .any(|x| x.from == node.id && x.on == Outcome::Failed);
                    if matches!(node.step, Step::MoveTo { .. }) {
                        self.note_step(flow_run, node, Some(&Outcome::Failed), None, Some(&error_text(&e)))
                            .await?;
                    }
                    if !goes_on {
                        return Err(e);
                    }
                    run.output = Some(error_text(&e));
                    ended.insert(&node.id, Outcome::Failed);
                    acted = true;
                    continue;
                }
                if matches!(node.step, Step::MoveTo { .. }) {
                    self.note_step(flow_run, node, Some(&Outcome::Done), None, None).await?;
                }
                let mut message = format!(
                    "{label}: {} → {}{}",
                    state_name(workflow, &run.task.state),
                    state_name(workflow, &to),
                    because(&decided)
                );
                if let Some(input) = run.input.as_ref().filter(|_| own_input && !moved) {
                    message.push_str(&format!("\n\n{input}"));
                }
                run.task = self
                    .inner
                    .tasks
                    .enter_state(&run.task, &to, stage.as_deref(), run.actor)
                    .await?;
                self.inner
                    .tasks
                    .log(&run.task, TaskEventKind::Transition, message, actor, None)
                    .await?;
                moved = true;
                // A handover ends the chain: the rest was for going on.
                if stop {
                    break;
                }
            }
        }
        if acted && !moved {
            let mut message = format!("Ran “{label}”{}", because(&decided));
            if let Some(input) = run.input.as_ref().filter(|_| own_input) {
                message.push_str(&format!("\n\n{input}"));
            }
            self.inner
                .tasks
                .log(&run.task, TaskEventKind::Transition, message, actor, None)
                .await?;
        }
        let carry = Carry {
            input: run.input,
            output: run.output,
            agent: run.agent,
            round: run.round,
            // Only the first move goes past gates.
            past_gates: false,
        };
        Ok((run.task, carry))
    }

    /// Starts a session for the task (task page button and `start_session` action).
    #[allow(clippy::too_many_arguments)]
    pub async fn start_session(
        &self,
        task: &Task,
        agent: AgentChoice,
        prompt: Option<String>,
        worktree: Option<WorktreeId>,
        actor: &str,
        user: Option<UserId>,
        attachments: Vec<Attachment>,
    ) -> ServiceResult<AgentSession> {
        let AgentChoice {
            harness,
            model,
            profile,
            permission_mode,
            agent,
            role,
            leave_out,
        } = agent;
        let project = self.inner.projects.project(task.project_id).await?;
        let (task, worktree) = match worktree {
            Some(id) => (task.clone(), self.inner.projects.get_worktree(&project, id).await?),
            None => self.ensure_task_worktree(task, None, None).await?,
        };
        let task = &task;
        // What the agent may read of the task's files depends on where its model runs:
        // the one it will start with (a policy's default when none is chosen).
        let launching = self
            .inner
            .sessions
            .launch_model(
                &project,
                harness.clone(),
                model.clone(),
                profile.clone(),
                agent.as_deref(),
            )
            .await?;
        let (attachments, held) =
            super::sessions::readable_files(attachments, self.labels().max_label(launching.as_deref()));
        let prompt = match (prompt, held) {
            (Some(p), Some(h)) => Some(format!("{p}\n\n{h}")),
            (None, Some(h)) => Some(h),
            (p, None) => p,
        };
        let session = self
            .inner
            .sessions
            .start(NewSession {
                terminal: None,
                project: &project,
                worktree: &worktree,
                harness,
                prompt,
                model,
                title: Some(task.title.clone()),
                task_id: Some(task.id),
                spawned_by: None,
                system_prompt: Some({
                    let added = self
                        .plugin_context(project.id, Some(task), launching.as_deref(), user)
                        .await;
                    format!("{}{added}", system_prompt(&project, task, Some(&worktree)))
                }),
                profile,
                user,
                attachments,
                permission_mode,
                agent,
                role,
                plugin_id: None,
                leave_out,
                runner: None,
            })
            .await?;
        self.inner
            .tasks
            .log(
                task,
                TaskEventKind::SessionStarted,
                // Short, for the timeline: the role says who, the agent (or harness)
                // what; the worktree is in the task's details.
                match session.role.as_deref() {
                    Some(role) => format!(
                        "Started the {role} #{} ({})",
                        session.number,
                        session.agent.clone().unwrap_or_else(|| session.harness.to_string())
                    ),
                    None => format!(
                        "Started {} session #{}",
                        match &session.agent {
                            Some(agent) => format!("{agent} ({})", session.harness),
                            None => session.harness.to_string(),
                        },
                        session.number
                    ),
                },
                actor,
                Some(session.id),
            )
            .await?;
        Ok(session)
    }

    /// The system prompt addition for a project's sessions: a task's, or the
    /// project's for one without a task (also used on resume and fork).
    pub async fn system_prompt_for(
        &self,
        project: ProjectId,
        task_id: Option<TaskId>,
        model: Option<&str>,
        user: Option<UserId>,
    ) -> ServiceResult<Option<String>> {
        let Some(task_id) = task_id else {
            let project = self.inner.projects.project(project).await?;
            let added = self.plugin_context(project.id, None, model, user).await;
            return Ok(Some(format!(
                "You are running inside Stithy, a control plane for coding agents, in project {}.{added}",
                project.name
            )));
        };
        let task = self.inner.tasks.get(task_id).await?;
        let project = self.inner.projects.project(task.project_id).await?;
        let worktree = match task.worktree_id {
            Some(id) => self.inner.projects.get_worktree(&project, id).await.ok(),
            None => None,
        };
        let added = self.plugin_context(project.id, Some(&task), model, user).await;
        Ok(Some(format!(
            "{}{added}",
            system_prompt(&project, &task, worktree.as_ref())
        )))
    }

    /// What plugins allowed to add to an agent's start add, as
    /// paragraphs after Stithy's own; empty when none does.
    async fn plugin_context(
        &self,
        project: ProjectId,
        task: Option<&Task>,
        model: Option<&str>,
        user: Option<UserId>,
    ) -> String {
        let Ok(plugins) = self.plugins() else {
            return String::new();
        };
        let max_label = serde_json::to_value(self.labels().max_label(model))
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned));
        let added = plugins
            .agent_context(&super::plugins::app::AgentStart {
                project,
                task,
                person: user,
                model,
                max_label,
            })
            .await;
        if added.is_empty() {
            String::new()
        } else {
            format!("\n\n{added}")
        }
    }

    /// Looks at the pull requests of tasks in states that listen to them
    /// (a "Pull request activity" trigger), every `every`, and at once when
    /// `nudged` (a webhook delivery from a tracker).
    pub fn spawn_pr_watcher(&self, every: std::time::Duration, nudged: Arc<tokio::sync::Notify>) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    () = nudged.notified() => {}
                }
                if let Err(e) = this.watch_pull_requests().await {
                    tracing::warn!(error = %e, "watching pull requests failed");
                }
            }
        });
    }

    async fn watch_pull_requests(&self) -> ServiceResult<()> {
        for project in self.inner.store.projects().list_all().await? {
            // Each task by its own workflow's steps that wait for its pull
            // request or its branch.
            let mut listening: HashMap<stithy_core::WorkflowId, Vec<Node>> = HashMap::new();
            for w in self.inner.tasks.workflows(project.id).await? {
                let nodes: Vec<Node> = w
                    .workflow
                    .nodes
                    .iter()
                    .filter(|n| matches!(n.step, Step::PullRequest { .. } | Step::Branch { .. }))
                    .cloned()
                    .collect();
                if !nodes.is_empty() {
                    listening.insert(w.id, nodes);
                }
            }
            if listening.is_empty() {
                continue;
            }
            for task in self.inner.tasks.list(project.id).await? {
                let of = self.inner.tasks.task_workflow(&task).await?.id;
                let Some(nodes) = listening.get(&of) else {
                    continue;
                };
                let here: Vec<&Node> = nodes
                    .iter()
                    .filter(|n| n.state == ANY_STATE || n.state == task.state)
                    .collect();
                if here.iter().any(|n| matches!(n.step, Step::PullRequest { .. }))
                    && let Err(e) = self.check_pull_request(&project, &task).await
                {
                    tracing::warn!(task = %task.id, error = %e, "checking the pull request failed");
                }
                let wanted: Vec<stithy_core::BranchEvent> = here
                    .iter()
                    .flat_map(|n| match &n.step {
                        Step::Branch { on } => on.clone(),
                        _ => Vec::new(),
                    })
                    .collect();
                if !wanted.is_empty()
                    && let Err(e) = self.check_branch(&project, &task, &wanted).await
                {
                    tracing::warn!(task = %task.id, error = %e, "checking the branch failed");
                }
            }
        }
        Ok(())
    }

    /// Looks at the task's branch once and fires the "Branch activity"
    /// triggers for what happened, of the events `wanted`.
    pub async fn check_branch(
        &self,
        project: &Project,
        task: &Task,
        wanted: &[stithy_core::BranchEvent],
    ) -> ServiceResult<Vec<stithy_core::BranchEvent>> {
        use stithy_core::BranchEvent;
        let behind = wanted.contains(&BranchEvent::Behind);
        let checks = wanted.iter().any(|e| *e != BranchEvent::Behind);
        let check = self.inner.prs.check_branch(project, task, behind, checks).await?;
        let events = check.events;
        if events.is_empty() {
            return Ok(events);
        }
        self.fire_matching(task.id, Trigger::Branch, None, check.input, |n| match &n.step {
            Step::Branch { on } => on.iter().any(|e| events.contains(e)),
            _ => false,
        })
        .await?;
        Ok(events)
    }

    /// Looks at the task's pull request once and fires the triggers for what happened.
    pub async fn check_pull_request(&self, project: &Project, task: &Task) -> ServiceResult<Vec<stithy_core::PrEvent>> {
        let check = self.inner.prs.check(project, task).await?;
        let events = check.events;
        if events.is_empty() {
            return Ok(events);
        }
        let ran = self
            .fire_matching(task.id, Trigger::PullRequest, None, check.input, |n| match &n.step {
                Step::PullRequest { on } => on.iter().any(|e| events.contains(e)),
                _ => false,
            })
            .await?;
        // Comments are new until something took them on.
        let taken = ran
            .iter()
            .any(|n| matches!(&n.step, Step::PullRequest { on } if on.contains(&stithy_core::PrEvent::Comments)));
        if taken {
            self.inner.prs.mark_notified(&check.announce).await?;
        }
        Ok(events)
    }

    /// Fires the "Waiting longer than" triggers that are due, every `every`.
    pub fn spawn_timer(&self, every: std::time::Duration) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if let Err(e) = this.check_timers(now_unix()).await {
                    tracing::warn!(error = %e, "time triggers failed");
                }
            }
        });
    }

    /// Fires the "Waiting longer than" triggers due at `now`, once per visit.
    /// (Work on a schedule is an automation's.)
    pub async fn check_timers(&self, now: i64) -> ServiceResult<()> {
        let timed = |n: &Node| matches!(n.step, Step::Waited { .. });
        for project in self.inner.store.projects().list_all().await? {
            let workflows: HashMap<_, _> = self
                .inner
                .tasks
                .workflows(project.id)
                .await?
                .into_iter()
                .filter(|w| w.workflow.nodes.iter().any(timed))
                .map(|w| (w.id, w.workflow))
                .collect();
            if workflows.is_empty() {
                continue;
            }
            let fires = self.inner.store.timed_fires().for_project(project.id).await?;
            for task in self.inner.tasks.list(project.id).await? {
                let of = self.inner.tasks.task_workflow(&task).await?.id;
                let Some(workflow) = workflows.get(&of) else {
                    continue;
                };
                let info = fires.get(&task.id).cloned().unwrap_or_default();
                let mut due = Vec::new();
                for node in workflow.triggers_at(&task.state, task.stage.as_deref(), Trigger::Waited, None) {
                    // A node limited to stages counts from the stage's arrival.
                    let entered = if node.stages.is_empty() {
                        task.state_entered_at
                    } else {
                        task.state_entered_at.max(info.stage_entered_at.unwrap_or(0))
                    };
                    let fired = info.fired.get(&node.id).copied();
                    if timer_due(&node.step, entered, fired, now) {
                        due.push(node.id.clone());
                    }
                }
                for node in due {
                    // Noted first: a chain that fails isn't tried again each look.
                    self.inner.store.timed_fires().record(task.id, &node, now).await?;
                    if let Err(e) = self
                        .fire_matching(task.id, Trigger::Waited, None, None, |n| n.id == node)
                        .await
                    {
                        tracing::warn!(task = %task.id, node, error = %e, "a time trigger failed");
                    }
                }
            }
        }
        Ok(())
    }

    /// Fires "Issue closed upstream" for the tasks whose issue a sync saw
    /// closed, and "New comment upstream" with the comments as input.
    pub fn spawn_issue_listener(&self, imports: &super::ImportService) {
        let this = self.clone();
        let mut comments = imports.subscribe_commented();
        tokio::spawn(async move {
            loop {
                match comments.recv().await {
                    Ok((task, text)) => {
                        if let Err(e) = this
                            .fire_matching(task, Trigger::IssueCommented, None, Some(text), |_| true)
                            .await
                        {
                            tracing::warn!(task = %task, error = %e, "new comment trigger failed");
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "workflow engine fell behind on issue comments");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        let this = self.clone();
        let mut rx = imports.subscribe_closed();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(task) => {
                        if let Err(e) = this.fire(task, Trigger::IssueClosed, None).await {
                            tracing::warn!(task = %task, error = %e, "issue closed trigger failed");
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "workflow engine fell behind on closed issues");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    pub fn pull_requests(&self) -> &PullRequestService {
        &self.inner.prs
    }

    /// Which models may read what.
    pub fn labels(&self) -> super::labels::LabelService {
        self.inner.labels.clone()
    }

    /// Reacts to agent state changes.
    pub fn spawn(&self) {
        let this = self.clone();
        let mut rx = self.inner.sessions.subscribe_transitions();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(change) => {
                        let this = this.clone();
                        tokio::spawn(async move {
                            if let Err(e) = this.on_session_change(change).await {
                                tracing::warn!(error = %e, "workflow trigger failed");
                            }
                        });
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "workflow engine fell behind on session events");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    async fn on_session_change(&self, change: SessionTransition) -> ServiceResult<()> {
        let SessionTransition { session, from } = change;
        let Some(task_id) = session.task_id else { return Ok(()) };
        // The assistant watches the work; its turns don't advance the task.
        if session.is_task_assistant() {
            return Ok(());
        }
        self.after_turn(task_id, &session, from).await?;
        // A decider's turns go on through its step only.
        if session.is_decider() {
            return Ok(());
        }
        let trigger = if session.relation == Relation::Spawned {
            // Spawned helpers don't advance the task themselves; their parent
            // may wait for all of them.
            let finished = matches!(session.state, SessionState::Idle | SessionState::Exited)
                && matches!(
                    from,
                    SessionState::Working | SessionState::Starting | SessionState::Waiting
                );
            let Some(parent) = session.parent_id.filter(|_| finished) else {
                return Ok(());
            };
            let siblings = self.inner.sessions.spawned_children(parent).await?;
            if siblings
                .iter()
                .any(|s| matches!(s.state, SessionState::Working | SessionState::Starting))
            {
                return Ok(());
            }
            Trigger::SpawnedDone
        } else {
            match (from, session.state) {
                (SessionState::Working, SessionState::Idle) => {
                    // A turn that ended asking the user isn't the work being done:
                    // the answer starts its next turn.
                    let task = self.inner.tasks.get(task_id).await?;
                    if task.question.is_some_and(|q| q.session_id == Some(session.id)) {
                        return Ok(());
                    }
                    // It said it couldn't do it: "Agent failed", with why, instead.
                    if let Some(why) = self.inner.sessions.failure(session.id).await? {
                        let ran = self
                            .fire_matching(
                                task_id,
                                Trigger::AgentFailed,
                                session.role.as_deref(),
                                Some(why.clone()),
                                |_| true,
                            )
                            .await?;
                        // Nothing of the workflow says it: the timeline does.
                        if ran.is_empty() {
                            let task = self.inner.tasks.get(task_id).await?;
                            let actor = format!("agent:#{}", session.number);
                            self.inner
                                .tasks
                                .add_note(&task, &format!("Couldn't finish: {why}"), &actor, Some(session.id))
                                .await?;
                        }
                        return Ok(());
                    }
                    Trigger::AgentFinished
                }
                (_, SessionState::Waiting) => Trigger::AgentWaiting,
                (f, SessionState::Exited) if f != SessionState::Exited => Trigger::SessionExited,
                _ => return Ok(()),
            }
        };
        self.fire(task_id, trigger, session.role.as_deref()).await
    }
}

impl WorkflowEngine {
    /// A chain that waits for this agent's turn goes on: by Then when the turn
    /// ended, by If it fails when the agent said it failed or exited. A turn
    /// that ended with a question for the user isn't over: its answer goes on.
    async fn after_turn(&self, task_id: TaskId, session: &AgentSession, from: SessionState) -> ServiceResult<()> {
        // A turn that ended with a question for the user isn't over.
        if (from, session.state) == (SessionState::Working, SessionState::Idle) {
            let task = self.inner.tasks.get(task_id).await?;
            if task.question.is_some_and(|q| q.session_id == Some(session.id)) {
                return Ok(());
            }
        }
        let ended = super::flows::agent::turn_end(&self.inner.sessions, &self.inner.store, session, from)
            .await?
            .map(|end| (end.outcome, end.output));
        let Some((outcome, output)) = ended else { return Ok(()) };
        let flows = self.inner.store.flow_runs();
        let Some((flow_run, step)) = flows.waiting_for(session.id).await? else {
            return Ok(());
        };
        // Taken before a decider is stopped: its exit then finds nothing waiting.
        if !flows.claim_step(step.id).await? {
            return Ok(());
        }
        let (outcome, output) = if session.is_decider() {
            match self.decided(session, outcome, output).await {
                Ok(Some(went)) => went,
                // Asked again: the step waits for this turn.
                Ok(None) => return Ok(flows.unclaim_step(step.id).await?),
                Err(e) => {
                    flows.unclaim_step(step.id).await?;
                    return Err(e);
                }
            }
        } else {
            (outcome, output)
        };
        let at = StepAt {
            run: flow_run.id,
            step: step.id,
            node: step.node_id,
        };
        self.after_step(task_id, at, outcome, output).await
    }
}

/// What a chain is called in the activity: its trigger's name, or how the
/// step it goes on from ended.
fn chain_label(workflow: &Workflow, trigger: &Node, outcome: &Outcome) -> String {
    match &trigger.step {
        // A command's end: how it ended, by its name.
        Step::RunCommand { .. } => match outcome {
            Outcome::Failed => format!("“{}” failed", command_name(trigger)),
            _ => format!("“{}” succeeded", command_name(trigger)),
        },
        Step::Decide { .. } | Step::DecideByScript { .. } => match &outcome {
            Outcome::Failed => format!("“{}” couldn't decide", command_name(trigger)),
            went => decision(trigger, went),
        },
        _ => trigger.label.clone().unwrap_or_else(|| match &trigger.step {
            // "Ran “Task entered the state”" says little.
            // As the canvas names it: "Arrives from Backlog", else "Arrival in Review".
            Step::Entered { from } if !from.is_empty() => format!(
                "Arrives from {}",
                from.iter()
                    .map(|key| place_name(workflow, key))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
            Step::Entered { .. } if trigger.state != ANY_STATE => {
                format!("Arrival in {}", state_name(workflow, &trigger.state))
            }
            Step::Waited { minutes } => wait_label(*minutes),
            _ => trigger.step.describe().to_owned(),
        }),
    }
}

/// A prompt with the person's line comments after it.
fn with_drafts(text: String, drafts: &[stithy_core::ReviewComment]) -> String {
    if drafts.is_empty() {
        return text;
    }
    format!("{}\n\n{}", text.trim_end(), review::prompt(drafts))
}

/// What a task's agents are told about Stithy and the task (plugins add
/// theirs after it).
fn system_prompt(project: &Project, task: &Task, worktree: Option<&Worktree>) -> String {
    // Task worktrees often sit inside the main checkout, where a search finds
    // both copies of every file.
    let place = match worktree.filter(|w| !w.is_main) {
        Some(w) => format!(
            " Your working directory {} is the task's own git worktree{}: make every change there, with paths \
             inside it. The project's main checkout at {} is shared; don't change files in it.",
            w.path.display(),
            w.branch
                .as_deref()
                .map(|b| format!(" (branch {b})"))
                .unwrap_or_default(),
            project.path.display()
        ),
        None => String::new(),
    };
    format!(
        "You are running inside Stithy, a control plane for coding agents, working on task #{} “{}” of \
         project {}. Stithy's tools (named `stithy` / `stithy_*`) give you the task: `get_task` (details, state, \
         documents), `set_task_document` (save documents such as the plan, in Markdown), `add_task_note` (record \
         progress worth keeping), `add_task_output` (attach a test run's output, a screenshot or a file you made), `add_task_link` (link a pull request you opened), and `spawn_session` / `wait_for_session` to delegate \
         work to separate agent sessions. Use them when the task or the user asks for it. When you need the user to \
         decide something, ask with your question tool (AskUserQuestion, or Stithy's `ask_user` if you have no own) \
         and end your turn, rather than only asking in your reply: the questions then show on the task and its card, \
         and the answers come back to you as a message. If you can't do what you were asked, say so with \
         `report_failure` (and why) before ending your turn, rather than ending it as if it were done.{place}",
        task.number, task.title, project.name
    )
}

/// Whether a "Waiting longer than" is due at `now`, for a task that got
/// where it is at `entered` and that the node last fired for at `fired`.
fn timer_due(step: &Step, entered: i64, fired: Option<i64>, now: i64) -> bool {
    match step {
        Step::Waited { minutes } => fired.is_none_or(|f| f < entered) && now - entered >= i64::from(*minutes) * 60,
        _ => false,
    }
}

/// "Waiting longer than 2 h", "… 90 min", "… 3 days".
pub fn wait_label(minutes: u32) -> String {
    let span = match minutes {
        m if m >= 24 * 60 && m % (24 * 60) == 0 => match m / (24 * 60) {
            1 => "1 day".to_owned(),
            d => format!("{d} days"),
        },
        m if m >= 60 && m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{m} min"),
    };
    format!("Waiting longer than {span}")
}

/// A pull request's description when the step gives none.
/// What the committer wrote for the pull request, else the builder's summary.
const DEFAULT_PR_BODY: &str = "{{doc.pull_request}}";
const FALLBACK_PR_BODY: &str = "{{doc.summary}}";

/// Following "task entered" chains stops after this many moves in a row.
const MAX_ENTERED_CHAINS: usize = 8;

fn state_name(workflow: &Workflow, id: &str) -> String {
    workflow.state(id).map_or(id.to_owned(), |s| s.name.clone())
}

/// A place as "Review" or "Review · Look" (a state, or a stage of it).
fn place_name(workflow: &Workflow, key: &str) -> String {
    match key.split_once(':') {
        Some((state, stage)) => {
            let name = workflow
                .state(state)
                .and_then(|s| s.stages.iter().find(|st| st.id == stage))
                .map_or(stage.to_owned(), |st| st.name.clone());
            format!("{} · {name}", state_name(workflow, state))
        }
        None => state_name(workflow, key),
    }
}

fn error_text(e: &ServiceError) -> String {
    match e {
        ServiceError::Internal(e) => format!("{e:#}"),
        other => other.to_string(),
    }
}

/// A round with its line comments, as the task page shows it.
#[derive(Debug, serde::Serialize, TS)]
pub struct RoundView {
    #[serde(flatten)]
    pub round: TaskRound,
    pub comments: Vec<stithy_core::ReviewComment>,
}

/// What a step tells the chain: go on, or hand the task over to a state and stop.
enum Flow {
    Continue,
    /// To this state (and stage, else its first); the chain stops.
    HandOver(String, Option<String>),
    /// An `If`: yes or no.
    Went(Outcome),
    /// A command: what follows it goes on once it has ended.
    Waits,
}

/// Where a task is: its state, and its stage there.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    state: String,
    stage: Option<String>,
}

impl Place {
    fn of(task: &Task) -> Self {
        Self {
            state: task.state.clone(),
            stage: task.stage.clone(),
        }
    }
}

/// What a chain that moved the task passes on to the chains of the state it
/// entered: the button's input, the user's agent changes and the round it
/// recorded, so the work can start where it belongs.
/// A step that waited, and the run it is part of.
#[derive(Debug, Clone)]
pub(super) struct StepAt {
    pub run: FlowRunId,
    pub step: FlowStepId,
    pub node: String,
}

#[derive(Debug, Clone, Default)]
struct Carry {
    input: Option<String>,
    /// What the last step passed on (`{{output}}`); the input to begin with.
    output: Option<String>,
    agent: AgentOverride,
    round: Option<TaskRound>,
    /// A project owner moves the task anyway, past gates that refuse: the
    /// chain's first move only.
    past_gates: bool,
}

/// State of one chain run: the task as its steps change it.
struct Run<'a> {
    engine: &'a WorkflowEngine,
    project: &'a Project,
    task: Task,
    input: Option<String>,
    /// What the step before passed on, for `{{output}}`.
    output: Option<String>,
    /// The user's changes to the agents the chain starts.
    agent: AgentOverride,
    /// The user whose action runs the chain, if it was one.
    on_behalf: Option<UserId>,
    /// Who runs it: `user:<name>`, `agent:#<number>` or `workflow`.
    actor: &'a str,
    /// The round this chain recorded, for `{{round.*}}`.
    round: Option<TaskRound>,
    /// The workflow run this chain is part of, and the step running now.
    flow_run: FlowRunId,
    step: Option<FlowStepId>,
    /// Its first move goes past gates that refuse (an owner's Move anyway).
    past_gates: bool,
}

impl Run<'_> {
    async fn execute(&mut self, node: &Node) -> ServiceResult<Flow> {
        let inner = &self.engine.inner;
        let role = node.step.role();
        match &node.step {
            Step::EnsureWorktree { name, base } => {
                let name = match name {
                    Some(template) => Some(self.render(template).await?),
                    None => None,
                };
                let (task, _) = self
                    .engine
                    .ensure_task_worktree(&self.task, name, base.as_deref())
                    .await?;
                self.task = task;
            }
            Step::StartSession {
                harness,
                prompt,
                model,
                profile,
                mode,
                agent,
                role,
                follow_up,
                wait,
                leave_out,
            } => {
                let wait = wait.unwrap_or(false);
                // One with the role is still there: it carries on instead.
                if let Some(follow_up) = follow_up
                    && let Some(session) = self.latest_session(true, role.as_deref()).await?
                {
                    // It carries on in the step's mode, e.g. a planner that now builds.
                    if let Some(mode) = mode
                        .as_deref()
                        .and_then(|m| Some(inner.sessions.catalog().get(&session.harness)?.mode_for(m)?.to_owned()))
                        && session.permission_mode.as_deref() != Some(mode.as_str())
                        && let Err(e) = inner.sessions.set_permission_mode(&session, &mode).await
                    {
                        tracing::warn!(session = %session.id, "couldn't switch to {mode}: {e}");
                    }
                    // Its harness may wait on something of its own that carrying on
                    // answers (omp's plan review: approved, omp builds from its plan).
                    if !inner.sessions.follow_up(&session, None).await {
                        self.send(&session, follow_up).await?;
                    }
                    return self.awaiting(wait, session.id, node).await;
                }
                let files = self.files(prompt).await?;
                // The comments it hands over, as rendered now.
                let sent = self.pr_changes(prompt).await?;
                let drafts = self.own_drafts(prompt).await?;
                let prompt = with_drafts(self.render(prompt).await?, &drafts);
                let mut agent = self.agent.apply(
                    inner.sessions.catalog(),
                    harness,
                    model.as_ref(),
                    profile.as_ref(),
                    mode.as_ref(),
                    agent.as_ref(),
                    role.as_ref(),
                );
                agent.leave_out.clone_from(leave_out);
                let started = self
                    .engine
                    .start_session(&self.task, agent, Some(prompt), None, "workflow", self.on_behalf, files)
                    .await?;
                inner.prs.mark_sent(&self.task, &sent).await?;
                self.mark_drafts_sent(&drafts, started.id).await?;
                // Starting may have given the task a worktree.
                self.task = inner.tasks.get(self.task.id).await?;
                return self.awaiting(wait, started.id, node).await;
            }
            Step::SendPrompt { prompt, at_most, .. } => {
                let session = self.latest_session(true, role).await?.ok_or_else(|| {
                    ServiceError::Conflict(match role {
                        Some(role) => format!("the task has no running {role} session to send the prompt to"),
                        None => "the task has no running session to send the prompt to".into(),
                    })
                })?;
                if let Some(max) = at_most {
                    let mut sent = inner.sent.lock().expect("lock");
                    let count = sent.entry((session.id, node.id.clone())).or_default();
                    if *count >= *max {
                        return Ok(Flow::Continue);
                    }
                    *count += 1;
                }
                self.send(&session, prompt).await?;
            }
            Step::SetMode { mode, .. } => {
                let session = self
                    .latest_session(true, role)
                    .await?
                    .ok_or_else(|| ServiceError::Conflict("the task has no running session to switch".into()))?;
                let mode = inner
                    .sessions
                    .harness(&session.harness)?
                    .mode_for(mode)
                    .map(str::to_owned)
                    .ok_or_else(|| ServiceError::Invalid(format!("{} has no mode {mode}", session.harness)))?;
                inner.sessions.set_permission_mode(&session, &mode).await?;
            }
            Step::CaptureDocument { name, .. } => {
                let existing = inner.tasks.document(self.task.id, name, None).await?;
                // The agent already saved it (e.g. through `set_task_document`).
                if existing.is_some_and(|d| d.created_at >= self.task.state_entered_at) {
                    return Ok(Flow::Continue);
                }
                let Some(session) = self.latest_session(false, role).await? else {
                    return Ok(Flow::Continue);
                };
                let Some(text) = inner.sessions.last_message(session.id).await? else {
                    return Ok(Flow::Continue);
                };
                inner
                    .tasks
                    .set_document(
                        &self.task,
                        name,
                        &text,
                        &format!("agent:#{}", session.number),
                        Some(session.id),
                    )
                    .await?;
            }
            Step::StopSessions { .. } => {
                for session in inner.sessions.list_for_task(self.task.id).await? {
                    // "All agents" are the ones doing the work, not the assistant.
                    let picked = match role {
                        Some(r) => session.role.as_deref() == Some(r),
                        None => !session.is_task_assistant(),
                    };
                    if session.state.is_running() && picked {
                        inner.sessions.stop(&session).await?;
                    }
                }
            }
            Step::RecordRound {
                loop_name,
                verdict,
                limit,
                then,
                then_stage,
            } => {
                return self
                    .record_round(loop_name, *verdict, *limit, then.as_deref(), then_stage.as_deref())
                    .await;
            }
            Step::Commit { message } => {
                let message = match message {
                    Some(template) => self.render(template).await?,
                    None => self.task.title.clone(),
                };
                inner.prs.commit(self.project, &self.task, &message, self.actor).await?;
            }
            Step::Push { remote } => {
                let remote = remote
                    .as_deref()
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .unwrap_or("origin");
                inner.prs.push(self.project, &self.task, remote, self.actor).await?;
            }
            Step::OpenPullRequest {
                title,
                body,
                base,
                draft,
                command,
            } => {
                let title = match title {
                    Some(t) => self.render(t).await?,
                    None => self.task.title.clone(),
                };
                let body = match body {
                    Some(b) => self.render(b).await?,
                    // The committer's description (the builder's last summary may be
                    // about review threads), else that summary, else what the task asks for.
                    None => match self.render(DEFAULT_PR_BODY).await? {
                        b if !b.trim().is_empty() => b,
                        _ => match self.render(FALLBACK_PR_BODY).await? {
                            b if b.trim().is_empty() => self.task.description.clone(),
                            b => b,
                        },
                    },
                };
                let author = match command {
                    Some(command) => {
                        let workflow = inner.tasks.task_workflow(&self.task).await?;
                        inner.tasks.command_author(workflow.id, &node.id, command).await?
                    }
                    None => None,
                };
                let request = OpenRequest {
                    title: title.trim().to_owned(),
                    body: body.trim().to_owned(),
                    base: base.clone(),
                    draft: *draft,
                    command: command.clone(),
                    author,
                };
                self.task = inner.prs.open(self.project, &self.task, request, self.actor).await?;
            }
            Step::PostReplies => {
                inner.prs.post_replies(self.project, &self.task, self.actor).await?;
                // "Only reply" with comments still set to change the code: they'd wait unseen
                // in "open", where no button decides them. Back to the comments, saying why.
                let waiting = inner.prs.waiting_for_change(self.task.id).await?;
                if waiting > 0 && self.task.stage.as_deref() != Some("comments") {
                    let workflow = inner.tasks.task_workflow(&self.task).await?;
                    let has_comments = workflow
                        .workflow
                        .state(&self.task.state)
                        .is_some_and(|s| s.stages.iter().any(|st| st.id == "comments"));
                    if has_comments {
                        let text = format!(
                            "{} still set to “Change code”: choose “Only reply” or “Skip” for {}, or change the code.",
                            if waiting == 1 {
                                "1 comment is".to_owned()
                            } else {
                                format!("{waiting} comments are")
                            },
                            if waiting == 1 { "it" } else { "them" },
                        );
                        inner
                            .tasks
                            .log(&self.task, TaskEventKind::Note, text, "workflow", None)
                            .await?;
                        return Ok(Flow::HandOver(self.task.state.clone(), Some("comments".into())));
                    }
                }
            }
            Step::SetTicketStatus { status } => {
                let status = self.render(status).await?;
                let imports = inner.prs.imports();
                if imports
                    .set_ticket_status(self.project, &self.task, &status, self.actor)
                    .await?
                {
                    self.task = inner.tasks.get(self.task.id).await?;
                }
            }
            Step::RunCommand {
                command,
                timeout_minutes,
                ..
            } => {
                self.engine
                    .start_command(
                        self.project,
                        &self.task,
                        self.command_step(node)?,
                        command_name(node),
                        command,
                        *timeout_minutes,
                        self.input.as_deref(),
                        self.output.as_deref(),
                    )
                    .await?;
                return Ok(Flow::Waits);
            }
            Step::DecideByScript {
                command,
                timeout_minutes,
                ..
            } => {
                self.engine
                    .start_command(
                        self.project,
                        &self.task,
                        self.command_step(node)?,
                        command_name(node),
                        command,
                        *timeout_minutes,
                        self.input.as_deref(),
                        self.output.as_deref(),
                    )
                    .await?;
                return Ok(Flow::Waits);
            }
            Step::Decide {
                prompt,
                choices,
                harness,
                model,
                profile,
                agent,
            } => {
                let files = self.files(prompt).await?;
                let prompt = decide_prompt(&self.render(prompt).await?, choices, self.task.branch.as_deref());
                // A person's agent changes are for the agents doing the work, not the decider.
                let agent = AgentOverride::default().apply(
                    inner.sessions.catalog(),
                    harness,
                    model.as_ref(),
                    profile.as_ref(),
                    Some(&"plan".to_owned()),
                    agent.as_ref(),
                    Some(&DECIDER_ROLE.to_owned()),
                );
                let started = self
                    .engine
                    .start_session(&self.task, agent, Some(prompt), None, "workflow", self.on_behalf, files)
                    .await?;
                self.task = inner.tasks.get(self.task.id).await?;
                return self.awaiting(true, started.id, node).await;
            }
            Step::If { value, test, pattern } => {
                let text = self.render(value).await?;
                let held = passes(*test, pattern, &text).map_err(ServiceError::Invalid)?;
                return Ok(Flow::Went(if held { Outcome::Yes } else { Outcome::No }));
            }
            Step::Plugin(step) => {
                let plugins = self.engine.plugins().map_err(ServiceError::Invalid)?;
                let values = self.engine.gate_values(self.project, &self.task).await?;
                let mut values = values;
                values.insert("input".into(), self.input.clone().unwrap_or_default());
                if let Some(output) = &self.output {
                    values.insert("output".into(), output.clone());
                }
                let call = super::plugins::Call {
                    project: self.project,
                    input: self.input.as_deref().unwrap_or_default(),
                    output: self.output.as_deref(),
                    values: &values,
                    person: None,
                };
                let (_, output) = plugins.run_step(step, call).await.map_err(ServiceError::Invalid)?;
                self.output = output;
                self.task = inner.tasks.get(self.task.id).await?;
            }
            // Triggers start chains and moves are the engine's; neither runs here.
            Step::Button { .. }
            | Step::Entered { .. }
            | Step::AgentFinished { .. }
            | Step::AgentFailed { .. }
            | Step::AgentWaiting { .. }
            | Step::SessionExited { .. }
            | Step::SpawnedDone
            | Step::IssueClosed
            | Step::IssueCommented
            | Step::PullRequest { .. }
            | Step::Branch { .. }
            | Step::Waited { .. }
            | Step::SetStage { .. }
            | Step::MoveTo { .. }
            // Gates are asked before a move, never run in a chain.
            | Step::ChecksPassed { .. }
            | Step::Require { .. } => {}
            // An automation's kinds: saving a workflow refuses them.
            Step::Schedule { .. }
            | Step::Issue { .. }
            | Step::Manual { .. }
            | Step::Checks { .. }
            | Step::Finished { .. }
            | Step::Tag { .. }
            | Step::Webhook
            | Step::BranchPushed { .. }
            | Step::CreateTask { .. }
            | Step::AskAssistant { .. } => {
                return Err(ServiceError::Invalid(format!(
                    "“{}” can't run in a workflow",
                    node.step.describe()
                )));
            }
        }
        Ok(Flow::Continue)
    }

    /// Records a reviewer's verdict as the next round, with `{{input}}` as its
    /// review and the reviewer's line comments since the last round.
    async fn record_round(
        &mut self,
        loop_name: &str,
        verdict: Verdict,
        limit: Option<u32>,
        then: Option<&str>,
        then_stage: Option<&str>,
    ) -> ServiceResult<Flow> {
        let inner = &self.engine.inner;
        let earlier: Vec<_> = inner
            .store
            .rounds()
            .list_for_task(self.task.id)
            .await?
            .into_iter()
            .filter(|r| r.loop_name == loop_name)
            .collect();
        let (series, number) = match earlier.last() {
            Some(last) if last.ends_series() => (last.series + 1, 1),
            Some(last) => (last.series, last.number + 1),
            None => (1, 1),
        };
        // The reviewer: the agent that pressed the button, else the newest reviewer.
        let pressed_by = match self.actor.strip_prefix("agent:#").and_then(|n| n.parse::<i64>().ok()) {
            Some(number) => inner
                .sessions
                .list_for_task(self.task.id)
                .await?
                .into_iter()
                .find(|s| s.number == number && !s.is_task_assistant()),
            None => None,
        };
        let reviewer = match pressed_by {
            Some(session) => Some(session),
            None => self.latest_session(false, Some("reviewer")).await?,
        };
        let builder = self.latest_session(false, Some("builder")).await?;
        let summary = inner.tasks.document(self.task.id, "summary", None).await?;
        let handed_over =
            verdict == Verdict::Changes && limit.is_some_and(|l| number >= i64::from(l)) && then.is_some();
        let now = now_unix();
        let round = TaskRound {
            id: RoundId::new(),
            task_id: self.task.id,
            loop_name: loop_name.to_owned(),
            series,
            number,
            verdict,
            review: self.input.clone().unwrap_or_default(),
            reviewer_session_id: reviewer.as_ref().map(|s| s.id),
            builder_session_id: builder.as_ref().map(|s| s.id),
            summary_version: summary.map(|d| d.version),
            limit: limit.map(i64::from),
            handed_over,
            started_at: reviewer.as_ref().map_or(now, |s| s.created_at),
            ended_at: now,
        };
        inner.store.rounds().create(&round).await?;
        let comments = match &reviewer {
            Some(r) => inner.store.reviews().claim_for_round(r.id, round.id).await?.len(),
            None => 0,
        };
        let of = limit.map(|l| format!(" of {l}")).unwrap_or_default();
        let outcome = match verdict {
            Verdict::Changes => "changes requested",
            Verdict::Approved => "approved",
        };
        let notes = match comments {
            0 => String::new(),
            1 => ", 1 line comment".into(),
            n => format!(", {n} line comments"),
        };
        let name = capitalize(loop_name);
        inner
            .tasks
            .log(
                &self.task,
                TaskEventKind::Transition,
                format!("{name} round {number}{of}: {outcome}{notes}"),
                self.actor,
                reviewer.as_ref().map(|s| s.id),
            )
            .await?;
        inner.bus.publish(Event::TaskRounds {
            project_id: self.task.project_id,
            task_id: self.task.id,
            limit_reached: handed_over,
        });
        self.round = Some(round);
        match (handed_over, then) {
            (true, Some(then)) => {
                inner
                    .tasks
                    .log(
                        &self.task,
                        TaskEventKind::Transition,
                        format!("Round limit reached ({number}{of}): the reviewer still wants changes, so a person takes over"),
                        self.actor,
                        None,
                    )
                    .await?;
                Ok(Flow::HandOver(then.to_owned(), then_stage.map(str::to_owned)))
            }
            _ => Ok(Flow::Continue),
        }
    }

    /// The round's line comments, and before them the reviewers' open ones the
    /// builder never got (those of a round that went to your review at the
    /// round limit): what goes to the builder with the round.
    async fn round_comments(&self, round: &TaskRound) -> ServiceResult<Vec<stithy_core::ReviewComment>> {
        let mut comments: Vec<_> = self
            .engine
            .open_reviewer_threads(&self.task)
            .await?
            .into_iter()
            .filter(|c| c.sent_at.is_none() && c.round_id != Some(round.id))
            .collect();
        comments.extend(self.engine.inner.store.reviews().list_for_round(round.id).await?);
        Ok(comments)
    }

    /// Sends `prompt` (a template) to a running session of the task.
    async fn send(&self, session: &AgentSession, prompt: &str) -> ServiceResult<()> {
        let inner = &self.engine.inner;
        if let (Some(user), Some(_)) = (self.on_behalf, &self.input) {
            // The user's input is typed into the agent, as its account.
            inner.sessions.may_type_by_id(user, session).await?;
        }
        let files = self.files(prompt).await?;
        let (files, held) = super::sessions::readable_files(files, inner.labels.max_label(session.model.as_deref()));
        let sent = self.pr_changes(prompt).await?;
        let drafts = self.own_drafts(prompt).await?;
        let mut text = with_drafts(self.render(prompt).await?, &drafts);
        if let Some(h) = held {
            text = format!("{text}\n\n{h}");
        }
        inner.sessions.send_prompt_with(session, &text, true, &files).await?;
        inner.prs.mark_sent(&self.task, &sent).await?;
        self.mark_drafts_sent(&drafts, session.id).await?;
        if prompt.contains("round.comments")
            && let Some(round) = &self.round
        {
            let ids: Vec<_> = self.round_comments(round).await?.into_iter().map(|c| c.id).collect();
            inner.store.reviews().mark_sent(&ids, session.id, now_unix()).await?;
        }
        Ok(())
    }

    /// The line comments the person pressing the button wrote and hasn't sent:
    /// they go along with a prompt that carries their words (`{{input}}`), as
    /// "Send to agent" would send them. An agent's own comments go with its
    /// review round instead.
    async fn own_drafts(&self, template: &str) -> ServiceResult<Vec<stithy_core::ReviewComment>> {
        let (Some(user), Some(worktree)) = (self.on_behalf, self.task.worktree_id) else {
            return Ok(Vec::new());
        };
        if !template.contains("input") {
            return Ok(Vec::new());
        }
        Ok(self
            .engine
            .inner
            .store
            .reviews()
            .list_for_worktree(worktree)
            .await?
            .into_iter()
            .filter(|c| c.sent_at.is_none() && c.author_session_id.is_none() && c.author_id == user)
            .collect())
    }

    async fn mark_drafts_sent(&self, drafts: &[stithy_core::ReviewComment], session: SessionId) -> ServiceResult<()> {
        if drafts.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = drafts.iter().map(|c| c.id).collect();
        let inner = &self.engine.inner;
        inner.store.reviews().mark_sent(&ids, session, now_unix()).await?;
        if let Some(worktree_id) = self.task.worktree_id {
            inner.bus.publish(Event::ReviewCommentsChanged {
                project_id: self.task.project_id,
                worktree_id,
            });
        }
        Ok(())
    }

    /// The task's newest non-spawned session, with the role if given (without
    /// one, not the assistant).
    /// Waits for the agent's turn when the step says so (what follows goes on
    /// then), else goes on now.
    /// Ends the step running now.
    async fn end_step(&self, outcome: &Outcome, error: Option<&str>) -> ServiceResult<()> {
        if let Some(step) = self.step {
            self.engine
                .inner
                .store
                .flow_runs()
                .end_step(step, outcome.as_str(), self.output.as_deref(), error, now_unix())
                .await?;
        }
        Ok(())
    }

    /// The step waits for the agent's turn: its session ends it.
    async fn awaiting(&self, wait: bool, session: SessionId, _node: &Node) -> ServiceResult<Flow> {
        if !wait {
            return Ok(Flow::Continue);
        }
        if let Some(step) = self.step {
            self.engine
                .inner
                .store
                .flow_runs()
                .set_step_session(step, session)
                .await?;
        }
        Ok(Flow::Waits)
    }

    /// Where a command's end goes on.
    fn command_step(&self, node: &Node) -> ServiceResult<StepAt> {
        let step = self
            .step
            .ok_or_else(|| ServiceError::Internal(anyhow::anyhow!("a command started outside a step")))?;
        Ok(StepAt {
            run: self.flow_run,
            step,
            node: node.id.clone(),
        })
    }

    async fn latest_session(&self, running_only: bool, role: Option<&str>) -> ServiceResult<Option<AgentSession>> {
        let sessions = self.engine.inner.sessions.list_for_task(self.task.id).await?;
        Ok(sessions
            .into_iter()
            .filter(|s| s.relation != Relation::Spawned && (!running_only || s.state.is_running()))
            .filter(|s| match role {
                Some(r) => s.role.as_deref() == Some(r),
                None => !s.is_task_assistant() && !s.is_decider(),
            })
            .max_by_key(|s| s.number))
    }

    /// The pull request comments a prompt hands to the builder (`{{pr.comments}}`).
    async fn pr_changes(&self, template: &str) -> ServiceResult<Vec<stithy_core::PrCommentId>> {
        if !template.contains("pr.comments") {
            return Ok(Vec::new());
        }
        Ok(self.engine.inner.prs.changes_prompt(self.task.id).await?.1)
    }

    /// The task's files, when the template asks for them with `{{task.attachments}}`
    /// (which itself renders as nothing: the files are sent along).
    async fn files(&self, template: &str) -> ServiceResult<Vec<Attachment>> {
        if !template.contains("task.attachments") {
            return Ok(Vec::new());
        }
        self.engine.inner.uploads.task_attachments(self.task.id).await
    }

    async fn render(&self, template: &str) -> ServiceResult<String> {
        let inner = &self.engine.inner;
        let zone = inner.zone.read().expect("zone").clone();
        let mut values = super::flows::FlowVars {
            input: self.input.as_deref().unwrap_or_default(),
            output: self.output.as_deref(),
            project: self.project,
            task: Some(&self.task),
            zone: &zone,
        }
        .values();
        if template.contains("doc.") {
            for doc in inner.tasks.documents(self.task.id).await? {
                values.insert(format!("doc.{}", doc.name), doc.content);
            }
        }
        if template.contains("task.feedback") {
            let mut feedback = people_feedback(&inner.tasks.events(self.task.id).await?);
            let handed = inner.prs.handed_prompt(self.task.id).await?;
            if !handed.is_empty() {
                if !feedback.is_empty() {
                    feedback.push_str("\n\n");
                }
                feedback.push_str(
                    "Reviewers of the pull request asked for these changes, and the user chose to have them made; \
                     they are part of the task:\n\n",
                );
                feedback.push_str(handed.trim_end());
            }
            values.insert("task.feedback".into(), feedback);
        }
        if template.contains("session.last_message")
            && let Some(session) = self.latest_session(false, None).await?
            && let Some(text) = inner.sessions.last_message(session.id).await?
        {
            values.insert("session.last_message".into(), text);
        }
        if template.contains("pr.") {
            values.extend(PullRequestService::link_values(&self.task));
            if template.contains("pr.comments") {
                values.insert("pr.comments".into(), inner.prs.changes_prompt(self.task.id).await?.0);
            }
            if template.contains("pr.new_comments") {
                values.insert(
                    "pr.new_comments".into(),
                    inner.prs.unassessed_prompt(self.task.id).await?,
                );
            }
        }
        if template.contains("round.") {
            let rounds = inner.store.rounds().list_for_task(self.task.id).await?;
            // This chain's round, else the latest one.
            let current = self.round.clone().or_else(|| rounds.last().cloned());
            if let Some(round) = &current {
                let comments = self.round_comments(round).await?;
                values.insert("round.number".into(), round.number.to_string());
                values.insert("round.limit".into(), round.limit.map_or("–".into(), |l| l.to_string()));
                values.insert("round.review".into(), round.review.clone());
                values.insert(
                    "round.comments".into(),
                    if comments.is_empty() {
                        String::new()
                    } else {
                        review::prompt(&comments)
                    },
                );
            }
            // For the next reviewer: the latest round, unless it ended its series.
            let previous = rounds.last().filter(|r| !r.ends_series());
            let text = match previous {
                Some(round) => previous_round(round, &inner.store.reviews().list_for_round(round.id).await?),
                None => String::new(),
            };
            values.insert("round.previous".into(), text);
        }
        Ok(render_template(template, |key| values.get(key).cloned()))
    }
}

/// What people asked for with the workflow's buttons ("Request changes" and
/// its text), oldest first: part of the task now, for a reviewer to judge by.
fn people_feedback(events: &[TaskEvent]) -> String {
    let asked: Vec<String> = events
        .iter()
        .filter(|e| e.kind == TaskEventKind::Transition && e.actor.starts_with("user:"))
        .filter_map(|e| e.message.split_once("\n\n").map(|(_, text)| text.trim()))
        .filter(|text| !text.is_empty())
        .map(|text| format!("- {}", text.replace('\n', "\n  ")))
        .collect();
    if asked.is_empty() {
        return String::new();
    }
    format!(
        "Since the task was written, the user asked for this too; it is part of the task:\n{}",
        asked.join("\n")
    )
}

/// The previous round for a fresh reviewer: what was asked, and which
/// commented lines changed since (probably addressed) and which didn't.
fn previous_round(round: &TaskRound, comments: &[stithy_core::ReviewComment]) -> String {
    let mut out = format!(
        "This is a re-review: in round {} the reviewer asked for changes.\n\nThat review:\n{}\n",
        round.number,
        round.review.trim()
    );
    if !comments.is_empty() {
        out.push_str("\nIts line comments (threads), what the builder answered, and whether the code there changed:\n");
        for c in comments {
            let lines = match c.end_line {
                Some(end) => format!("{}-{end}", c.line),
                None => c.line.to_string(),
            };
            let status = match (c.is_open(), c.answer()) {
                (false, _) => "resolved".to_owned(),
                (true, Some(kind)) => format!("open, answered: {}", kind.label()),
                (true, None) => "open, not answered".to_owned(),
            };
            let code = if c.code_changed_at.is_some() {
                "code changed since"
            } else {
                "code not changed"
            };
            out.push_str(&format!(
                "- [comment {}] {}:{lines} [{status}; {code}]: {}\n",
                c.id,
                c.path,
                c.body.lines().next().unwrap_or_default()
            ));
            for r in c
                .replies
                .iter()
                .filter(|r| r.author_session_id.is_some() || r.kind.is_some())
            {
                out.push_str(&format!("    reply: {}\n", r.body.lines().next().unwrap_or_default()));
            }
        }
        out.push_str(
            "\nResolve each thread that was dealt with (resolve_review_comment), answer questions with \
             reply_to_review_comment, and leave the rest open. You can only approve once all your threads are \
             resolved; otherwise request changes.",
        );
    }
    out.push_str("\nCheck that these were addressed, then review the rest as usual.");
    out
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    use serde_json::json;
    use stithy_core::{
        CommandRunState, Key, PressedBy, TerminalAttachment, TerminalHost, User, UserId, Username, Workflow,
    };
    use stithy_store::Store;

    use super::*;
    use crate::services::EventBus;

    #[tokio::test]
    async fn agent_overrides() {
        let catalog = crate::testing::shipped_harnesses().await.catalog().clone();
        let (model, profile, mode) = (
            Some("sonnet".to_owned()),
            Some("Careful".to_owned()),
            Some("plan".to_owned()),
        );
        let start = |o: AgentOverride| {
            o.apply(
                &catalog,
                &stithy_core::HarnessId::CLAUDE,
                model.as_ref(),
                profile.as_ref(),
                mode.as_ref(),
                Some(&"code-reviewer".to_owned()),
                None,
            )
        };

        let same = start(AgentOverride::default());
        assert_eq!(
            (&same.harness, same.model.as_deref(), same.profile.as_deref()),
            (&stithy_core::HarnessId::CLAUDE, Some("sonnet"), Some("Careful"))
        );
        assert_eq!(same.permission_mode.as_deref(), Some("plan"));

        let haiku = start(AgentOverride {
            model: Some("haiku".into()),
            mode: Some(" ".into()),
            ..Default::default()
        });
        assert_eq!(
            (haiku.model.as_deref(), haiku.profile.as_deref()),
            (Some("haiku"), Some("Careful"))
        );
        assert_eq!(haiku.permission_mode.as_deref(), Some("plan"));

        // Another harness: the step's model and profile don't fit it; the mode maps.
        let pi = start(AgentOverride {
            harness: Some(stithy_core::HarnessId::PI),
            ..Default::default()
        });
        assert_eq!(
            (pi.harness, pi.model, pi.profile, pi.agent),
            (stithy_core::HarnessId::PI, None, None, None)
        );
        assert_eq!(pi.permission_mode.as_deref(), Some("plan"));

        // The step's library agent stays, or is replaced, or dropped with an empty choice.
        assert_eq!(same.agent.as_deref(), Some("code-reviewer"));
        let other = start(AgentOverride {
            agent: Some("builder".into()),
            ..Default::default()
        });
        assert_eq!(other.agent.as_deref(), Some("builder"));
        let none = start(AgentOverride {
            agent: Some(String::new()),
            ..Default::default()
        });
        assert_eq!(none.agent, None);
    }

    /// Records what the engine asks of the terminal host.
    #[derive(Default)]
    pub(crate) struct FakeHost {
        pub(crate) created: StdMutex<Vec<(String, Vec<String>)>>,
        pub(crate) sent: StdMutex<Vec<String>>,
        killed: StdMutex<Vec<String>>,
        /// Shift+Tab presses, cycling Claude Code's modes from manual.
        mode_presses: StdMutex<usize>,
        /// What every terminal shows instead of Claude Code's input, when set.
        screen: StdMutex<Option<String>>,
    }

    #[async_trait::async_trait]
    impl TerminalHost for FakeHost {
        fn kind(&self) -> &'static str {
            "fake"
        }
        async fn version(&self) -> anyhow::Result<String> {
            Ok("fake 1".into())
        }
        async fn create(&self, name: &str, _: &Path, argv: &[String], _: &[(String, String)]) -> anyhow::Result<()> {
            self.created.lock().unwrap().push((name.to_owned(), argv.to_vec()));
            Ok(())
        }
        async fn exists(&self, name: &str) -> anyhow::Result<bool> {
            Ok(!self.killed.lock().unwrap().iter().any(|k| k == name))
        }
        async fn list(&self) -> anyhow::Result<Vec<String>> {
            Ok(self.created.lock().unwrap().iter().map(|(n, _)| n.clone()).collect())
        }
        async fn kill(&self, name: &str) -> anyhow::Result<()> {
            self.killed.lock().unwrap().push(name.to_owned());
            Ok(())
        }
        async fn send_text(&self, _: &str, text: &str, _: bool) -> anyhow::Result<()> {
            self.sent.lock().unwrap().push(text.to_owned());
            Ok(())
        }
        async fn send_key(&self, _: &str, key: Key) -> anyhow::Result<()> {
            if key == Key::BackTab {
                *self.mode_presses.lock().unwrap() += 1;
            }
            Ok(())
        }
        async fn capture(&self, _: &str) -> anyhow::Result<String> {
            if let Some(screen) = self.screen.lock().unwrap().clone() {
                return Ok(screen);
            }
            // Claude Code's line below the input box.
            let modes = ["manual mode on", "accept edits on", "plan mode on", "auto mode on"];
            let mode = modes[*self.mode_presses.lock().unwrap() % modes.len()];
            Ok(format!("❯ \n────\n  ⏸ {mode} (shift+tab to cycle)\n"))
        }
        fn attach(&self, _: &str, _: u16, _: u16) -> anyhow::Result<Box<dyn TerminalAttachment>> {
            anyhow::bail!("not supported")
        }
        async fn attach_argv(&self, name: &str) -> anyhow::Result<Vec<String>> {
            Ok(vec![name.to_owned()])
        }
    }

    async fn git_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &[
                "-c",
                "user.email=t@e",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "init",
            ],
        ] {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .status()
                .unwrap();
            assert!(ok.success());
        }
        dir
    }

    #[tokio::test]
    async fn several_workflows_each_hold_their_own_tasks() {
        let h = setup().await;
        let dev = h.tasks.default_workflow(h.project.id).await.unwrap();
        let mut planning = Workflow::simple();
        planning.name = "Planning".into();
        let planning = h.tasks.add_workflow(&h.project, &planning, None).await.unwrap();
        assert!(!planning.is_default);
        // Names are unique within the project.
        assert!(
            h.tasks
                .add_workflow(&h.project, &planning.workflow, None)
                .await
                .is_err()
        );

        // Made without choosing: the default, and kept when the default changes.
        let a = h.tasks.create(&h.project, "A", "", &[], None, "t").await.unwrap();
        assert_eq!(a.workflow_id, Some(dev.id));
        let b = h
            .tasks
            .create(&h.project, "B", "", &[], Some(planning.id), "t")
            .await
            .unwrap();
        assert_eq!(h.tasks.task_workflow(&b).await.unwrap().id, planning.id);

        // A task from before workflows were several follows the default until it changes.
        h.store.workflows().assign(a.id, None, 1).await.unwrap();
        h.tasks.set_default_workflow(&h.project, planning.id).await.unwrap();
        let a = h.tasks.get(a.id).await.unwrap();
        assert_eq!(a.workflow_id, Some(dev.id));

        // Switching: to the other's first state, logged.
        let second = dev.workflow.states[1].id.clone();
        h.store.tasks().set_state(a.id, &second, None, None, 2).await.unwrap();
        let moved = h.tasks.get(a.id).await.unwrap();
        let switched = h.tasks.switch_workflow(&moved, planning.id, "t").await.unwrap();
        assert_eq!(switched.workflow_id, Some(planning.id));
        assert_eq!(switched.state, planning.workflow.initial);
        let events = h.tasks.events(a.id).await.unwrap();
        assert!(
            events
                .iter()
                .any(|e| e.message.starts_with("Switched to the Planning workflow"))
        );

        // The default can't go; another can, its tasks moving to where they're told.
        assert!(
            h.tasks
                .delete_workflow(&h.project, planning.id, dev.id, "t")
                .await
                .is_err()
        );
        h.tasks.set_default_workflow(&h.project, dev.id).await.unwrap();
        h.tasks
            .delete_workflow(&h.project, planning.id, dev.id, "t")
            .await
            .unwrap();
        assert_eq!(h.tasks.workflows(h.project.id).await.unwrap().len(), 1);
        for id in [a.id, b.id] {
            let t = h.tasks.get(id).await.unwrap();
            assert_eq!(t.workflow_id, Some(dev.id));
            assert_eq!(t.state, dev.workflow.initial);
        }
    }

    pub(crate) struct HarnessId {
        pub(crate) engine: WorkflowEngine,
        pub(crate) tasks: TaskService,
        pub(crate) sessions: SessionManager,
        pub(crate) store: Store,
        pub(crate) bus: EventBus,
        pub(crate) host: Arc<FakeHost>,
        pub(crate) user: User,
        pub(crate) project: Project,
        pub(crate) imports: super::super::ImportService,
        _repo: tempfile::TempDir,
    }

    pub(crate) async fn setup() -> HarnessId {
        let store = stithy_store::testing::store().await;
        let user = store
            .users()
            .create(&Username::parse("u").unwrap(), "h", true)
            .await
            .unwrap();
        let bus = EventBus::new();
        let host = Arc::new(FakeHost::default());
        let harnesses = crate::testing::shipped_harnesses().await;
        let local = crate::runner::LocalRunner::new(
            host.clone(),
            "/bin/stithyd".into(),
            std::env::temp_dir().join("stithy-assets"),
        );
        let sessions = SessionManager::new(
            store.clone(),
            bus.clone(),
            Arc::new(crate::runner::Runners::new(Arc::new(crate::runner::Everyone(
                Arc::new(local),
                user.id,
            )))),
            harnesses,
            "http://127.0.0.1:1/api".into(),
        );
        // The tests play the agents' hooks.
        sessions.terminals_by_default();
        let projects = ProjectService::new(store.clone(), bus.clone(), Vec::new());
        let tasks = TaskService::new(store.clone(), bus.clone());
        let data = tempfile::tempdir().unwrap().keep();
        let uploads = UploadService::new(store.clone(), &data).unwrap();
        let secrets = super::super::SecretBox::open(&data.join("secret.key")).unwrap();
        let imports = super::super::ImportService::new(store.clone(), bus.clone(), tasks.clone(), secrets)
            .unwrap()
            .with_trackers(crate::testing::shipped_trackers());
        let prs = PullRequestService::new(
            store.clone(),
            bus.clone(),
            tasks.clone(),
            sessions.clone(),
            projects.clone(),
            imports.clone(),
        );
        let engine = WorkflowEngine::new(
            tasks.clone(),
            sessions.clone(),
            projects.clone(),
            uploads,
            prs,
            store.clone(),
            bus.clone(),
        );
        engine.spawn();
        engine.spawn_issue_listener(&imports);
        let repo = git_repo().await;
        let project = projects.add(&user, repo.path()).await.unwrap();
        HarnessId {
            engine,
            tasks,
            sessions,
            store,
            bus,
            host,
            user,
            project,
            imports,
            _repo: repo,
        }
    }

    impl HarnessId {
        /// Sends a hook event as the session's harness would; the questions it took over.
        pub(crate) async fn hook(
            &self,
            session: &AgentSession,
            payload: serde_json::Value,
        ) -> Option<(AgentSession, Vec<stithy_core::Question>)> {
            let token = self.store.sessions().hook_token(session.id).await.unwrap().unwrap();
            let (session, asks) = self.sessions.handle_hook(session.id, &token, &payload).await.unwrap();
            asks.map(|questions| (session, questions))
        }

        /// Waits for the task to be in `state`, or `state:stage`.
        pub(crate) async fn wait_for_state(&self, task: TaskId, state: &str) -> Task {
            for _ in 0..100 {
                let t = self.tasks.get(task).await.unwrap();
                let place = stithy_core::place_key(&t.state, t.stage.as_deref());
                if t.state == state || place == state {
                    // The state's own chains run right after the move, under the task's lock.
                    let lock = self.engine.lock(task);
                    let _done = lock.lock().await;
                    return self.tasks.get(task).await.unwrap();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let t = self.tasks.get(task).await.unwrap();
            panic!("task never reached {state}: {:?} {:?}", t.state, t.stage);
        }

        /// One agent turn: prompt submitted, then Stop with a final message.
        pub(crate) async fn agent_turn(&self, session: &AgentSession, answer: &str) {
            self.hook(
                session,
                json!({"hook_event_name": "UserPromptSubmit", "session_id": "h"}),
            )
            .await;
            self.hook(
                session,
                json!({"hook_event_name": "Stop", "last_assistant_message": answer}),
            )
            .await;
        }
    }

    #[tokio::test]
    async fn task_worktrees() {
        let h = setup().await;
        let project = &h.project;
        let main = h.engine.inner.projects.worktree_list(project).await.unwrap()[0].clone();
        let a = h.tasks.create(project, "Add login", "", &[], None, "t").await.unwrap();
        let b = h.tasks.create(project, "Fix logout", "", &[], None, "t").await.unwrap();

        // Reusing a worktree checks out the task's own branch in it.
        let a = h
            .engine
            .set_task_worktree(
                a.id,
                WorktreeChoice::Existing {
                    worktree_id: main.id,
                    branch: None,
                },
                "t",
            )
            .await
            .unwrap();
        assert_eq!(a.worktree_id, Some(main.id));
        assert_eq!(a.branch.as_deref(), Some("task-1-add-login"));
        let status = stithy_git::status(&main.path).await.unwrap();
        assert_eq!(status.branch.as_deref(), Some("task-1-add-login"));

        // Another task can't take it while task 1 holds it.
        let err = h
            .engine
            .set_task_worktree(
                b.id,
                WorktreeChoice::Existing {
                    worktree_id: main.id,
                    branch: None,
                },
                "t",
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::Conflict(_)), "{err:?}");

        // A worktree with uncommitted work can't be reused.
        let ws = h.engine.inner.projects.worktree_list(project).await.unwrap()[0].clone();
        assert_eq!(ws.id, main.id);
        std::fs::write(main.path.join("scratch.txt"), "x").unwrap();
        h.tasks.move_to(&a, "done", None, "t").await.unwrap();
        let err = h
            .engine
            .set_task_worktree(
                b.id,
                WorktreeChoice::Existing {
                    worktree_id: main.id,
                    branch: None,
                },
                "t",
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ServiceError::Conflict(m) if m.contains("uncommitted")),
            "{err:?}"
        );
        std::fs::remove_file(main.path.join("scratch.txt")).unwrap();

        // Without a choice, starting work creates a new worktree on a custom branch.
        h.engine
            .set_task_worktree(
                b.id,
                WorktreeChoice::New {
                    branch: Some("fix/logout".into()),
                },
                "t",
            )
            .await
            .unwrap();
        let session = h
            .engine
            .start_session(
                &b,
                AgentChoice {
                    harness: stithy_core::HarnessId::CLAUDE,
                    model: None,
                    profile: None,
                    permission_mode: None,
                    agent: None,
                    role: None,
                    leave_out: Vec::new(),
                },
                None,
                None,
                "t",
                None,
                Vec::new(),
            )
            .await
            .unwrap();
        let b = h.tasks.get(b.id).await.unwrap();
        let wt = h
            .engine
            .inner
            .projects
            .get_worktree(project, b.worktree_id.unwrap())
            .await
            .unwrap();
        assert_eq!(session.worktree_id, wt.id);
        assert_eq!(
            (wt.name.as_str(), wt.branch.as_deref()),
            ("task-2-fix-logout", Some("fix/logout"))
        );

        // Changing the worktree of a task with a running session is refused.
        let err = h
            .engine
            .set_task_worktree(b.id, WorktreeChoice::New { branch: None }, "t")
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::Conflict(_)), "{err:?}");
    }

    #[tokio::test]
    async fn an_agent_that_dies_leaves_its_exit_code_and_last_output() {
        let h = setup().await;
        h.tasks
            .set_default_definition(&h.project, &Workflow::plan_build_review(), "test")
            .await
            .unwrap();
        let task = h.tasks.create(&h.project, "Task", "", &[], None, "test").await.unwrap();
        h.engine
            .press(task.id, "start", None, None, "u", Origin::User)
            .await
            .unwrap();
        let session = h.sessions.list_for_task(task.id).await.unwrap().pop().unwrap();
        // The agent runs in the wrapper that reports how it ends.
        let argv = h.host.created.lock().unwrap()[0].1.clone();
        assert_eq!(argv[..2], ["sh".to_owned(), "-c".to_owned()]);
        assert!(argv[2].contains("The agent exited with code"), "{argv:?}");

        // Running: reconciling leaves it be.
        h.sessions.reconcile().await.unwrap();
        assert_ne!(h.sessions.get(session.id).await.unwrap().state, SessionState::Exited);

        *h.host.screen.lock().unwrap() =
            Some("Starting…\nError: ANTHROPIC_API_KEY is not set\n\n⏹ The agent exited with code 2\n".into());
        // Screens are read every few rounds.
        for _ in 0..EXIT_ROUNDS {
            h.sessions.reconcile().await.unwrap();
        }
        let ended = h.sessions.get(session.id).await.unwrap();
        assert_eq!(ended.state, SessionState::Exited);
        assert_eq!(
            ended.exit,
            Some(stithy_core::SessionExit {
                code: 2,
                output: "Starting…\nError: ANTHROPIC_API_KEY is not set".into()
            })
        );
        // Its terminal, lingering to show that, is closed.
        assert!(h.host.killed.lock().unwrap().contains(&session.terminal));
    }

    /// Enough reconcile rounds for one that reads screens.
    const EXIT_ROUNDS: usize = 5;

    #[tokio::test]
    async fn a_waiting_plan_review_is_answered_not_typed_into() {
        let h = setup().await;
        // omp's agents in its terminal: its plan review waits, and its plugin
        // says how a follow-up answers it.
        let profile = stithy_core::Profile {
            id: stithy_core::ProfileId::new(),
            owner_id: h.user.id,
            spec: stithy_core::ProfileSpec {
                name: "omp in a terminal".into(),
                harness: stithy_core::HarnessId::OMP,
                model: None,
                permission_mode: None,
                thinking: None,
                settings: json!({}),
                args: Vec::new(),
                terminal: true,
            },
            created_at: 0,
            updated_at: 0,
        };
        h.store.profiles().create(&profile).await.unwrap();
        let mut wf = Workflow::plan_build_review();
        for node in &mut wf.nodes {
            if let Step::StartSession {
                harness, profile: p, ..
            } = &mut node.step
            {
                *harness = stithy_core::HarnessId::OMP;
                *p = Some(profile.spec.name.clone());
            }
        }
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h
            .tasks
            .create(&h.project, "Fix it", "", &[], None, "test")
            .await
            .unwrap();
        h.engine
            .press(task.id, "start", None, None, "u", Origin::User)
            .await
            .unwrap();
        let session = h.sessions.list_for_task(task.id).await.unwrap().pop().unwrap();
        assert_eq!(session.harness, stithy_core::HarnessId::OMP);
        assert!(!session.chat, "{:?}", session.profile_id);
        // omp's turn ends in its plan review, which waits for Stithy's answer.
        let plan = async |text: &str| {
            h.hook(&session, json!({"hook_event_name": "agent_start"})).await;
            h.hook(
                &session,
                json!({"hook_event_name": "plan_review_requested", "plan": text}),
            )
            .await;
        };
        plan("## Plan\n1. Fix it").await;
        h.wait_for_state(task.id, "plan_review").await;
        assert_eq!(h.sessions.waits_on(session.id).as_deref(), Some("plan-review"));
        let typed = h.host.sent.lock().unwrap().len();

        // Request changes: the feedback refines the plan.
        h.engine
            .press(
                task.id,
                "revise_plan",
                Some("Smaller steps".into()),
                None,
                "u",
                Origin::User,
            )
            .await
            .unwrap();
        let answer = h.sessions.answer(session.id, Duration::from_secs(1)).await.unwrap();
        assert_eq!(answer["choice"], "refine");
        assert!(answer["feedback"].as_str().unwrap().contains("Smaller steps"));
        assert_eq!(h.host.sent.lock().unwrap().len(), typed, "nothing typed");

        // Approve: execute; omp builds from its plan, no build prompt typed.
        h.hook(
            &session,
            json!({"hook_event_name": "plan_review_resolved", "choice": "refine"}),
        )
        .await;
        plan("## Plan\n1. Fix it in small steps").await;
        h.wait_for_state(task.id, "plan_review").await;
        let typed = h.host.sent.lock().unwrap().len();
        h.engine
            .press(task.id, "approve", None, None, "u", Origin::User)
            .await
            .unwrap();
        let answer = h.sessions.answer(session.id, Duration::from_secs(1)).await.unwrap();
        assert_eq!(answer, serde_json::json!({"choice": "execute"}));
        assert_eq!(h.host.sent.lock().unwrap().len(), typed, "nothing typed");
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "building");

        // Not waiting: typed, as for any harness.
        h.hook(
            &session,
            json!({"hook_event_name": "plan_review_resolved", "choice": "execute"}),
        )
        .await;
        assert_eq!(h.sessions.waits_on(session.id), None);
        let typed = h.host.sent.lock().unwrap().len();
        assert!(!h.sessions.follow_up(&session, Some("Also this")).await);
        h.sessions.send_prompt(&session, "Also this", true).await.unwrap();
        assert!(h.host.sent.lock().unwrap().len() > typed);
    }

    #[tokio::test]
    async fn plan_build_review_cycle() {
        let h = setup().await;
        h.tasks
            .set_default_definition(&h.project, &Workflow::plan_build_review(), "test")
            .await
            .unwrap();
        let task = h
            .tasks
            .create(
                &h.project,
                "Fix the login bug",
                "Users get logged out.",
                &[],
                None,
                "test",
            )
            .await
            .unwrap();
        assert_eq!(task.state, "backlog");

        // Approving makes no sense yet.
        let err = h
            .engine
            .press(task.id, "approve", None, None, "u", Origin::User)
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::Conflict(_)));

        let task = h
            .engine
            .press(
                task.id,
                "start",
                Some("Look at auth.rs".into()),
                None,
                "u",
                Origin::User,
            )
            .await
            .unwrap();
        assert_eq!(task.state, "planning");
        let worktree = task.worktree_id.expect("task got a worktree");
        let session = h
            .sessions
            .list_for_task(task.id)
            .await
            .unwrap()
            .pop()
            .expect("session started");
        assert_eq!(session.worktree_id, worktree);
        let argv = h.host.created.lock().unwrap()[0].1.clone();
        let prompt = argv.last().unwrap();
        assert!(
            prompt.contains("task #1: Fix the login bug") && prompt.contains("Look at auth.rs"),
            "{prompt}"
        );
        assert!(argv.iter().any(|a| a == "--mcp-config"));
        assert!(
            argv.iter().any(|a| a.contains("task #1 “Fix the login bug”")),
            "system prompt"
        );

        // A fresh session reporting idle (SessionStart) must not count as finished.
        h.hook(&session, json!({"hook_event_name": "SessionStart", "session_id": "h"}))
            .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "planning");

        h.agent_turn(&session, "## Plan\n1. Fix it").await;
        let task = h.wait_for_state(task.id, "plan_review").await;
        let plan = h.tasks.document(task.id, "plan", None).await.unwrap().unwrap();
        assert_eq!(
            (plan.content.as_str(), plan.author.as_str()),
            ("## Plan\n1. Fix it", "agent:#1")
        );

        // The user edits the plan, then approves; the agent gets the edited plan.
        h.tasks
            .set_document(&task, "plan", "## Plan\n1. Fix it properly", "user:u", None)
            .await
            .unwrap();
        h.engine
            .press(task.id, "approve", None, None, "u", Origin::User)
            .await
            .unwrap();
        // Building runs in auto mode: manual → accept edits → plan → auto.
        assert_eq!(*h.host.mode_presses.lock().unwrap(), 3);
        assert!(
            h.host
                .sent
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .contains("1. Fix it properly")
        );

        h.agent_turn(&session, "Changed auth.rs; tests pass.").await;
        let task = h.wait_for_state(task.id, "code_review").await;
        assert_eq!(
            h.tasks
                .document(task.id, "summary", None)
                .await
                .unwrap()
                .unwrap()
                .content,
            "Changed auth.rs; tests pass."
        );

        // Review feedback requires input.
        let err = h
            .engine
            .press(task.id, "rework", None, None, "u", Origin::User)
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::Invalid(_)));
        // A line comment the person left as a draft goes along with their feedback.
        let draft = stithy_core::ReviewComment {
            id: stithy_core::ReviewCommentId::new(),
            project_id: h.project.id,
            worktree_id: worktree,
            path: "auth.rs".into(),
            side: stithy_core::DiffSide::New,
            line: 3,
            end_line: None,
            line_text: "fn login() {}".into(),
            body: "Check the token here".into(),
            author_id: h.user.id,
            created_at: now_unix(),
            sent_at: None,
            sent_to: None,
            commit: None,
            code_changed_at: None,
            author_session_id: None,
            round_id: None,
            resolved_at: None,
            resolved_by_user: None,
            resolved_by_session: None,
            replies: Vec::new(),
        };
        h.store.reviews().create(&draft).await.unwrap();
        h.engine
            .press(
                task.id,
                "rework",
                Some("Add a test".into()),
                None,
                &format!("user:{}", h.user.username),
                Origin::User,
            )
            .await
            .unwrap();
        let prompt = h.host.sent.lock().unwrap().last().unwrap().clone();
        assert!(prompt.contains("Add a test"), "{prompt}");
        assert!(
            prompt.contains("auth.rs:3") && prompt.contains("Check the token here"),
            "{prompt}"
        );
        let sent = h.store.reviews().list_for_worktree(worktree).await.unwrap();
        assert!(sent.iter().all(|c| c.sent_at.is_some()), "the draft is sent");
        h.agent_turn(&session, "Added a test.").await;
        let task = h.wait_for_state(task.id, "code_review").await;

        let task = h
            .engine
            .press(task.id, "accept", None, None, "u", Origin::User)
            .await
            .unwrap();
        assert_eq!(task.state, "done");
        assert_eq!(*h.host.killed.lock().unwrap(), vec![session.terminal.clone()]);

        let log: Vec<_> = h
            .tasks
            .events(task.id)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.message)
            .collect();
        assert!(
            log.iter().any(|m| m.starts_with("Plan ready: Planning → Plan review")),
            "{log:#?}"
        );
        // The feedback shows once, with the button; Building's chain doesn't repeat it.
        assert_eq!(log.iter().filter(|m| m.contains("Add a test")).count(), 1, "{log:#?}");
        let _ = &h.user;

        // A drag that no button covers starts nothing: Building only reacts to
        // tasks from Plan review or Code review.
        let other = h
            .tasks
            .create(&h.project, "Other", "", &[], None, "test")
            .await
            .unwrap();
        let started = h.host.created.lock().unwrap().len();
        let other = h.engine.move_task(other.id, "building", None, "u").await.unwrap();
        assert_eq!(other.state, "building");
        assert_eq!(h.host.created.lock().unwrap().len(), started);
        assert!(other.worktree_id.is_none());
    }

    #[tokio::test]
    async fn agent_saved_plan_is_not_overwritten_and_agent_permissions() {
        let h = setup().await;
        let mut wf = Workflow::plan_build_review();
        let approve = wf.nodes.iter_mut().find(|n| n.id == "approve").unwrap();
        approve.step = Step::Button {
            input: None,
            by: PressedBy::Agents,
        };
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Task", "", &[], None, "test").await.unwrap();
        let task = h
            .engine
            .press(task.id, "start", None, None, "u", Origin::User)
            .await
            .unwrap();
        let session = h.sessions.list_for_task(task.id).await.unwrap().pop().unwrap();

        // The agent saves its plan through the tool before finishing.
        h.tasks
            .set_document(&task, "plan", "tool plan", "agent:#1", Some(session.id))
            .await
            .unwrap();
        h.agent_turn(&session, "Summary: plan saved").await;
        let task = h.wait_for_state(task.id, "plan_review").await;
        assert_eq!(
            h.tasks.document(task.id, "plan", None).await.unwrap().unwrap().content,
            "tool plan"
        );

        // Agents may only press buttons that are theirs.
        let err = h
            .engine
            .press(task.id, "revise_plan", Some("x".into()), None, "a", Origin::Agent)
            .await;
        assert!(matches!(err, Err(ServiceError::Forbidden)));
        // And people only theirs: the agents' verdict isn't on their page.
        let err = h.engine.press(task.id, "approve", None, None, "u", Origin::User).await;
        assert!(matches!(err, Err(ServiceError::Forbidden)));
        let task = h
            .engine
            .press(task.id, "approve", None, None, "a", Origin::Agent)
            .await
            .unwrap();
        assert_eq!(task.state, "building");
    }

    #[test]
    fn a_reviewer_hears_what_people_asked_for() {
        let event = |message: &str, actor: &str| TaskEvent {
            id: stithy_core::TaskEventId::new(),
            task_id: TaskId::new(),
            kind: TaskEventKind::Transition,
            message: message.into(),
            actor: actor.into(),
            session_id: None,
            created_at: 0,
        };
        assert_eq!(people_feedback(&[]), "");
        let text = people_feedback(&[
            event("Start: Backlog → Building", "user:u"),
            event("Request changes: Review → Building\n\nNo tests.", "agent:#2"),
            event(
                "Request changes: Your review → Building\n\nAlso add a line\n'world'.",
                "user:u",
            ),
        ]);
        // The person's, not the reviewer's own, nor moves without text.
        assert_eq!(
            text,
            "Since the task was written, the user asked for this too; it is part of the task:\n- Also add a line\n  'world'."
        );
    }

    #[tokio::test]
    async fn token_usage_goes_to_the_place_the_task_was_in() {
        let h = setup().await;
        h.tasks
            .set_default_definition(&h.project, &Workflow::plan_build_review(), "test")
            .await
            .unwrap();
        let task = h
            .tasks
            .create(&h.project, "Count", "", &[], None, "test")
            .await
            .unwrap();
        let task = h
            .engine
            .press(task.id, "start", None, None, "u", Origin::User)
            .await
            .unwrap();
        let session = h.sessions.list_for_task(task.id).await.unwrap().pop().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("h.jsonl");
        let reply = |id: &str, input: i64| {
            json!({"type": "assistant", "message": {"id": id, "model": "claude-opus-5-5",
                   "usage": {"input_tokens": input, "output_tokens": 10}}})
            .to_string()
                + "\n"
        };
        std::fs::write(&transcript, reply("m1", 1_000_000)).unwrap();
        h.hook(
            &session,
            json!({"hook_event_name": "SessionStart", "session_id": "h", "transcript_path": transcript}),
        )
        .await;
        h.agent_turn(&session, "## Plan").await;
        h.wait_for_state(task.id, "plan_review").await;
        // The next turn is in another place; the first reply isn't counted again.
        h.hook(
            &session,
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "h"}),
        )
        .await;
        // The task moves on while the turn runs (a reviewer that approves):
        // the turn's tokens stay where it began.
        let now = h.tasks.get(task.id).await.unwrap();
        h.tasks.move_to(&now, "building", None, "u").await.unwrap();
        let mut more = reply("m1", 1_000_000);
        more.push_str(&reply("m2", 500_000));
        std::fs::write(&transcript, more).unwrap();
        h.hook(
            &session,
            json!({"hook_event_name": "Stop", "last_assistant_message": "ok"}),
        )
        .await;
        let usage = h.tasks.usage(&task).await.unwrap();
        assert_eq!(
            usage
                .by_place
                .iter()
                .map(|p| (p.place.as_str(), p.usage.input))
                .collect::<Vec<_>>(),
            [("planning", 1_000_000), ("plan_review", 500_000)]
        );
        assert!(
            (usage.total.cost_usd - (4.0 + 2.0 + 20.0 * 20.0 / 1e6)).abs() < 1e-6,
            "{:?}",
            usage.total
        );
        assert_eq!(usage.by_session.len(), 1);
        let session = h.sessions.get(session.id).await.unwrap();
        assert_eq!(session.spent.map(|u| u.input), Some(1_500_000));
        // Reading the same transcript again adds nothing.
        h.hook(
            &session,
            json!({"hook_event_name": "Stop", "last_assistant_message": "ok"}),
        )
        .await;
        assert_eq!(h.tasks.usage(&task).await.unwrap().total.input, 1_500_000);

        // A fork starts from what the parent used: its copied history isn't counted.
        let worktree = h.store.worktrees().get(session.worktree_id).await.unwrap().unwrap();
        let fork = h.sessions.fork(&session, &worktree, None, None, None).await.unwrap();
        assert_eq!(
            stithy_core::usage::total(&h.store.sessions().usage(fork.id).await.unwrap()).input,
            1_500_000
        );
        // and shows only what it used itself.
        assert_eq!(h.sessions.get(fork.id).await.unwrap().spent.map(|u| u.input), Some(0));
    }

    #[tokio::test]
    async fn failed_action_keeps_state_and_logs() {
        let h = setup().await;
        // Building switches the agent's mode, which needs a running agent.
        let mut wf = Workflow::plan_build_review();
        let start = wf.chain("build").last().unwrap().id.clone();
        wf.nodes.iter_mut().find(|n| n.id == start).unwrap().step = Step::SetMode {
            mode: "auto".into(),
            role: None,
        };
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Task", "", &[], None, "test").await.unwrap();
        // Free move to plan review without any session, then approve: nothing to send to.
        let task = h.tasks.move_to(&task, "plan_review", None, "u").await.unwrap();
        let err = h
            .engine
            .press(task.id, "approve", None, None, "u", Origin::User)
            .await
            .unwrap_err();
        assert!(matches!(err, ServiceError::Conflict(_)));
        // Building couldn't start the work, so the task went back.
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "plan_review");
        let events = h.tasks.events(task.id).await.unwrap();
        assert!(events[0].message.starts_with("Back to Plan review"), "{:?}", events[0]);
        assert!(
            events[1].message.contains("failed at Change the agent's mode"),
            "{:?}",
            events[1]
        );
    }

    #[tokio::test]
    async fn waiting_longer_fires_once_per_visit() {
        let h = setup().await;
        let mut wf = Workflow::simple();
        let node = |id: &str, state: &str, step: Step| Node {
            id: id.into(),
            state: state.into(),
            label: None,
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        wf.nodes = vec![
            node("stale", "backlog", Step::Waited { minutes: 60 }),
            node(
                "start",
                "backlog",
                Step::MoveTo {
                    to: "in_progress".into(),
                    stage: None,
                },
            ),
        ];
        wf.edges = vec![stithy_core::Edge::then("stale", "start")];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Old", "", &[], None, "test").await.unwrap();
        let entered = task.state_entered_at;

        // Not yet an hour in the backlog.
        h.engine.check_timers(entered + 59 * 60).await.unwrap();
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "backlog");
        // Past it: on to In progress.
        h.engine.check_timers(entered + 61 * 60).await.unwrap();
        let task = h.wait_for_state(task.id, "in_progress").await;
        // Once per visit: looking again fires nothing more.
        h.engine.check_timers(entered + 10 * 3600).await.unwrap();
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "in_progress");
    }

    #[tokio::test]
    async fn a_failed_step_goes_on_by_if_it_fails_and_an_if_branches() {
        let h = setup().await;
        let node = |id: &str, step: Step| Node {
            id: id.into(),
            state: "backlog".into(),
            label: Some(id.into()),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let on = |from: &str, to: &str, on| stithy_core::Edge {
            from: from.into(),
            to: to.into(),
            on,
        };
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            node(
                "go",
                Step::Button {
                    input: None,
                    by: Default::default(),
                },
            ),
            // The task has no worktree, so pushing fails.
            node("switch", Step::Push { remote: None }),
            node(
                "done",
                Step::MoveTo {
                    to: "done".into(),
                    stage: None,
                },
            ),
            node(
                "why",
                Step::If {
                    value: "{{output}}".into(),
                    test: stithy_core::Test::Contains,
                    pattern: "no worktree".into(),
                },
            ),
            node(
                "review",
                Step::MoveTo {
                    to: "review".into(),
                    stage: None,
                },
            ),
            node(
                "progress",
                Step::MoveTo {
                    to: "in_progress".into(),
                    stage: None,
                },
            ),
        ];
        wf.edges = vec![
            on("go", "switch", Outcome::Done),
            on("switch", "done", Outcome::Done),
            on("switch", "why", Outcome::Failed),
            on("why", "review", Outcome::Yes),
            on("why", "progress", Outcome::No),
        ];
        wf.validate().unwrap();
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Branch", "", &[], None, "t").await.unwrap();
        h.engine
            .press(task.id, "go", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        // Not "done" (it didn't succeed), not "in_progress" (the If said yes).
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "review");
        let events = h.tasks.events(task.id).await.unwrap();
        assert!(
            events.iter().any(|e| e.kind == TaskEventKind::ActionFailed
                && e.message.contains("failed at switch")
                && e.message.contains("going on by “If it fails”")),
            "{events:?}"
        );
        // The move says how the If decided, so why the task went there.
        assert!(
            events
                .iter()
                .any(|e| e.kind == TaskEventKind::Transition && e.message.ends_with("Backlog → Review (“why”: yes)")),
            "{events:?}"
        );

        // Without an "if it fails" edge the chain stops there, as before.
        wf.edges.retain(|e| e.on != Outcome::Failed);
        wf.nodes
            .retain(|n| !matches!(n.id.as_str(), "why" | "review" | "progress"));
        wf.edges.retain(|e| wf.nodes.iter().any(|n| n.id == e.to));
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Stops", "", &[], None, "t").await.unwrap();
        assert!(
            h.engine
                .press(task.id, "go", None, None, "user:u", Origin::User)
                .await
                .is_err()
        );
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "backlog");
    }

    #[tokio::test]
    async fn a_press_runs_to_its_end_when_whoever_pressed_goes_away() {
        let h = setup().await;
        let node = |id: &str, state: &str, step: Step| Node {
            id: id.into(),
            state: state.into(),
            label: Some(id.into()),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let to = |state: &str| Step::MoveTo {
            to: state.into(),
            stage: None,
        };
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            node(
                "go",
                "backlog",
                Step::Button {
                    input: None,
                    by: PressedBy::People,
                },
            ),
            node("start", "backlog", to("in_progress")),
            // The work of the state it arrives in.
            node("arrive", "in_progress", Step::Entered { from: Vec::new() }),
            node("on", "in_progress", to("review")),
        ];
        wf.edges = vec![
            stithy_core::Edge::then("go", "start"),
            stithy_core::Edge::then("arrive", "on"),
        ];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Left", "", &[], None, "t").await.unwrap();

        // Whoever pressed stops waiting at once (a page left, a dropped
        // connection). On a busy machine the first poll may already get
        // through it all; either way the chain has to end where it ends.
        let press = h.engine.press(task.id, "go", None, None, "u", Origin::User);
        let _ = tokio::time::timeout(Duration::ZERO, press).await;

        // The press and the chain of the state it arrived in still ran.
        h.engine.settled(task.id).await;
        let mut state = String::new();
        for _ in 0..100 {
            state = h.tasks.get(task.id).await.unwrap().state;
            if state == "review" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            h.engine.settled(task.id).await;
        }
        assert_eq!(state, "review");
    }

    #[tokio::test]
    async fn chains_without_moves_and_entered_triggers() {
        let h = setup().await;
        let node = |id: &str, state: &str, step: Step| Node {
            id: id.into(),
            state: state.into(),
            label: Some(id.into()),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let edge = |from: &str, to: &str| stithy_core::Edge::then(from, to);
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            // Entering "In progress" (by a drag) starts an agent.
            node("on_enter", "in_progress", Step::Entered { from: Vec::new() }),
            node(
                "start",
                "in_progress",
                Step::StartSession {
                    harness: stithy_core::HarnessId::CLAUDE,
                    prompt: "Work on {{task.title}} ({{date}})".into(),
                    model: None,
                    profile: None,
                    mode: None,
                    agent: None,
                    role: None,
                    follow_up: None,
                    wait: None,
                    leave_out: vec!["deploy_desk_fail".into()],
                },
            ),
            // Each finished turn saves a summary but stays in the state.
            node("turn", "in_progress", Step::AgentFinished { role: None }),
            node(
                "save",
                "in_progress",
                Step::CaptureDocument {
                    name: "summary".into(),
                    role: None,
                },
            ),
            // A button that only sends a prompt.
            node(
                "nudge",
                "in_progress",
                Step::Button {
                    input: None,
                    by: PressedBy::People,
                },
            ),
            node(
                "say",
                "in_progress",
                Step::SendPrompt {
                    prompt: "Keep going".into(),
                    role: None,
                    at_most: None,
                },
            ),
        ];
        wf.edges = vec![edge("on_enter", "start"), edge("turn", "save"), edge("nudge", "say")];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h
            .tasks
            .create(&h.project, "Tidy up", "", &[], None, "test")
            .await
            .unwrap();

        let task = h.engine.move_task(task.id, "in_progress", None, "u").await.unwrap();
        let session = h.sessions.list_for_task(task.id).await.unwrap().pop().expect("started");
        // The plugin tools the step leaves out stay with the session.
        assert_eq!(h.sessions.tools_off(session.id).await.unwrap(), ["deploy_desk_fail"]);
        assert!(h.host.created.lock().unwrap()[0].1.last().unwrap().contains(&format!(
                    "Work on Tidy up ({})",
                    jiff::Zoned::now()
                        .with_time_zone(jiff::tz::TimeZone::system())
                        .strftime("%Y-%m-%d")
                )));

        h.agent_turn(&session, "First pass done.").await;
        for _ in 0..100 {
            if h.tasks.document(task.id, "summary", None).await.unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let doc = h.tasks.document(task.id, "summary", None).await.unwrap().unwrap();
        assert_eq!(doc.content, "First pass done.");
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "in_progress");

        let buttons = h.engine.available(&task).await.unwrap();
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].to, None);
        h.engine
            .press(task.id, "nudge", None, None, "u", Origin::User)
            .await
            .unwrap();
        assert_eq!(h.host.sent.lock().unwrap().last().unwrap(), "Keep going");
        let log: Vec<_> = h
            .tasks
            .events(task.id)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.message)
            .collect();
        assert!(log.iter().any(|m| m == "Ran “nudge”"), "{log:#?}");
    }

    #[tokio::test]
    async fn an_agent_step_that_waits_goes_on_when_its_turn_ends() {
        let h = setup().await;
        let node = |id: &str, step: Step| Node {
            id: id.into(),
            state: "in_progress".into(),
            label: Some(id.into()),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            node("on_enter", Step::Entered { from: Vec::new() }),
            node(
                "start",
                Step::StartSession {
                    harness: stithy_core::HarnessId::CLAUDE,
                    prompt: "Work on {{task.title}}".into(),
                    model: None,
                    profile: None,
                    mode: None,
                    agent: None,
                    role: None,
                    follow_up: None,
                    wait: Some(true),
                    leave_out: Vec::new(),
                },
            ),
            // Its answer is the output: "done" in it, the task moves on.
            node(
                "check",
                Step::If {
                    value: "{{output}}".into(),
                    test: Test::Contains,
                    pattern: "done".into(),
                },
            ),
            node(
                "on",
                Step::MoveTo {
                    to: "done".into(),
                    stage: None,
                },
            ),
        ];
        wf.edges = vec![
            stithy_core::Edge::then("on_enter", "start"),
            stithy_core::Edge::then("start", "check"),
            stithy_core::Edge {
                from: "check".into(),
                to: "on".into(),
                on: Outcome::Yes,
            },
        ];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h
            .tasks
            .create(&h.project, "Tidy up", "", &[], None, "test")
            .await
            .unwrap();

        // Started, it doesn't go on yet.
        let task = h.engine.move_task(task.id, "in_progress", None, "u").await.unwrap();
        assert_eq!(task.state, "in_progress");
        let session = h.sessions.list_for_task(task.id).await.unwrap().pop().expect("started");

        h.agent_turn(&session, "All done.").await;
        let mut state = String::new();
        for _ in 0..100 {
            state = h.tasks.get(task.id).await.unwrap().state;
            if state == "done" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(state, "done");
        // It waited once: nothing waits on the agent any more, and the run it
        // was part of ended, its agent step with the turn.
        let flows = h.store.flow_runs();
        assert!(flows.waiting_for(session.id).await.unwrap().is_none());
        // The run ends just after the move.
        let mut runs = Vec::new();
        for _ in 0..250 {
            runs = flows.for_task(task.id, 20).await.unwrap();
            if runs.iter().all(|r| r.state == "succeeded") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(runs.iter().all(|r| r.state == "succeeded"), "{runs:?}");
        let mut agent_steps = Vec::new();
        for run in &runs {
            let steps = flows.steps(run.id).await.unwrap();
            agent_steps.extend(steps.into_iter().filter(|s| s.session_id == Some(session.id)));
        }
        assert_eq!(agent_steps.len(), 1, "{agent_steps:?}");
        assert_eq!(agent_steps[0].state, "done");
        assert_eq!(agent_steps[0].output.as_deref(), Some("All done."));
    }

    #[tokio::test]
    async fn an_agent_that_says_it_failed_fires_agent_failed_with_why_not_agent_finished() {
        let h = setup().await;
        let node = |id: &str, step: Step| Node {
            id: id.into(),
            state: "in_progress".into(),
            label: Some(id.into()),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let edge = |from: &str, to: &str| stithy_core::Edge::then(from, to);
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            node("on_enter", Step::Entered { from: Vec::new() }),
            node(
                "start",
                Step::StartSession {
                    harness: stithy_core::HarnessId::CLAUDE,
                    prompt: "Fix {{task.title}}".into(),
                    model: None,
                    profile: None,
                    mode: None,
                    agent: None,
                    role: None,
                    follow_up: None,
                    wait: None,
                    leave_out: Vec::new(),
                },
            ),
            node("finished", Step::AgentFinished { role: None }),
            node(
                "to_review",
                Step::MoveTo {
                    to: "review".into(),
                    stage: None,
                },
            ),
            node("failed", Step::AgentFailed { role: None }),
            node(
                "again",
                Step::SendPrompt {
                    prompt: "Look again: {{input}}".into(),
                    role: None,
                    at_most: None,
                },
            ),
        ];
        wf.edges = vec![
            edge("on_enter", "start"),
            edge("finished", "to_review"),
            edge("failed", "again"),
        ];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h
            .tasks
            .create(&h.project, "Flaky test", "", &[], None, "test")
            .await
            .unwrap();
        let task = h.engine.move_task(task.id, "in_progress", None, "u").await.unwrap();
        let session = h.sessions.list_for_task(task.id).await.unwrap().pop().expect("started");

        // Idle as it starts is no finished turn.
        h.hook(&session, json!({"hook_event_name": "SessionStart", "session_id": "h"}))
            .await;
        assert!(!h.sessions.finished_a_turn(session.id).await.unwrap());
        // It says it couldn't, then its turn ends: it stays, and hears why.
        h.hook(
            &session,
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "h"}),
        )
        .await;
        h.sessions
            .report_failure(session.id, "the cause isn't found")
            .await
            .unwrap();
        h.hook(
            &session,
            json!({"hook_event_name": "Stop", "last_assistant_message": "Gave up."}),
        )
        .await;
        for _ in 0..100 {
            if h.host
                .sent
                .lock()
                .unwrap()
                .last()
                .is_some_and(|m| m.starts_with("Look again"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            h.host.sent.lock().unwrap().last().unwrap(),
            "Look again: the cause isn't found"
        );
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "in_progress");
        assert!(h.sessions.finished_a_turn(session.id).await.unwrap());
        // The timeline says it once: the workflow's entry, with why (written
        // as the node runs, which may be a moment after the prompt went out).
        let said = |events: &[stithy_core::TaskEvent]| -> Vec<String> {
            events
                .iter()
                .map(|e| e.message.clone())
                .filter(|m| m.contains("the cause isn't found"))
                .collect()
        };
        let mut events = h.tasks.events(task.id).await.unwrap();
        for _ in 0..100 {
            if !said(&events).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            events = h.tasks.events(task.id).await.unwrap();
        }
        // (The test's nodes are labelled by their ids.)
        assert_eq!(said(&events), ["Ran “failed”\n\nthe cause isn't found"], "{events:#?}");

        // Its next turn starts without it, and finishing moves the task on.
        h.agent_turn(&session, "Fixed it.").await;
        h.wait_for_state(task.id, "review").await;
        assert_eq!(h.sessions.failure(session.id).await.unwrap(), None);
    }

    #[tokio::test]
    async fn sessions_start_as_library_agents() {
        use stithy_core::library::{AgentSpec, LibraryItem, example_code_reviewer};

        let h = setup().await;
        let item = |project: Option<stithy_core::ProjectId>, name: &str, spec: AgentSpec| LibraryItem {
            id: stithy_core::LibraryItemId::new(),
            project_id: project,
            name: name.into(),
            spec,
            created_by: h.user.id,
            created_at: 0,
            updated_at: 0,
        };
        let mut reviewer = example_code_reviewer();
        reviewer.model = Some("haiku".into());
        let mut global = reviewer.clone();
        global.instructions = "Write British English.".into();
        let mut local = reviewer;
        local.instructions = format!("{}\n\nWrite American English.", local.instructions);
        for i in [
            item(None, "code-reviewer", global),
            // The project's own reviewer replaces the global one there.
            item(Some(h.project.id), "code-reviewer", local),
        ] {
            h.store.library().create(&i).await.unwrap();
        }
        let task = h
            .tasks
            .create(&h.project, "Review it", "", &[], None, "t")
            .await
            .unwrap();
        let choice = |agent: Option<&str>| AgentChoice {
            // An agent's harness wins over the one asked for.
            harness: if agent.is_some() {
                stithy_core::HarnessId::PI
            } else {
                stithy_core::HarnessId::CLAUDE
            },
            model: None,
            profile: None,
            permission_mode: None,
            agent: agent.map(str::to_owned),
            role: None,
            leave_out: Vec::new(),
        };
        let session = h
            .engine
            .start_session(&task, choice(Some("code-reviewer")), None, None, "t", None, Vec::new())
            .await
            .unwrap();
        assert_eq!(session.agent.as_deref(), Some("code-reviewer"));
        assert_eq!(session.harness, stithy_core::HarnessId::CLAUDE);
        assert_eq!(session.model.as_deref(), Some("haiku"));
        let argv = h.host.created.lock().unwrap().last().unwrap().1.clone();
        let arg = |flag: &str| argv[argv.iter().position(|a| a == flag).unwrap() + 1].clone();
        let system = arg("--append-system-prompt");
        assert!(
            system.contains("Write American English.") && !system.contains("British"),
            "{system}"
        );
        assert!(
            system.contains("Your access is read-only") && system.contains("You review code"),
            "{system}"
        );
        let settings: serde_json::Value = serde_json::from_str(&arg("--settings")).unwrap();
        assert_eq!(settings["permissions"]["deny"][0], "Edit");
        let log = h.tasks.events(task.id).await.unwrap();
        assert!(
            log.iter()
                .any(|e| e.message.starts_with("Started code-reviewer (claude) session"))
        );

        // A session without an agent gets nothing from the library.
        h.engine
            .start_session(&task, choice(None), None, None, "t", None, Vec::new())
            .await
            .unwrap();
        let argv = h.host.created.lock().unwrap().last().unwrap().1.clone();
        let plain = argv.join(" ");
        assert!(
            !plain.contains("American English") && !plain.contains("read-only"),
            "{plain}"
        );

        let err = h
            .engine
            .start_session(&task, choice(Some("nobody")), None, None, "t", None, Vec::new())
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ServiceError::Invalid(m) if m.contains("no agent named nobody")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn review_loop_rounds_and_limit() {
        use crate::services::review::{AgentComment, ReviewService, ThreadActor};
        use stithy_core::ReplyKind;
        use stithy_core::library::{LibraryItem, example_code_reviewer};

        let h = setup().await;
        let reviews = ReviewService::new(h.store.clone(), h.bus.clone(), h.sessions.clone());
        h.store
            .library()
            .create(&LibraryItem {
                id: stithy_core::LibraryItemId::new(),
                project_id: None,
                name: "code-reviewer".into(),
                spec: example_code_reviewer(),
                created_by: h.user.id,
                created_at: 0,
                updated_at: 0,
            })
            .await
            .unwrap();
        h.tasks
            .set_default_definition(&h.project, &Workflow::build_review(), "test")
            .await
            .unwrap();
        let task = h
            .tasks
            .create(&h.project, "Add div", "", &[], None, "test")
            .await
            .unwrap();
        let task = h
            .engine
            .press(task.id, "start", None, None, "u", Origin::User)
            .await
            .unwrap();
        assert_eq!(task.state, "building");
        let builder = builder_of(&h, task.id).await;
        let wt = h
            .store
            .worktrees()
            .get(h.tasks.get(task.id).await.unwrap().worktree_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        let file = wt.path.join("calc.py");
        std::fs::write(&file, "def div(a, b):\n    return a / b\n").unwrap();

        // The builder finishes: a fresh reviewer starts as the library's code reviewer.
        let review_round = |n: i64| {
            let h = &h;
            let reviews = &reviews;
            let wt = &wt;
            async move {
                h.agent_turn(&builder_of(h, task.id).await, "Added div.").await;
                h.wait_for_state(task.id, "review:ai").await;
                let reviewer = reviewer_of(h, task.id).await;
                assert_eq!(reviewer.agent.as_deref(), Some("code-reviewer"));
                reviews
                    .add_agent_comment(
                        &reviewer,
                        wt,
                        AgentComment {
                            path: "calc.py".into(),
                            side: stithy_core::DiffSide::New,
                            line: 2,
                            end_line: None,
                            body: format!("Handle b == 0 (round {n})"),
                        },
                    )
                    .await
                    .unwrap();
                if n == 1 {
                    // Its comment can't be closed to make way for an approval: the builder gets it first.
                    let approved = h
                        .engine
                        .press(
                            task.id,
                            "approve",
                            None,
                            None,
                            &format!("agent:#{}", reviewer.number),
                            Origin::Agent,
                        )
                        .await;
                    assert!(
                        matches!(&approved, Err(ServiceError::Conflict(m)) if m.contains("The builder hasn't got these yet") && m.contains("request_changes")),
                        "{approved:?}"
                    );
                    let comment = reviews.comments(wt).await.unwrap().remove(0);
                    let resolved = reviews.resolve(wt, &comment, ThreadActor::Agent(&reviewer)).await;
                    assert!(
                        matches!(&resolved, Err(ServiceError::Denied(m)) if m.contains("hasn't got the comment")),
                        "{resolved:?}"
                    );
                }
                h.engine
                    .press(
                        task.id,
                        "request_changes",
                        Some(format!("Division by zero isn't handled (round {n}).")),
                        None,
                        &format!("agent:#{}", reviewer.number),
                        Origin::Agent,
                    )
                    .await
                    .unwrap();
                reviewer
            }
        };
        let first = review_round(1).await;
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "building");
        let rounds = h.engine.rounds(task.id).await.unwrap();
        assert_eq!(rounds.len(), 1);
        assert_eq!((rounds[0].round.number, rounds[0].round.verdict), (1, Verdict::Changes));
        assert_eq!(rounds[0].round.reviewer_session_id, Some(first.id));
        assert_eq!(rounds[0].comments.len(), 1);
        // Nobody was stopped: the builder got the review and the comment, the
        // reviewer waits for the next round.
        assert!(!h.host.killed.lock().unwrap().contains(&first.terminal));
        assert!(!h.host.killed.lock().unwrap().contains(&builder.terminal));
        let sent = h.host.sent.lock().unwrap().last().unwrap().clone();
        assert!(
            sent.contains("review round 1 of 3") && sent.contains("Division by zero isn't handled (round 1)"),
            "{sent}"
        );
        assert!(
            sent.contains("calc.py:2") && sent.contains("Handle b == 0 (round 1)"),
            "{sent}"
        );
        let comment = &h.engine.rounds(task.id).await.unwrap()[0].comments[0];
        assert!(comment.sent_at.is_some());
        // The builder hears to answer each thread, by its id.
        assert!(
            sent.contains(&format!("[comment {}]", comment.id)) && sent.contains("reply_to_review_comment"),
            "{sent}"
        );
        // It answers; closing is the reviewer's.
        let builder_now = builder_of(&h, task.id).await;
        reviews
            .reply(
                &wt,
                comment,
                ThreadActor::Agent(&builder_now),
                "Returns 0 for b == 0.",
                Some(ReplyKind::Fixed),
            )
            .await
            .unwrap();
        assert!(matches!(
            reviews.resolve(&wt, comment, ThreadActor::Agent(&builder_now)).await,
            Err(ServiceError::Denied(_))
        ));
        // The reviewer answers without a kind.
        assert!(matches!(
            reviews
                .reply(&wt, comment, ThreadActor::Agent(&first), "Ok", Some(ReplyKind::Fixed))
                .await,
            Err(ServiceError::Invalid(_))
        ));
        // The diff it was about is kept, whatever the code does later.
        let kept = reviews.comment_diff(&wt, comment.id).await.unwrap().diff;
        assert!(kept.contains("+    return a / b"), "{kept}");

        // Lines added above move the comment; changing its line marks it.
        std::fs::write(&file, "# calc\ndef div(a, b):\n    return a / b\n").unwrap();
        reviews.reanchor(&wt).await.unwrap();
        let moved = &h.engine.rounds(task.id).await.unwrap()[0].comments[0];
        assert_eq!((moved.line, moved.code_changed_at), (3, None));
        std::fs::write(&file, "# calc\ndef div(a, b):\n    return a / b if b else 0\n").unwrap();
        reviews.reanchor(&wt).await.unwrap();
        assert_eq!(reviews.comment_diff(&wt, comment.id).await.unwrap().diff, kept);
        assert!(
            h.engine.rounds(task.id).await.unwrap()[0].comments[0]
                .code_changed_at
                .is_some()
        );

        // The same reviewer carries on: it hears what changed since its review.
        let started = h.host.created.lock().unwrap().len();
        h.agent_turn(&builder_of(&h, task.id).await, "Handled zero.").await;
        h.wait_for_state(task.id, "review:ai").await;
        let second = reviewer_of(&h, task.id).await;
        assert_eq!(second.id, first.id);
        assert_eq!(h.host.created.lock().unwrap().len(), started, "no new session");
        let prompt = h.host.sent.lock().unwrap().last().unwrap().clone();
        assert!(
            prompt.contains("worked on your review")
                && prompt.contains("[open, answered: Fixed; code changed since]")
                && prompt.contains("Returns 0 for b == 0.")
                && prompt.contains("resolve_review_comment"),
            "{prompt}"
        );
        h.engine
            .press(
                task.id,
                "request_changes",
                Some("Still wrong.".into()),
                None,
                &format!("agent:#{}", second.number),
                Origin::Agent,
            )
            .await
            .unwrap();

        // Round 3 reaches the limit: a person takes over.
        review_round(3).await;
        let task_now = h.tasks.get(task.id).await.unwrap();
        assert_eq!(
            (task_now.state.as_str(), task_now.stage.as_deref()),
            ("review", Some("yours"))
        );
        let rounds = h.engine.rounds(task.id).await.unwrap();
        assert_eq!(rounds.len(), 3);
        assert!(rounds[2].round.handed_over);
        let log = h.tasks.events(task.id).await.unwrap();
        assert!(
            log.iter()
                .any(|e| e.message.starts_with("Round limit reached (3 of 3)"))
        );

        // Back to building from the human review: a new series.
        h.engine
            .press(
                task.id,
                "rework",
                Some("Try once more.".into()),
                None,
                "u",
                Origin::User,
            )
            .await
            .unwrap();
        h.agent_turn(&builder_of(&h, task.id).await, "Done.").await;
        h.wait_for_state(task.id, "review:ai").await;
        let last = reviewer_of(&h, task.id).await;
        assert_ne!(last.id, first.id, "a new series has a fresh reviewer");
        // Not with the reviewers' threads still open.
        let refused = h
            .engine
            .press(
                task.id,
                "approve",
                None,
                None,
                &format!("agent:#{}", last.number),
                Origin::Agent,
            )
            .await;
        assert!(
            matches!(&refused, Err(ServiceError::Conflict(m)) if m.contains("still open") && m.contains("calc.py")),
            "{refused:?}"
        );
        // The last round's comment went to your review at the limit, not to the builder: it goes with
        // the next request for changes, before the reviewer may close it.
        let unsent: Vec<_> = reviews
            .comments(&wt)
            .await
            .unwrap()
            .into_iter()
            .filter(|c| c.is_open() && c.sent_at.is_none())
            .collect();
        assert_eq!(unsent.len(), 1);
        assert!(
            matches!(&refused, Err(ServiceError::Conflict(m)) if m.contains("The builder hasn't got these yet") && m.contains(&unsent[0].id.to_string())),
            "{refused:?}"
        );
        h.engine
            .press(
                task.id,
                "request_changes",
                Some("See the old comment.".into()),
                None,
                &format!("agent:#{}", last.number),
                Origin::Agent,
            )
            .await
            .unwrap();
        h.wait_for_state(task.id, "building").await;
        let sent = h.host.sent.lock().unwrap().last().unwrap().clone();
        assert!(sent.contains(&format!("[comment {}]", unsent[0].id)), "{sent}");
        assert!(reviews.get_comment(&wt, unsent[0].id).await.unwrap().sent_at.is_some());
        h.agent_turn(&builder_of(&h, task.id).await, "Done.").await;
        h.wait_for_state(task.id, "review:ai").await;
        assert_eq!(reviewer_of(&h, task.id).await.id, last.id);
        // The task's reviewer closes them; a person can open one again and close it.
        let open: Vec<_> = reviews
            .comments(&wt)
            .await
            .unwrap()
            .into_iter()
            .filter(|c| c.is_open())
            .collect();
        assert_eq!(open.len(), 2);
        for c in &open {
            reviews.resolve(&wt, c, ThreadActor::Agent(&last)).await.unwrap();
        }
        let closed = reviews.get_comment(&wt, open[0].id).await.unwrap();
        assert_eq!(
            (
                closed.resolved_by_session,
                closed.resolved_by_user,
                closed.replies.len()
            ),
            (Some(last.id), None, 1)
        );
        reviews.reopen(&wt, &closed).await.unwrap();
        reviews
            .resolve(&wt, &closed, ThreadActor::Person(&h.user))
            .await
            .unwrap();
        let closed = reviews.get_comment(&wt, open[0].id).await.unwrap();
        assert_eq!(
            (closed.resolved_by_session, closed.resolved_by_user),
            (None, Some(h.user.id))
        );
        h.engine
            .press(
                task.id,
                "approve",
                None,
                None,
                &format!("agent:#{}", last.number),
                Origin::Agent,
            )
            .await
            .unwrap();
        let now = h.tasks.get(task.id).await.unwrap();
        assert_eq!((now.state.as_str(), now.stage.as_deref()), ("review", Some("yours")));
        let rounds = h.engine.rounds(task.id).await.unwrap();
        // Changes asked for once more in the new series, then approved.
        assert_eq!(
            rounds[3..]
                .iter()
                .map(|r| (r.round.series, r.round.number, r.round.verdict))
                .collect::<Vec<_>>(),
            [(2, 1, Verdict::Changes), (2, 2, Verdict::Approved)]
        );
    }

    async fn builder_of(h: &HarnessId, task: TaskId) -> AgentSession {
        session_with_role(h, task, "builder").await
    }

    async fn reviewer_of(h: &HarnessId, task: TaskId) -> AgentSession {
        session_with_role(h, task, "reviewer").await
    }

    pub(crate) async fn session_with_role(h: &HarnessId, task: TaskId, role: &str) -> AgentSession {
        h.sessions
            .list_for_task(task)
            .await
            .unwrap()
            .into_iter()
            .filter(|s| s.role.as_deref() == Some(role))
            .max_by_key(|s| s.number)
            .unwrap()
    }

    /// A GitHub whose issues the test opens and closes; the list answers by state.
    async fn mock_github_issues(open: Arc<std::sync::Mutex<Vec<bool>>>) -> String {
        use axum::extract::{Path, Query};
        use axum::routing::get;
        let issue = |n: usize, open: bool| {
            serde_json::json!({
                "number": n, "title": format!("Issue {n}"), "body": "", "labels": [],
                "state": if open { "open" } else { "closed" },
                "html_url": format!("https://github.com/acme/app/issues/{n}"),
            })
        };
        let list = open.clone();
        let app = axum::Router::new()
            .route(
                "/repos/acme/app/issues",
                get(move |Query(q): Query<HashMap<String, String>>| {
                    let all = list.lock().unwrap().clone();
                    async move {
                        let page = q.get("page").map_or("1", String::as_str);
                        let want_open = q.get("state").map_or("open", String::as_str) == "open";
                        let items: Vec<_> = all
                            .iter()
                            .enumerate()
                            .filter(|(_, o)| page == "1" && **o == want_open)
                            .map(|(i, o)| issue(i + 1, *o))
                            .collect();
                        axum::Json(items)
                    }
                }),
            )
            .route(
                "/repos/acme/app/issues/{n}",
                get({
                    let open = open.clone();
                    move |Path(n): Path<usize>| {
                        let state = open.lock().unwrap().get(n - 1).copied();
                        async move {
                            match state {
                                Some(o) => Ok(axum::Json(issue(n, o))),
                                None => Err(axum::http::StatusCode::NOT_FOUND),
                            }
                        }
                    }
                })
                .patch(
                    move |Path(n): Path<usize>, axum::Json(body): axum::Json<serde_json::Value>| {
                        let mut all = open.lock().unwrap();
                        let found = all.get_mut(n - 1).map(|o| {
                            *o = body["state"] == "open";
                            issue(n, *o)
                        });
                        async move { found.map(axum::Json).ok_or(axum::http::StatusCode::NOT_FOUND) }
                    },
                ),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn an_issue_closed_upstream_updates_its_task_and_fires_the_trigger() {
        let h = setup().await;
        let mut wf = Workflow::simple();
        let node = |id: &str, step: Step| Node {
            id: id.into(),
            state: ANY_STATE.into(),
            label: None,
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        wf.nodes = vec![
            node("closed", Step::IssueClosed),
            node(
                "done",
                Step::MoveTo {
                    to: "done".into(),
                    stage: None,
                },
            ),
        ];
        wf.edges = vec![stithy_core::Edge::then("closed", "done")];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();

        let upstream = Arc::new(std::sync::Mutex::new(vec![true, true]));
        let source = h
            .imports
            .create(
                &h.project,
                super::super::SourceInput {
                    tracker: "github".into(),
                    name: "GitHub".into(),
                    base_url: mock_github_issues(upstream.clone()).await,
                    username: String::new(),
                    token: Some("tok".into()),
                    query: "acme/app".into(),
                    options: stithy_core::ImportOptions {
                        issues: true,
                        pull_requests: false,
                        ..Default::default()
                    },
                    target_state: None,
                    workflow_rules: Vec::new(),
                    label_map: Vec::new(),
                    import_labels: true,
                    extra_labels: Vec::new(),
                    poll_minutes: 0,
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.imports.sync(&h.project, &source).await.unwrap();
        async fn find(h: &HarnessId, title: &str) -> Task {
            h.tasks
                .list(h.project.id)
                .await
                .unwrap()
                .into_iter()
                .find(|t| t.title == title)
                .unwrap()
        }
        let badge = |t: &Task| (t.links[0].state.clone(), t.links[0].phase.clone());
        assert_eq!(badge(&find(&h, "Issue 1").await), ("open".into(), Some("todo".into())));

        // Closed upstream: gone from the "open" list, looked up on its own.
        upstream.lock().unwrap()[0] = false;
        let synced = h.imports.sync(&h.project, &source).await.unwrap();
        assert_eq!(synced.last_error, None);
        assert_eq!(
            badge(&find(&h, "Issue 1").await),
            ("closed".into(), Some("done".into()))
        );
        h.wait_for_state(find(&h, "Issue 1").await.id, "done").await;
        assert_eq!(find(&h, "Issue 2").await.state, "backlog");

        // Reopened: the task's sync button brings the badge back; nothing moves.
        upstream.lock().unwrap()[0] = true;
        let reopened = find(&h, "Issue 1").await;
        h.imports.sync_task(&h.project, &reopened).await.unwrap();
        let reopened = find(&h, "Issue 1").await;
        assert_eq!(badge(&reopened), ("open".into(), Some("todo".into())));
        assert_eq!(reopened.state, "done");
        // Closed again and synced by hand: the trigger fires again (the task is in Done already).
        upstream.lock().unwrap()[0] = false;
        h.imports.sync_task(&h.project, &reopened).await.unwrap();
        assert_eq!(badge(&find(&h, "Issue 1").await).1, Some("done".into()));

        // An issue that's gone upstream says so.
        upstream.lock().unwrap().pop();
        let gone = h.imports.sync_task(&h.project, &find(&h, "Issue 2").await).await;
        assert!(gone.unwrap_err().to_string().contains("acme/app#2 wasn't found"));
    }

    #[tokio::test]
    async fn a_node_sets_the_ticket_status_without_firing_closed_upstream() {
        let h = setup().await;
        let mut wf = Workflow::simple();
        let node = |id: &str, state: &str, step: Step| Node {
            id: id.into(),
            state: state.into(),
            label: None,
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        wf.nodes = vec![
            node("entered", "done", Step::Entered { from: Vec::new() }),
            node(
                "close",
                "done",
                Step::SetTicketStatus {
                    status: "closed".into(),
                },
            ),
            // Would show that our own close counted as one upstream.
            node("closed", ANY_STATE, Step::IssueClosed),
            node(
                "back",
                ANY_STATE,
                Step::MoveTo {
                    to: "review".into(),
                    stage: None,
                },
            ),
        ];
        wf.edges = vec![
            stithy_core::Edge::then("entered", "close"),
            stithy_core::Edge::then("closed", "back"),
        ];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let upstream = Arc::new(std::sync::Mutex::new(vec![true]));
        let source = h
            .imports
            .create(
                &h.project,
                super::super::SourceInput {
                    tracker: "github".into(),
                    name: "GitHub".into(),
                    base_url: mock_github_issues(upstream.clone()).await,
                    username: String::new(),
                    token: Some("tok".into()),
                    query: "acme/app".into(),
                    options: stithy_core::ImportOptions {
                        pull_requests: false,
                        ..Default::default()
                    },
                    target_state: None,
                    workflow_rules: Vec::new(),
                    label_map: Vec::new(),
                    import_labels: true,
                    extra_labels: Vec::new(),
                    poll_minutes: 0,
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.imports.sync(&h.project, &source).await.unwrap();
        let task = h.tasks.list(h.project.id).await.unwrap().remove(0);
        let local = h
            .tasks
            .create(&h.project, "Not imported", "", &[], None, "t")
            .await
            .unwrap();

        h.engine.move_task(task.id, "done", None, "u").await.unwrap();
        h.engine.move_task(local.id, "done", None, "u").await.unwrap();
        assert_eq!(*upstream.lock().unwrap(), [false]);
        let after = h.tasks.get(task.id).await.unwrap();
        assert_eq!(
            (after.links[0].state.as_str(), after.links[0].phase.as_deref()),
            ("closed", Some("done"))
        );
        let notes: Vec<_> = h
            .tasks
            .events(task.id)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == stithy_core::TaskEventKind::Note)
            .map(|e| e.message)
            .collect();
        assert_eq!(notes, ["Set acme/app#1 to “closed” on GitHub"]);
        // Nothing fired "Issue closed upstream", not even after a sync.
        h.imports.sync(&h.project, &source).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "done");
        assert_eq!(h.tasks.get(local.id).await.unwrap().state, "done");
    }

    #[tokio::test]
    async fn a_new_comment_upstream_fires_its_trigger_with_the_comments() {
        use axum::routing::get;
        let h = setup().await;
        let mut wf = Workflow::simple();
        let node = |id: &str, step: Step| Node {
            id: id.into(),
            state: ANY_STATE.into(),
            label: None,
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        wf.nodes = vec![
            node("commented", Step::IssueCommented),
            node(
                "answer",
                Step::StartSession {
                    harness: stithy_core::HarnessId::CLAUDE,
                    prompt: "Answer this:\n{{input}}".into(),
                    model: None,
                    profile: None,
                    mode: None,
                    agent: None,
                    role: None,
                    follow_up: None,
                    wait: None,
                    leave_out: Vec::new(),
                },
            ),
        ];
        wf.edges = vec![stithy_core::Edge::then("commented", "answer")];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();

        // One issue; its comments and when it changed, as the test sets them.
        let state = Arc::new(std::sync::Mutex::new((
            "2024-05-01T10:00:00Z",
            vec![
                serde_json::json!({ "id": 1, "user": { "login": "ann" }, "body": "Old news.",
                "html_url": "https://github.com/acme/app/issues/1#issuecomment-1", "created_at": "2024-05-01T10:00:00Z" }),
            ],
        )));
        let (list, talk) = (state.clone(), state.clone());
        let app = axum::Router::new()
            .route(
                "/repos/acme/app/issues",
                get(move || {
                    let (updated, comments) = list.lock().unwrap().clone();
                    async move {
                        axum::Json(serde_json::json!([{
                            "number": 1, "title": "Issue 1", "body": "", "labels": [], "state": "open",
                            "html_url": "https://github.com/acme/app/issues/1",
                            "updated_at": updated, "comments": comments.len()
                        }]))
                    }
                }),
            )
            .route(
                "/repos/acme/app/issues/1/comments",
                get(move || {
                    let comments = talk.lock().unwrap().1.clone();
                    async move { axum::Json(comments) }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let source = h
            .imports
            .create(
                &h.project,
                super::super::SourceInput {
                    tracker: "github".into(),
                    name: "GitHub".into(),
                    base_url: format!("http://{addr}"),
                    username: String::new(),
                    token: Some("tok".into()),
                    query: "acme/app".into(),
                    options: stithy_core::ImportOptions {
                        pull_requests: false,
                        ..Default::default()
                    },
                    target_state: None,
                    workflow_rules: Vec::new(),
                    label_map: Vec::new(),
                    import_labels: true,
                    extra_labels: Vec::new(),
                    poll_minutes: 0,
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let synced = h.imports.sync(&h.project, &source).await.unwrap();
        assert_eq!(synced.last_result.as_deref(), Some("1 new, 1 comment"));
        let task = h.tasks.list(h.project.id).await.unwrap().remove(0);
        let sessions = || async { h.store.sessions().list_for_task(task.id).await.unwrap() };

        // The first import's comments aren't news; nor is a sync with nothing new.
        h.imports.sync(&h.project, &source).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(sessions().await.is_empty());

        // Bob comments: an agent starts with what he said.
        {
            let mut s = state.lock().unwrap();
            s.0 = "2024-05-02T10:00:00Z";
            s.1.push(serde_json::json!({ "id": 2, "user": { "login": "bob" }, "body": "It crashes on start.",
                "html_url": "https://github.com/acme/app/issues/1#issuecomment-2", "created_at": "2024-05-02T10:00:00Z" }));
        }
        let synced = h.imports.sync(&h.project, &source).await.unwrap();
        assert_eq!(synced.last_result.as_deref(), Some("1 comment"));
        for _ in 0..100 {
            if !sessions().await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let started = sessions().await;
        assert_eq!(started.len(), 1);
        // The session's row comes before its agent starts.
        for _ in 0..100 {
            if !h.host.created.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let sent = h.host.created.lock().unwrap()[0].1.last().unwrap().clone();
        assert!(
            sent.contains("Answer this:\nbob on acme/app#1:\nIt crashes on start.") && !sent.contains("Old news."),
            "{sent}"
        );
    }

    #[tokio::test]
    async fn commands_belong_to_whoever_wrote_them() {
        let h = setup().await;
        let other = h
            .store
            .users()
            .create(&Username::parse("o").unwrap(), "h", false)
            .await
            .unwrap();
        let with = |command: &str, x: f64| {
            let mut wf = Workflow::simple();
            wf.nodes.push(Node {
                id: "run".into(),
                state: ANY_STATE.into(),
                label: None,
                x,
                y: 0.0,
                stages: Vec::new(),
                step: Step::RunCommand {
                    command: command.into(),
                    timeout_minutes: None,
                    author: None,
                },
            });
            wf.validate().unwrap();
            wf
        };
        let id = h.tasks.default_workflow(h.project.id).await.unwrap().id;
        let save = |wf: Workflow, by: Option<UserId>| {
            let h = &h;
            async move { h.tasks.set_workflow(&h.project, id, &wf, "t", by).await.unwrap() }
        };
        let author = |command: &'static str| {
            let h = &h;
            async move { h.tasks.command_author(id, "run", command).await.unwrap() }
        };
        save(with("make", 0.0), Some(h.user.id)).await;
        assert_eq!(author("make").await, Some(h.user.id));
        // Saved by someone else with the command as it was: still the writer's.
        save(with("make", 40.0), Some(other.id)).await;
        assert_eq!(author("make").await, Some(h.user.id));
        // Changed: the one who changed it wrote it now, and the old text is nobody's.
        save(with("make test", 40.0), Some(other.id)).await;
        assert_eq!(author("make test").await, Some(other.id));
        assert_eq!(author("make").await, None);
        // Changed without a user (a test, a seed): nobody's.
        save(with("rm -rf build", 40.0), None).await;
        assert_eq!(author("rm -rf build").await, None);
        // Gone from the workflow: gone.
        save(Workflow::simple(), Some(h.user.id)).await;
        assert!(h.store.command_authors().for_workflow(id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn commands_run_in_the_background_and_pass_their_result_on() {
        let h = setup().await;
        let mut signals = h.tasks.subscribe_signals();
        let mut wf = Workflow::simple();
        let node = |id: &str, label: Option<&str>, step: Step| Node {
            id: id.into(),
            state: ANY_STATE.into(),
            label: label.map(Into::into),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let button = |id: &str| {
            node(
                id,
                Some(id),
                Step::Button {
                    input: None,
                    by: PressedBy::People,
                },
            )
        };
        let run = |id: &str, name: &str, command: &str| {
            node(
                id,
                Some(name),
                Step::RunCommand {
                    command: command.into(),
                    timeout_minutes: None,
                    author: None,
                },
            )
        };
        wf.nodes = vec![
            button("check"),
            // The input on stdin and in the environment; the result in $STITHY_OUTPUT.
            run(
                "run-check",
                "Check it",
                r#"read -r line; printf '%s|%s|%s|%s' "$line" "$STITHY_INPUT" "$STITHY_TASK_TITLE" "$STITHY_DOC_PLAN" > "$STITHY_OUTPUT"; echo "to the log"; echo "an error" >&2"#,
            ),
            // It goes on when what the command passed on mentions the plan.
            node(
                "has-plan",
                None,
                Step::If {
                    value: "{{output}}".into(),
                    test: stithy_core::Test::Contains,
                    pattern: "THE PLAN".into(),
                },
            ),
            node(
                "answer",
                None,
                Step::StartSession {
                    harness: stithy_core::HarnessId::CLAUDE,
                    // The command line is never a template; prompts are.
                    prompt: "Passed: {{output}} after {{input}}".into(),
                    model: None,
                    profile: None,
                    mode: None,
                    agent: None,
                    role: None,
                    follow_up: None,
                    wait: None,
                    leave_out: Vec::new(),
                },
            ),
            button("lint"),
            run("run-lint", "lint", "echo 'line 1'; echo 'bad: x'; exit 3"),
            node(
                "to-review",
                None,
                Step::MoveTo {
                    to: "review".into(),
                    stage: None,
                },
            ),
            button("slow"),
            run("run-slow", "slow", "sleep 30; echo done"),
        ];
        let edge = |from: &str, to: &str| stithy_core::Edge::then(from, to);
        wf.edges = vec![
            edge("check", "run-check"),
            edge("run-check", "has-plan"),
            stithy_core::Edge {
                on: stithy_core::Outcome::Yes,
                ..edge("has-plan", "answer")
            },
            edge("lint", "run-lint"),
            // A failed command goes on by "if it fails"; nothing follows its success.
            stithy_core::Edge {
                on: stithy_core::Outcome::Failed,
                ..edge("run-lint", "to-review")
            },
            edge("slow", "run-slow"),
        ];
        wf.validate().unwrap();
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h
            .tasks
            .create(&h.project, "Fix $(rm -rf ~) `x`", "", &[], None, "t")
            .await
            .unwrap();
        h.tasks
            .set_document(&task, "plan", "the plan", "user:u", None)
            .await
            .unwrap();
        let runs = || async { h.engine.command_runs(task.id).await.unwrap() };
        let ended = |name: &'static str| async move {
            for _ in 0..200 {
                if let Some(r) = runs()
                    .await
                    .into_iter()
                    .find(|r| r.name == name && r.state != CommandRunState::Running)
                {
                    return r;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("{name} never ended");
        };

        // The chain goes on once the command succeeded: the If finds the plan in its
        // result, and the agent gets the result as {{output}}, the chain's input as {{input}}.
        h.engine
            .press(task.id, "check", Some("hello".into()), None, "user:u", Origin::User)
            .await
            .unwrap();
        let check = ended("Check it").await;
        assert_eq!(check.state, CommandRunState::Succeeded);
        assert_eq!(check.exit_code, Some(0));
        for _ in 0..100 {
            if !h.host.created.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let sent = h.host.created.lock().unwrap()[0].1.last().unwrap().clone();
        assert!(
            sent.contains("Passed: hello|hello|Fix $(rm -rf ~) `x`|the plan after hello"),
            "{sent}"
        );
        // Its log is one of the task's outputs, both streams.
        let (log, text) = h
            .store
            .outputs()
            .get(task.id, check.output_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        // Named after the step, as an output's name has to be.
        assert_eq!(log.name, "check-it");
        assert!(text.contains("to the log") && text.contains("an error"), "{text}");

        // A failure goes on by its "if it fails" edge.
        h.engine
            .press(task.id, "lint", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        let lint = ended("lint").await;
        assert_eq!((lint.state, lint.exit_code), (CommandRunState::Failed, Some(3)));
        h.wait_for_state(task.id, "review").await;

        // A stopped command fires nothing.
        h.engine
            .press(task.id, "slow", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        let slow = runs().await.into_iter().find(|r| r.name == "slow").unwrap();
        assert_eq!(slow.state, CommandRunState::Running);
        // One run of a command at a time.
        let again = h
            .engine
            .press(task.id, "slow", None, None, "user:u", Origin::User)
            .await
            .unwrap_err();
        assert!(again.to_string().contains("still running"), "{again}");
        let task_now = h.tasks.get(task.id).await.unwrap();
        let stopped = h.engine.stop_command(&task_now, slow.id, "user:u").await.unwrap();
        assert_eq!(stopped.state, CommandRunState::Stopped);
        assert!(h.engine.stop_command(&task_now, slow.id, "user:u").await.is_err());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "review");
        assert_eq!(
            runs().await.into_iter().find(|r| r.name == "slow").unwrap().state,
            CommandRunState::Stopped
        );

        // The timeline tells how each went.
        let story = super::super::story::story(&h.store, &h.project, &task_now, None, None)
            .await
            .unwrap();
        let titles: Vec<_> = story
            .entries
            .iter()
            .filter(|e| e.kind == stithy_core::StoryKind::Command)
            .map(|e| e.title.clone())
            .collect();
        assert!(titles[0].starts_with("“Check it” succeeded in "), "{titles:?}");
        assert!(titles[1].starts_with("“lint” failed (exit 3) after "), "{titles:?}");
        assert_eq!(titles.len(), 2, "{titles:?}");
        // The log isn't a second entry.
        assert!(!story.entries.iter().any(|e| e.kind == stithy_core::StoryKind::Output));
        // A failure that goes on by "if it fails" holds nothing up.
        assert!(std::iter::from_fn(|| signals.try_recv().ok()).all(|s| s.event != "step.failed"));
    }

    /// A workflow in `in_progress`: arriving runs `decide`, whose ways move
    /// the task to Review (`review`) or Done (`skip`); "if it fails" to Backlog.
    fn deciding(decide: Step) -> Workflow {
        let node = |id: &str, step: Step| Node {
            id: id.into(),
            state: "in_progress".into(),
            label: Some(id.into()),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let to = |to: &str| Step::MoveTo {
            to: to.into(),
            stage: None,
        };
        let on = |from: &str, to: &str, on: Outcome| stithy_core::Edge {
            from: from.into(),
            to: to.into(),
            on,
        };
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            node("arrive", Step::Entered { from: Vec::new() }),
            node("decide", decide),
            node("to_review", to("review")),
            node("to_done", to("done")),
            node("to_backlog", to("backlog")),
        ];
        wf.edges = vec![
            stithy_core::Edge::then("arrive", "decide"),
            on("decide", "to_review", Outcome::Choice("review".into())),
            on("decide", "to_done", Outcome::Choice("skip".into())),
            on("decide", "to_backlog", Outcome::Failed),
        ];
        wf.validate().unwrap();
        wf
    }

    fn ways() -> Vec<Choice> {
        vec![
            Choice::named("review", "anything that changes behaviour"),
            Choice::named("skip", "only typos"),
        ]
    }

    async fn state_becomes(h: &HarnessId, task: TaskId, want: &str) -> String {
        let mut state = String::new();
        for _ in 0..200 {
            state = h.tasks.get(task).await.unwrap().state;
            if state == want {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        state
    }

    #[tokio::test]
    async fn an_agent_decides_which_way_the_task_goes() {
        let h = setup().await;
        let wf = deciding(Step::Decide {
            prompt: "Does {{task.title}} need a review?".into(),
            choices: ways(),
            harness: stithy_core::HarnessId::CLAUDE,
            model: None,
            profile: None,
            agent: None,
        });
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h
            .tasks
            .create(&h.project, "Fix a typo", "", &[], None, "t")
            .await
            .unwrap();

        h.engine.move_task(task.id, "in_progress", None, "u").await.unwrap();
        let decider = h.sessions.list_for_task(task.id).await.unwrap().pop().expect("started");
        assert_eq!(decider.role.as_deref(), Some(DECIDER_ROLE));
        assert_eq!(decider.permission_mode.as_deref(), Some("plan"));
        let asked = h.host.created.lock().unwrap()[0].1.last().unwrap().clone();
        assert!(
            asked.starts_with("Does Fix a typo need a review?") && asked.contains("- `skip`: only typos"),
            "{asked}"
        );

        // It chooses during its turn (a new turn starts without a choice).
        h.hook(
            &decider,
            json!({"hook_event_name": "UserPromptSubmit", "session_id": "h"}),
        )
        .await;
        h.sessions
            .record_choice(decider.id, "skip", "Only a comment changed.")
            .await
            .unwrap();
        h.hook(
            &decider,
            json!({"hook_event_name": "Stop", "last_assistant_message": "Skip it."}),
        )
        .await;
        assert_eq!(state_becomes(&h, task.id, "done").await, "done");
        // The move is logged just after it.
        let mut log = Vec::new();
        for _ in 0..250 {
            log = h
                .tasks
                .events(task.id)
                .await
                .unwrap()
                .into_iter()
                .map(|e| e.message)
                .collect();
            if log
                .iter()
                .any(|m| m.starts_with("“decide” decided: Skip: In progress → Done"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            log.iter()
                .any(|m| m.starts_with("“decide” decided: Skip: In progress → Done")),
            "{log:#?}"
        );
        // It decided; it's stopped, and its turn fired nothing else.
        for _ in 0..100 {
            if !h.sessions.get(decider.id).await.unwrap().state.is_running() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!h.sessions.get(decider.id).await.unwrap().state.is_running());
    }

    #[tokio::test]
    async fn an_agent_that_doesnt_choose_is_asked_once_more_then_it_fails() {
        let h = setup().await;
        let wf = deciding(Step::Decide {
            prompt: "Review?".into(),
            choices: ways(),
            harness: stithy_core::HarnessId::CLAUDE,
            model: None,
            profile: None,
            agent: None,
        });
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Tidy", "", &[], None, "t").await.unwrap();
        h.engine.move_task(task.id, "in_progress", None, "u").await.unwrap();
        let decider = h.sessions.list_for_task(task.id).await.unwrap().pop().expect("started");

        h.agent_turn(&decider, "Hmm.").await;
        for _ in 0..100 {
            if !h.host.sent.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(h.host.sent.lock().unwrap().last().unwrap().contains("call `choose`"));
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "in_progress");

        h.agent_turn(&decider, "Still not sure.").await;
        assert_eq!(state_becomes(&h, task.id, "backlog").await, "backlog");
    }

    #[tokio::test]
    async fn a_script_decides_by_the_way_it_prints() {
        let h = setup().await;
        for (script, want) in [
            ("echo skip", "done"),
            ("printf 'review\\n' > \"$STITHY_OUTPUT\"; echo skip", "review"),
            ("echo maybe", "backlog"),
            ("echo skip; exit 1", "backlog"),
        ] {
            let wf = deciding(Step::DecideByScript {
                command: script.into(),
                choices: ways(),
                timeout_minutes: None,
            });
            h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
            let task = h.tasks.create(&h.project, script, "", &[], None, "t").await.unwrap();
            h.engine.move_task(task.id, "in_progress", None, "u").await.unwrap();
            assert_eq!(state_becomes(&h, task.id, want).await, want, "{script}");
        }
    }

    #[tokio::test]
    async fn a_label_is_taken_off_every_task_of_the_project() {
        let h = setup().await;
        let labels = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let a = h
            .tasks
            .create(&h.project, "A", "", &labels(&["Bug", "ui"]), None, "t")
            .await
            .unwrap();
        let b = h
            .tasks
            .create(&h.project, "B", "", &labels(&["bug"]), None, "t")
            .await
            .unwrap();
        let c = h
            .tasks
            .create(&h.project, "C", "", &labels(&["ui"]), None, "t")
            .await
            .unwrap();
        assert_eq!(h.tasks.remove_label(h.project.id, "bug", "user:t").await.unwrap(), 2);
        assert_eq!(h.tasks.get(a.id).await.unwrap().labels, ["ui"]);
        assert!(h.tasks.get(b.id).await.unwrap().labels.is_empty());
        assert_eq!(h.tasks.get(c.id).await.unwrap().labels, ["ui"]);
        assert_eq!(h.tasks.remove_label(h.project.id, "bug", "user:t").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_workflow_with_an_ai_review_brings_its_reviewer_along() {
        let h = setup().await;
        let names = |h: &HarnessId| {
            let store = h.store.clone();
            let project = h.project.id;
            async move {
                store
                    .library()
                    .list(Some(project))
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|i| i.name)
                    .collect::<Vec<_>>()
            }
        };
        assert!(names(&h).await.is_empty());
        let wf = Workflow::build_review();
        h.tasks.set_default_definition(&h.project, &wf, "t").await.unwrap();
        assert_eq!(names(&h).await, ["code-reviewer"]);
        let item = h.store.library().list(Some(h.project.id)).await.unwrap().remove(0);
        assert_eq!(item.project_id, Some(h.project.id));
        assert_eq!(item.spec, stithy_core::library::example_code_reviewer());
        // Saved again, or another workflow with it: still one.
        h.tasks.set_default_definition(&h.project, &wf, "t").await.unwrap();
        let mut other = wf.clone();
        other.name = "Again".into();
        h.tasks.add_workflow(&h.project, &other, None).await.unwrap();
        assert_eq!(names(&h).await, ["code-reviewer"]);
    }

    #[tokio::test]
    async fn a_move_can_go_into_a_stage() {
        let h = setup().await;
        let mut wf = Workflow::build_review();
        let start = wf.nodes.iter_mut().find(|n| n.id == "start").unwrap();
        start.label = Some("Straight to you".into());
        let to = wf
            .nodes
            .iter_mut()
            .find(|n| n.state == "backlog" && matches!(n.step, Step::MoveTo { .. }))
            .unwrap();
        to.step = Step::MoveTo {
            to: "review".into(),
            stage: Some("yours".into()),
        };
        wf.validate().unwrap();
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Small", "", &[], None, "t").await.unwrap();
        let task = h
            .engine
            .press(task.id, "start", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        assert_eq!((task.state.as_str(), task.stage.as_deref()), ("review", Some("yours")));
        // No reviewer: its stage was skipped.
        assert!(
            h.sessions
                .list_for_task(task.id)
                .await
                .unwrap()
                .iter()
                .all(|s| s.role.as_deref() != Some("reviewer"))
        );
    }
}

#[cfg(test)]
mod gate_tests {
    use stithy_core::{Edge, PressedBy, Test};

    use super::tests::setup;
    use super::*;

    fn node(id: &str, state: &str, label: Option<&str>, step: Step) -> Node {
        Node {
            id: id.into(),
            state: state.into(),
            label: label.map(str::to_owned),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        }
    }

    /// Review lets a task in once it has a summary; Done once CI passed.
    fn gated(on_refusal: bool) -> Workflow {
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            node(
                "summary",
                "review",
                None,
                Step::Require {
                    value: "{{doc.summary}}".into(),
                    test: Test::Empty,
                    pattern: String::new(),
                    not: true,
                    message: None,
                },
            ),
            node(
                "ci",
                "done",
                None,
                Step::ChecksPassed {
                    message: None,
                    let_through: false,
                },
            ),
            node(
                "send",
                "in_progress",
                Some("Send to review"),
                Step::Button {
                    input: None,
                    by: PressedBy::People,
                },
            ),
            node(
                "to_review",
                "in_progress",
                None,
                Step::MoveTo {
                    to: "review".into(),
                    stage: None,
                },
            ),
        ];
        wf.edges = vec![Edge::then("send", "to_review")];
        if on_refusal {
            wf.nodes.push(node(
                "why",
                "in_progress",
                None,
                Step::If {
                    value: "{{output}}".into(),
                    test: Test::Contains,
                    pattern: "summary is empty".into(),
                },
            ));
            let mut failed = Edge::then("to_review", "why");
            failed.on = Outcome::Failed;
            wf.edges.push(failed);
        }
        wf.validate().unwrap();
        wf
    }

    fn refusal(e: ServiceError) -> stithy_core::flow::MoveRefusal {
        match e {
            ServiceError::Refused(r) => *r,
            other => panic!("not refused: {other:?}"),
        }
    }

    async fn log(h: &super::tests::HarnessId, task: TaskId) -> Vec<String> {
        h.tasks
            .events(task)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == TaskEventKind::Gate)
            .map(|e| e.message)
            .collect()
    }

    #[tokio::test]
    async fn a_gate_refuses_a_move_until_it_holds_and_moves_back_skip_it() {
        let h = setup().await;
        let mut signals = h.tasks.subscribe_signals();
        h.tasks
            .set_default_definition(&h.project, &gated(false), "t")
            .await
            .unwrap();
        let task = h
            .tasks
            .create(&h.project, "Book rooms", "", &[], None, "t")
            .await
            .unwrap();

        // No summary yet: Review refuses, the task stays, and says why.
        let refused = refusal(
            h.engine
                .move_task(task.id, "review", None, "agent:#1")
                .await
                .unwrap_err(),
        );
        assert_eq!((refused.from.as_str(), refused.to.as_str()), ("Backlog", "Review"));
        assert!(!refused.can_force, "an agent may not move it anyway");
        assert_eq!(refused.gates.len(), 1);
        assert_eq!(refused.gates[0].name, "Require");
        assert_eq!(refused.gates[0].reason.as_deref(), Some("doc.summary is empty"));
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "backlog");
        assert_eq!(
            log(&h, task.id).await,
            ["not moved to Review\n\nRequire: doc.summary is empty"]
        );
        let signals: Vec<_> = std::iter::from_fn(|| signals.try_recv().ok()).collect();
        assert!(signals.iter().any(|s| s.event == "gate.refused"), "{signals:?}");

        // With one, it goes in; back to In progress needs nothing.
        h.tasks
            .set_document(&task, "summary", "Hourly slots.", "t", None)
            .await
            .unwrap();
        let task = h.engine.move_task(task.id, "review", None, "agent:#1").await.unwrap();
        assert_eq!(task.state, "review");
        let task = h
            .engine
            .move_task(task.id, "in_progress", None, "agent:#1")
            .await
            .unwrap();
        assert_eq!(task.state, "in_progress");

        // CI can't tell without a branch: Done refuses. An owner moves it anyway, noted.
        let refused = refusal(h.engine.move_task(task.id, "done", None, "user:u").await.unwrap_err());
        assert!(refused.gates[0].unsure && refused.can_force, "{refused:?}");
        let task = h
            .engine
            .move_task_with(task.id, "done", None, "user:u", true)
            .await
            .unwrap();
        assert_eq!(task.state, "done");
        assert!(
            log(&h, task.id)
                .await
                .iter()
                .any(|m| m.starts_with("moved to Done past its gates\n\nCI passed: the task has no branch yet")),
            "{:?}",
            log(&h, task.id).await
        );
    }

    #[tokio::test]
    async fn a_refused_move_in_a_chain_fails_its_step_and_goes_on_by_if_it_fails() {
        let h = setup().await;
        h.tasks
            .set_default_definition(&h.project, &gated(false), "t")
            .await
            .unwrap();
        let task = h
            .tasks
            .create(&h.project, "Book rooms", "", &[], None, "t")
            .await
            .unwrap();
        let task = h.engine.move_task(task.id, "in_progress", None, "u").await.unwrap();

        // Nothing after "If it fails": the press is refused, the task stays.
        let e = h
            .engine
            .press(task.id, "send", None, None, "user:u", Origin::User)
            .await
            .unwrap_err();
        assert_eq!(refusal(e).to_state, "review");
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "in_progress");
        assert_eq!(
            log(&h, task.id).await,
            ["Send to review: not moved to Review\n\nRequire: doc.summary is empty"]
        );

        // With a step after it: that runs, with why as its {{output}}.
        h.tasks
            .set_default_definition(&h.project, &gated(true), "t")
            .await
            .unwrap();
        let task = h
            .engine
            .press(task.id, "send", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        assert_eq!(task.state, "in_progress");
        let flows = h.store.flow_runs();
        let run = flows.for_task(task.id, 1).await.unwrap().pop().unwrap();
        let steps: Vec<(String, String)> = flows
            .steps(run.id)
            .await
            .unwrap()
            .into_iter()
            .map(|s| (s.node_id, s.state))
            .collect();
        assert_eq!(
            steps,
            [("to_review".into(), "failed".into()), ("why".into(), "yes".into())]
        );

        // An owner's Move anyway takes the press's move past the gate.
        let task = h
            .engine
            .press_with(task.id, "send", None, None, "user:u", Origin::User, true)
            .await
            .unwrap();
        assert_eq!(task.state, "review");
    }
}
