//! Terminals on a task: the account's own shell in the task's worktree, for
//! looking at something or running commands by hand. A task may have several.
//! When one ends, what it showed is kept as one of the task's outputs, and
//! its end is kept as friction: what people do by hand
//! may belong in the workflow.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use stithy_core::{
    Event, OutputKind, Project, Runner, SHELL_EXIT_LINE, ShellLaunch, Task, TaskEventKind, TaskId, TaskTerminal,
    TaskTerminalId, User, now_unix,
};
use stithy_store::Store;
use tokio::sync::broadcast;

use super::workflow::commands::took;
use super::{EventBus, ProjectService, ServiceError, ServiceResult, SessionManager, TaskService};

/// How often open terminals are checked for having ended.
const CHECK_EVERY: Duration = Duration::from_secs(15);
/// The most terminals a task has open at once.
const MAX_OPEN: usize = 8;
/// Lines of a terminal's end kept as friction.
const FRICTION_LINES: usize = 60;
/// The most of a terminal's log that is kept.
const MAX_LOG_BYTES: usize = 1024 * 1024;

/// An open terminal by its name, with the runner it runs in.
type Live = (String, Arc<dyn Runner>);

/// An attachment to a terminal, its host, and its name.
type Attached = (
    Box<dyn stithy_core::TerminalAttachment>,
    Arc<dyn stithy_core::TerminalHost>,
    String,
);

#[derive(Clone)]
pub struct TerminalService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    bus: EventBus,
    sessions: SessionManager,
    projects: ProjectService,
    tasks: TaskService,
    /// One end at a time, so a terminal's end is kept once.
    ending: tokio::sync::Mutex<()>,
    /// The open terminals by task, with their runner: a removed task's
    /// rows are gone with it, its terminals are not.
    live: Mutex<HashMap<TaskId, Vec<Live>>>,
}

