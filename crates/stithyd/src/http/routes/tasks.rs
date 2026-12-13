use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use stithy_core::{
    AgentSession, Block, BlockInfo, BlockResult, CommandRun, CommandRunId, CommandRunState, Composition, HarnessId,
    Placement, Project, ProjectId, ProjectWorkflow, Task, TaskButton, TaskDocument, TaskEvent, TaskId, TaskRound,
    TaskTerminal, TaskTerminalId, UploadId, User, UserId, Workflow, WorkflowId, WorktreeId,
};
use ts_rs::TS;

use crate::http::session::CurrentUser;
use crate::http::{ApiError, ApiJson, AppState};
use crate::services::{AgentChoice, AgentOverride, Origin, RoundView, TaskFileView, WorktreeChoice};

fn actor(current: &CurrentUser) -> String {
    format!("user:{}", current.user.username)
}

pub(super) async fn owned_task(
    state: &AppState,
    current: &CurrentUser,
    id: TaskId,
) -> Result<(Task, Project), ApiError> {
    let task = state.tasks().get(id).await?;
    let project = state.projects().get_owned(&current.user, task.project_id).await?;
    Ok((task, project))
}

#[derive(Deserialize)]
pub(super) struct ComposeQuery {
    project: Option<ProjectId>,
}

/// The blocks workflows are built from.
pub(super) async fn blocks(_current: CurrentUser) -> Json<Vec<BlockInfo>> {
    Json(Workflow::blocks())
}

/// A new workflow from blocks (not saved); for the tutorial's example
/// project, run by the demo agent.
pub(super) async fn compose(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(q): Query<ComposeQuery>,
    ApiJson(mut c): ApiJson<Composition>,
) -> Result<Json<Workflow>, ApiError> {
    if let Some(id) = q.project {
        let project = state.projects().get_owned(&current.user, id).await?;
        if state.projects().is_example(project.id).await? {
            c.harness = Some(HarnessId::DEMO);
        }
    }
    let mut workflow = Workflow::compose(&c);
    workflow.fit_harnesses(state.sessions().catalog());
    Ok(Json(workflow))
}

#[derive(Deserialize, TS)]
pub(super) struct AddBlock {
    workflow: Workflow,
    block: Block,
    at: Placement,
    #[serde(default)]
    #[ts(optional)]
    back_to: Option<String>,
}

/// The workflow with a block added (not saved), and what to check.
pub(super) async fn add_block(
    State(state): State<AppState>,
    _current: CurrentUser,
    ApiJson(req): ApiJson<AddBlock>,
) -> Result<Json<BlockResult>, ApiError> {
    let mut result = req
        .workflow
        .add_block(req.block, &req.at, req.back_to.as_deref())
        .map_err(|e| ApiError::BadRequest(e.0))?;
    result.workflow.fit_harnesses(state.sessions().catalog());
    Ok(Json(result))
}

/// Columns to take out of a workflow, with their wiring (not saved).
#[derive(Deserialize, TS)]
pub(super) struct RemoveStates {
    workflow: Workflow,
    states: Vec<String>,
}

pub(super) async fn remove_states(
    _current: CurrentUser,
    ApiJson(req): ApiJson<RemoveStates>,
) -> Result<Json<BlockResult>, ApiError> {
    req.workflow
        .remove_states(&req.states)
        .map(Json)
        .map_err(|e| ApiError::BadRequest(e.0))
}

/// A block of a workflow (by its place in `origins`) to give a skip button
/// with this text, or none (not saved).
#[derive(Deserialize, TS)]
pub(super) struct SetSkip {
    workflow: Workflow,
    origin: usize,
    #[serde(default)]
    #[ts(optional)]
    skip: Option<String>,
}

pub(super) async fn set_skip(
    _current: CurrentUser,
    ApiJson(req): ApiJson<SetSkip>,
) -> Result<Json<BlockResult>, ApiError> {
    req.workflow
        .set_skip(req.origin, req.skip.as_deref())
        .map(Json)
        .map_err(|e| ApiError::BadRequest(e.0))
}

/// Which of the project's workflows; none: the default.
#[derive(Deserialize)]
pub(super) struct WhichWorkflow {
    workflow: Option<WorkflowId>,
}

async fn which(state: &AppState, project: ProjectId, which: Option<WorkflowId>) -> Result<ProjectWorkflow, ApiError> {
    Ok(match which {
        Some(id) => state.tasks().project_workflow(project, id).await?,
        None => state.tasks().default_workflow(project).await?,
    })
}

