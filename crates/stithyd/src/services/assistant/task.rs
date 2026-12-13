//! The assistant on a task: the task's chat. It acts only when the user
//! writes to it ([`AssistantService::task_message`]) or answers a question
//! it asked.
//!
//! It costs nothing until it's needed: the session starts with the first
//! message, is parked (stopped) when it has been idle a while or the task is
//! done, and the next message resumes the same conversation. Every answer
//! the user gives is kept as a decision of the project.

use std::time::Duration;

use stithy_core::{
    ASSISTANT_ROLE, AgentSession, AssistantSettings, Event, Project, ProjectId, Question, SessionState, Task,
    TaskEvent, TaskEventId, TaskEventKind, TaskId, TaskQuestion, User, Workflow,
};
use tokio::sync::broadcast;

use super::{AssistantService, board_worktree};
use crate::services::{Attachment, NewSession, ServiceError, ServiceResult, SessionTransition};

/// How the activity says an assistant didn't start (not friction of the task).
pub(crate) const COULD_NOT_START: &str = "The assistant couldn't start";

/// How much of the task's description the assistant's instructions quote.
const QUOTE_CHARS: usize = 1500;
/// How long an assistant may sit idle before it's parked (stopped, resumed by the
/// next message).
pub(super) const PARK_AFTER: Duration = Duration::from_secs(30 * 60);
/// Messages kept for an assistant that's busy; older ones go.
const MAX_INBOX: usize = 10;

/// What the user wrote to the assistant, for its next turn.
pub(super) struct Message {
    text: String,
    attachments: Vec<Attachment>,
}

/// A task's assistant as its chat shows it.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
pub struct TaskAssistantView {
    /// The newest conversation, running or parked; none until the first
    /// message.
    pub session: Option<AgentSession>,
    /// Messages waiting for its turn to end.
    pub queued: usize,
}

/// The user's answers to an agent's questions, in their order; none
/// dismisses them.
#[derive(Debug, Default, serde::Deserialize)]
pub struct Answer {
    #[serde(default)]
    pub answers: Vec<QuestionAnswer>,
}

/// The answer to one question: the options picked, their own words, or both.
#[derive(Debug, Default, Clone, serde::Deserialize)]
pub struct QuestionAnswer {
    /// Indexes of the options picked (one unless the question allows several).
    #[serde(default)]
    pub options: Vec<usize>,
    /// Their own words (with options: added to them).
    #[serde(default)]
    pub text: Option<String>,
}

impl AssistantService {
    /// The task's assistant session (the newest), running or not.
    pub async fn task_session(&self, task: TaskId) -> ServiceResult<Option<AgentSession>> {
        Ok(self
            .inner
            .sessions
            .list_for_task(task)
            .await?
            .into_iter()
            .filter(AgentSession::is_task_assistant)
            .max_by_key(|s| s.number))
    }

    /// The task's assistant as its chat shows it.
    pub async fn task_view(&self, task: &Task) -> ServiceResult<TaskAssistantView> {
        Ok(TaskAssistantView {
            session: self.task_session(task.id).await?,
            queued: self.inner.inbox.lock().unwrap().get(&task.id).map_or(0, Vec::len),
        })
    }

    /// The user writes to the task's assistant. It gets the message now if it's
    /// idle, when its turn ends if it's busy; a parked one is resumed with
    /// it, and a task without one gets its assistant started.
    pub async fn task_message(
        &self,
        task: &Task,
        text: &str,
        attachments: Vec<Attachment>,
    ) -> ServiceResult<TaskAssistantView> {
        let text = text.trim();
        if text.is_empty() && attachments.is_empty() {
            return Err(ServiceError::Invalid("the message is empty".into()));
        }
        {
            let mut inbox = self.inner.inbox.lock().unwrap();
            let messages = inbox.entry(task.id).or_default();
            messages.push(Message {
                text: text.to_owned(),
                attachments,
            });
            if messages.len() > MAX_INBOX {
                let extra = messages.len() - MAX_INBOX;
                messages.drain(..extra);
            }
        }
        if let Err(e) = self.deliver(task.id).await {
            // Not delivered: it isn't left waiting for a later turn either.
            self.inner.inbox.lock().unwrap().remove(&task.id);
            return Err(e);
        }
        self.task_view(task).await
    }