impl TerminalService {
    pub fn new(
        store: Store,
        bus: EventBus,
        sessions: SessionManager,
        projects: ProjectService,
        tasks: TaskService,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                bus,
                sessions,
                projects,
                tasks,
                ending: tokio::sync::Mutex::new(()),
                live: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The runner a task's terminals run in, once `user` may use it: a
    /// terminal acts as its account, as typing into an agent does.
    async fn runner(&self, user: &User, task: &Task, project: &Project) -> ServiceResult<Arc<dyn Runner>> {
        let account = self.inner.sessions.task_account(task.id, project.owner_id).await?;
        self.inner.sessions.may_act_as(user, account.clone())?;
        Ok(self.inner.sessions.runners().get(account.as_deref()))
    }

    /// Whether a terminal on the task may be opened in the project's sandbox.
    pub async fn sandbox_offered(&self, task: &Task) -> ServiceResult<bool> {
        let runner = self.task_runner(task).await?;
        let (policy, why) = self
            .inner
            .sessions
            .project_sandbox(task.project_id, runner.as_ref())
            .await?;
        Ok(policy.enabled && why.is_none())
    }

    /// Attaches a web terminal to an open terminal of the task.
    pub async fn attach(
        &self,
        user: &User,
        task: &Task,
        id: TaskTerminalId,
        cols: u16,
        rows: u16,
    ) -> ServiceResult<Attached> {
        let terminal = self.get(task, id).await?;
        let project = self
            .inner
            .store
            .projects()
            .get(task.project_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        let runner = self.runner(user, task, &project).await?;
        let host = runner.host().clone();
        if terminal.ended_at.is_some() || !host.exists(&terminal.terminal).await.unwrap_or(false) {
            return Err(ServiceError::Conflict(format!("{} is closed", terminal.title())));
        }
        // Attaching may wait for a helper process (another account's runner).
        let attachment = tokio::task::block_in_place(|| host.attach(&terminal.terminal, cols, rows))?;
        Ok((attachment, host, terminal.terminal))
    }

    /// The command an SSH user runs to attach to the terminal.
    pub async fn attach_command(&self, task: &Task, terminal: &TaskTerminal) -> String {
        match self.task_runner(task).await {
            Ok(runner) => runner.host().attach_command(&terminal.terminal).await,
            Err(_) => String::new(),
        }
    }

    /// The task's terminals, oldest first.
    pub async fn list(&self, task: &Task) -> ServiceResult<Vec<TaskTerminal>> {
        Ok(self.inner.store.task_terminals().list_for_task(task.id).await?)
    }

    pub async fn get(&self, task: &Task, id: TaskTerminalId) -> ServiceResult<TaskTerminal> {
        self.inner
            .store
            .task_terminals()
            .get(id)
            .await?
            .filter(|t| t.task_id == task.id)
            .ok_or(ServiceError::NotFound)
    }

    /// Opens a terminal on the task, in its worktree (else the project's
    /// checkout), in the project's sandbox when asked.
    pub async fn open(&self, user: &User, task: &Task, sandboxed: bool) -> ServiceResult<TaskTerminal> {
        let inner = &self.inner;
        let project = inner
            .store
            .projects()
            .get(task.project_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        let runner = self.runner(user, task, &project).await?;
        let terminals = inner.store.task_terminals();
        if terminals
            .list_for_task(task.id)
            .await?
            .iter()
            .filter(|t| t.ended_at.is_none())
            .count()
            >= MAX_OPEN
        {
            return Err(ServiceError::Conflict(format!(
                "the task has {MAX_OPEN} terminals open already: close one first"
            )));
        }
        let cwd = match task.worktree_id {
            Some(id) => inner.projects.get_worktree(&project, id).await?.path,
            None => project.path.clone(),
        };
        let sandbox = if sandboxed {
            match inner.sessions.project_sandbox(project.id, runner.as_ref()).await? {
                (policy, None) if policy.enabled => policy,
                (_, Some(stithy_core::Unsandboxed::Unavailable)) => {
                    return Err(ServiceError::Invalid(
                        "the terminal can't be sandboxed: bubblewrap isn't working on this server".into(),
                    ));
                }
                _ => return Err(ServiceError::Invalid("the project's agents aren't sandboxed".into())),
            }
        } else {
            Default::default()
        };
        let id = TaskTerminalId::new();
        let number = terminals.next_number(task.id).await?;
        let terminal = TaskTerminal {
            id,
            task_id: task.id,
            number,
            terminal: format!("stithy-{}", id.0.simple()),
            cwd: cwd.to_string_lossy().into_owned(),
            sandboxed,
            opened_by: format!("user:{}", user.username),
            output_id: None,
            started_at: now_unix(),
            ended_at: None,
        };
        let launch = ShellLaunch {
            terminal: terminal.terminal.clone(),
            cwd,
            label: format!(
                "{}#task{}-sh{}\tshell\t{}",
                project.name, task.number, number, task.title
            ),
            env: vec![
                ("STITHY_TASK_NUMBER".to_owned(), task.number.to_string()),
                ("STITHY_TASK_TITLE".to_owned(), task.title.clone()),
                ("STITHY_BRANCH".to_owned(), task.branch.clone().unwrap_or_default()),
                ("STITHY_WORKTREE".to_owned(), terminal.cwd.clone()),
            ],
            sandbox,
        };
        runner.open_shell(&launch).await?;
        terminals.create(&terminal).await?;
        self.track(task.id, &terminal.terminal, runner.clone());
        let place = if sandboxed { " in the sandbox" } else { "" };
        inner
            .tasks
            .log(
                task,
                TaskEventKind::Transition,
                format!("Opened {}{place}", terminal.title()),
                &terminal.opened_by,
                None,
            )
            .await?;
        self.publish(task).await;
        Ok(terminal)
    }

    /// Closes a terminal: what it showed is kept, then it goes.
    pub async fn close(&self, user: &User, task: &Task, id: TaskTerminalId) -> ServiceResult<TaskTerminal> {
        let terminal = self.get(task, id).await?;
        if terminal.ended_at.is_some() {
            return Err(ServiceError::Conflict(format!(
                "{} is closed already",
                terminal.title()
            )));
        }
        let project = self
            .inner
            .store
            .projects()
            .get(task.project_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        let runner = self.runner(user, task, &project).await?;
        self.end(task, &terminal, runner.as_ref(), &format!("user:{}", user.username))
            .await?;
        self.get(task, id).await
    }

    /// Keeps what an open terminal showed, ends it, and records the friction.
    async fn end(&self, task: &Task, terminal: &TaskTerminal, runner: &dyn Runner, actor: &str) -> ServiceResult<()> {
        let inner = &self.inner;
        let _one = inner.ending.lock().await;
        if inner
            .store
            .task_terminals()
            .get(terminal.id)
            .await?
            .is_none_or(|t| t.ended_at.is_some())
        {
            return Ok(());
        }
        let host = runner.host();
        let shown = match host.capture_history(&terminal.terminal).await {
            Ok(text) => clean_log(&text),
            // Gone already (e.g. it closed by itself while Stithy was down).
            Err(_) => String::new(),
        };
        if let Err(e) = host.kill(&terminal.terminal).await {
            tracing::debug!(terminal = %terminal.terminal, error = %e, "ending a task terminal");
        }
        self.untrack(task.id, &terminal.terminal);
        let saved = if shown.is_empty() {
            None
        } else {
            let name = format!("terminal-{}", terminal.number);
            match inner
                .tasks
                .add_output(
                    task,
                    &name,
                    Some(OutputKind::Log),
                    &format!("{name}.log"),
                    shown.clone().into_bytes(),
                    &terminal.opened_by,
                    None,
                )
                .await
            {
                Ok(output) => Some(output.id),
                Err(e) => {
                    tracing::warn!(task = %task.id, error = %e, "keeping a terminal's log failed");
                    None
                }
            }
        };
        let ended = now_unix();
        if !inner.store.task_terminals().finish(terminal.id, ended, saved).await? {
            return Ok(());
        }
        let open_for = took(ended - terminal.started_at);
        inner
            .tasks
            .log(
                task,
                TaskEventKind::Transition,
                format!("Closed {} after {open_for}", terminal.title()),
                actor,
                None,
            )
            .await?;
        // A terminal that showed more than its first prompt was used.
        if shown.lines().filter(|l| !l.trim().is_empty()).count() > 1 {
            let detail = format!(
                "In {} (open {open_for}{}), a person ran commands by hand. The end of what it showed:\n{}",
                terminal.title(),
                if terminal.sandboxed { ", in the sandbox" } else { "" },
                last_lines(&shown, FRICTION_LINES)
            );
            inner.tasks.signal(task, "terminal.closed", None, &detail);
        }
        self.publish(task).await;
        Ok(())
    }

    fn track(&self, task: TaskId, terminal: &str, runner: Arc<dyn Runner>) {
        let mut live = self.inner.live.lock().expect("lock");
        let open = live.entry(task).or_default();
        if !open.iter().any(|(name, _)| name == terminal) {
            open.push((terminal.to_owned(), runner));
        }
    }

    fn untrack(&self, task: TaskId, terminal: &str) {
        let mut live = self.inner.live.lock().expect("lock");
        if let Some(open) = live.get_mut(&task) {
            open.retain(|(name, _)| name != terminal);
            if open.is_empty() {
                live.remove(&task);
            }
        }
    }

    async fn publish(&self, task: &Task) {
        if let Ok(task) = self.inner.tasks.get(task.id).await {
            self.inner.bus.publish(Event::Task { task });
        }
    }

    /// Ends the open terminals whose shell exited or that are gone, and those
    /// of tasks that got done or removed.
    pub fn spawn(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(CHECK_EVERY);
            loop {
                every.tick().await;
                if let Err(e) = this.check_open().await {
                    tracing::debug!(error = %e, "checking task terminals failed");
                }
            }
        });
        let this = self.clone();
        let mut events = self.inner.bus.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::Task { task }) => {
                        if let Err(e) = this.on_task(&task).await {
                            tracing::debug!(task = %task.id, error = %e, "closing a done task's terminals failed");
                        }
                    }
                    Ok(Event::TaskRemoved { task_id, .. }) => this.on_removed(task_id).await,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    async fn task_runner(&self, task: &Task) -> ServiceResult<Arc<dyn Runner>> {
        let project = self
            .inner
            .store
            .projects()
            .get(task.project_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        self.inner.sessions.task_runner(task.id, project.owner_id).await
    }

    async fn check_open(&self) -> ServiceResult<()> {
        for terminal in self.inner.store.task_terminals().open().await? {
            let Ok(task) = self.inner.tasks.get(terminal.task_id).await else {
                continue;
            };
            let runner = self.task_runner(&task).await?;
            self.track(task.id, &terminal.terminal, runner.clone());
            let host = runner.host();
            let ended = match host.exists(&terminal.terminal).await {
                Ok(false) => true,
                Ok(true) => host
                    .capture(&terminal.terminal)
                    .await
                    .is_ok_and(|screen| stithy_core::shell_exited(&screen)),
                Err(_) => false,
            };
            // Its shell exited: the person who used it ended it.
            if ended {
                self.end(&task, &terminal, runner.as_ref(), &terminal.opened_by).await?;
            }
        }
        Ok(())
    }

    /// A task that got done needs no terminals.
    async fn on_task(&self, task: &Task) -> ServiceResult<()> {
        let open: Vec<TaskTerminal> = self
            .inner
            .store
            .task_terminals()
            .list_for_task(task.id)
            .await?
            .into_iter()
            // Opened before it got there: one opened on a done task stays.
            .filter(|t| t.ended_at.is_none() && t.started_at <= task.state_entered_at)
            .collect();
        if open.is_empty() {
            return Ok(());
        }
        let workflow = self.inner.tasks.workflow_for(task).await?;
        if workflow.states.last().is_none_or(|s| s.id != task.state) {
            return Ok(());
        }
        let runner = self.task_runner(task).await?;
        for terminal in open {
            self.end(task, &terminal, runner.as_ref(), "workflow").await?;
        }
        Ok(())
    }

    /// A removed task's terminals go with it; their rows went already.
    async fn on_removed(&self, task: TaskId) {
        let open = self.inner.live.lock().expect("lock").remove(&task).unwrap_or_default();
        for (terminal, runner) in open {
            if let Err(e) = runner.host().kill(&terminal).await {
                tracing::debug!(%terminal, error = %e, "ending a removed task's terminal");
            }
        }
    }
}

/// What is kept of a terminal: its text without the shell's exit line and
/// the blank lines around, its end when it is long.
fn clean_log(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let end = lines
        .iter()
        .rposition(|l| l.starts_with(SHELL_EXIT_LINE))
        .unwrap_or(lines.len());
    let kept = &lines[..end];
    let start = kept.iter().position(|l| !l.is_empty()).unwrap_or(kept.len());
    let stop = kept.iter().rposition(|l| !l.is_empty()).map_or(start, |i| i + 1);
    let text = kept[start..stop].join("\n");
    if text.len() <= MAX_LOG_BYTES {
        return text;
    }
    let mut cut = text.len() - MAX_LOG_BYTES;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    let rest = &text[cut..];
    format!("…\n{}", rest.split_once('\n').map_or(rest, |(_, r)| r))
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_the_terminal_showed() {
        let screen = format!("\n\n$ cargo test\nok\n$ exit\n\n{SHELL_EXIT_LINE}0\n\n");
        assert_eq!(clean_log(&screen), "$ cargo test\nok\n$ exit");
        assert_eq!(clean_log("$ ls   \nsrc\n$ "), "$ ls\nsrc\n$");
        assert_eq!(clean_log("\n\n"), "");
        assert_eq!(last_lines("a\nb\nc", 2), "b\nc");
    }
}