pub(super) async fn get_workflow(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    Query(q): Query<WhichWorkflow>,
) -> Result<Json<Workflow>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    Ok(Json(which(&state, project.id, q.workflow).await?.workflow))
}

/// Changing a project's workflows is for its owners and admins, like its
/// other settings: members work in them.
pub(super) async fn set_workflow(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    Query(q): Query<WhichWorkflow>,
    ApiJson(workflow): ApiJson<Workflow>,
) -> Result<Json<Workflow>, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    let target = which(&state, project.id, q.workflow).await?;
    state
        .tasks()
        .set_workflow(&project, target.id, &workflow, &actor(&current), Some(current.user.id))
        .await?;
    Ok(Json(workflow))
}

pub(super) async fn list_workflows(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<Vec<ProjectWorkflow>>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    Ok(Json(state.tasks().workflows(project.id).await?))
}

pub(super) async fn add_workflow(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(workflow): ApiJson<Workflow>,
) -> Result<(StatusCode, Json<ProjectWorkflow>), ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    let added = state
        .tasks()
        .add_workflow(&project, &workflow, Some(current.user.id))
        .await?;
    Ok((StatusCode::CREATED, Json(added)))
}

pub(super) async fn set_default_workflow(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, workflow)): Path<(ProjectId, WorkflowId)>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    state.tasks().set_default_workflow(&project, workflow).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn reorder_workflows(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(ids): ApiJson<Vec<WorkflowId>>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    state.tasks().reorder_workflows(&project, &ids).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct DeleteWorkflow {
    /// Where its tasks go.
    move_to: WorkflowId,
}

pub(super) async fn delete_workflow(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, workflow)): Path<(ProjectId, WorkflowId)>,
    Query(q): Query<DeleteWorkflow>,
) -> Result<StatusCode, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    state
        .tasks()
        .delete_workflow(&project, workflow, q.move_to, &actor(&current))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct SwitchWorkflow {
    workflow_id: WorkflowId,
}

pub(super) async fn switch_workflow(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<SwitchWorkflow>,
) -> Result<Json<Task>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(
        state
            .tasks()
            .switch_workflow(&task, req.workflow_id, &actor(&current))
            .await?,
    ))
}

#[derive(Serialize, TS)]
pub(super) struct Board {
    /// The workflow shown (the one asked for, else the default), and its id.
    workflow: Workflow,
    workflow_id: WorkflowId,
    /// All of the project's workflows, in order: to switch between, and for
    /// the state names of tasks in the others.
    workflows: Vec<ProjectWorkflow>,
    /// All of the project's tasks; a task without a workflow of its own is
    /// in the default one.
    tasks: Vec<Task>,
    /// Each task's latest review round, for the "Review 2/3" badge.
    rounds: Vec<TaskRound>,
}

pub(super) async fn board(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    Query(q): Query<WhichWorkflow>,
) -> Result<Json<Board>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let workflows = state.tasks().workflows(project.id).await?;
    let shown = which(&state, project.id, q.workflow).await?;
    Ok(Json(Board {
        workflow: shown.workflow,
        workflow_id: shown.id,
        workflows,
        tasks: state.tasks().list(project.id).await?,
        rounds: state.store().rounds().latest_per_task(project.id).await?,
    }))
}

#[derive(Deserialize)]
pub(super) struct NewTask {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    labels: Vec<String>,
    /// Its workflow; by default the project's default.
    workflow_id: Option<WorkflowId>,
    /// Where the work happens; by default a new worktree once work starts.
    worktree: Option<WorktreeChoice>,
    /// Who it's for; by default nobody.
    #[serde(default)]
    assignee_id: Option<UserId>,
    /// The task it is split off; it then takes that task's workflow.
    #[serde(default)]
    parent_id: Option<TaskId>,
}