    /// Ends the assistant's conversation; the next message starts a new one.
    pub async fn new_task_conversation(&self, task: &Task) -> ServiceResult<TaskAssistantView> {
        let workflow = self.inner.tasks.workflow_for(task).await?;
        if let Some(running) = self.task_session(task.id).await?.filter(|s| s.state.is_running()) {
            self.inner.sessions.stop(&running).await?;
        }
        self.inner.seen.lock().unwrap().remove(&task.id);
        let settings = self.project_settings(task.project_id).await?;
        self.start_on_task(task, &workflow, &settings, None, Vec::new()).await?;
        self.task_view(task).await
    }

    /// The task's activity entries the assistant hasn't read yet (all with
    /// `since_last` false, the last `last` of them), marked read.
    pub async fn read_activity(&self, task: TaskId, since_last: bool, last: usize) -> ServiceResult<Vec<TaskEvent>> {
        let mut events = self.inner.tasks.events(task).await?;
        let seen = match events.last() {
            Some(newest) => self.inner.seen.lock().unwrap().insert(task, newest.id),
            None => None,
        };
        if since_last {
            events = unread(events, seen);
        }
        let skip = events.len().saturating_sub(last);
        Ok(events.split_off(skip))
    }

    /// How many activity entries the assistant hasn't read.
    async fn unread_count(&self, task: TaskId) -> ServiceResult<usize> {
        let events = self.inner.tasks.events(task).await?;
        let seen = self.inner.seen.lock().unwrap().get(&task).copied();
        Ok(unread(events, seen).len())
    }

    #[cfg(test)]
    pub(crate) fn park_after(&self, after: Duration) {
        *self.inner.park_after.lock().unwrap() = after;
    }

    /// The project's assistant settings.
    async fn project_settings(&self, project: ProjectId) -> ServiceResult<AssistantSettings> {
        Ok(self
            .inner
            .store
            .projects()
            .assistant(project)
            .await?
            .unwrap_or_default())
    }

    /// One of the task's agents (the assistant too) asks the user
    /// something, replacing an earlier question; the answer goes to it.
    pub async fn ask(&self, caller: &AgentSession, question: TaskQuestion) -> ServiceResult<Task> {
        let task_id = caller.task_id.ok_or(ServiceError::NotFound)?;
        let task = self.inner.tasks.get(task_id).await?;
        let question = TaskQuestion {
            session_id: Some(caller.id),
            ..question
        }
        .checked()
        .map_err(ServiceError::Invalid)?;
        let mut message = "Asks: ".to_owned();
        let details = question_details(&question);
        if question.questions.len() == 1 {
            message.push_str(question.title());
            if !details.is_empty() {
                message.push_str(&format!("\n\n{details}"));
            }
        } else {
            message.push_str(&format!("{} questions\n\n{details}", question.questions.len()));
        }
        let task = self
            .inner
            .tasks
            .set_question(
                &task,
                Some(&question),
                message,
                &format!("agent:#{}", caller.number),
                Some(caller.id),
            )
            .await?;
        Ok(task)
    }

    /// A task's agent asks the user with its harness's own tool: the
    /// questions go on the task like `ask_user`'s. What to tell the agent
    /// instead of running the tool; none outside a task, where the terminal asks.
    pub async fn take_over(&self, session: &AgentSession, questions: Vec<Question>) -> ServiceResult<Option<String>> {
        if session.task_id.is_none() {
            return Ok(None);
        }
        Ok(Some(match self.ask(session, TaskQuestion::new(questions)).await {
            Ok(_) => "Stithy has put your questions to the user on the task; this tool doesn't run here. Don't \
                      ask again and don't wait: end your turn now with one short line. The answers arrive as your \
                      next message."
                .to_owned(),
            Err(ServiceError::Invalid(why)) => {
                format!("Stithy couldn't put these questions to the user: {why}. Fix that and ask again.")
            }
            Err(e) => return Err(e),
        }))
    }

