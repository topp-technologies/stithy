//! A workflow's own commands ("Run a command"): started by a chain, run in
//! the background in the task's worktree as whoever wrote it (in the
//! project's sandbox when its agents have one), and on their end the chain
//! goes on from the command's node, by "then" or "if it fails", with what
//! the command passed on as `{{output}}`.
//!
//! The command line is never a template: what it gets (the task, the
//! chain's input) comes in `STITHY_*` variables and on stdin, so nothing
//! from a task or a tracker ends up as shell code. What every flow's
//! command gets is in `flows::command`.
//!
//! Part of the workflow engine.

use stithy_core::{
    CommandRun, CommandRunId, CommandRunState, Event, JobOutput, Outcome, OutputKind, Project, Task, TaskEventKind,
    TaskId, now_unix,
};
use tokio::sync::broadcast;

use super::{ServiceError, ServiceResult, WorkflowEngine, error_text};
use crate::services::flows;

/// What a failed command passes on when it wrote nothing: its log's end.
const FAILURE_LINES: usize = 50;

/// "42 s", "3 min 5 s", "1 h 2 min".
pub fn took(secs: i64) -> String {
    match secs {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => match s % 60 {
            0 => format!("{} min", s / 60),
            r => format!("{} min {r} s", s / 60),
        },
        s => match (s % 3600) / 60 {
            0 => format!("{} h", s / 3600),
            m => format!("{} h {m} min", s / 3600),
        },
    }
}

/// `STITHY_DOC_PLAN` for the document `plan`.
fn doc_var(name: &str) -> String {
    format!(
        "STITHY_DOC_{}",
        name.chars()
            .map(|c| if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            })
            .collect::<String>()
    )
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// A name as an output's and its file's: a-z and digits, the rest as dashes,
/// at most 40 characters ("Check input" → `check-input`). A step's name is
/// free text; an output's name isn't.
fn file_name(name: &str) -> String {
    let slug = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = slug.get(..40).unwrap_or(&slug).trim_end_matches('-');
    if slug.is_empty() {
        "command".into()
    } else {
        slug.to_owned()
    }
}