pub(super) async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<NewTask>,
) -> Result<(StatusCode, Json<Task>), ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    let actor = actor(&current);
    // Checked before the task exists.
    let assignee = match req.assignee_id {
        Some(user) => Some(person(&state, &project, user).await?),
        None => None,
    };
    let task = match req.parent_id {
        Some(parent) => {
            let parent = state.tasks().get(parent).await?;
            state
                .tasks()
                .create_sub(&project, &parent, &req.title, &req.description, &req.labels, &actor)
                .await?
        }
        None => {
            state
                .tasks()
                .create(
                    &project,
                    &req.title,
                    &req.description,
                    &req.labels,
                    req.workflow_id,
                    &actor,
                )
                .await?
        }
    };
    let task = match req.worktree {
        Some(choice) => match state.engine().set_task_worktree(task.id, choice, &actor).await {
            Ok(task) => task,
            Err(e) => {
                // Don't leave a task behind that the user thinks failed.
                state.tasks().delete(&task).await?;
                return Err(e.into());
            }
        },
        None => task,
    };
    let task = match assignee {
        Some(user) => state.tasks().assign(&task, Some(&user), &actor).await?,
        None => task,
    };
    Ok((StatusCode::CREATED, Json(task)))
}

#[derive(Serialize, TS)]
pub(super) struct TaskDetail {
    #[serde(flatten)]
    task: Task,
    documents: Vec<DocumentSummary>,
    /// Buttons of the current state.
    buttons: Vec<TaskButton>,
    /// The workflow's commands running for it.
    commands: Vec<CommandRun>,
    /// Its open terminals.
    terminals: Vec<TaskTerminal>,
    /// A terminal may be opened in the project's sandbox.
    terminal_sandbox: bool,
    /// The task it was split off.
    parent: Option<RelatedTask>,
    /// The tasks split off it, by number.
    sub_tasks: Vec<RelatedTask>,
}

/// Another task, as a task's page names it.
#[derive(Serialize, TS)]
pub(super) struct RelatedTask {
    id: TaskId,
    number: i64,
    title: String,
    /// The name of the column it is in.
    column: String,
    /// It is in its workflow's last column.
    done: bool,
}

async fn task_ref(state: &AppState, task: Task) -> Result<RelatedTask, ApiError> {
    let workflow = state.tasks().task_workflow(&task).await?.workflow;
    Ok(RelatedTask {
        id: task.id,
        number: task.number,
        column: workflow.place_name(&task.state, None),
        done: workflow.states.last().is_some_and(|s| s.id == task.state),
        title: task.title,
    })
}

#[derive(Serialize, TS)]
pub(super) struct DocumentSummary {
    name: String,
    version: i64,
    author: String,
    created_at: i64,
}

pub(super) async fn get(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<TaskDetail>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    let documents = state
        .tasks()
        .documents(task.id)
        .await?
        .into_iter()
        .map(|d| DocumentSummary {
            name: d.name,
            version: d.version,
            author: d.author,
            created_at: d.created_at,
        })
        .collect();
    let buttons = state.engine().available(&task).await?;
    let commands = state
        .engine()
        .command_runs(task.id)
        .await?
        .into_iter()
        .filter(|r| r.state == CommandRunState::Running)
        .collect();
    let terminals = state
        .terminals()
        .list(&task)
        .await?
        .into_iter()
        .filter(|t| t.ended_at.is_none())
        .collect();
    let terminal_sandbox = state.terminals().sandbox_offered(&task).await.unwrap_or(false);
    let parent = match task.parent_id {
        Some(parent) => Some(task_ref(&state, state.tasks().get(parent).await?).await?),
        None => None,
    };
    let mut sub_tasks = Vec::new();
    for sub in state.tasks().sub_tasks(task.id).await? {
        sub_tasks.push(task_ref(&state, sub).await?);
    }
    Ok(Json(TaskDetail {
        task,
        documents,
        buttons,
        commands,
        terminals,
        terminal_sandbox,
        parent,
        sub_tasks,
    }))
}

#[derive(Deserialize)]
pub(super) struct UpdateTask {
    title: Option<String>,
    description: Option<String>,
    labels: Option<Vec<String>>,
}

pub(super) async fn update(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<UpdateTask>,
) -> Result<Json<Task>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    let task = state
        .tasks()
        .update(
            &task,
            req.title.as_deref(),
            req.description.as_deref(),
            req.labels.as_deref(),
            &actor(&current),
        )
        .await?;
    Ok(Json(task))
}

/// A label to take off every task of the project.
#[derive(Deserialize, TS)]
pub(super) struct RemoveLabel {
    label: String,
}

/// How many tasks had the label.
#[derive(Serialize, TS)]
pub(super) struct LabelRemoved {
    tasks: usize,
}