    /// The user answers the open questions with their options or in their own
    /// words (no answers dismiss them). The asking agent gets the answers;
    /// plugins hear each (`question.answered`: knowledge keeps it as a decision).
    pub async fn answer(&self, user: &User, task: &Task, answer: Answer) -> ServiceResult<Task> {
        let Some(asked) = task.question.clone() else {
            return Err(ServiceError::Conflict("no question is open".into()));
        };
        let replies = if answer.answers.is_empty() {
            None
        } else {
            if answer.answers.len() != asked.questions.len() {
                return Err(ServiceError::Invalid("answer every question".into()));
            }
            let replies = asked
                .questions
                .iter()
                .zip(&answer.answers)
                .map(|(q, a)| reply_to(q, a))
                .collect::<Result<Vec<_>, _>>()?;
            // Every one skipped: nothing answered, the questions closed.
            replies.iter().any(Option::is_some).then_some(replies)
        };
        let actor = format!("user:{}", user.username);
        let title = asked.title().to_owned();
        let message = match &replies {
            Some(replies) if replies.len() == 1 => format!("Answered “{title}”: {}", said(&replies[0])),
            Some(replies) => format!("Answered:\n{}", answers_list(&asked, replies)),
            None => format!("Dismissed the question “{title}”"),
        };
        let task = self.inner.tasks.set_question(task, None, message, &actor, None).await?;
        let given = replies
            .iter()
            .flatten()
            .zip(&asked.questions)
            .filter_map(|(r, q)| Some((q, r.as_ref()?)));
        for (q, reply) in given {
            self.inner.bus.publish(stithy_core::Event::QuestionAnswered {
                project_id: task.project_id,
                task_id: task.id,
                question: q.question.clone(),
                answer: reply.to_owned(),
                context: q.description.clone(),
                actor: actor.clone(),
            });
        }
        let Some(asker) = asked.session_id else {
            return Ok(task);
        };
        let Ok(session) = self.inner.sessions.get(asker).await else {
            return Ok(task);
        };
        let answered = match &replies {
            Some(replies) if replies.len() == 1 => {
                format!("The user answered your question “{title}”: {}", said(&replies[0]))
            }
            Some(replies) if replies.iter().any(Option::is_none) => format!(
                "The user answered your questions:\n{}\nWhere they gave no answer, go on as you see fit.",
                answers_list(&asked, replies)
            ),
            Some(replies) => format!("The user answered your questions:\n{}", answers_list(&asked, replies)),
            None => format!("The user dismissed your question “{title}” without an answer; go on as you see fit."),
        };
        if session.is_task_assistant() {
            // Its own question: the answer is the user's word, as a message.
            self.inner
                .inbox
                .lock()
                .unwrap()
                .entry(task.id)
                .or_default()
                .push(Message {
                    text: answered,
                    attachments: Vec::new(),
                });
            self.schedule(task.id);
        } else if session.state.is_running() {
            self.inner.sessions.send_prompt(&session, &answered, true).await?;
        }
        Ok(task)
    }

