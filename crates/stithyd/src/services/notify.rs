//! When an agent or the workflow needs a person: one source for push and
//! email. Push goes out at once; an email waits (each person's delay), is
//! dropped if the need was dealt with meanwhile, and bundles what else waits.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use stithy_core::place_key;
use stithy_core::{
    AgentSession, Event, ImportSourceId, NeedKind, NotificationPrefs, Project, ProjectId, ProjectNotify, Relation,
    SessionId, SessionState, Task, TaskId, UserId, now_unix,
};
use stithy_store::{QueuedEmail, Store};
use tokio::sync::broadcast;
use ts_rs::TS;

use super::channels::Channels;
use super::email::{Mailer, compose};
use super::presence::Presence;
use super::sealed;
use super::secrets::SecretBox;
use super::tasks::PlaceChange;
use super::{
    AssistantService, EventBus, ProjectService, PushService, ServiceError, ServiceResult, SessionManager,
    SessionTransition, TaskService,
};

/// The same need isn't announced again within this time.
const DEBOUNCE: Duration = Duration::from_secs(60);
/// How often due emails are looked at.
const TICK: Duration = Duration::from_secs(30);
/// After a failed send, the next try waits this long.
const RETRY_SECS: i64 = 300;
/// How long a need is kept for escalation.
const WAITING_KEPT_SECS: i64 = 7 * 24 * 3600;
/// A proposal older than this when its change is seen is no news (a restart).
const FRESH_PROPOSAL_SECS: i64 = 120;

/// What push shows, and an email lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// Notifications with the same tag replace each other.
    pub tag: String,
    /// Opened on click.
    pub url: String,
    #[serde(skip)]
    pub urgent: bool,
}

/// Something a person may need to act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "need", rename_all = "snake_case")]
pub enum Need {
    /// An agent asks for permission or has a question.
    AgentAsks {
        project_id: ProjectId,
        session_id: SessionId,
    },
    /// An agent put a question on the task for the user to answer.
    TaskQuestion { project_id: ProjectId, task_id: TaskId },
    /// A task reached a place where a person decides.
    PersonsStep {
        project_id: ProjectId,
        task_id: TaskId,
        place: String,
        /// The person who moved it there, who needn't be told.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        moved_by: Option<String>,
    },
    /// A task's review ran out of rounds; it waits where it is.
    RoundsUsedUp {
        project_id: ProjectId,
        task_id: TaskId,
        place: String,
    },
    /// The assistant reviewed a workflow and proposes a change.
    Proposal { project_id: ProjectId, created_at: i64 },
    /// An agent has shown no progress for a while.
    AgentQuiet {
        project_id: ProjectId,
        session_id: SessionId,
    },
    /// A task's agent finished its turn.
    TaskReady {
        project_id: ProjectId,
        session_id: SessionId,
        task_id: TaskId,
    },
    /// Nobody acted on a need within the project's time; its owners are
    /// told, and those it was for reminded.
    Escalated {
        inner: Box<Need>,
        /// How long it had waited, in minutes.
        waited_min: i64,
        to: Vec<UserId>,
    },
    /// A plugin tells people that something needs them (`needs.raise`),
    /// such as an automation's run that failed or waits for approval.
    FromPlugin {
        project_id: ProjectId,
        plugin: String,
        /// The plugin's own key: the same again replaces it.
        key: String,
        title: String,
        text: String,
        /// A path in Stithy (`/p/…`).
        link: String,
        /// The task it is about: its assignee hears of it, as of Stithy's own needs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<TaskId>,
        /// Whom it is for, among the project's people; none: as Stithy's own
        /// (the task's assignee, else everyone in the project).
        to: Vec<UserId>,
    },
    /// A plugin failed too often and was stopped; its steps fail and its
    /// gates say no until an admin turns it on again.
    PluginStopped {
        /// The project of the call that failed last; none for a harness,
        /// which every project's agents use.
        project_id: Option<ProjectId>,
        plugin: String,
        /// It is a harness: agents run on it, rather than steps.
        #[serde(default)]
        harness: bool,
        name: String,
        problem: String,
        /// When it was stopped: each stop is its own need.
        at: i64,
        /// The admins.
        to: Vec<UserId>,
    },
    /// A project's connection to a tracker has failed to sync for an hour:
    /// its issues and pull requests don't update.
    ConnectionFailing {
        project_id: ProjectId,
        source: ImportSourceId,
        name: String,
        error: String,
        /// When its first failed sync in a row was: each run of failures is its own need.
        since: i64,
        /// The admins.
        to: Vec<UserId>,
    },
}

impl Need {
    pub fn kind(&self) -> NeedKind {
        match self {
            Self::AgentAsks { .. } | Self::TaskQuestion { .. } => NeedKind::AgentAsks,
            Self::PersonsStep { .. } | Self::RoundsUsedUp { .. } => NeedKind::PersonsStep,
            Self::Proposal { .. } => NeedKind::Proposal,
            Self::AgentQuiet { .. } => NeedKind::AgentQuiet,
            Self::TaskReady { .. } => NeedKind::TaskReady,
            Self::FromPlugin { .. } => NeedKind::PluginAsks,
            Self::PluginStopped { .. } => NeedKind::Plugin,
            Self::ConnectionFailing { .. } => NeedKind::Connection,
            Self::Escalated { inner, .. } => inner.kind(),
        }
    }