pub(super) async fn remove_label(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
    ApiJson(req): ApiJson<RemoveLabel>,
) -> Result<Json<LabelRemoved>, ApiError> {
    let project = state.projects().get_managed(&current.user, id).await?;
    let tasks = state
        .tasks()
        .remove_label(project.id, &req.label, &actor(&current))
        .await?;
    Ok(Json(LabelRemoved { tasks }))
}

/// Someone a project's tasks can be assigned to.
#[derive(Debug, Serialize, TS)]
pub struct Person {
    pub id: UserId,
    pub username: String,
    pub display_name: Option<String>,
}

/// The project's people who may sign in: its members and the admins.
async fn people(state: &AppState, project: &Project) -> Result<Vec<User>, ApiError> {
    let mut out = Vec::new();
    for user in state.projects().people(project).await? {
        if !user.disabled {
            out.push(user);
        }
    }
    Ok(out)
}

/// One of the project's people, or why not.
async fn person(state: &AppState, project: &Project, id: UserId) -> Result<User, ApiError> {
    people(state, project)
        .await?
        .into_iter()
        .find(|u| u.id == id)
        .ok_or(ApiError::BadRequest("they aren't one of the project's people".into()))
}

pub(super) async fn list_people(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<ProjectId>,
) -> Result<Json<Vec<Person>>, ApiError> {
    let project = state.projects().get_owned(&current.user, id).await?;
    Ok(Json(
        people(&state, &project)
            .await?
            .into_iter()
            .map(|u| Person {
                id: u.id,
                username: u.username.to_string(),
                display_name: u.display_name,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub(super) struct Assign {
    /// None: nobody.
    user_id: Option<UserId>,
}

/// Assigns the task; anyone who can open it may, so members take tasks.
pub(super) async fn assign(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<Assign>,
) -> Result<Json<Task>, ApiError> {
    let (task, project) = owned_task(&state, &current, id).await?;
    let user = match req.user_id {
        Some(user) => Some(person(&state, &project, user).await?),
        None => None,
    };
    Ok(Json(
        state.tasks().assign(&task, user.as_ref(), &actor(&current)).await?,
    ))
}

pub(super) async fn delete(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<StatusCode, ApiError> {
    // Its sessions go with it; running agents are stopped first.
    let (task, _) = owned_task(&state, &current, id).await?;
    let sessions = state.sessions().list_for_task(task.id).await?;
    state.sessions().delete_all(&current.user, &sessions).await?;
    state.tasks().delete(&task).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct Move {
    state: String,
    position: Option<f64>,
    /// A project owner's "Move anyway": past the gates that refuse.
    #[serde(default)]
    past_gates: bool,
}

pub(super) async fn move_task(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<Move>,
) -> Result<Json<Task>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(
        state
            .engine()
            .move_task_with(task.id, &req.state, req.position, &actor(&current), req.past_gates)
            .await?,
    ))
}

pub(super) async fn set_worktree(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(choice): ApiJson<WorktreeChoice>,
) -> Result<Json<Task>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(
        state
            .engine()
            .set_task_worktree(task.id, choice, &actor(&current))
            .await?,
    ))
}

#[derive(Deserialize, Default)]
pub(super) struct Press {
    input: Option<String>,
    /// Changes to the agents the button starts.
    agent: Option<AgentOverride>,
    /// A project owner's "Move anyway": its move goes past the gates that refuse.
    #[serde(default)]
    past_gates: bool,
}

pub(super) async fn press(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, button)): Path<(TaskId, String)>,
    ApiJson(req): ApiJson<Press>,
) -> Result<Json<Task>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    let task = state
        .engine()
        .press_with(
            task.id,
            &button,
            req.input,
            req.agent,
            &actor(&current),
            Origin::User,
            req.past_gates,
        )
        .await?;
    Ok(Json(task))
}

/// Stops a command the workflow runs for the task.
pub(super) async fn stop_command(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, run)): Path<(TaskId, CommandRunId)>,
) -> Result<Json<CommandRun>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.engine().stop_command(&task, run, &actor(&current)).await?))
}

#[derive(Deserialize)]
pub(super) struct OpenTerminal {
    #[serde(default)]
    sandboxed: bool,
}

/// Opens a terminal on the task.
pub(super) async fn open_terminal(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    Json(body): Json<OpenTerminal>,
) -> Result<(StatusCode, Json<TaskTerminal>), ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    let terminal = state.terminals().open(&current.user, &task, body.sandboxed).await?;
    Ok((StatusCode::CREATED, Json(terminal)))
}