    /// Follows tasks and their assistants: parks an assistant whose task is
    /// done, or that sat idle a while, and gives it what the user wrote
    /// while it was busy once its turn ends.
    pub(super) fn follow_tasks(&self) {
        let this = self.clone();
        let mut events = self.inner.bus.subscribe();
        tokio::spawn(async move {
            loop {
                let result = match events.recv().await {
                    Ok(Event::TaskActivity { event, .. })
                        if matches!(event.kind, TaskEventKind::Transition | TaskEventKind::Moved) =>
                    {
                        this.park_when_finished(event.task_id).await
                    }
                    Ok(Event::TaskRemoved { task_id, .. }) => {
                        this.inner.inbox.lock().unwrap().remove(&task_id);
                        Ok(())
                    }
                    Ok(_) => Ok(()),
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "the assistant fell behind on task activity");
                        Ok(())
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                if let Err(e) = result {
                    tracing::debug!(error = %e, "parking a task's assistant failed");
                }
            }
        });
        let this = self.clone();
        let mut transitions = self.inner.sessions.subscribe_transitions();
        tokio::spawn(async move {
            loop {
                match transitions.recv().await {
                    Ok(change) => this.own_turn_changed(change),
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "the assistant fell behind on session events");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    /// A task's assistant finished a turn (what the user wrote meanwhile goes
    /// to it now; idle a while, it's parked) or exited.
    fn own_turn_changed(&self, change: SessionTransition) {
        let SessionTransition { session, from } = change;
        let Some(task_id) = session.task_id.filter(|_| session.is_task_assistant()) else {
            return;
        };
        // Ready after starting (Claude says so before its first prompt runs) ends no turn.
        if session.state == SessionState::Idle && !matches!(from, SessionState::Idle | SessionState::Starting) {
            self.schedule(task_id);
            self.park_when_idle(&session);
        } else if session.state == SessionState::Exited {
            self.inner.idle_spells.lock().unwrap().remove(&session.id);
        }
    }

    /// Stops the task's assistant once it's done or back at the start, unless it's
    /// on a turn; the next message resumes it.
    async fn park_when_finished(&self, task_id: TaskId) -> ServiceResult<()> {
        let task = match self.inner.tasks.get(task_id).await {
            Ok(task) => task,
            Err(ServiceError::NotFound) => return Ok(()),
            Err(e) => return Err(e),
        };
        let workflow = self.inner.tasks.workflow_for(&task).await?;
        if active(&workflow, &task) {
            return Ok(());
        }
        if let Some(own) = self
            .task_session(task.id)
            .await?
            .filter(|s| s.state == SessionState::Idle)
        {
            self.inner.sessions.stop(&own).await?;
        }
        Ok(())
    }

    /// Parks the assistant if it's still idle after a while, in the same spell.
    fn park_when_idle(&self, session: &AgentSession) {
        let spell = {
            let mut spells = self.inner.idle_spells.lock().unwrap();
            let spell = spells.entry(session.id).or_default();
            *spell += 1;
            *spell
        };
        let after = *self.inner.park_after.lock().unwrap();
        let (this, id) = (self.clone(), session.id);
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            if this.inner.idle_spells.lock().unwrap().get(&id) != Some(&spell) {
                return;
            }
            let Ok(session) = this.inner.sessions.get(id).await else {
                return;
            };
            if session.state == SessionState::Idle {
                tracing::debug!(session = %id, "parking an idle assistant");
                if let Err(e) = this.inner.sessions.stop(&session).await {
                    tracing::warn!(session = %id, error = %e, "parking the assistant failed");
                }
            }
        });
    }

    /// Delivers what the user wrote shortly, once for a burst.
    fn schedule(&self, task: TaskId) {
        if !self.inner.scheduled.lock().unwrap().insert(task) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(this.inner.batch).await;
            this.inner.scheduled.lock().unwrap().remove(&task);
            if let Err(e) = this.deliver(task).await {
                tracing::warn!(task = %task, error = %e, "assistant delivery failed");
            }
        });
    }