impl WorkflowEngine {
    /// Starts a "Run a command" step and returns at once; the chain goes on.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start_command(
        &self,
        project: &Project,
        task: &Task,
        at: super::StepAt,
        name: &str,
        command: &str,
        timeout_minutes: Option<u32>,
        input: Option<&str>,
        output: Option<&str>,
    ) -> ServiceResult<CommandRun> {
        let node_id = at.node.as_str();
        let inner = &self.inner;
        // As whoever wrote it.
        let workflow = inner.tasks.task_workflow(task).await?;
        let author = inner.tasks.command_author(workflow.id, node_id, command).await?;
        let (runner, sandbox) = flows::command::runner(&inner.sessions, project.id, author, name).await?;
        if inner
            .store
            .command_runs()
            .list_for_task(task.id)
            .await?
            .iter()
            .any(|r| r.node_id == node_id && r.state == CommandRunState::Running)
        {
            return Err(ServiceError::Conflict(format!(
                "“{name}” is still running: stop it on the task, or wait until it ends"
            )));
        }
        let cwd = match task.worktree_id {
            Some(id) => inner.projects.get_worktree(project, id).await?.path,
            None => project.path.clone(),
        };
        let docs = inner.tasks.documents(task.id).await?;
        let zone = inner.zone.read().expect("zone").clone();
        let vars = flows::FlowVars {
            input: input.unwrap_or_default(),
            output,
            project,
            task: Some(task),
            zone: &zone,
        };
        let docs = docs.into_iter().map(|d| (doc_var(&d.name), d.content)).collect();
        let job = flows::command::job(command, timeout_minutes, &vars, &cwd, name, sandbox, docs);
        let minutes = flows::command::minutes(timeout_minutes);
        let run = CommandRun {
            id: CommandRunId::new(),
            task_id: task.id,
            node_id: node_id.to_owned(),
            name: name.to_owned(),
            command: command.to_owned(),
            state: CommandRunState::Running,
            exit_code: None,
            timed_out: false,
            output_id: None,
            started_at: now_unix(),
            ended_at: None,
        };
        inner.store.command_runs().create(&run).await?;
        let this = self.clone();
        let (task_c, run_c) = (task.clone(), run.clone());
        {
            // Registered before it can end, so its end always finds it.
            let mut running = inner.commands.lock().expect("lock");
            let handle = tokio::spawn(async move {
                let out = runner.run_job(&job).await;
                this.inner.commands.lock().expect("lock").remove(&run_c.id);
                if let Err(e) = this.clone().command_ended(task_c.id, run_c, out, minutes, at).await {
                    tracing::warn!(task = %task_c.id, error = %e, "recording a command's end failed");
                }
            });
            running.insert(run.id, (task.id, handle.abort_handle()));
        }
        self.publish_task(task.id).await;
        Ok(run)
    }

    async fn publish_task(&self, task: TaskId) {
        if let Ok(task) = self.inner.tasks.get(task).await {
            self.inner.bus.publish(Event::Task { task });
        }
    }

    /// Records how a run went, saves its log, and fires what follows. Boxed:
    /// what follows may start another command.
    fn command_ended(
        self,
        task: TaskId,
        run: CommandRun,
        out: Result<JobOutput, stithy_core::RunnerError>,
        minutes: u32,
        at: super::StepAt,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ServiceResult<()>> + Send>> {
        Box::pin(async move { self.record_end(task, run, out, minutes, at).await })
    }

    async fn record_end(
        &self,
        task: TaskId,
        mut run: CommandRun,
        out: Result<JobOutput, stithy_core::RunnerError>,
        minutes: u32,
        at: super::StepAt,
    ) -> ServiceResult<()> {
        let inner = &self.inner;
        // The task may be gone, with its runs.
        let Ok(task) = inner.tasks.get(task).await else {
            return Ok(());
        };
        let out = out.unwrap_or_else(|e| JobOutput {
            code: None,
            timed_out: false,
            log: format!("Couldn't run the command: {e}"),
            stdout: String::new(),
            result: None,
        });
        let success = out.success();
        let log = if out.log.is_empty() {
            "(no output)".to_owned()
        } else {
            out.log.clone()
        };
        let saved = inner
            .tasks
            .add_output(
                &task,
                &file_name(&run.name),
                Some(OutputKind::Log),
                &format!("{}.log", file_name(&run.name)),
                log.into_bytes(),
                "workflow",
                None,
            )
            .await;
        let ended = now_unix();
        run.state = if success {
            CommandRunState::Succeeded
        } else {
            CommandRunState::Failed
        };
        run.exit_code = out.code.map(i64::from);
        run.timed_out = out.timed_out;
        run.output_id = saved.as_ref().ok().map(|o| o.id);
        run.ended_at = Some(ended);
        if let Err(e) = &saved {
            tracing::warn!(task = %task.id, error = %e, "saving a command's log failed");
        }
        // Stopped meanwhile: it ended as that.
        if !inner.store.command_runs().finish(&run).await? {
            return Ok(());
        }
        self.publish_task(task.id).await;
        let result = match (success, out.result) {
            (_, Some(written)) => written,
            (true, None) => out.stdout,
            (false, None) => match last_lines(&out.log, FAILURE_LINES) {
                tail if tail.trim().is_empty() && out.timed_out => format!("timed out after {minutes} min"),
                tail => tail,
            },
        };
        let outcome = if success { Outcome::Done } else { Outcome::Failed };
        if let Err(e) = self.after_step(task.id, at, outcome, result).await {
            tracing::warn!(task = %task.id, error = %error_text(&e), "what follows a command failed");
        }
        Ok(())
    }

    /// The task's command runs, oldest first.
    pub async fn command_runs(&self, task: TaskId) -> ServiceResult<Vec<CommandRun>> {
        Ok(self.inner.store.command_runs().list_for_task(task).await?)
    }

    /// Stops a running command; nothing follows it.
    pub async fn stop_command(&self, task: &Task, id: CommandRunId, actor: &str) -> ServiceResult<CommandRun> {
        let inner = &self.inner;
        let mut run = inner
            .store
            .command_runs()
            .get(id)
            .await?
            .filter(|r| r.task_id == task.id)
            .ok_or(ServiceError::NotFound)?;
        if run.state != CommandRunState::Running {
            return Err(ServiceError::Conflict(format!("“{}” already ended", run.name)));
        }
        if let Some((_, handle)) = inner.commands.lock().expect("lock").remove(&id) {
            handle.abort();
        }
        let ended = now_unix();
        run.state = CommandRunState::Stopped;
        run.ended_at = Some(ended);
        if !inner.store.command_runs().finish(&run).await? {
            return Err(ServiceError::Conflict(format!("“{}” already ended", run.name)));
        }
        inner
            .tasks
            .log(
                task,
                TaskEventKind::Transition,
                format!("Stopped “{}” after {}", run.name, took(ended - run.started_at)),
                actor,
                None,
            )
            .await?;
        self.publish_task(task.id).await;
        Ok(run)
    }

    /// Marks runs the daemon left running as interrupted, and stops a
    /// removed task's commands.
    /// Ends the steps that ran a command when Stithy stopped, and their runs
    /// once nothing else in them waits.
    async fn end_interrupted_steps(&self) -> ServiceResult<()> {
        let flows = self.inner.store.flow_runs();
        flows.unclaim_all().await?;
        let now = now_unix();
        for step in flows.running_without_agent().await? {
            let why = "Stithy restarted while it ran";
            flows.end_step(step.id, "failed", None, Some(why), now).await?;
            if flows.running_steps(step.run_id).await? == 0 {
                flows.end(step.run_id, "failed", Some(why), now).await?;
            }
        }
        Ok(())
    }

    pub fn spawn_commands(&self) {
        let this = self.clone();
        let mut rx = self.inner.bus.subscribe();
        tokio::spawn(async move {
            match this.inner.store.command_runs().interrupt_all(now_unix()).await {
                Ok(runs) => {
                    for run in runs {
                        if let Ok(task) = this.inner.tasks.get(run.task_id).await {
                            let message = format!("“{}” was interrupted: Stithy restarted while it ran", run.name);
                            let _ = this
                                .inner
                                .tasks
                                .log(&task, TaskEventKind::ActionFailed, message, "workflow", None)
                                .await;
                        }
                    }
                }
                Err(e) => tracing::warn!(error = %e, "marking interrupted commands failed"),
            }
            // Their steps end with them; an agent's step goes on waiting for its turn.
            if let Err(e) = this.end_interrupted_steps().await {
                tracing::warn!(error = %error_text(&e), "ending interrupted workflow steps failed");
            }
            loop {
                match rx.recv().await {
                    Ok(Event::TaskRemoved { task_id, .. }) => {
                        let mut running = this.inner.commands.lock().expect("lock");
                        running.retain(|_, (task, handle)| {
                            if *task == task_id {
                                handle.abort();
                            }
                            *task != task_id
                        });
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_names() {
        assert_eq!(took(42), "42 s");
        assert_eq!(took(185), "3 min 5 s");
        assert_eq!(took(600), "10 min");
        assert_eq!(took(3720), "1 h 2 min");
        assert_eq!(doc_var("plan"), "STITHY_DOC_PLAN");
        assert_eq!(doc_var("test-report"), "STITHY_DOC_TEST_REPORT");
        assert_eq!(last_lines("a\nb\nc", 2), "b\nc");
        // A step's free-text name as a valid output name.
        assert_eq!(file_name("Grep ok"), "grep-ok");
        assert_eq!(file_name("Prüfe: das Ergebnis!"), "pr-fe-das-ergebnis");
        assert_eq!(file_name("…"), "command");
        assert_eq!(file_name(&"a ".repeat(30)), "a-a-a-a-a-a-a-a-a-a-a-a-a-a-a-a-a-a-a-a");
    }
}