#[derive(Serialize, TS)]
pub(super) struct TaskTerminalView {
    #[serde(flatten)]
    terminal: TaskTerminal,
    /// What an SSH user runs to attach to it.
    attach_command: String,
}

pub(super) async fn get_terminal(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, terminal)): Path<(TaskId, TaskTerminalId)>,
) -> Result<Json<TaskTerminalView>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    let terminal = state.terminals().get(&task, terminal).await?;
    let attach_command = match terminal.ended_at {
        None => state.terminals().attach_command(&task, &terminal).await,
        Some(_) => String::new(),
    };
    Ok(Json(TaskTerminalView {
        terminal,
        attach_command,
    }))
}

/// Closes a terminal; what it showed is kept on the task.
pub(super) async fn close_terminal(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, terminal)): Path<(TaskId, TaskTerminalId)>,
) -> Result<Json<TaskTerminal>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.terminals().close(&current.user, &task, terminal).await?))
}

pub(super) async fn events(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Vec<TaskEvent>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.tasks().events(task.id).await?))
}

/// The task's review rounds, oldest first, with their line comments.
pub(super) async fn rounds(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Vec<RoundView>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.engine().rounds(task.id).await?))
}

/// Everything that happened to the task, oldest first, with when the user
/// last looked at it before now.
pub(super) async fn story(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<stithy_core::Story>, ApiError> {
    let (task, project) = owned_task(&state, &current, id).await?;
    let worktree = match task.worktree_id {
        Some(wt) => state.store().worktrees().get(wt).await?,
        None => None,
    };
    let last_seen = state.store().places().last_seen(current.user.id, task.id).await?;
    let story = crate::services::story::story(state.store(), &project, &task, worktree.as_ref(), last_seen).await?;
    Ok(Json(story))
}

#[derive(Deserialize)]
pub(super) struct MomentQuery {
    at: i64,
}

/// The task as it was at a moment: the code then, and its line comments.
pub(super) async fn moment(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    Query(q): Query<MomentQuery>,
) -> Result<Json<crate::services::snapshots::Moment>, ApiError> {
    let (task, project) = owned_task(&state, &current, id).await?;
    let worktree = match task.worktree_id {
        Some(wt) => state.store().worktrees().get(wt).await?,
        None => None,
    };
    let moment = crate::services::snapshots::moment(state.store(), &project, &task, worktree.as_ref(), q.at).await?;
    Ok(Json(moment))
}

#[derive(Deserialize)]
pub(super) struct SnapshotDiffQuery {
    path: String,
    #[serde(default)]
    old_path: Option<String>,
    /// From the snapshot to now, instead of the snapshot against its base.
    #[serde(default)]
    since: bool,
}

/// One file's diff in a snapshot of the task's worktree.
pub(super) async fn snapshot_diff(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, snapshot)): Path<(TaskId, stithy_core::SnapshotId)>,
    Query(q): Query<SnapshotDiffQuery>,
) -> Result<Json<crate::services::review::FileDiff>, ApiError> {
    let (task, project) = owned_task(&state, &current, id).await?;
    let worktree = match task.worktree_id {
        Some(wt) => state.store().worktrees().get(wt).await?,
        None => None,
    };
    let diff = crate::services::snapshots::snapshot_diff(
        state.store(),
        &project,
        &task,
        worktree.as_ref(),
        snapshot,
        &q.path,
        q.old_path.as_deref(),
        q.since,
    )
    .await?;
    Ok(Json(diff))
}

/// What changed in the task's worktree since a snapshot.
pub(super) async fn changes_since(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, snapshot)): Path<(TaskId, stithy_core::SnapshotId)>,
) -> Result<Json<Vec<stithy_git::review::FileChange>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    let worktree = match task.worktree_id {
        Some(wt) => state.store().worktrees().get(wt).await?,
        None => None,
    };
    let changes = crate::services::snapshots::changes_since(state.store(), &task, worktree.as_ref(), snapshot).await?;
    Ok(Json(changes))
}

/// Deletes one version of an output.
pub(super) async fn delete_output(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, output)): Path<(TaskId, stithy_core::OutputId)>,
) -> Result<StatusCode, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    state.tasks().delete_output(&task, output).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Notes that the user looked at the task now.
pub(super) async fn seen(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<StatusCode, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    state
        .store()
        .places()
        .set_seen(current.user.id, task.id, stithy_core::now_unix())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The tokens the task's sessions used, in all, per place and per session.
pub(super) async fn usage(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<crate::services::TaskUsage>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.tasks().usage(&task).await?))
}