    /// Gives the task's assistant what the user wrote. An idle one gets it
    /// now, a busy one when its turn ends; a parked one is resumed with it
    /// and a task without a session gets one started.
    async fn deliver(&self, task_id: TaskId) -> ServiceResult<()> {
        let lock = self.inner.locks.lock().unwrap().entry(task_id).or_default().clone();
        let _guard = lock.lock().await;
        // The state's own chains first: they start its work (and its worktree).
        self.inner.engine.settled(task_id).await;
        let task = match self.inner.tasks.get(task_id).await {
            Ok(task) => task,
            Err(ServiceError::NotFound) => return Ok(()),
            Err(e) => return Err(e),
        };
        let workflow = self.inner.tasks.workflow_for(&task).await?;
        let messages = self.inner.inbox.lock().unwrap().remove(&task.id).unwrap_or_default();
        if messages.is_empty() {
            return Ok(());
        }
        let current = self.task_session(task.id).await?;
        match &current {
            Some(own) if own.state == SessionState::Idle => {
                let prompt = self.prompt(&task, &workflow, &messages).await?;
                let files: Vec<Attachment> = messages.into_iter().flat_map(|m| m.attachments).collect();
                self.inner.sessions.send_prompt_with(own, &prompt, true, &files).await?;
            }
            // Busy, or still starting: it gets them when its turn is over.
            Some(own) if own.state.is_running() => self.put_back_messages(task.id, messages),
            // Parked: the same conversation goes on.
            Some(own) if own.harness_session_id.is_some() => {
                let prompt = self.prompt(&task, &workflow, &messages).await?;
                let files: Vec<Attachment> = messages.into_iter().flat_map(|m| m.attachments).collect();
                let project = self.inner.projects.project(task.project_id).await?;
                let worktree = self.inner.projects.get_worktree(&project, own.worktree_id).await?;
                let settings = self.project_settings(project.id).await?;
                let system = task_system_prompt(
                    &project,
                    &workflow,
                    &task,
                    &settings,
                    self.inner.sessions.asks_natively(&settings.harness),
                );
                self.inner
                    .sessions
                    .resume_with(own, &worktree, Some(system), Some(prompt), files)
                    .await?;
            }
            _ => {
                let prompt = self.prompt(&task, &workflow, &messages).await?;
                let files: Vec<Attachment> = messages.into_iter().flat_map(|m| m.attachments).collect();
                let settings = self.project_settings(task.project_id).await?;
                if let Err(e) = self
                    .start_on_task(&task, &workflow, &settings, Some(prompt), files)
                    .await
                {
                    self.inner
                        .tasks
                        .log(
                            &task,
                            TaskEventKind::ActionFailed,
                            format!("{COULD_NOT_START}: {e}"),
                            "workflow",
                            None,
                        )
                        .await?;
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// The assistant's next prompt: the user's messages under a line on where the
    /// task is.
    async fn prompt(&self, task: &Task, workflow: &Workflow, messages: &[Message]) -> ServiceResult<String> {
        let unread = self.unread_count(task.id).await?;
        Ok(format!(
            "[Stithy] Task #{} is in {}; {}.\n\nThe user writes:\n\n{}",
            task.number,
            workflow.place_name(&task.state, task.stage.as_deref()),
            match unread {
                0 => "nothing new in its activity".to_owned(),
                1 => "1 new activity entry since you last looked (get_activity since_last)".to_owned(),
                n => format!("{n} new activity entries since you last looked (get_activity since_last)"),
            },
            messages
                .iter()
                .map(|m| m.text.as_str())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n---\n\n"),
        ))
    }

    fn put_back_messages(&self, task: TaskId, messages: Vec<Message>) {
        if !messages.is_empty() {
            let mut inbox = self.inner.inbox.lock().unwrap();
            let now = inbox.entry(task).or_default();
            let later = std::mem::replace(now, messages);
            now.extend(later);
        }
    }

    async fn start_on_task(
        &self,
        task: &Task,
        workflow: &Workflow,
        settings: &AssistantSettings,
        prompt: Option<String>,
        attachments: Vec<Attachment>,
    ) -> ServiceResult<AgentSession> {
        let project = self.inner.projects.project(task.project_id).await?;
        let worktree = match task.worktree_id {
            Some(id) => self.inner.projects.get_worktree(&project, id).await?,
            None => board_worktree(&self.inner.projects, &project).await?,
        };
        let session = self
            .inner
            .sessions
            .start(NewSession {
                terminal: None,
                project: &project,
                worktree: &worktree,
                harness: settings.harness.clone(),
                prompt,
                model: settings.model.clone(),
                title: Some(format!("Assistant: {}", task.title)),
                task_id: Some(task.id),
                spawned_by: None,
                system_prompt: Some(task_system_prompt(
                    &project,
                    workflow,
                    task,
                    settings,
                    self.inner.sessions.asks_natively(&settings.harness),
                )),
                profile: settings.profile.clone(),
                user: None,
                attachments,
                permission_mode: settings.mode.clone(),
                agent: None,
                role: Some(ASSISTANT_ROLE.into()),
                plugin_id: None,
                leave_out: Vec::new(),
                runner: None,
            })
            .await?;
        self.inner
            .tasks
            .log(
                task,
                TaskEventKind::SessionStarted,
                format!(
                    "Started the assistant ({}) as session #{}",
                    session.harness, session.number
                ),
                "workflow",
                Some(session.id),
            )
            .await?;
        Ok(session)
    }
}

/// The entries after the one read last (all if it's unknown or gone).
fn unread(events: Vec<TaskEvent>, seen: Option<TaskEventId>) -> Vec<TaskEvent> {
    match seen.and_then(|id| events.iter().position(|e| e.id == id)) {
        Some(at) => events.into_iter().skip(at + 1).collect(),
        None => events,
    }
}

/// Between leaving the start state and reaching the last one.
fn active(workflow: &Workflow, task: &Task) -> bool {
    task.state != workflow.initial && workflow.states.last().is_none_or(|s| s.id != task.state)
}

fn quote(text: &str) -> String {
    let text = text.trim();
    let mut quote: String = text.chars().take(QUOTE_CHARS).collect();
    if quote.len() < text.len() {
        quote.push_str(" […]");
    }
    quote.lines().collect::<Vec<_>>().join("\n  > ")
}

/// The questions with their descriptions and numbered options, as the
/// activity shows them.
fn question_details(set: &TaskQuestion) -> String {
    let several = set.questions.len() > 1;
    set.questions
        .iter()
        .enumerate()
        .map(|(n, q)| {
            let mut parts = Vec::new();
            if several {
                let header = q.header.as_ref().map(|h| format!("[{h}] ")).unwrap_or_default();
                parts.push(format!("Q{}. {header}{}", n + 1, q.question));
            }
            if let Some(description) = &q.description {
                parts.push(description.clone());
            }
            if !q.options.is_empty() {
                let mut options: Vec<String> = q
                    .options
                    .iter()
                    .enumerate()
                    .map(|(i, o)| {
                        let mut line = format!("{}. {}", i + 1, o.label);
                        if q.recommended == Some(i) {
                            line.push_str(" (recommended)");
                        }
                        if let Some(d) = &o.description {
                            line.push_str(&format!(" — {d}"));
                        }
                        line
                    })
                    .collect();
                if q.multi_select {
                    options.insert(0, "(any of)".into());
                }
                parts.push(options.join("\n"));
            }
            parts.join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The user's answer to one question, in words: the options' labels, their
/// own words. None: they skipped it.
pub(crate) fn reply_to(q: &stithy_core::Question, a: &QuestionAnswer) -> ServiceResult<Option<String>> {
    let mut picked = Vec::new();
    for &i in &a.options {
        let option = q
            .options
            .get(i)
            .ok_or_else(|| ServiceError::Invalid("no such option".into()))?;
        if !picked.contains(&option.label) {
            picked.push(option.label.clone());
        }
    }
    if picked.len() > 1 && !q.multi_select {
        return Err(ServiceError::Invalid(format!("“{}” takes one option", q.question)));
    }
    let text = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
    Ok(match (picked.is_empty(), text) {
        (true, None) => None,
        (true, Some(text)) => Some(text.to_owned()),
        (false, None) => Some(picked.join(", ")),
        (false, Some(text)) => Some(format!("{} — {text}", picked.join(", "))),
    })
}

/// One reply in words, a skipped one too.
fn said(reply: &Option<String>) -> &str {
    reply.as_deref().unwrap_or("no answer")
}

/// “Question” → answer, one per line.
fn answers_list(set: &TaskQuestion, replies: &[Option<String>]) -> String {
    set.questions
        .iter()
        .zip(replies)
        .map(|(q, r)| format!("- “{}” → {}", q.question, said(r)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn task_system_prompt(
    project: &Project,
    workflow: &Workflow,
    task: &Task,
    settings: &AssistantSettings,
    asks_natively: bool,
) -> String {
    let states = workflow
        .states
        .iter()
        .map(|s| s.name.as_str())
        .collect::<Vec<_>>()
        .join(" → ");
    let mut prompt = format!(
        "You are the assistant on task #{number} “{title}” of the project “{name}” in Stithy, a control plane for \
         coding agents: the user's one place to talk about the task. Other agents do the work as the task moves \
         through the workflow “{workflow}”: {states}. The user writes to you in the task's chat, often from a \
         phone; each message starts with a line from Stithy on where the task is.\n\n\
         What the user asks you for, and how:\n\
         - Status and explanations (where it stands, what an agent did, why a review asked for changes, what a \
           change does): read what you need — get_task, get_activity (since_last for what's new), list_agents, \
           read_agent, get_review, get_task_document, and read-only git in your working directory. Don't read \
           more than the question needs.\n\
         - Changes: you never change files or write code; the task's agents do. Before the work starts, change \
           the plan or the description (write_task_document, update_task). While an agent works on it, send it \
           the request (send_to_agent). When the task waits for a review or the user's decision, press the \
           button that sends the work back with the request as its input (press_task_button).\n\
         - Workflow steps (\"accept it\", \"push\"): press the matching button. When the user asked for that step \
           in so many words, press it; when you'd only infer it, ask first.\n\
         - Splitting the task (\"split it\"): name the sub-tasks with what each does and which files, then \
           split_task; each becomes a task of its own in the first column. When the user names none, propose \
           them and ask first.\n\
         - Housekeeping: rename or label the task (update_task), note a follow-up as a new task (create_task), \
           propose a rule the user states for the project's knowledge (knowledge_propose, category Decision, the \
           user's words as an answer source). Answers they give to questions are recorded already.\n\
         You act only when the user writes to you; ask them with {ask}.\n\n\
         Keep replies short: a few lines, the answer first. Refer to agents by role and number (the builder, #3).",
        number = task.number,
        title = task.title,
        name = project.name,
        workflow = workflow.name,
        ask = if asks_natively {
            "your own question tool (AskUserQuestion), then end your turn"
        } else {
            "ask_user"
        },
    );
    // The tools come from Stithy's MCP server, which may still be connecting on the first turn: a question
    // about the task is answered from here then, and the tools are looked up rather than given up on.
    prompt.push_str(
        "\n\nYour Stithy tools (get_task and the others above) come from the MCP server “stithy”. If they don't \
         show yet, it is still connecting: look them up (in Claude Code with ToolSearch, query \"stithy\") instead \
         of saying you have none.",
    );
    if !task.description.trim().is_empty() {
        prompt.push_str("\n\nThe task's description when this chat started (get_task has the current one):\n  > ");
        prompt.push_str(&quote(&task.description));
    }
    if !settings.instructions.trim().is_empty() {
        prompt.push_str("\n\nThe project's instructions (they settle questions as its knowledge does):\n");
        prompt.push_str(settings.instructions.trim());
    }
    prompt
}

#[cfg(test)]
mod tests;