    /// The project it is about; none for one about the whole server.
    pub fn project(&self) -> Option<ProjectId> {
        match self {
            Self::Escalated { inner, .. } => inner.project(),
            Self::AgentAsks { project_id, .. }
            | Self::TaskQuestion { project_id, .. }
            | Self::PersonsStep { project_id, .. }
            | Self::RoundsUsedUp { project_id, .. }
            | Self::Proposal { project_id, .. }
            | Self::AgentQuiet { project_id, .. }
            | Self::TaskReady { project_id, .. }
            | Self::FromPlugin { project_id, .. } => Some(*project_id),
            Self::PluginStopped { project_id, .. } => *project_id,
            Self::ConnectionFailing { project_id, .. } => Some(*project_id),
        }
    }

    /// The same need has the same key: it's announced and queued once.
    pub fn key(&self) -> String {
        match self {
            Self::AgentAsks { session_id, .. } => format!("asks:{session_id}"),
            Self::TaskQuestion { task_id, .. } => format!("question:{task_id}"),
            Self::PersonsStep { task_id, place, .. } => format!("step:{task_id}:{place}"),
            Self::RoundsUsedUp { task_id, place, .. } => format!("rounds:{task_id}:{place}"),
            Self::Proposal { project_id, created_at } => format!("proposal:{project_id}:{created_at}"),
            Self::AgentQuiet { session_id, .. } => format!("quiet:{session_id}"),
            Self::TaskReady { session_id, .. } => format!("ready:{session_id}"),
            Self::FromPlugin { plugin, key, .. } => format!("from-plugin:{plugin}:{key}"),
            Self::PluginStopped { plugin, at, .. } => format!("plugin:{plugin}:{at}"),
            Self::ConnectionFailing { source, since, .. } => format!("connection:{source}:{since}"),
            Self::Escalated { inner, .. } => format!("escalated:{}", inner.key()),
        }
    }

    /// Someone has to act on it, so it's kept for escalation.
    pub fn waits_for_someone(&self) -> bool {
        matches!(
            self,
            Self::AgentAsks { .. }
                | Self::TaskQuestion { .. }
                | Self::PersonsStep { .. }
                | Self::RoundsUsedUp { .. }
                | Self::Proposal { .. }
                | Self::FromPlugin { .. }
        )
    }