/// What pauses the task's agents (a budget's hold), for its page.
pub(super) async fn holds(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Vec<crate::services::holds::TaskHold>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(crate::services::holds::of_task(&state, &task).await?))
}

/// What reviewers said on the task's pull requests, oldest first.
pub(super) async fn pr_comments(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Vec<stithy_core::PrComment>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.engine().pull_requests().comments(task.id).await?))
}

/// The user decides what happens with a comment, and the reply to post.
pub(super) async fn decide_pr_comment(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, comment)): Path<(TaskId, stithy_core::PrCommentId)>,
    ApiJson(req): ApiJson<crate::services::CommentDecision>,
) -> Result<Json<stithy_core::PrComment>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.engine().pull_requests().decide(&task, comment, req).await?))
}

#[derive(Serialize, TS)]
pub(super) struct PullRequestCheck {
    events: Vec<stithy_core::PrEvent>,
}

/// Looks at the task's pull request now instead of at the next poll.
pub(super) async fn check_pull_request(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<PullRequestCheck>, ApiError> {
    let (task, project) = owned_task(&state, &current, id).await?;
    let events = state.engine().check_pull_request(&project, &task).await?;
    Ok(Json(PullRequestCheck { events }))
}

/// Brings an imported task up to date with its issue now, closed or reopened ones too.
pub(super) async fn sync_ticket(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<StatusCode, ApiError> {
    let (task, project) = owned_task(&state, &current, id).await?;
    state.imports().sync_task(&project, &task).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(super) struct Note {
    text: String,
}

pub(super) async fn add_note(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<Note>,
) -> Result<StatusCode, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    state.tasks().add_note(&task, &req.text, &actor(&current), None).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Answers (or, with neither an option nor text, dismisses) what one of the
/// task's agents asks.
pub(super) async fn answer(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<crate::services::Answer>,
) -> Result<Json<Task>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.assistant().answer(&current.user, &task, req).await?))
}

#[derive(Deserialize)]
pub(super) struct DocQuery {
    version: Option<i64>,
}

pub(super) async fn get_document(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, name)): Path<(TaskId, String)>,
    Query(q): Query<DocQuery>,
) -> Result<Json<TaskDocument>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    state
        .tasks()
        .document(task.id, &name, q.version)
        .await?
        .map(Json)
        .ok_or(ApiError::NotFound)
}

#[derive(Deserialize)]
pub(super) struct SetDocument {
    content: String,
}

pub(super) async fn set_document(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, name)): Path<(TaskId, String)>,
    ApiJson(req): ApiJson<SetDocument>,
) -> Result<Json<TaskDocument>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(
        state
            .tasks()
            .set_document(&task, &name, &req.content, &actor(&current), None)
            .await?,
    ))
}

pub(super) async fn sessions(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Vec<AgentSession>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.sessions().list_for_task(task.id).await?))
}

#[derive(Deserialize)]
pub(super) struct StartSession {
    harness: HarnessId,
    prompt: Option<String>,
    model: Option<String>,
    /// A profile id.
    profile_id: Option<String>,
    worktree_id: Option<WorktreeId>,
    /// Send the task's files along with the prompt.
    #[serde(default)]
    task_files: bool,
    /// Claude Code's permission mode to start in.
    permission_mode: Option<String>,
    /// A library agent to run as; its harness replaces `harness`.
    agent: Option<String>,
}

pub(super) async fn start_session(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<StartSession>,
) -> Result<(StatusCode, Json<AgentSession>), ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    let files = match req.task_files {
        true => state.uploads().task_attachments(task.id).await?,
        false => Vec::new(),
    };
    let session = state
        .engine()
        .start_session(
            &task,
            AgentChoice {
                harness: req.harness,
                model: req.model.filter(|m| !m.trim().is_empty()),
                profile: req.profile_id.filter(|p| !p.trim().is_empty()),
                permission_mode: req.permission_mode.filter(|m| !m.trim().is_empty()),
                agent: req.agent.filter(|a| !a.trim().is_empty()),
                role: None,
                leave_out: Vec::new(),
            },
            req.prompt.filter(|p| !p.trim().is_empty()),
            req.worktree_id,
            &actor(&current),
            Some(current.user.id),
            files,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(session)))
}

