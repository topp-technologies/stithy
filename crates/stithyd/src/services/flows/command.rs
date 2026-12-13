//! A command step, as every flow runs it: whose account, which sandbox,
//! what it gets. The engines decide where it runs and what its end does.

use std::path::Path;
use std::sync::Arc;

use stithy_core::workflow::{DEFAULT_COMMAND_MINUTES, MAX_COMMAND_MINUTES};
use stithy_core::{CommandJob, ProjectId, Runner, SandboxPolicy, UserId};

use super::FlowVars;
use crate::services::{ServiceError, ServiceResult, SessionManager};

/// The runner of `author` (their own, if they have one), and the
/// project's sandbox there. Refused as "“name” can't run: …".
pub async fn runner(
    sessions: &SessionManager,
    project: ProjectId,
    author: Option<UserId>,
    name: &str,
) -> ServiceResult<(Arc<dyn Runner>, SandboxPolicy)> {
    let runner = sessions.command_runner(author).await.map_err(|e| match e {
        ServiceError::Invalid(why) | ServiceError::Denied(why) => {
            ServiceError::Invalid(format!("“{name}” can't run: {why}"))
        }
        e => e,
    })?;
    let (sandbox, _) = sessions.project_sandbox(project, runner.as_ref()).await?;
    Ok((runner, sandbox))
}

/// Its time limit in minutes: as set, else the default, within bounds.
pub fn minutes(timeout_minutes: Option<u32>) -> u32 {
    timeout_minutes
        .unwrap_or(DEFAULT_COMMAND_MINUTES)
        .clamp(1, MAX_COMMAND_MINUTES)
}

/// The job: `sh -c command` in `cwd`. On stdin what the step before passed
/// on, else the input. In its environment the input, that output, the
/// project, the step's name, the folder and, with a task, the task's;
/// then `extra` (a workflow's documents, an automation's name).
pub fn job(
    command: &str,
    timeout_minutes: Option<u32>,
    vars: &FlowVars<'_>,
    cwd: &Path,
    name: &str,
    sandbox: SandboxPolicy,
    extra: Vec<(String, String)>,
) -> CommandJob {
    let mut env = vec![
        ("STITHY_INPUT".to_owned(), vars.input.to_owned()),
        (
            "STITHY_PREVIOUS_OUTPUT".to_owned(),
            vars.output.unwrap_or_default().to_owned(),
        ),
        ("STITHY_PROJECT".to_owned(), vars.project.name.clone()),
        ("STITHY_COMMAND_NAME".to_owned(), name.to_owned()),
        ("STITHY_WORKTREE".to_owned(), cwd.to_string_lossy().into_owned()),
    ];
    if let Some(task) = vars.task {
        env.extend([
            ("STITHY_TASK_NUMBER".to_owned(), task.number.to_string()),
            ("STITHY_TASK_TITLE".to_owned(), task.title.clone()),
            ("STITHY_TASK_DESCRIPTION".to_owned(), task.description.clone()),
            ("STITHY_TASK_STATE".to_owned(), task.state.clone()),
            ("STITHY_TASK_LABELS".to_owned(), task.labels.join(",")),
            ("STITHY_BRANCH".to_owned(), task.branch.clone().unwrap_or_default()),
        ]);
    }
    env.extend(extra);
    CommandJob {
        cwd: cwd.to_path_buf(),
        command: command.to_owned(),
        env,
        stdin: vars.output.unwrap_or(vars.input).to_owned(),
        timeout_secs: u64::from(minutes(timeout_minutes)) * 60,
        sandbox,
    }
}