    /// A newer push for the same session replaces one still at the push service.
    fn topic(&self) -> Option<SessionId> {
        match self {
            Self::AgentAsks { session_id, .. }
            | Self::AgentQuiet { session_id, .. }
            | Self::TaskReady { session_id, .. } => Some(*session_id),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct NotifyService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    bus: EventBus,
    projects: ProjectService,
    tasks: TaskService,
    sessions: SessionManager,
    assistant: AssistantService,
    push: PushService,
    mailer: Option<Arc<dyn Mailer>>,
    presence: Presence,
    /// Prefixes the links in emails, e.g. `https://stithy.example.com`.
    public_url: Option<String>,
    recent: Mutex<HashMap<String, Instant>>,
    /// The newest proposal announced per project.
    proposals: Mutex<HashMap<ProjectId, i64>>,
    /// The question announced per task (its first line), while it waits.
    questions: Mutex<HashMap<TaskId, String>>,
    /// The notification channel plugins that run.
    channels: Channels,
    /// Seals and opens the channels' secret settings.
    secrets: Option<SecretBox>,
    /// How the last notice to each person's channel went, since the start.
    sent: Arc<Mutex<HashMap<(UserId, String), ChannelSent>>>,
}

/// How the last notice to a person's channel went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChannelSent {
    pub at: i64,
    /// Why it wasn't sent, if it wasn't.
    pub error: Option<String>,
}

impl NotifyService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Store,
        bus: EventBus,
        projects: ProjectService,
        tasks: TaskService,
        sessions: SessionManager,
        assistant: AssistantService,
        push: PushService,
        mailer: Option<Arc<dyn Mailer>>,
        presence: Presence,
        public_url: Option<&str>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                bus,
                projects,
                tasks,
                sessions,
                assistant,
                push,
                mailer,
                presence,
                public_url: public_url.map(|u| u.trim_end_matches('/').to_owned()),
                recent: Mutex::new(HashMap::new()),
                proposals: Mutex::new(HashMap::new()),
                questions: Mutex::new(HashMap::new()),
                channels: Channels::default(),
                secrets: None,
                sent: Arc::default(),
            }),
        }
    }

    /// The notification channel plugins that run; set before the service is shared.
    pub fn with_channels(mut self, channels: Channels, secrets: SecretBox) -> Self {
        let inner = Arc::get_mut(&mut self.inner).expect("set up before it is shared");
        inner.channels = channels;
        inner.secrets = Some(secrets);
        self
    }

    /// Whose a person's secrets for a channel are.
    fn channel_owner(user: UserId, id: &str) -> String {
        format!("channel:{user}:{id}")
    }

    pub fn channels(&self) -> &Channels {
        &self.inner.channels
    }

    /// How the last notice to the person's channel `id` went, if one was sent.
    pub fn channel_sent(&self, user: UserId, id: &str) -> Option<ChannelSent> {
        self.inner
            .sent
            .lock()
            .expect("lock")
            .get(&(user, id.to_owned()))
            .cloned()
    }

    /// Sends `notice` to the person's channel `id` with `settings`, and notes how it went.
    async fn send_to_channel(
        &self,
        user: UserId,
        id: &str,
        settings: &serde_json::Value,
        notice: &Notice,
    ) -> Result<(), String> {
        let opened = match (&self.inner.secrets, settings.as_object()) {
            (Some(secrets), Some(o)) => {
                sealed::open(secrets, &Self::channel_owner(user, id), o).map(serde_json::Value::Object)
            }
            _ => Ok(settings.clone()),
        };
        let result = match (self.inner.channels.get(id), opened) {
            (_, Err(why)) => Err(why),
            (Some(channel), Ok(settings)) => channel.send(notice, &settings).await.map_err(|e| format!("{e:#}")),
            (None, _) => Err("its plugin isn't installed and on".to_owned()),
        };
        self.inner.sent.lock().expect("lock").insert(
            (user, id.to_owned()),
            ChannelSent {
                at: now_unix(),
                error: result.as_ref().err().cloned(),
            },
        );
        result
    }

    /// Sends a test notice to the person's channel `id` with the settings they saved.
    pub async fn test_channel(&self, user: UserId, id: &str) -> ServiceResult<()> {
        let prefs = self.prefs(user).await?;
        let settings = prefs.channels.get(id).map(|c| c.settings.clone()).unwrap_or_default();
        let notice = Notice {
            title: "Stithy: a test".into(),
            body: "This channel works: what needs you comes here too.".into(),
            tag: "test".into(),
            url: self.inner.public_url.clone().unwrap_or_default(),
            urgent: false,
        };
        self.send_to_channel(user, id, &settings, &notice)
            .await
            .map_err(ServiceError::Invalid)
    }

    /// Whether this server sends emails.
    pub fn email_configured(&self) -> bool {
        self.inner.mailer.is_some()
    }

    pub fn presence(&self) -> &Presence {
        &self.inner.presence
    }

    /// Listens for needs, and sends the emails as they come due.
    pub fn spawn(&self) {
        let this = self.clone();
        let mut sessions = self.inner.sessions.subscribe_transitions();
        tokio::spawn(async move {
            loop {
                match sessions.recv().await {
                    Ok(change) => this.handle(this.on_session(change)),
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "notifications fell behind on session events");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        let this = self.clone();
        let mut places = self.inner.tasks.subscribe_places();
        tokio::spawn(async move {
            loop {
                match places.recv().await {
                    Ok(change) => this.handle(this.on_place(change)),
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(missed = n, "notifications fell behind on task moves");
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        let this = self.clone();
        let mut bus = self.inner.bus.subscribe();
        tokio::spawn(async move {
            loop {
                match bus.recv().await {
                    Ok(event) => this.handle(this.on_event(event)),
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                if let Err(e) = this.send_due(now_unix()).await {
                    tracing::warn!(error = %e, "sending notification emails failed");
                }
            }
        });
    }

    fn handle(&self, work: impl Future<Output = ServiceResult<Option<Need>>> + Send + 'static) {
        let this = self.clone();
        tokio::spawn(async move {
            match work.await {
                Ok(Some(need)) => {
                    if let Err(e) = this.raise(need).await {
                        tracing::warn!(error = %e, "notifying failed");
                    }
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "notifying failed"),
            }
        });
    }

    fn on_session(&self, change: SessionTransition) -> impl Future<Output = ServiceResult<Option<Need>>> + use<> {
        async move {
            let SessionTransition { session, from } = change;
            Ok(session_need(&session, from))
        }
    }

    fn on_place(&self, change: PlaceChange) -> impl Future<Output = ServiceResult<Option<Need>>> + use<> {
        let tasks = self.inner.tasks.clone();
        async move {
            let task = change.task;
            let workflow = tasks.workflow_for(&task).await?;
            let place = place_key(&task.state, task.stage.as_deref());
            Ok(workflow.gate_states().contains(&place).then_some(Need::PersonsStep {
                project_id: task.project_id,
                task_id: task.id,
                place,
                moved_by: change.actor.strip_prefix("user:").map(str::to_owned),
            }))
        }
    }

    fn on_event(&self, event: Event) -> impl Future<Output = ServiceResult<Option<Need>>> + use<> {
        let this = self.clone();
        async move {
            match event {
                Event::TaskRounds {
                    task_id,
                    limit_reached: true,
                    ..
                } => {
                    let task = this.inner.tasks.get(task_id).await?;
                    Ok(Some(Need::RoundsUsedUp {
                        project_id: task.project_id,
                        task_id,
                        place: place_key(&task.state, task.stage.as_deref()),
                    }))
                }
                Event::Task { task } => {
                    let mut asked = this.inner.questions.lock().expect("lock");
                    let open = task.question.as_ref();
                    let Some(first) = open.and_then(|q| q.questions.first()) else {
                        asked.remove(&task.id);
                        return Ok(None);
                    };
                    // Every change of the task comes by; the question is news once.
                    if asked.insert(task.id, first.question.clone()).as_ref() == Some(&first.question) {
                        return Ok(None);
                    }
                    Ok(Some(Need::TaskQuestion {
                        project_id: task.project_id,
                        task_id: task.id,
                    }))
                }
                Event::AssistantChanged { project_id } => {
                    let project = this.inner.projects.project(project_id).await?;
                    let Some(proposal) = this.inner.assistant.proposal(&project).await? else {
                        return Ok(None);
                    };
                    // A review takes a while; other proposals answer someone who's in the chat.
                    if proposal.changes.is_empty() || proposal.created_at < now_unix() - FRESH_PROPOSAL_SECS {
                        return Ok(None);
                    }
                    let mut seen = this.inner.proposals.lock().expect("lock");
                    if seen.insert(project_id, proposal.created_at) == Some(proposal.created_at) {
                        return Ok(None);
                    }
                    Ok(Some(Need::Proposal {
                        project_id,
                        created_at: proposal.created_at,
                    }))
                }
                _ => Ok(None),
            }
        }
    }

    /// Tells the people who want to hear about it: push now, email later.
    /// A plugin's need no longer needs anyone (`needs.resolve`).
    pub async fn resolve_from_plugin(&self, plugin: &str, key: &str) -> ServiceResult<()> {
        let key = format!("from-plugin:{plugin}:{key}");
        self.inner.store.waiting_needs().remove(&key).await?;
        Ok(())
    }

    pub async fn raise(&self, need: Need) -> ServiceResult<()> {
        let moved_by = match &need {
            Need::PersonsStep { moved_by, .. } => moved_by.as_deref(),
            _ => None,
        };
        // Per mover: another person's move tells the one who moved it before.
        let announced = match moved_by {
            Some(name) => format!("{}:by:{name}", need.key()),
            None => need.key(),
        };
        if !self.first_in_a_while(&announced) {
            return Ok(());
        }
        if need.waits_for_someone()
            && let Some(project) = need.project()
        {
            let now = now_unix();
            let waiting = self.inner.store.waiting_needs();
            waiting.prune(now - WAITING_KEPT_SECS).await?;
            waiting
                .add(
                    &need.key(),
                    project,
                    &serde_json::to_string(&need).expect("serializable"),
                    now,
                )
                .await?;
        }
        let Some(notice) = self.notice(&need).await? else {
            return Ok(());
        };
        let kind = need.kind();
        let now = now_unix();
        let mut pushed = HashSet::new();
        let mut to_channels = Vec::new();
        for user in self.recipients(&need).await? {
            if let Some(name) = moved_by
                && self
                    .inner
                    .store
                    .users()
                    .get(user)
                    .await?
                    .is_some_and(|u| u.username.as_str() == name)
            {
                continue;
            }
            let prefs = self.prefs(user).await?;
            // One about the whole server goes to whom it is for.
            let heard = match need.project().map(|p| prefs.project(p)) {
                None | Some(ProjectNotify::Everything) => true,
                Some(ProjectNotify::Mine) => self.concerns(&need, user).await?,
                Some(ProjectNotify::Nothing) => false,
            };
            if !heard {
                continue;
            }
            // In the app, whatever else tells them: with push and email off,
            // the bell is where they learn of it.
            self.inner
                .store
                .notifications()
                .add(
                    user,
                    &stithy_store::StoredNotification {
                        need_key: need.key(),
                        project_id: need.project(),
                        title: notice.title.clone(),
                        body: notice.body.clone(),
                        url: notice.url.clone(),
                        created_at: now,
                        read_at: None,
                    },
                )
                .await?;
            self.inner.bus.publish(Event::InboxChanged { user_id: user });
            if prefs.kinds.wants(kind) {
                pushed.insert(user);
            }
            for (id, channel) in &prefs.channels {
                if channel.on && channel.kinds.wants(kind) && self.inner.channels.get(id).is_some() {
                    to_channels.push((user, id.clone(), channel.settings.clone()));
                }
            }
            if prefs.emails(kind) && self.email_configured() && self.inner.store.emails().address(user).await?.is_some()
            {
                self.inner
                    .store
                    .emails()
                    .enqueue(&QueuedEmail {
                        user_id: user,
                        need_key: need.key(),
                        need: serde_json::to_string(&need).expect("serializable"),
                        due_at: now + i64::from(prefs.delay_min) * 60,
                        created_at: now,
                    })
                    .await?;
            }
        }
        if !pushed.is_empty() {
            self.inner
                .push
                .deliver_to(need.project(), &pushed, &notice, need.topic())
                .await?;
        }
        // A channel answers in its own time: nobody waits for it.
        for (user, id, settings) in to_channels {
            let (this, notice) = (self.clone(), notice.clone());
            tokio::spawn(async move {
                if let Err(e) = this.send_to_channel(user, &id, &settings, &notice).await {
                    tracing::warn!(channel = %id, "a notice to a channel failed: {e}");
                }
            });
        }
        Ok(())
    }

    /// Whether a need is the person's own: about their task or agent, or
    /// addressed to them.
    async fn concerns(&self, need: &Need, user: UserId) -> ServiceResult<bool> {
        let store = &self.inner.store;
        let assigned = |task: Option<TaskId>| async move {
            Ok::<_, ServiceError>(match task {
                Some(id) => store.tasks().get(id).await?.and_then(|t| t.assignee_id) == Some(user),
                None => false,
            })
        };
        Ok(match need {
            Need::AgentAsks { session_id, .. }
            | Need::AgentQuiet { session_id, .. }
            | Need::TaskReady { session_id, .. } => match store.sessions().get(*session_id).await? {
                Some(s) => s.user_id == Some(user) || assigned(s.task_id).await?,
                None => false,
            },
            Need::TaskQuestion { task_id, .. }
            | Need::PersonsStep { task_id, .. }
            | Need::RoundsUsedUp { task_id, .. } => assigned(Some(*task_id)).await?,
            Need::FromPlugin { to, task_id, .. } if to.is_empty() => assigned(*task_id).await?,
            Need::FromPlugin { to, .. } => to.contains(&user),
            Need::Proposal { .. } => false,
            // Sent to whom it's for.
            Need::Escalated { .. } | Need::PluginStopped { .. } | Need::ConnectionFailing { .. } => true,
        })
    }

    /// Who hears about a need: everyone in the project, unless it's about
    /// a task assigned to one of them; then that person alone.
    pub async fn recipients(&self, need: &Need) -> ServiceResult<Vec<UserId>> {
        let everyone = match need.project() {
            Some(project) => self.inner.store.emails().recipients(project).await?,
            None => Vec::new(),
        };
        let task = match need {
            Need::TaskQuestion { task_id, .. }
            | Need::PersonsStep { task_id, .. }
            | Need::RoundsUsedUp { task_id, .. }
            | Need::TaskReady { task_id, .. } => Some(*task_id),
            Need::FromPlugin { to, task_id, .. } if to.is_empty() => *task_id,
            Need::AgentAsks { session_id, .. } | Need::AgentQuiet { session_id, .. } => self
                .inner
                .store
                .sessions()
                .get(*session_id)
                .await?
                .and_then(|s| s.task_id),
            Need::Proposal { .. } => None,
            Need::FromPlugin { to, .. } => {
                return Ok(everyone.into_iter().filter(|u| to.contains(u)).collect());
            }
            Need::Escalated { to, .. } | Need::PluginStopped { to, .. } | Need::ConnectionFailing { to, .. } => {
                return Ok(to.clone());
            }
        };
        let assignee = match task {
            Some(id) => self.inner.store.tasks().get(id).await?.and_then(|t| t.assignee_id),
            None => None,
        };
        // Someone who left the project or was disabled hears nothing; everyone does.
        Ok(match assignee.filter(|a| everyone.contains(a)) {
            Some(a) => vec![a],
            None => everyone,
        })
    }

    /// Sends each person with something due one email with what still waits.
    pub async fn send_due(&self, now: i64) -> ServiceResult<usize> {
        let due = self.inner.store.emails().due(now).await?;
        let mut per_user: Vec<(UserId, Vec<QueuedEmail>)> = Vec::new();
        for email in due {
            match per_user.last_mut() {
                Some((user, rows)) if *user == email.user_id => rows.push(email),
                _ => per_user.push((email.user_id, vec![email])),
            }
        }
        let mut sent = 0;
        for (user, rows) in per_user {
            if self.send_to(user, rows, now).await? {
                sent += 1;
            }
        }
        Ok(sent)
    }

    async fn send_to(&self, user: UserId, rows: Vec<QueuedEmail>, now: i64) -> ServiceResult<bool> {
        let emails = self.inner.store.emails();
        let prefs = self.prefs(user).await?;
        let address = emails.address(user).await?;
        let (Some(mailer), Some(address), true) = (&self.inner.mailer, address, prefs.email) else {
            emails.clear(user).await?;
            return Ok(false);
        };
        if prefs.skip_when_present && self.inner.presence.is_present(user) {
            emails
                .postpone(user, now + i64::from(prefs.delay_min.max(1)) * 60)
                .await?;
            return Ok(false);
        }
        let mut items = Vec::new();
        for row in &rows {
            let need: Option<Need> = serde_json::from_str(&row.need).ok();
            let notice = match &need {
                Some(need) if prefs.emails(need.kind()) && self.still_open(need).await? => self.notice(need).await?,
                _ => None,
            };
            match notice {
                Some(notice) => items.push(notice),
                None => emails.remove(user, &row.need_key).await?,
            }
        }
        if items.is_empty() {
            return Ok(false);
        }
        let mail = compose(&address, &items, self.inner.public_url.as_deref());
        if let Err(e) = mailer.send(&mail).await {
            tracing::warn!(error = %format!("{e:#}"), "a notification email didn't go out; trying again later");
            emails.postpone(user, now + RETRY_SECS).await?;
            return Ok(false);
        }
        for row in &rows {
            emails.remove(user, &row.need_key).await?;
        }
        Ok(true)
    }

    /// Whether the need still waits for a person.
    pub async fn still_open(&self, need: &Need) -> ServiceResult<bool> {
        let gone = |r: ServiceResult<bool>| match r {
            Err(ServiceError::NotFound) => Ok(false),
            other => other,
        };
        match need {
            Need::Escalated { inner, .. } => Box::pin(self.still_open(inner)).await,
            Need::AgentAsks { session_id, .. } => gone(
                self.inner
                    .sessions
                    .get(*session_id)
                    .await
                    .map(|s| s.state == SessionState::Waiting),
            ),
            Need::TaskQuestion { task_id, .. } => {
                gone(self.inner.tasks.get(*task_id).await.map(|t| t.question.is_some()))
            }
            Need::PersonsStep { task_id, place, .. } | Need::RoundsUsedUp { task_id, place, .. } => gone(
                self.inner
                    .tasks
                    .get(*task_id)
                    .await
                    .map(|t| place_key(&t.state, t.stage.as_deref()) == *place),
            ),
            Need::Proposal { project_id, created_at } => {
                let project = match self.inner.projects.project(*project_id).await {
                    Err(ServiceError::NotFound) => return Ok(false),
                    other => other?,
                };
                Ok(self
                    .inner
                    .assistant
                    .proposal(&project)
                    .await?
                    .is_some_and(|p| p.created_at == *created_at))
            }
            Need::AgentQuiet { .. } | Need::TaskReady { .. } => Ok(true),
            // Until the plugin resolves it.
            Need::FromPlugin { .. } => Ok(self.inner.store.waiting_needs().has(&need.key()).await?),
            // Still stopped.
            Need::PluginStopped { .. } => Ok(true),
            // Still failing, since then.
            Need::ConnectionFailing {
                project_id,
                source,
                since,
                ..
            } => Ok(self
                .inner
                .store
                .imports()
                .failing(*project_id)
                .await?
                .iter()
                .any(|f| f.source == *source && f.since == *since)),
        }
    }

    /// What to say about it; None when what it's about is gone.
    pub async fn notice(&self, need: &Need) -> ServiceResult<Option<Notice>> {
        if let Need::PluginStopped {
            plugin,
            name,
            problem,
            harness,
            ..
        } = need
        {
            let then = if *harness {
                "Agents running on it go on, but Stithy can't tell what they do; new ones can't start until you turn it on again."
            } else {
                "Its steps fail and its gates say no until you turn it on again."
            };
            return Ok(Some(Notice {
                title: format!("The plugin {} was stopped", clip(name, 60)),
                body: format!("{}. {then}", clip(problem, 160)),
                tag: format!("plugin-{plugin}"),
                url: "/marketplace/installed".into(),
                urgent: false,
            }));
        }
        let Some(project) = need.project() else { return Ok(None) };
        let project = match self.inner.projects.project(project).await {
            Err(ServiceError::NotFound) => return Ok(None),
            other => other?,
        };
        let session = |id: SessionId| async move {
            match self.inner.sessions.get(id).await {
                Ok(s) => Ok(Some(s)),
                Err(ServiceError::NotFound) => Ok(None),
                Err(e) => Err(e),
            }
        };
        let task = |id: TaskId| async move {
            match self.inner.tasks.get(id).await {
                Ok(t) => Ok(Some(t)),
                Err(ServiceError::NotFound) => Ok(None),
                Err(e) => Err(e),
            }
        };
        let task_of = |s: &AgentSession| s.task_id;
        if let Need::Escalated { inner, waited_min, .. } = need {
            return Ok(Box::pin(self.notice(inner)).await?.map(|n| Notice {
                title: format!("Waiting {}: {}", waited(*waited_min), n.title),
                body: format!("Nobody acted yet. {}", n.body),
                tag: format!("escalated-{}", n.tag),
                url: n.url,
                urgent: true,
            }));
        }
        Ok(match need {
            // Told above.
            Need::Escalated { .. } => None,
            Need::AgentAsks { session_id, .. } => match session(*session_id).await? {
                Some(s) => {
                    let t = match task_of(&s) {
                        Some(id) => task(id).await?,
                        None => None,
                    };
                    Some(waiting_notice(&s, self.inner.sessions.catalog(), &project, t.as_ref()))
                }
                None => None,
            },
            Need::AgentQuiet { session_id, .. } => match session(*session_id).await? {
                Some(s) => {
                    let t = match task_of(&s) {
                        Some(id) => task(id).await?,
                        None => None,
                    };
                    Some(quiet_notice(&s, self.inner.sessions.catalog(), &project, t.as_ref()))
                }
                None => None,
            },
            Need::TaskReady {
                session_id, task_id, ..
            } => match (session(*session_id).await?, task(*task_id).await?) {
                (Some(s), Some(t)) => Some(finished_notice(&s, self.inner.sessions.catalog(), &project, &t)),
                _ => None,
            },
            Need::PersonsStep { task_id, place, .. } => match task(*task_id).await? {
                Some(t) => {
                    let workflow = self.inner.tasks.workflow_for(&t).await?;
                    let (state, stage) = place
                        .split_once(':')
                        .map_or((place.as_str(), None), |(a, b)| (a, Some(b)));
                    Some(step_notice(&project, &t, &workflow.place_name(state, stage)))
                }
                None => None,
            },
            Need::TaskQuestion { task_id, .. } => task(*task_id).await?.map(|t| question_notice(&project, &t)),
            Need::RoundsUsedUp { task_id, .. } => task(*task_id).await?.map(|t| rounds_notice(&project, &t)),
            Need::Proposal { .. } => self
                .inner
                .assistant
                .proposal(&project)
                .await?
                .map(|p| proposal_notice(&project, &p.summary)),
            Need::FromPlugin {
                plugin,
                key,
                title,
                text,
                link,
                ..
            } => Some(Notice {
                title: clip(title, 80),
                body: format!("{}: {}", clip(&project.name, 40), clip(text, 160)),
                tag: format!("plugin-{plugin}-{key}"),
                url: link.clone(),
                urgent: false,
            }),
            // Told above.
            Need::PluginStopped { .. } => None,
            Need::ConnectionFailing {
                source, name, error, ..
            } => Some(Notice {
                title: format!("The connection {} keeps failing", clip(name, 60)),
                body: format!(
                    "{}: its syncs have failed for an hour, so its issues don't update. Last: {}",
                    clip(&project.name, 40),
                    clip(error, 140)
                ),
                tag: format!("connection-{source}"),
                url: format!("/p/{}/settings#connections", project.id),
                urgent: false,
            }),
        })
    }

    /// Emails the person to check the setup.
    pub async fn send_test(&self, user: UserId) -> ServiceResult<String> {
        let Some(mailer) = &self.inner.mailer else {
            return Err(ServiceError::Conflict("email isn't set up on this server".into()));
        };
        let Some(address) = self.inner.store.emails().address(user).await? else {
            return Err(ServiceError::Conflict("enter your email address first".into()));
        };
        let notice = Notice {
            title: "Stithy can email you".into(),
            body: "You'll get an email like this when an agent or the workflow waits for you.".into(),
            tag: "test".into(),
            url: "/settings/notifications".into(),
            urgent: false,
        };
        let mail = compose(&address, &[notice], self.inner.public_url.as_deref());
        mailer
            .send(&mail)
            .await
            .map_err(|e| ServiceError::Conflict(format!("the email didn't go out: {e:#}")))?;
        Ok(address)
    }

    pub async fn prefs(&self, user: UserId) -> ServiceResult<NotificationPrefs> {
        let raw = self.inner.store.prefs().get(user, NotificationPrefs::PREF).await?;
        Ok(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default())
    }

    /// Saves a person's settings and address; turning email off drops what waits.
    pub async fn set_prefs(
        &self,
        user: UserId,
        mut prefs: NotificationPrefs,
        email: Option<String>,
    ) -> ServiceResult<()> {
        let email = match email.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            Some(raw) => Some(
                stithy_core::clean_email(raw)
                    .ok_or_else(|| ServiceError::Invalid(format!("{raw:?} is not an email address")))?,
            ),
            None => None,
        };
        if prefs.email && email.is_none() {
            return Err(ServiceError::Invalid("enter the address to email".into()));
        }
        prefs.delay_min = prefs.delay_min.min(NotificationPrefs::MAX_DELAY_MIN);
        // A channel's secret settings are kept sealed, for this person only.
        if let Some(secrets) = &self.inner.secrets {
            for (id, channel) in &mut prefs.channels {
                let Some(plugin) = self.inner.channels.get(id) else {
                    continue;
                };
                let names = stithy_core::plugin::secret_fields(plugin.schema.as_ref());
                if let Some(settings) = channel.settings.as_object_mut() {
                    sealed::seal(secrets, &Self::channel_owner(user, id), &names, settings)?;
                }
            }
        }
        let store = &self.inner.store;
        store.emails().set_address(user, email.as_deref()).await?;
        store
            .prefs()
            .set(
                user,
                NotificationPrefs::PREF,
                &serde_json::to_string(&prefs).expect("serializable"),
                now_unix(),
            )
            .await?;
        if !prefs.email {
            store.emails().clear(user).await?;
        }
        Ok(())
    }

    pub async fn address(&self, user: UserId) -> ServiceResult<Option<String>> {
        Ok(self.inner.store.emails().address(user).await?)
    }

    pub fn has_public_url(&self) -> bool {
        self.inner.public_url.is_some()
    }

    fn first_in_a_while(&self, key: &str) -> bool {
        let now = Instant::now();
        let mut recent = self.inner.recent.lock().expect("lock");
        recent.retain(|_, at| now.duration_since(*at) < DEBOUNCE);
        if recent.contains_key(key) {
            return false;
        }
        recent.insert(key.to_owned(), now);
        true
    }
}

/// What a session's change asks of a person.
fn session_need(session: &AgentSession, from: SessionState) -> Option<Need> {
    let project_id = session.project_id;
    let session_id = session.id;
    match (from, session.state) {
        (f, SessionState::Waiting) if f != SessionState::Waiting => Some(Need::AgentAsks { project_id, session_id }),
        // Sent when the watchdog marks the turn as quiet.
        (f, SessionState::Working | SessionState::Starting) if f == session.state && session.quiet_since.is_some() => {
            Some(Need::AgentQuiet { project_id, session_id })
        }
        // A task's agent finished its turn: the task's next step is the user's.
        // Spawned helpers report to their parent agent instead.
        (SessionState::Working, SessionState::Idle) if session.relation != Relation::Spawned => {
            session.task_id.map(|task_id| Need::TaskReady {
                project_id,
                session_id,
                task_id,
            })
        }
        _ => None,
    }
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(max - 1).collect::<String>())
    }
}

/// "Claude opus", "pi": its harness's short name.
fn agent_name(session: &AgentSession, harnesses: &stithy_core::HarnessCatalog) -> String {
    let harness = harnesses
        .get(&session.harness)
        .map_or_else(|| session.harness.to_string(), |d| d.short_name);
    let harness = harness.as_str();
    // "default" says nothing, and the demo agent's model is its name again.
    match &session.model {
        Some(model) if model != "default" && !model.eq_ignore_ascii_case(harness) => {
            format!("{harness} {}", clip(model, 30))
        }
        _ => harness.to_owned(),
    }
}

/// What the agent asks for, from its activity ("Permission: Bash: …"). The
/// tool's input stays out: it may hold anything.
fn asks_for(activity: Option<&str>) -> Option<String> {
    let what = activity?.strip_prefix("Permission: ")?;
    let tool = what.split(':').next().unwrap_or(what).trim();
    Some(match tool {
        "Bash" => "run a command".to_owned(),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "edit files".to_owned(),
        "WebFetch" | "WebSearch" => "use the web".to_owned(),
        "a tool" | "" => "use a tool".to_owned(),
        other => format!("use {}", clip(other, 30)),
    })
}

fn about(session: &AgentSession, task: Option<&Task>) -> String {
    match task {
        Some(task) => format!("#{} {}", task.number, clip(&task.title, 80)),
        None => clip(&session.title, 80),
    }
}

fn waiting_notice(
    session: &AgentSession,
    harnesses: &stithy_core::HarnessCatalog,
    project: &Project,
    task: Option<&Task>,
) -> Notice {
    let n = session.number;
    let title = match asks_for(session.activity.as_deref()) {
        Some(what) => format!("Agent #{n} asks to {what}"),
        None => format!("Agent #{n} needs you"),
    };
    Notice {
        title,
        body: format!(
            "{} in {}: {}",
            agent_name(session, harnesses),
            clip(&project.name, 40),
            about(session, task)
        ),
        tag: format!("session-{}", session.id),
        url: format!("/p/{}/sessions/{}", project.id, session.id),
        urgent: true,
    }
}

fn quiet_notice(
    session: &AgentSession,
    harnesses: &stithy_core::HarnessCatalog,
    project: &Project,
    task: Option<&Task>,
) -> Notice {
    let minutes = session.quiet_since.map_or(0, |since| (now_unix() - since) / 60);
    Notice {
        title: format!("Agent #{} has been quiet for {minutes} min", session.number),
        body: format!(
            "{} in {}: {} · it may be stuck",
            agent_name(session, harnesses),
            clip(&project.name, 40),
            about(session, task)
        ),
        tag: format!("session-{}", session.id),
        url: format!("/p/{}/sessions/{}", project.id, session.id),
        urgent: false,
    }
}

fn finished_notice(
    session: &AgentSession,
    harnesses: &stithy_core::HarnessCatalog,
    project: &Project,
    task: &Task,
) -> Notice {
    Notice {
        title: format!("#{} is ready", task.number),
        body: format!(
            "{} · agent #{} ({}) finished in {}",
            clip(&task.title, 80),
            session.number,
            agent_name(session, harnesses),
            clip(&project.name, 40)
        ),
        tag: format!("session-{}", session.id),
        url: format!("/p/{}/tasks/{}", project.id, task.id),
        urgent: false,
    }
}

fn step_notice(project: &Project, task: &Task, place: &str) -> Notice {
    Notice {
        title: format!("#{} waits for you: {}", task.number, clip(place, 40)),
        body: format!("{} in {}", clip(&task.title, 80), clip(&project.name, 40)),
        tag: format!("task-{}", task.id),
        url: format!("/p/{}/tasks/{}", project.id, task.id),
        urgent: false,
    }
}

fn question_notice(project: &Project, task: &Task) -> Notice {
    let n = task.question.as_ref().map_or(1, |q| q.questions.len());
    Notice {
        title: if n == 1 {
            format!("#{} has a question for you", task.number)
        } else {
            format!("#{} has {n} questions for you", task.number)
        },
        body: format!("{} in {}", clip(&task.title, 80), clip(&project.name, 40)),
        tag: format!("task-{}", task.id),
        url: format!("/p/{}/tasks/{}", project.id, task.id),
        urgent: true,
    }
}

fn rounds_notice(project: &Project, task: &Task) -> Notice {
    Notice {
        title: format!("#{} needs you: review rounds used up", task.number),
        body: format!(
            "{} in {}: the reviewer still wants changes after the last round",
            clip(&task.title, 80),
            clip(&project.name, 40)
        ),
        tag: format!("task-{}", task.id),
        url: format!("/p/{}/tasks/{}", project.id, task.id),
        urgent: true,
    }
}

/// "45 min", "3 h", "2 h 10 min".
fn waited(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn proposal_notice(project: &Project, summary: &str) -> Notice {
    Notice {
        title: "The assistant proposes a workflow change".into(),
        body: format!("{} · {}", clip(summary, 120), clip(&project.name, 40)),
        tag: format!("proposal-{}", project.id),
        url: format!("/p/{}/workflow", project.id),
        urgent: false,
    }
}

#[cfg(test)]
mod tests;