pub(super) async fn files(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Vec<TaskFileView>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.uploads().task_files(task.id).await?))
}

#[derive(Deserialize)]
pub(super) struct AddFiles {
    uploads: Vec<UploadId>,
}

/// Moves the user's uploads onto the task.
pub(super) async fn add_files(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
    ApiJson(req): ApiJson<AddFiles>,
) -> Result<(StatusCode, Json<Vec<TaskFileView>>), ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    // A task's files are internal, or what the organisation's floor says.
    let label = stithy_core::Label::Internal.max(state.engine().labels().label_floor());
    let added = state
        .uploads()
        .attach_to_task(&current.user, &task, &req.uploads, label, &actor(&current))
        .await?;
    Ok((StatusCode::CREATED, Json(added)))
}

/// A task's file: pictures are shown in the page, everything else is downloaded.
pub(super) async fn get_file(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, file)): Path<(TaskId, UploadId)>,
) -> Result<axum::response::Response, ApiError> {
    use axum::http::header;
    use axum::response::IntoResponse;

    let (task, _) = owned_task(&state, &current, id).await?;
    let (file, data) = state.uploads().task_file(task.id, file).await?;
    let media_type = match file.media_type.as_str() {
        t @ ("image/png" | "image/jpeg" | "image/gif" | "image/webp") => t.to_owned(),
        _ => "application/octet-stream".to_owned(),
    };
    // Names are cleaned to plain ASCII without quotes on upload.
    let disposition = match media_type.starts_with("image/") {
        true => format!("inline; filename=\"{}\"", file.name),
        false => format!("attachment; filename=\"{}\"", file.name),
    };
    Ok((
        [
            (header::CONTENT_TYPE, media_type),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, "private, max-age=31536000, immutable".to_owned()),
        ],
        data,
    )
        .into_response())
}

/// Every version of the agents' outputs on the task, without their content.
pub(super) async fn outputs(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TaskId>,
) -> Result<Json<Vec<stithy_core::TaskOutput>>, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    Ok(Json(state.store().outputs().list(task.id).await?))
}

/// One output's content: pictures inline, logs as plain text, other files to download.
pub(super) async fn output_content(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, output)): Path<(TaskId, stithy_core::OutputId)>,
) -> Result<axum::response::Response, ApiError> {
    use axum::http::header;
    use axum::response::IntoResponse;
    use base64::Engine as _;
    use stithy_core::OutputKind;

    let (task, _) = owned_task(&state, &current, id).await?;
    let (output, data) = state
        .store()
        .outputs()
        .get(task.id, output)
        .await?
        .ok_or(crate::services::ServiceError::NotFound)?;
    let (media_type, bytes) = match output.kind {
        OutputKind::Log => ("text/plain; charset=utf-8".to_owned(), data.into_bytes()),
        kind => {
            let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| {
                crate::services::ServiceError::Internal(anyhow::anyhow!("stored output is invalid: {e}"))
            })?;
            let media_type = match (kind, output.media_type.as_str()) {
                (OutputKind::Image, t @ ("image/png" | "image/jpeg" | "image/gif" | "image/webp")) => t.to_owned(),
                _ => "application/octet-stream".to_owned(),
            };
            (media_type, bytes)
        }
    };
    // File names are cleaned to plain ASCII without quotes when added.
    let disposition = match output.kind {
        OutputKind::File => format!("attachment; filename=\"{}\"", output.file_name),
        _ => format!("inline; filename=\"{}\"", output.file_name),
    };
    Ok((
        [
            (header::CONTENT_TYPE, media_type),
            (header::CONTENT_DISPOSITION, disposition),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
            (header::CACHE_CONTROL, "private, max-age=31536000, immutable".to_owned()),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
pub(super) struct FileLabel {
    label: stithy_core::Label,
}

/// Which models may read one of the task's files.
pub(super) async fn label_file(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, file)): Path<(TaskId, UploadId)>,
    ApiJson(req): ApiJson<FileLabel>,
) -> Result<StatusCode, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    state.uploads().label_task_file(task.id, file, req.label).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn delete_file(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((id, file)): Path<(TaskId, UploadId)>,
) -> Result<StatusCode, ApiError> {
    let (task, _) = owned_task(&state, &current, id).await?;
    state.uploads().remove_task_file(task.id, file).await?;
    Ok(StatusCode::NO_CONTENT)
}
