//! Import sources (issue trackers) of a project, syncing them into tasks, and
//! the links of tasks to tickets and pull requests.
//!
//! A sync is idempotent: items are matched by (source, the tracker's id) and
//! update the task they became. Local edits win: a field (title, description)
//! follows the tracker only while the task still has the value the last sync
//! wrote, so an edit made in Stithy is never overwritten. Labels merge: labels
//! added or removed upstream since the last sync are added or removed here,
//! labels added here stay. The tracker's status goes to the ticket link (the
//! badge); the task's workflow state is Stithy's own and never changes on sync.
//! Items imported earlier that the source's query no longer returns (closed,
//! when it asks for open ones) are looked up one by one, so their badge
//! follows; a close seen this way fires the workflow's "Issue closed upstream"
//! trigger (see [`ImportService::subscribe_closed`]).
//! A task deleted here stays deleted: its item is remembered and skipped.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use stithy_core::{
    Credentials, Event, ExternalItem, ExternalLink, ExternalPerson, ImportOptions, ImportPerson, ImportSource,
    ImportSourceId, Importer, LabelRename, LinkKind, MatchedBy, Project, ProjectId, ProjectWorkflow, SyncedField, Task,
    TaskEventKind, TaskId, TaskLinkId, User, UserId, WebhookDelivery, WebhookOutcome, WorkflowRule, now_unix,
};
use stithy_store::{ImportedItem, Store};
use tokio::sync::broadcast;
use ts_rs::TS;

mod pages;
pub use pages::{PageSiteInput, PageSiteView, PageSites, PagesProvider};

use super::secrets::SecretBox;
use super::tasks::{ImportedTask, check_labels};
use super::{EventBus, ServiceError, ServiceResult, TaskService};

/// Tasks with a branch whose pull requests one sync looks up, most recently updated first.
const MAX_BRANCH_LOOKUPS: usize = 50;
const POLL_TICK: Duration = Duration::from_secs(30);

/// A source as the client sends it.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "ImportSourceInput")]
pub struct SourceInput {
    /// The tracker plugin that serves it ([`stithy_core::TrackerInfo::id`]).
    pub tracker: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub username: String,
    /// None keeps the stored token, "" removes it.
    #[ts(optional)]
    pub token: Option<String>,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub options: ImportOptions,
    pub target_state: Option<String>,
    /// Which workflow items go to; the first that matches.
    #[serde(default)]
    pub workflow_rules: Vec<WorkflowRule>,
    /// New names for the tracker's labels and issue types.
    #[serde(default)]
    pub label_map: Vec<LabelRename>,
    #[serde(default = "yes")]
    pub import_labels: bool,
    #[serde(default)]
    pub extra_labels: Vec<String>,
    #[serde(default)]
    pub poll_minutes: i64,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// One sync of a source: how to reach its tracker, where new tasks go, and
/// who can be assigned.
struct SyncRun {
    source: ImportSource,
    workflows: Vec<ProjectWorkflow>,
    /// The project's people who can be assigned, with their email.
    people: Vec<(User, Option<String>)>,
    importer: Arc<dyn Importer>,
    creds: Credentials,
    actor: String,
    /// The user each tracker person is, as this run found it.
    seen: Mutex<HashMap<String, Option<UserId>>>,
    /// The project's other sources on the same tracker: an issue one of them
    /// imported already isn't imported a second time.
    twins: Vec<ImportSourceId>,
}

impl SyncRun {
    fn user(&self, id: Option<UserId>) -> Option<&User> {
        id.and_then(|id| self.people.iter().find(|(u, _)| u.id == id).map(|(u, _)| u))
    }

    /// Where new tasks go: the workflow the source's rules pick (else the
    /// default), in the source's state if that workflow has it.
    fn of(&self, item: &ExternalItem) -> (&ProjectWorkflow, String) {
        let default = self
            .workflows
            .iter()
            .find(|w| w.is_default)
            .unwrap_or(&self.workflows[0]);
        // A label rule matches the tracker's label or its name here.
        let mut named = item.clone();
        named
            .labels
            .extend(stithy_core::map_labels(&self.source.label_map, item));
        let workflow = stithy_core::workflow_for_item(&self.source.workflow_rules, &named)
            .and_then(|id| self.workflows.iter().find(|w| w.id == id))
            .unwrap_or(default);
        let state = self
            .source
            .target_state
            .clone()
            .filter(|s| workflow.workflow.state(s).is_some())
            .unwrap_or_else(|| workflow.workflow.initial.clone());
        (workflow, state)
    }
}

/// The user a tracker's person is: the one with their email, else their
/// login as username, else their name as display name or username; only
/// when exactly one of the people fits.
fn match_person(person: &ExternalPerson, people: &[(User, Option<String>)]) -> Option<(UserId, MatchedBy)> {
    let eq = |a: &str, b: &str| {
        let (a, b) = (a.trim(), b.trim());
        !a.is_empty() && a.eq_ignore_ascii_case(b)
    };
    let only = |fits: &dyn Fn(&User, Option<&str>) -> bool| {
        let mut found = people.iter().filter(|(u, e)| fits(u, e.as_deref()));
        match (found.next(), found.next()) {
            (Some((u, _)), None) => Some(u.id),
            _ => None,
        }
    };
    if let Some(email) = person.email.as_deref()
        && let Some(u) = only(&|_, e| e.is_some_and(|e| eq(e, email)))
    {
        return Some((u, MatchedBy::Email));
    }
    if let Some(login) = person.login.as_deref()
        && let Some(u) = only(&|u, _| eq(u.username.as_str(), login))
    {
        return Some((u, MatchedBy::Login));
    }
    only(&|u, _| {
        u.display_name.as_deref().is_some_and(|d| eq(d, &person.name)) || eq(u.username.as_str(), &person.name)
    })
    .map(|u| (u, MatchedBy::Name))
}

/// Keeps or drops `field` among the held ones: held while the task's own
/// value differs from upstream, with a note each time upstream changes it.
fn hold(
    held: &mut Vec<SyncedField>,
    notes: &mut Vec<String>,
    field: SyncedField,
    differs: bool,
    changed_upstream: bool,
    note: impl FnOnce() -> String,
) {
    if !differs {
        held.retain(|f| *f != field);
    } else if changed_upstream {
        if !held.contains(&field) {
            held.push(field);
        }
        notes.push(note());
    }
}

/// Who a tracker's person is to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonMapping {
    /// This user (None: nobody), kept by syncs.
    Hand(Option<UserId>),
    /// Whoever matches, as syncs find it.
    Auto,
}

/// What an imported task's tracker has that local edits hold back.
#[derive(Debug, Serialize, TS)]
pub struct Upstream {
    pub source_name: String,
    /// The issue, e.g. `ENG-12`.
    pub key: String,
    pub held: Vec<HeldValue>,
}

/// A field the tracker changed while the task had its own value.
#[derive(Debug, Serialize, TS)]
pub struct HeldValue {
    pub field: SyncedField,
    /// The tracker's: the title, the description, or the assignee's name
    /// (empty: nobody, or nobody here).
    pub value: String,
}

/// What the project's git remote suggests for a new forge source.
#[derive(Debug, Serialize, TS)]
#[ts(rename = "ImportSuggestion")]
pub struct Suggestion {
    pub tracker: String,
    pub base_url: String,
    pub repo: String,
}

#[derive(Clone)]
pub struct ImportService {
    store: Store,
    bus: EventBus,
    tasks: TaskService,
    secrets: SecretBox,
    /// The tracker plugins that run.
    trackers: super::trackers::Trackers,
    /// Sources being synced, so a manual sync and the poller don't overlap.
    running: Arc<Mutex<HashSet<ImportSourceId>>>,
    /// Sources a webhook delivery asked to sync whose sync hasn't started.
    webhook_due: Arc<Mutex<HashSet<ImportSourceId>>>,
    /// The last webhook delivery of each source since the daemon started.
    deliveries: Arc<Mutex<HashMap<ImportSourceId, WebhookSeen>>>,
    /// Woken by a webhook delivery that changed something: the pull request
    /// watcher looks again at once.
    webhooked: Arc<tokio::sync::Notify>,
    /// Tasks whose issue a sync saw closed.
    closed: broadcast::Sender<TaskId>,
    /// Tasks a sync just made from new issues.
    imported: broadcast::Sender<TaskId>,
    /// Tasks whose issue got comments, with them as text.
    commented: broadcast::Sender<(TaskId, String)>,
    /// Connections that have failed to sync for an hour (told once per run of failures).
    failing: broadcast::Sender<FailingConnection>,
}

/// Why a sync doesn't start: another of the same source runs.
const SYNCING: &str = "this source is syncing already";

/// A webhook delivery a source got, as its line shows it.
#[derive(Debug, Clone, Serialize, TS)]
pub struct WebhookSeen {
    pub source: ImportSourceId,
    pub at: i64,
    /// What happened ("pull_request_review (approved) on #212").
    pub summary: String,
}

/// Imported items a sync looks up because its query no longer returns them, at most.
const MAX_LOOKUPS: usize = 50;

/// A sync's summary when it found nothing.
const UP_TO_DATE: &str = "Up to date";

#[derive(Default)]
struct Stats {
    created: usize,
    updated: usize,
    comments: usize,
    pull_requests: usize,
}

impl Stats {
    fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.created > 0 {
            parts.push(format!("{} new", self.created));
        }
        if self.updated > 0 {
            parts.push(format!("{} updated", self.updated));
        }
        if self.comments > 0 {
            parts.push(format!(
                "{} comment{}",
                self.comments,
                if self.comments == 1 { "" } else { "s" }
            ));
        }
        if self.pull_requests > 0 {
            parts.push(format!(
                "{} pull request{} changed",
                self.pull_requests,
                if self.pull_requests == 1 { "" } else { "s" }
            ));
        }
        if parts.is_empty() {
            UP_TO_DATE.into()
        } else {
            parts.join(", ")
        }
    }
}

/// Why nothing on this server serves a source: it is kept and shown, not synced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unserved {
    /// No plugin for its tracker is installed and on: the tracker's name.
    Plugin(String),
}

impl Unserved {
    pub fn message(self) -> String {
        match self {
            Self::Plugin(tracker) => {
                format!("No plugin for {tracker} is installed and on: add it, or turn it on, in the marketplace")
            }
        }
    }

    fn error(self) -> ServiceError {
        match self {
            Self::Plugin(_) => ServiceError::Conflict(self.message()),
        }
    }
}

/// Stands in for a tracker nothing here serves: nothing is fetched, and what
/// would change something says why it can't.
struct Refuses(String);

#[async_trait::async_trait]
impl Importer for Refuses {
    async fn check(&self, _: &ImportSource, _: &Credentials) -> anyhow::Result<String> {
        anyhow::bail!("{}", self.0)
    }

    async fn fetch(&self, _: &ImportSource, _: &Credentials) -> anyhow::Result<Vec<ExternalItem>> {
        anyhow::bail!("{}", self.0)
    }

    async fn open_pull_request(
        &self,
        _: &ImportSource,
        _: &Credentials,
        _: &stithy_core::NewPullRequest,
    ) -> anyhow::Result<ExternalLink> {
        anyhow::bail!("{}", self.0)
    }

    async fn reply(
        &self,
        _: &ImportSource,
        _: &Credentials,
        _: u64,
        _: stithy_core::ReplyTo<'_>,
        _: &str,
    ) -> anyhow::Result<String> {
        anyhow::bail!("{}", self.0)
    }
}

/// Removes the source from the running set when the sync ends, however it ends.
struct RunGuard {
    running: Arc<Mutex<HashSet<ImportSourceId>>>,
    id: ImportSourceId,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        self.running.lock().expect("lock").remove(&self.id);
    }
}

/// How long a connection fails before the admins are told.
pub const FAILING_TOLD_AFTER_SECS: i64 = 3600;

/// A connection that has failed to sync for an hour.
#[derive(Debug, Clone)]
pub struct FailingConnection {
    pub project_id: ProjectId,
    pub source: ImportSourceId,
    pub name: String,
    pub error: String,
    /// When its first failed sync in a row was.
    pub since: i64,
}

impl ImportService {
    pub fn new(store: Store, bus: EventBus, tasks: TaskService, secrets: SecretBox) -> anyhow::Result<Self> {
        Ok(Self {
            store,
            bus,
            tasks,
            secrets,
            trackers: super::trackers::Trackers::default(),
            running: Arc::default(),
            webhook_due: Arc::default(),
            deliveries: Arc::default(),
            webhooked: Arc::default(),
            closed: broadcast::channel(64).0,
            imported: broadcast::channel(64).0,
            commented: broadcast::channel(64).0,
            failing: broadcast::channel(16).0,
        })
    }

    /// Connections whose syncs have failed for an hour, at each failed sync after that.
    pub fn subscribe_failing(&self) -> broadcast::Receiver<FailingConnection> {
        self.failing.subscribe()
    }

    /// Tasks whose issue was just closed on its tracker, as syncs see it.
    pub fn subscribe_closed(&self) -> broadcast::Receiver<TaskId> {
        self.closed.subscribe()
    }

    /// Tasks a sync just made from new issues on the tracker.
    pub fn subscribe_imported(&self) -> broadcast::Receiver<TaskId> {
        self.imported.subscribe()
    }

    /// Tasks whose issue got new comments, as syncs see them, with the
    /// comments as text ("Ann on ENG-12:\n…").
    pub fn subscribe_commented(&self) -> broadcast::Receiver<(TaskId, String)> {
        self.commented.subscribe()
    }

    /// The project's people who can be assigned (and so matched), with their email.
    async fn assignable(&self, project: &Project) -> ServiceResult<Vec<(User, Option<String>)>> {
        let mut people = Vec::new();
        for id in self.store.emails().recipients(project.id).await? {
            let Some(user) = self.store.users().get(id).await? else {
                continue;
            };
            if !user.disabled {
                let email = self.store.emails().address(id).await?;
                people.push((user, email));
            }
        }
        Ok(people)
    }

    /// The tracker plugins that run (filled by the plugin service).
    #[must_use]
    pub fn with_trackers(mut self, trackers: super::trackers::Trackers) -> Self {
        self.trackers = trackers;
        self
    }

    /// What a sync needs to reach the source and assign its tasks.
    async fn start(&self, project: &Project, source: &ImportSource) -> ServiceResult<SyncRun> {
        let people = self.assignable(project).await?;
        let twins = self
            .store
            .imports()
            .list_for_project(project.id)
            .await?
            .into_iter()
            .filter(|o| o.id != source.id && o.tracker == source.tracker && o.api_base() == source.api_base())
            .map(|o| o.id)
            .collect();
        Ok(SyncRun {
            twins,
            creds: self.credentials(source).await?,
            importer: self.importer(source),
            workflows: self.tasks.workflows(project.id).await?,
            source: source.clone(),
            people,
            actor: format!("import:{}", source.name),
            seen: Mutex::default(),
        })
    }

    /// Records a person the tracker named; returns the user they are here
    /// (set by hand, else matched now), if one of the project's people.
    async fn person(&self, run: &SyncRun, p: &ExternalPerson) -> ServiceResult<Option<UserId>> {
        if p.id.trim().is_empty() {
            return Ok(None);
        }
        if let Some(user) = run.seen.lock().expect("lock").get(&p.id) {
            return Ok(*user);
        }
        let imports = self.store.imports();
        let known = imports.person(run.source.id, &p.id).await?;
        imports
            .put_person(&ImportPerson {
                source_id: run.source.id,
                external_id: p.id.clone(),
                name: p.name.clone(),
                login: p.login.clone(),
                email: p.email.clone(),
                user_id: None,
                matched_by: None,
                seen_at: now_unix(),
            })
            .await?;
        let user = match known.as_ref().filter(|k| k.matched_by == Some(MatchedBy::Hand)) {
            Some(k) => k.user_id.filter(|u| run.user(Some(*u)).is_some()),
            None => {
                let found = match_person(p, &run.people);
                let (user, by) = (found.map(|f| f.0), found.map(|f| f.1));
                if known.as_ref().map(|k| (k.user_id, k.matched_by)) != Some((user, by)) {
                    imports.set_person_user(run.source.id, &p.id, user, by).await?;
                }
                user
            }
        };
        run.seen.lock().expect("lock").insert(p.id.clone(), user);
        Ok(user)
    }

    /// The people a source's tracker named, and who they are here.
    pub async fn people(&self, source: &ImportSource) -> ServiceResult<Vec<ImportPerson>> {
        Ok(self.store.imports().people(source.id).await?)
    }

    /// Sets who a tracker's person is here: `Hand(user)` for good (syncs
    /// keep it; None is nobody), or `Auto` to match them again as syncs do.
    /// Tasks that follow the tracker's assignee follow at once.
    pub async fn map_person(
        &self,
        project: &Project,
        source: &ImportSource,
        external_id: &str,
        mapping: PersonMapping,
        actor: &str,
    ) -> ServiceResult<ImportPerson> {
        let people = self.assignable(project).await?;
        let imports = self.store.imports();
        let Some(person) = imports.person(source.id, external_id).await? else {
            return Err(ServiceError::NotFound);
        };
        let (user, by) = match mapping {
            PersonMapping::Hand(user) => (user, Some(MatchedBy::Hand)),
            PersonMapping::Auto => {
                let found = match_person(
                    &ExternalPerson {
                        id: person.external_id.clone(),
                        name: person.name.clone(),
                        login: person.login.clone(),
                        email: person.email.clone(),
                    },
                    &people,
                );
                (found.map(|f| f.0), found.map(|f| f.1))
            }
        };
        let to = match user {
            Some(id) => Some(
                people
                    .iter()
                    .find(|(u, _)| u.id == id)
                    .map(|(u, _)| u.clone())
                    .ok_or_else(|| ServiceError::Invalid("they aren't one of the project's people".into()))?,
            ),
            None => None,
        };
        imports.set_person_user(source.id, external_id, user, by).await?;
        for mut item in imports.items_with_tasks(source.id).await? {
            if item.synced_assignee.as_deref() != Some(external_id) || item.synced_assignee_user == user {
                continue;
            }
            let Some(task) = item.task_id else { continue };
            let Some(task) = self.store.tasks().get(task).await? else {
                continue;
            };
            // Assigned otherwise here: stays so.
            if task.assignee_id == item.synced_assignee_user {
                self.tasks
                    .assign_as(&task, to.as_ref(), actor, Some(&item.external_key))
                    .await?;
            }
            item.synced_assignee_user = user;
            imports.put_item(&item).await?;
        }
        imports
            .person(source.id, external_id)
            .await?
            .ok_or(ServiceError::NotFound)
    }

    /// What the task's tracker has that a local edit holds back.
    pub async fn upstream(&self, project: &Project, task: &Task) -> ServiceResult<Option<Upstream>> {
        let Some(item) = self.store.imports().item_for_task(task.id).await? else {
            return Ok(None);
        };
        let Some(source) = self.store.imports().get(item.source_id).await? else {
            return Ok(None);
        };
        let people = self.assignable(project).await?;
        let held = item
            .held
            .iter()
            .map(|&field| HeldValue {
                field,
                value: match field {
                    SyncedField::Title => item.synced_title.clone(),
                    SyncedField::Description => item.synced_description.clone(),
                    SyncedField::Assignee => item
                        .synced_assignee_user
                        .and_then(|id| people.iter().find(|(u, _)| u.id == id))
                        .map(|(u, _)| u.display_name.clone().unwrap_or_else(|| u.username.to_string()))
                        .unwrap_or_default(),
                },
            })
            .collect();
        Ok(Some(Upstream {
            source_name: source.name,
            key: item.external_key,
            held,
        }))
    }

    /// Settles a held field: `take` sets the tracker's value (and the field
    /// follows the tracker again); otherwise the task keeps its own, quietly.
    pub async fn settle(
        &self,
        project: &Project,
        task: &Task,
        field: SyncedField,
        take: bool,
        actor: &str,
    ) -> ServiceResult<Task> {
        let imports = self.store.imports();
        let Some(mut item) = imports.item_for_task(task.id).await? else {
            return Err(ServiceError::Invalid("this task wasn't imported from a tracker".into()));
        };
        if take {
            match field {
                SyncedField::Title | SyncedField::Description => {
                    let (title, description) = match field {
                        SyncedField::Title => (item.synced_title.as_str(), task.description.as_str()),
                        _ => (task.title.as_str(), item.synced_description.as_str()),
                    };
                    self.tasks
                        .apply_upstream(
                            task,
                            ImportedTask {
                                source: &task.source,
                                key: &item.external_key,
                                title,
                                description,
                                labels: &task.labels,
                            },
                            actor,
                        )
                        .await?;
                }
                SyncedField::Assignee => {
                    let people = self.assignable(project).await?;
                    let user = item
                        .synced_assignee_user
                        .and_then(|id| people.into_iter().find(|(u, _)| u.id == id))
                        .map(|(u, _)| u);
                    self.tasks
                        .assign_as(task, user.as_ref(), actor, Some(&item.external_key))
                        .await?;
                }
            }
        }
        item.held.retain(|f| *f != field);
        imports.put_item(&item).await?;
        self.tasks.publish(task.id).await
    }

    /// Brings one imported task up to date with its issue, whatever the
    /// source's filter (a closed or reopened issue too).
    pub async fn sync_task(&self, project: &Project, task: &Task) -> ServiceResult<()> {
        let Some(known) = self.store.imports().item_for_task(task.id).await? else {
            return Err(ServiceError::Invalid("this task wasn't imported from a tracker".into()));
        };
        let source = self.get(project, known.source_id).await?;
        let run = self.start(project, &source).await?;
        let items = run
            .importer
            .items(&source, &run.creds, std::slice::from_ref(&known.external_id))
            .await
            .map_err(remote)?;
        let Some(item) = items.first() else {
            return Err(ServiceError::Invalid(format!(
                "{} wasn't found on {}",
                known.external_key, source.name
            )));
        };
        self.apply(project, item, &run, &mut Stats::default()).await
    }

    /// Moves the issue the task was imported from to `status` on its
    /// tracker, then brings the task's badge up to date. A task that wasn't
    /// imported, or whose issue has that status already, is left alone;
    /// returns whether the status changed.
    pub async fn set_ticket_status(
        &self,
        project: &Project,
        task: &Task,
        status: &str,
        actor: &str,
    ) -> ServiceResult<bool> {
        let status = status.trim();
        let Some(known) = self.store.imports().item_for_task(task.id).await? else {
            return Ok(false);
        };
        let source = self.get(project, known.source_id).await?;
        let links = self.store.links().list_for_task(task.id).await?;
        let provider = source.tracker.as_str();
        let current = links
            .iter()
            .find(|l| l.kind == LinkKind::Ticket && l.provider == provider && l.external_id == known.external_key);
        if current.is_some_and(|l| l.state.eq_ignore_ascii_case(status)) {
            return Ok(false);
        }
        let run = self.start(project, &source).await?;
        run.importer
            .set_status(&source, &run.creds, &known.external_id, status)
            .await
            .map_err(remote)?;
        self.tasks
            .log(
                task,
                TaskEventKind::Note,
                format!("Set {} to “{status}” on {}", known.external_key, source.name),
                actor,
                None,
            )
            .await?;
        // The badge follows now, not at the next sync; a close made here
        // isn't one "upstream", so the badge changes before the sync sees it.
        let refreshed = async {
            let items = run
                .importer
                .items(&source, &run.creds, std::slice::from_ref(&known.external_id))
                .await
                .map_err(remote)?;
            if let Some(item) = items.first() {
                self.store
                    .links()
                    .upsert(task.id, &item.link(&source.tracker), now_unix())
                    .await?;
                self.apply(project, item, &run, &mut Stats::default()).await?;
            }
            ServiceResult::Ok(())
        };
        if let Err(e) = refreshed.await {
            tracing::warn!(task = %task.id, "refreshing the ticket after setting its status: {e}");
        }
        self.tasks.publish(task.id).await?;
        Ok(true)
    }

    /// Looks up the items imported earlier that `fetched` lacks and whose
    /// badge isn't done yet: closed since, or otherwise out of the query.
    async fn refresh_missing(
        &self,
        project: &Project,
        run: &SyncRun,
        fetched: &[ExternalItem],
        stats: &mut Stats,
    ) -> ServiceResult<()> {
        let source = &run.source;
        let seen: HashSet<&str> = fetched.iter().map(|i| i.external_id.as_str()).collect();
        let links = self.store.links().list_for_project(project.id).await?;
        let provider = source.tracker.as_str();
        let ids: Vec<String> = self
            .store
            .imports()
            .items_with_tasks(source.id)
            .await?
            .into_iter()
            .filter(|known| !seen.contains(known.external_id.as_str()))
            .filter(|known| {
                let done = known.task_id.and_then(|t| links.get(&t)).is_some_and(|links| {
                    links.iter().any(|l| {
                        l.kind == LinkKind::Ticket
                            && l.provider == provider
                            && l.external_id == known.external_key
                            && l.phase.as_deref() == Some("done")
                    })
                });
                !done
            })
            .take(MAX_LOOKUPS)
            .map(|known| known.external_id)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        for item in run.importer.items(source, &run.creds, &ids).await.map_err(remote)? {
            self.apply(project, &item, run, stats).await?;
        }
        Ok(())
    }

    /// The tracker plugin that serves a source; one that only says why
    /// when none does.
    pub(crate) fn importer(&self, source: &ImportSource) -> Arc<dyn Importer> {
        match (self.trackers.get(&source.tracker), self.unserved(source)) {
            (Some(tracker), None) => tracker,
            (_, why) => Arc::new(Refuses(why.map(Unserved::message).unwrap_or_default())),
        }
    }

    /// Every tracker there is a plugin for, as their plugins describe them.
    pub fn trackers(&self) -> Vec<stithy_core::TrackerInfo> {
        self.trackers.known()
    }

    /// The trackers whose plugin runs and may be used.
    pub fn ready(&self) -> Vec<String> {
        self.trackers
            .running()
            .into_iter()
            .map(|t| t.info().id.clone())
            .collect()
    }

    /// The tracker of a source as its plugin describes it, while there is one.
    pub fn tracker(&self, source: &ImportSource) -> Option<stithy_core::TrackerInfo> {
        self.trackers.info(&source.tracker)
    }

    /// Why nothing here serves the source, if nothing does: its plugin
    /// none for its tracker is installed and on.
    pub fn unserved(&self, source: &ImportSource) -> Option<Unserved> {
        match self.trackers.get(&source.tracker) {
            Some(_) => None,
            None => Some(Unserved::Plugin(self.trackers.label(&source.tracker))),
        }
    }

    /// The source links pull requests of task branches: its tracker hosts code.
    fn links_pull_requests(&self, source: &ImportSource) -> bool {
        source.options.pull_requests && self.tracker(source).is_some_and(|t| t.pull_requests)
    }

    fn served(&self, source: &ImportSource) -> ServiceResult<()> {
        match self.unserved(source) {
            Some(why) => Err(why.error()),
            None => Ok(()),
        }
    }

    /// The forge source a pull request link belongs to: same provider and repository.
    pub(crate) async fn forge_for_link(
        &self,
        project: ProjectId,
        provider: &str,
        repo: &str,
    ) -> ServiceResult<Option<(ImportSource, Credentials)>> {
        let sources = self.store.imports().list_for_project(project).await?;
        let Some(source) = sources
            .into_iter()
            .find(|s| s.tracker == provider && s.query.eq_ignore_ascii_case(repo))
        else {
            return Ok(None);
        };
        let creds = self.credentials(&source).await?;
        Ok(Some((source, creds)))
    }

    /// The project's forge source for new pull requests: an enabled one that
    /// links pull requests, the one of the `origin` remote's repository first.
    pub(crate) async fn forge_for_project(
        &self,
        project: &Project,
    ) -> ServiceResult<Option<(ImportSource, Credentials)>> {
        let mut forges: Vec<_> = self
            .store
            .imports()
            .list_for_project(project.id)
            .await?
            .into_iter()
            .filter(|s| s.enabled && self.links_pull_requests(s))
            .collect();
        let origin = stithy_git::remote_url(&project.git_dir, "origin").await.ok().flatten();
        let mut ours = Vec::new();
        if let Some(url) = &origin {
            for s in &forges {
                let repo = self.importer(s).repository(url).await.ok().flatten();
                if repo.is_some_and(|r| r.eq_ignore_ascii_case(&s.query)) {
                    ours.push(s.id);
                }
            }
        }
        forges.sort_by_key(|s| !ours.contains(&s.id));
        let Some(source) = forges.into_iter().next() else {
            return Ok(None);
        };
        let creds = self.credentials(&source).await?;
        Ok(Some((source, creds)))
    }

    pub async fn list(&self, project: ProjectId) -> ServiceResult<Vec<ImportSource>> {
        Ok(self.store.imports().list_for_project(project).await?)
    }

    pub async fn get(&self, project: &Project, id: ImportSourceId) -> ServiceResult<ImportSource> {
        self.store
            .imports()
            .get(id)
            .await?
            .filter(|s| s.project_id == project.id)
            .ok_or(ServiceError::NotFound)
    }

    pub async fn create(&self, project: &Project, input: SourceInput) -> ServiceResult<ImportSource> {
        let now = now_unix();
        let base = ImportSource {
            created_at: now,
            updated_at: now,
            ..blank_source(project.id, &input.tracker)
        };
        let mut source = self.validate(project, base, &input).await?;
        self.served(&source)?;
        let sealed = self.seal_token(source.id, input.token.as_deref())?;
        source.has_token = sealed.is_some();
        self.store.imports().create(&source, sealed.as_deref()).await?;
        self.bus.publish(Event::ImportsChanged { project_id: project.id });
        Ok(source)
    }

    pub async fn update(
        &self,
        project: &Project,
        current: &ImportSource,
        input: SourceInput,
    ) -> ServiceResult<ImportSource> {
        if input.tracker != current.tracker {
            return Err(ServiceError::Invalid("the tracker of a connection can't change".into()));
        }
        let mut source = self.validate(project, current.clone(), &input).await?;
        // One that lost its integration can still be paused or renamed.
        if self.unserved(current).is_none() {
            self.served(&source)?;
        }
        if input.token.is_none() && current.has_token {
            keeps_address(current, &source)?;
        }
        source.updated_at = now_unix();
        self.store.imports().update(&source).await?;
        if let Some(token) = input.token.as_deref() {
            let sealed = self.seal_token(source.id, Some(token))?;
            self.store.imports().set_secret(source.id, sealed.as_deref()).await?;
        }
        self.bus.publish(Event::ImportsChanged { project_id: project.id });
        self.get(project, source.id).await
    }

    pub async fn delete(&self, source: &ImportSource) -> ServiceResult<()> {
        self.store.imports().delete(source.id).await?;
        self.bus.publish(Event::ImportsChanged {
            project_id: source.project_id,
        });
        Ok(())
    }

    /// Tries settings before (or without) saving them. Without a new token the
    /// stored one of `existing` is used.
    pub async fn test(
        &self,
        project: &Project,
        input: SourceInput,
        existing: Option<&ImportSource>,
    ) -> ServiceResult<Result<String, String>> {
        let base = match existing {
            Some(s) => s.clone(),
            None => blank_source(project.id, &input.tracker),
        };
        let source = self.validate(project, base, &input).await?;
        let creds = match (existing, input.token.as_deref()) {
            (_, Some(t)) => Credentials {
                username: source.username.clone(),
                token: Some(t.trim().to_owned()).filter(|t| !t.is_empty()),
            },
            (Some(existing), None) => {
                keeps_address(existing, &source)?;
                self.credentials(&source).await?
            }
            (None, None) => Credentials {
                username: source.username.clone(),
                token: None,
            },
        };
        self.served(&source)?;
        Ok(self
            .importer(&source)
            .check(&source, &creds)
            .await
            .map_err(|e| e.to_string()))
    }

    /// Syncs the source now and records the outcome on it.
    /// Syncs now, or, while a sync of it runs already (the one right after
    /// adding it, a poll), waits for that one: its outcome is the answer.
    pub async fn sync_now(&self, project: &Project, source: &ImportSource) -> ServiceResult<ImportSource> {
        match self.sync(project, source).await {
            Err(ServiceError::Conflict(m)) if m == SYNCING => {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
                while self.running.lock().expect("lock").contains(&source.id) {
                    if std::time::Instant::now() > deadline {
                        return Err(ServiceError::Conflict(SYNCING.into()));
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                }
                self.get(project, source.id).await
            }
            other => other,
        }
    }

    pub async fn sync(&self, project: &Project, source: &ImportSource) -> ServiceResult<ImportSource> {
        self.served(source)?;
        let _guard = {
            let mut running = self.running.lock().expect("lock");
            if !running.insert(source.id) {
                return Err(ServiceError::Conflict(SYNCING.into()));
            }
            RunGuard {
                running: self.running.clone(),
                id: source.id,
            }
        };
        let outcome = self.run_sync(project, source).await;
        let now = now_unix();
        match &outcome {
            Ok(summary) => {
                self.store
                    .imports()
                    .record_sync(source.id, now, Some(summary), None, summary != UP_TO_DATE)
                    .await?
            }
            Err(e) => {
                let message = match e {
                    ServiceError::Internal(e) => format!("{e:#}"),
                    other => other.to_string(),
                };
                tracing::info!(source = %source.id, error = %message, "import sync failed");
                let imports = self.store.imports();
                imports.record_sync(source.id, now, None, Some(&message), false).await?;
                let failing = imports.failing(source.project_id).await?;
                if let Some(f) = failing.iter().find(|f| f.source == source.id)
                    && now - f.since >= FAILING_TOLD_AFTER_SECS
                {
                    let _ = self.failing.send(FailingConnection {
                        project_id: source.project_id,
                        source: source.id,
                        name: source.name.clone(),
                        error: message.clone(),
                        since: f.since,
                    });
                }
            }
        }
        self.bus.publish(Event::ImportsChanged {
            project_id: source.project_id,
        });
        self.get(project, source.id).await
    }

    /// Syncs sources whose poll interval has passed, every 30 seconds.
    /// The secret a source's webhook deliveries carry (signed with, or as
    /// it is): the same until the server's key file changes.
    pub fn webhook_secret(&self, source: &ImportSource) -> String {
        self.secrets.derive(&format!("webhook:{}", source.id))
    }

    /// Woken by a webhook delivery that changed something.
    pub fn webhooked(&self) -> Arc<tokio::sync::Notify> {
        self.webhooked.clone()
    }

    /// The last webhook delivery of each of `sources` that got one.
    pub fn deliveries(&self, sources: &[ImportSource]) -> Vec<WebhookSeen> {
        let seen = self.deliveries.lock().expect("lock");
        sources.iter().filter_map(|s| seen.get(&s.id).cloned()).collect()
    }

    /// A webhook delivery for a source, from its tracker. Refused unless it
    /// carries the source's secret; otherwise, when something changed, the
    /// source is synced at once and the pull request watcher looks again.
    pub async fn webhook(&self, id: ImportSourceId, delivery: WebhookDelivery) -> ServiceResult<WebhookOutcome> {
        let source = self.store.imports().get(id).await?.ok_or(ServiceError::NotFound)?;
        self.served(&source)?;
        let secret = self.webhook_secret(&source);
        let outcome = self
            .importer(&source)
            .webhook(&source, &secret, &delivery)
            .await
            .map_err(remote)?;
        if !outcome.verified {
            return Err(ServiceError::Denied(
                "the delivery doesn't carry this connection's secret".into(),
            ));
        }
        self.deliveries.lock().expect("lock").insert(
            id,
            WebhookSeen {
                source: id,
                at: now_unix(),
                summary: outcome.summary.clone(),
            },
        );
        self.bus.publish(Event::ImportsChanged {
            project_id: source.project_id,
        });
        if outcome.sync && source.enabled {
            // Deliveries come in bursts (a review and its comments): one sync for them.
            if self.webhook_due.lock().expect("lock").insert(id) {
                let this = self.clone();
                tokio::spawn(async move { this.sync_soon(id).await });
            }
            self.webhooked.notify_one();
        }
        Ok(outcome)
    }

    /// Syncs the source now, or right after its sync that runs.
    async fn sync_soon(&self, id: ImportSourceId) {
        for _ in 0..60 {
            let (source, project) = match self.store.imports().get(id).await {
                Ok(Some(source)) => match self.store.projects().get(source.project_id).await {
                    Ok(Some(project)) => (source, project),
                    _ => break,
                },
                _ => break,
            };
            // Deliveries from here on ask for another sync.
            self.webhook_due.lock().expect("lock").remove(&id);
            match self.sync(&project, &source).await {
                Err(ServiceError::Conflict(m)) if m == SYNCING => {
                    self.webhook_due.lock().expect("lock").insert(id);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                Err(e) => {
                    tracing::warn!(source = %id, error = %e, "sync after a webhook delivery failed");
                    return;
                }
                Ok(_) => return,
            }
        }
        self.webhook_due.lock().expect("lock").remove(&id);
    }

    pub fn spawn_poller(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(POLL_TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                if let Err(e) = this.poll_once().await {
                    tracing::warn!(error = %e, "import polling failed");
                }
            }
        });
    }

    async fn poll_once(&self) -> ServiceResult<()> {
        let now = now_unix();
        for source in self.store.imports().list_polled().await? {
            let due = source
                .last_sync_at
                .is_none_or(|at| now - at >= source.poll_minutes * 60);
            if !due || self.unserved(&source).is_some() {
                continue;
            }
            let Some(project) = self.store.projects().get(source.project_id).await? else {
                continue;
            };
            match self.sync(&project, &source).await {
                Ok(_) | Err(ServiceError::Conflict(_)) => {}
                Err(e) => tracing::warn!(source = %source.id, error = %e, "import sync failed"),
            }
        }
        Ok(())
    }

    async fn run_sync(&self, project: &Project, source: &ImportSource) -> ServiceResult<String> {
        let run = self.start(project, source).await?;
        let mut stats = Stats::default();
        let items = run.importer.fetch(source, &run.creds).await.map_err(remote)?;
        for item in &items {
            self.apply(project, item, &run, &mut stats).await?;
        }
        self.refresh_missing(project, &run, &items, &mut stats).await?;
        if self.links_pull_requests(source) {
            self.link_pull_requests(project, source, &*run.importer, &run.creds, &mut stats)
                .await?;
        }
        Ok(stats.summary())
    }

    /// Creates or updates the task of one tracker item.
    async fn apply(
        &self,
        project: &Project,
        item: &ExternalItem,
        run: &SyncRun,
        stats: &mut Stats,
    ) -> ServiceResult<()> {
        let source = &run.source;
        let actor = run.actor.as_str();
        let provider = source.tracker.as_str();
        let title = clean_title(&item.title, &item.key);
        let upstream_labels = if source.import_labels {
            clean_labels(&stithy_core::map_labels(&source.label_map, item))
        } else {
            Vec::new()
        };
        let assignee = match &item.assignee {
            Some(p) => self.person(run, p).await?,
            None => None,
        };
        let mut record = ImportedItem {
            source_id: source.id,
            external_id: item.external_id.clone(),
            task_id: None,
            external_key: item.key.clone(),
            synced_title: title.clone(),
            synced_description: item.description.clone(),
            synced_labels: upstream_labels.clone(),
            synced_at: now_unix(),
            synced_assignee: item.assignee.as_ref().map(|p| p.id.clone()),
            synced_assignee_user: assignee,
            synced_updated_at: item.updated_at,
            held: Vec::new(),
        };
        let link = item.link(&source.tracker);
        let now = now_unix();

        let known = self.store.imports().item(source.id, &item.external_id).await?;
        let Some(known) = known else {
            // Another source of the project brought this issue in already: its task is the one.
            for twin in &run.twins {
                if self.store.imports().item(*twin, &item.external_id).await?.is_some() {
                    return Ok(());
                }
            }
            let mut labels = upstream_labels.clone();
            labels.extend(source.extra_labels.iter().cloned());
            let labels = clean_labels(&labels);
            let (workflow, state) = run.of(item);
            let mut task = self
                .tasks
                .create_imported(
                    project,
                    ImportedTask {
                        source: provider,
                        key: &item.key,
                        title: &title,
                        description: &item.description,
                        labels: &labels,
                    },
                    workflow,
                    &state,
                    actor,
                )
                .await?;
            if let Some(user) = run.user(assignee) {
                task = self.tasks.assign_as(&task, Some(user), actor, Some(&item.key)).await?;
            }
            record.task_id = Some(task.id);
            let (current, _) = self.sync_comments(run, item, &task, None, stats).await?;
            if !current {
                record.synced_updated_at = 0;
            }
            self.store.imports().put_item(&record).await?;
            self.store.links().upsert(task.id, &link, now).await?;
            let _ = self.imported.send(task.id);
            self.tasks.publish(task.id).await?;
            stats.created += 1;
            return Ok(());
        };
        // Deleted here: stays deleted.
        let Some(task_id) = known.task_id else {
            return Ok(());
        };
        let Some(mut task) = self.store.tasks().get(task_id).await? else {
            return Ok(());
        };
        record.task_id = Some(task.id);
        let key = item.key.as_str();

        // Each field follows upstream while the task still has what the last
        // sync wrote; an edit here wins and is held, with a note.
        let mut held = known.held.clone();
        let mut notes = Vec::new();
        let title_edited = task.title != known.synced_title;
        hold(
            &mut held,
            &mut notes,
            SyncedField::Title,
            title_edited && task.title != title,
            title != known.synced_title,
            || format!("{key}'s title changed upstream to “{title}”; kept yours."),
        );
        let title = if title_edited {
            task.title.clone()
        } else {
            title.clone()
        };
        let description_edited = task.description != known.synced_description;
        hold(
            &mut held,
            &mut notes,
            SyncedField::Description,
            description_edited && task.description != item.description,
            item.description != known.synced_description,
            || format!("{key}'s description changed upstream; kept yours."),
        );
        let description = if description_edited {
            task.description.clone()
        } else {
            item.description.clone()
        };
        // The first sync since assignees sync: a task assigned here keeps
        // them, quietly.
        let first =
            known.synced_updated_at == 0 && known.synced_assignee.is_none() && known.synced_assignee_user.is_none();
        let assignee_edited = if first {
            task.assignee_id.is_some()
        } else {
            task.assignee_id != known.synced_assignee_user
        };
        if !assignee_edited && task.assignee_id != assignee {
            task = self
                .tasks
                .assign_as(&task, run.user(assignee), actor, Some(key))
                .await?;
        }
        hold(
            &mut held,
            &mut notes,
            SyncedField::Assignee,
            assignee_edited && task.assignee_id != assignee,
            // Another person upstream who is the same one here changes nothing.
            !first
                && (assignee != known.synced_assignee_user
                    || (assignee.is_none() && record.synced_assignee != known.synced_assignee)),
            || match (run.user(assignee), &item.assignee) {
                (Some(u), _) => format!(
                    "{key} was assigned to {} upstream; kept yours.",
                    u.display_name.as_deref().unwrap_or(u.username.as_str())
                ),
                (None, Some(p)) => format!(
                    "{key} was assigned to {} upstream, who isn't one of the project's people; kept yours.",
                    p.name
                ),
                (None, None) => format!("{key} was unassigned upstream; kept yours."),
            },
        );
        record.held = held;

        let labels = merge_labels(&task.labels, &known.synced_labels, &upstream_labels);
        let changed = title != task.title
            || description != task.description
            || labels != task.labels
            || task.external_ref.as_deref() != Some(item.key.as_str());
        if changed {
            self.tasks
                .apply_upstream(
                    &task,
                    ImportedTask {
                        source: provider,
                        key: &item.key,
                        title: &title,
                        description: &description,
                        labels: &labels,
                    },
                    actor,
                )
                .await?;
        }
        for note in &notes {
            self.tasks
                .log(&task, TaskEventKind::Note, note.clone(), actor, None)
                .await?;
        }
        let (current, comments_changed) = self.sync_comments(run, item, &task, Some(&known), stats).await?;
        if !current {
            record.synced_updated_at = known.synced_updated_at;
        }
        if known.external_key != item.key {
            // Moved to another project upstream: the old key's badge goes.
            self.store
                .links()
                .delete_external(task.id, LinkKind::Ticket, provider, &known.external_key)
                .await?;
        }
        // Closed upstream: the badge was open before and is done now.
        let was_open = self
            .store
            .links()
            .list_for_task(task.id)
            .await?
            .iter()
            .find(|l| l.kind == LinkKind::Ticket && l.provider == provider && l.external_id == known.external_key)
            .is_some_and(|l| l.phase.as_deref() != Some("done"));
        let closed = was_open && item.phase == "done";
        self.store.imports().put_item(&record).await?;
        let link_changed = self.store.links().upsert(task.id, &link, now).await?;
        if changed || link_changed || known.external_key != item.key {
            stats.updated += 1;
        }
        if changed || link_changed || known.external_key != item.key || comments_changed || !notes.is_empty() {
            self.tasks.publish(task.id).await?;
        }
        if closed {
            tracing::info!(task = %task.id, issue = %item.key, "issue closed upstream");
            // Nobody listening (no engine yet) is fine.
            let _ = self.closed.send(task.id);
        }
        Ok(())
    }

    /// Brings the task's comments up to date when its item changed upstream.
    /// Returns whether they're current (a failed fetch is tried again next
    /// sync) and whether any changed. New ones on an item synced before are
    /// news: they go to [`Self::subscribe_commented`].
    async fn sync_comments(
        &self,
        run: &SyncRun,
        item: &ExternalItem,
        task: &Task,
        known: Option<&ImportedItem>,
        stats: &mut Stats,
    ) -> ServiceResult<(bool, bool)> {
        let unchanged = item.updated_at != 0 && known.is_some_and(|k| k.synced_updated_at == item.updated_at);
        let comments = match &item.comments {
            Some(c) => c.clone(),
            None if unchanged => return Ok((true, false)),
            None => {
                let had = !self.store.imports().comments(task.id).await?.is_empty();
                if item.comment_count == Some(0) && !had {
                    return Ok((true, false));
                }
                match run.importer.comments(&run.source, &run.creds, item).await {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!(issue = %item.key, error = %e, "fetching comments failed");
                        return Ok((false, false));
                    }
                }
            }
        };
        for c in &comments {
            self.person(run, &c.author).await?;
        }
        let synced = self
            .store
            .imports()
            .sync_comments(run.source.id, task.id, &comments)
            .await?;
        stats.comments += synced.added.len();
        let news = known.is_some_and(|k| k.synced_updated_at != 0);
        if news && !synced.added.is_empty() {
            let text = comments
                .iter()
                .filter(|c| synced.added.contains(&c.external_id))
                .map(|c| format!("{} on {}:\n{}", c.author.name, item.key, c.body.trim()))
                .collect::<Vec<_>>()
                .join("\n\n");
            let _ = self.commented.send((task.id, text));
        }
        Ok((true, synced.changed()))
    }

    /// Links the pull/merge requests of task branches, and refreshes the
    /// state of pull requests of this repository linked by hand.
    async fn link_pull_requests(
        &self,
        project: &Project,
        source: &ImportSource,
        importer: &dyn Importer,
        creds: &Credentials,
        stats: &mut Stats,
    ) -> ServiceResult<()> {
        let repo = source.query.trim();
        if repo.is_empty() {
            return Ok(());
        }
        let provider = source.tracker.as_str();
        let separator = self.tracker(source).map_or_else(|| "#".to_owned(), |t| t.pr_separator);
        let prefix = format!("{repo}{separator}");
        let mut tasks: Vec<Task> = self
            .store
            .tasks()
            .list_for_project(project.id)
            .await?
            .into_iter()
            .filter(|t| {
                t.branch.is_some()
                    || t.links
                        .iter()
                        .any(|l| l.kind == LinkKind::PullRequest && l.provider == provider)
            })
            .collect();
        tasks.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
        tasks.truncate(MAX_BRANCH_LOOKUPS);
        let now = now_unix();
        for task in tasks {
            let mut found = match &task.branch {
                Some(branch) => importer.pull_requests(source, creds, branch).await.map_err(remote)?,
                None => Vec::new(),
            };
            for link in &task.links {
                let number = link
                    .external_id
                    .strip_prefix(&prefix)
                    .and_then(|n| n.parse::<u64>().ok());
                let (Some(number), true) = (number, link.kind == LinkKind::PullRequest && link.provider == provider)
                else {
                    continue;
                };
                if found.iter().any(|f| f.external_id == link.external_id) {
                    continue;
                }
                if let Some(pr) = importer.pull_request(source, creds, number).await.map_err(remote)? {
                    found.push(pr);
                }
            }
            // Only what changed counts: one seen as before is "Up to date".
            let mut changed = false;
            for pr in &found {
                if self.store.links().upsert(task.id, pr, now).await? {
                    stats.pull_requests += 1;
                    changed = true;
                }
            }
            if changed {
                self.tasks.publish(task.id).await?;
            }
        }
        Ok(())
    }

    // --- links ---

    /// Links the task to `url`; tickets and pull requests of known trackers
    /// are recognised from the URL.
    pub async fn add_link(
        &self,
        task: &Task,
        url: &str,
        title: Option<&str>,
        kind: Option<LinkKind>,
    ) -> ServiceResult<Task> {
        let url = url.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() > 2000 {
            return Err(ServiceError::Invalid("the link should be an http(s) URL".into()));
        }
        let (kind, provider, external_id) = match self.recognise(task.project_id, url).await {
            Some(found) => found,
            None => match kind {
                Some(kind) => (kind, "web".to_owned(), url.to_owned()),
                None => {
                    return Err(ServiceError::Invalid(
                        "not a known ticket or pull request URL; pass the kind (ticket or pull_request)".into(),
                    ));
                }
            },
        };
        let title = title.map(str::trim).filter(|t| !t.is_empty());
        let mut link = ExternalLink {
            kind,
            provider,
            title: title.map_or_else(|| external_id.clone(), |t| t.chars().take(300).collect()),
            external_id,
            url: url.to_owned(),
            state: String::new(),
            phase: None,
            ci: None,
        };
        // Fill in the pull request's state right away when a source covers its repository.
        if link.kind == LinkKind::PullRequest
            && let Some(fresh) = self.lookup_pull_request(task.project_id, &link).await
        {
            link = ExternalLink {
                title: title.map_or(fresh.title.clone(), |_| link.title.clone()),
                ..fresh
            };
        }
        self.store.links().upsert(task.id, &link, now_unix()).await?;
        self.tasks.publish(task.id).await
    }

    pub async fn remove_link(&self, task: &Task, id: TaskLinkId) -> ServiceResult<Task> {
        let link = self.store.links().get(id).await?.filter(|l| l.task_id == task.id);
        if link.is_none() {
            return Err(ServiceError::NotFound);
        }
        self.store.links().delete(id).await?;
        self.tasks.publish(task.id).await
    }

    /// Kind, tracker and id of a ticket's or pull request's address, as a
    /// tracker plugin reads it: the one of the project's connection on that
    /// host first (a Jira can be Cloud's or a company's), then any.
    async fn recognise(&self, project: ProjectId, url: &str) -> Option<(LinkKind, String, String)> {
        let host = |u: &str| {
            u.split_once("://")
                .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
                .map(str::to_ascii_lowercase)
        };
        let sources = self.store.imports().list_for_project(project).await.ok()?;
        let mut trackers: Vec<Arc<super::trackers::WasmTracker>> = sources
            .iter()
            .filter(|s| host(&s.base_url).is_some() && host(&s.base_url) == host(url))
            .filter_map(|s| self.trackers.get(&s.tracker))
            .collect();
        trackers.extend(self.trackers.running());
        for tracker in trackers {
            if let Ok(Some((kind, id))) = tracker.link(url).await {
                return Some((kind, tracker.info().id.clone(), id));
            }
        }
        None
    }

    async fn lookup_pull_request(&self, project: ProjectId, link: &ExternalLink) -> Option<ExternalLink> {
        let (repo, number) = link.external_id.rsplit_once(['#', '!'])?;
        let number: u64 = number.parse().ok()?;
        let sources = self.store.imports().list_for_project(project).await.ok()?;
        let source = sources
            .into_iter()
            .find(|s| s.tracker == link.provider && s.query.eq_ignore_ascii_case(repo))?;
        let creds = self.credentials(&source).await.ok()?;
        self.importer(&source)
            .pull_request(&source, &creds, number)
            .await
            .ok()
            .flatten()
    }

    /// A forge source matching the project's `origin` remote: the first
    /// tracker that hosts code and knows the remote's host.
    pub async fn suggestion(&self, project: &Project) -> Option<Suggestion> {
        let url = stithy_git::remote_url(&project.git_dir, "origin").await.ok()??;
        for tracker in self.trackers.running() {
            if !tracker.info().pull_requests {
                continue;
            }
            let Ok(Some(base_url)) = tracker.address(&url).await else {
                continue;
            };
            if let Ok(Some(repo)) = tracker.repository(&url).await {
                return Some(Suggestion {
                    tracker: tracker.info().id.clone(),
                    base_url,
                    repo,
                });
            }
        }
        None
    }

    /// An issue of the project's trackers as it is now, imported or not: a
    /// Jira key (`PROJ-12`) on a Jira source, an issue of a forge source's
    /// repository by its address or `repo#12` (`#12` with a single forge).
    /// None when no source of the project serves it (or none could be
    /// reached), Some(None) when the one that does says it isn't there.
    pub async fn issue_now(
        &self,
        project: ProjectId,
        reference: &str,
        url: Option<&str>,
    ) -> ServiceResult<Option<Option<ExternalItem>>> {
        let sources = self.store.imports().list_for_project(project).await?;
        // `#12` is an issue of the only connection whose issues are numbered so (a forge's).
        let numbered = |s: &ImportSource| {
            self.tracker(s)
                .is_some_and(|t| t.pull_requests && t.issues != stithy_core::IssueImport::Never)
        };
        let alone = sources.iter().filter(|s| numbered(s)).count() == 1;
        let mut answered = false;
        for source in sources.iter().filter(|s| self.unserved(s).is_none()) {
            let creds = self.credentials(source).await?;
            let found = self
                .importer(source)
                .issue(source, &creds, reference, url, alone && numbered(source))
                .await;
            match found {
                Ok(None) => {}
                Ok(Some(Some(item))) => return Ok(Some(Some(item))),
                Ok(Some(None)) => answered = true,
                // Another source may serve it (a key of a Jira project this one can't see fails).
                Err(e) => tracing::debug!(error = %e, source = %source.id, "knowledge: reading an issue failed"),
            }
        }
        Ok(answered.then_some(None))
    }

    // --- helpers ---

    pub(crate) async fn credentials(&self, source: &ImportSource) -> ServiceResult<Credentials> {
        let token = match self.store.imports().secret(source.id).await? {
            Some(sealed) => Some(
                self.secrets
                    .open_sealed(&sealed, &source.id.to_string())
                    .map_err(|e| ServiceError::Invalid(e.to_string()))?,
            ),
            None => None,
        };
        Ok(Credentials {
            username: source.username.clone(),
            token,
        })
    }

    fn seal_token(&self, id: ImportSourceId, token: Option<&str>) -> ServiceResult<Option<String>> {
        let Some(token) = token.map(str::trim).filter(|t| !t.is_empty()) else {
            return Ok(None);
        };
        if token.len() > 4096 {
            return Err(ServiceError::Invalid("the token is too long".into()));
        }
        Ok(Some(self.secrets.seal(token, &id.to_string())?))
    }

    /// Applies `input` to `base` and checks it.
    async fn validate(
        &self,
        project: &Project,
        mut base: ImportSource,
        input: &SourceInput,
    ) -> ServiceResult<ImportSource> {
        // Without its plugin a
        // connection can still be paused or renamed: what it can't check
        // stays as it was given.
        let tracker = self.trackers.get(&input.tracker);
        let info = tracker.as_ref().map(|t| t.info().clone());
        let label = self.trackers.label(&input.tracker);
        let name = input.name.trim();
        base.name = if name.is_empty() {
            label.clone()
        } else {
            name.chars().take(80).collect()
        };
        let mut url = input.base_url.trim().trim_end_matches('/');
        if url.is_empty()
            && let Some(info) = &info
        {
            url = info.address.default.trim_end_matches('/');
        }
        if url.is_empty() && info.is_some() {
            return Err(ServiceError::Invalid(format!("enter the address of your {label}")));
        }
        if !url.is_empty() && !url.starts_with("https://") && !(url.starts_with("http://") && is_loopback(url)) {
            // Plain http would send the token unencrypted.
            return Err(ServiceError::Invalid("the address should start with https://".into()));
        }
        base.base_url = url.to_owned();
        base.username = input.username.trim().to_owned();
        if let Some(field) = info.as_ref().and_then(|i| i.username.as_ref())
            && field.required
            && base.username.is_empty()
        {
            return Err(ServiceError::Invalid(format!(
                "enter the {}",
                field.label.to_lowercase()
            )));
        }
        base.query = match &tracker {
            Some(tracker) => tracker
                .query(&input.query)
                .await
                .map_err(|e| ServiceError::Invalid(e.to_string()))?,
            None => input.query.trim().to_owned(),
        };
        base.options = input.options.clone();
        match info.as_ref().map(|i| i.issues) {
            Some(stithy_core::IssueImport::Never) => base.options.issues = false,
            Some(stithy_core::IssueImport::Always) => base.options.issues = true,
            _ => {}
        }
        // Only the tracker's filters (all kept while no plugin says which it has).
        if let Some(info) = &info {
            base.options.fit(&info.filters);
        }
        let workflows = self.tasks.workflows(project.id).await?;
        base.target_state = match input.target_state.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(state) => {
                // In the workflows that have it; the others take theirs' first.
                if !workflows.iter().any(|w| w.workflow.state(state).is_some()) {
                    return Err(ServiceError::Invalid(format!("no workflow has a state {state:?}")));
                }
                Some(state.to_owned())
            }
            None => None,
        };
        for rule in &input.workflow_rules {
            if rule.value.trim().is_empty() {
                return Err(ServiceError::Invalid("a workflow rule needs a value to match".into()));
            }
            if !workflows.iter().any(|w| w.id == rule.workflow_id) {
                return Err(ServiceError::Invalid(
                    "a workflow rule names a workflow the project hasn't got".into(),
                ));
            }
        }
        base.workflow_rules = input.workflow_rules.clone();
        if input.label_map.len() > 100 {
            return Err(ServiceError::Invalid("a source can rename at most 100 labels".into()));
        }
        let mut label_map: Vec<LabelRename> = Vec::new();
        for entry in &input.label_map {
            let from = entry.from.trim();
            if from.is_empty() {
                return Err(ServiceError::Invalid("a label rename needs the tracker's name".into()));
            }
            let to = check_labels(std::slice::from_ref(&entry.to))?.pop().unwrap_or_default();
            if label_map
                .iter()
                .any(|r| r.field == entry.field && r.from.eq_ignore_ascii_case(from))
            {
                return Err(ServiceError::Invalid(format!("“{from}” is renamed twice")));
            }
            label_map.push(LabelRename {
                field: entry.field,
                from: from.to_owned(),
                to,
            });
        }
        base.label_map = label_map;
        base.import_labels = input.import_labels;
        base.extra_labels = check_labels(&input.extra_labels)?;
        if input.poll_minutes != 0 && !(5..=1440).contains(&input.poll_minutes) {
            return Err(ServiceError::Invalid(
                "sync every 5 to 1440 minutes, or 0 for only on demand".into(),
            ));
        }
        base.poll_minutes = input.poll_minutes;
        base.enabled = input.enabled;
        Ok(base)
    }
}

/// A source with defaults, to apply client input to.
fn blank_source(project: ProjectId, tracker: &str) -> ImportSource {
    ImportSource {
        id: ImportSourceId::new(),
        project_id: project,
        tracker: tracker.to_owned(),
        name: String::new(),
        base_url: String::new(),
        username: String::new(),
        has_token: false,
        query: String::new(),
        options: ImportOptions::default(),
        target_state: None,
        workflow_rules: Vec::new(),
        label_map: Vec::new(),
        import_labels: true,
        extra_labels: Vec::new(),
        poll_minutes: 0,
        enabled: true,
        last_sync_at: None,
        last_result: None,
        last_error: None,
        last_change: None,
        last_change_at: None,
        created_at: 0,
        updated_at: 0,
    }
}

/// A tracker's error, shown to the user as is.
fn remote(e: anyhow::Error) -> ServiceError {
    ServiceError::Invalid(format!("{e:#}"))
}

/// A task title from a tracker title: within the limits titles have here.
fn clean_title(title: &str, key: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        return key.to_owned();
    }
    title.chars().take(300).collect()
}

/// Tracker labels within the limits labels have here.
fn clean_labels(labels: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for label in labels {
        let label: String = label.trim().chars().take(60).collect();
        if !label.is_empty() && !out.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
            out.push(label);
        }
    }
    out.truncate(30);
    out
}

/// Three-way merge: what changed upstream since the last sync is applied to
/// the local labels; local additions and removals are kept.
fn merge_labels(local: &[String], synced: &[String], upstream: &[String]) -> Vec<String> {
    let has = |list: &[String], l: &str| list.iter().any(|x| x.eq_ignore_ascii_case(l));
    let mut out: Vec<String> = local
        .iter()
        .filter(|l| !(has(synced, l) && !has(upstream, l)))
        .cloned()
        .collect();
    for label in upstream {
        if !has(synced, label) && !has(&out, label) {
            out.push(label.clone());
        }
    }
    out.truncate(30);
    out
}

/// A stored token is only ever sent to the server it was saved for: changing
/// the address needs the token entered again, so whoever can edit a source
/// can't redirect someone else's token to a server of their choosing.
fn keeps_address(saved: &ImportSource, edited: &ImportSource) -> ServiceResult<()> {
    if saved.api_base().eq_ignore_ascii_case(edited.api_base()) {
        Ok(())
    } else {
        Err(ServiceError::Invalid(
            "enter the token again when you change the address".into(),
        ))
    }
}

/// `http://localhost…`, `http://127.0.0.1…` or `http://[::1]…`: a tracker on this machine.
fn is_loopback(url: &str) -> bool {
    let rest = url.trim_start_matches("http://");
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn stored_tokens_stay_with_their_address() {
        let saved = ImportSource {
            base_url: "https://acme.atlassian.net".into(),
            ..blank_source(ProjectId::new(), "jira")
        };
        let moved = ImportSource {
            base_url: "https://evil.example".into(),
            ..saved.clone()
        };
        assert!(keeps_address(&saved, &saved.clone()).is_ok());
        assert!(keeps_address(&saved, &moved).is_err());
    }

    #[test]
    fn plain_http_only_on_this_machine() {
        assert!(is_loopback("http://localhost:8080/jira"));
        assert!(is_loopback("http://127.0.0.1:7515"));
        assert!(is_loopback("http://[::1]:80"));
        assert!(!is_loopback("http://jira.internal"));
        assert!(!is_loopback("http://localhost.evil.example"));
        assert!(!is_loopback("http://127.0.0.1.nip.io"));
    }

    #[test]
    fn labels_merge_three_ways() {
        // Upstream added "api" and dropped "old"; locally "mine" was added and "ui" removed.
        let merged = merge_labels(&s(&["old", "mine", "jira"]), &s(&["old", "ui"]), &s(&["ui", "api"]));
        assert_eq!(merged, s(&["mine", "jira", "api"]));
    }

    /// A Jira (Server-style search) whose issues the test changes between syncs.
    async fn mock_jira(issues: Arc<Mutex<Vec<serde_json::Value>>>) -> String {
        use axum::routing::get;
        let app = axum::Router::new().route(
            "/rest/api/2/search/jql",
            get(move || {
                let issues = issues.lock().unwrap().clone();
                async move { axum::Json(serde_json::json!({ "issues": issues, "total": issues.len() })) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    fn issue(id: u64, title: &str, desc: &str, status: &str, labels: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "id": id.to_string(), "key": format!("ENG-{id}"),
            "fields": { "summary": title, "description": desc, "labels": labels,
                        "status": { "name": status, "statusCategory": { "key": "new" } } }
        })
    }

    #[tokio::test]
    async fn an_issue_that_isnt_imported_is_read_from_the_tracker() {
        use axum::extract::Query;
        use axum::routing::get;
        use stithy_core::Username;
        let store = Store::connect("sqlite::memory:").await.unwrap();
        store.migrate().await.unwrap();
        let user = store
            .users()
            .create(&Username::parse("u").unwrap(), "h", true)
            .await
            .unwrap();
        let project = Project {
            id: ProjectId::new(),
            owner_id: user.id,
            name: "p".into(),
            path: "/nonexistent/p".into(),
            git_dir: "/nonexistent/p/.git".into(),
            bare: false,
            default_branch: "main".into(),
            created_at: 0,
        };
        store.projects().create(&project).await.unwrap();
        let bus = EventBus::new();
        let tasks = TaskService::new(store.clone(), bus.clone());
        let dir = tempfile::tempdir().unwrap();
        let secrets = SecretBox::open(&dir.path().join("secret.key")).unwrap();
        let imports = ImportService::new(store.clone(), bus, tasks, secrets)
            .unwrap()
            .with_trackers(crate::testing::shipped_trackers());
        // Only ENG-9 exists; the source's own query finds nothing.
        let app = axum::Router::new().route(
            "/rest/api/2/search/jql",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let found = q.get("jql").is_some_and(|j| j.contains("\"ENG-9\""));
                let issues = if found {
                    vec![issue(9, "Limit logins", "Five a minute.", "To Do", &[])]
                } else {
                    Vec::new()
                };
                axum::Json(serde_json::json!({ "issues": issues, "total": issues.len() }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        imports
            .create(
                &project,
                SourceInput {
                    tracker: "jira".into(),
                    name: "Jira".into(),
                    base_url: base,
                    username: "me@acme.test".into(),
                    token: Some("t".into()),
                    query: "assignee = currentUser()".into(),
                    options: ImportOptions::default(),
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

        let found = imports.issue_now(project.id, "ENG-9", None).await.unwrap();
        let item = found.flatten().unwrap();
        assert_eq!(
            (item.title.as_str(), item.description.as_str()),
            ("Limit logins", "Five a minute.")
        );
        // The tracker answers that it isn't there; nothing serves a forge issue.
        assert_eq!(
            imports
                .issue_now(project.id, "ENG-404", None)
                .await
                .unwrap()
                .map(|i| i.is_none()),
            Some(true)
        );
        assert!(
            imports
                .issue_now(project.id, "acme/app#3", None)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_pages_site_is_signed_in_to_and_its_pages_read_by_version() {
        use axum::extract::Path as UrlPath;
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::get;
        use stithy_core::Username;
        let store = Store::connect("sqlite::memory:").await.unwrap();
        store.migrate().await.unwrap();
        let user = store
            .users()
            .create(&Username::parse("u").unwrap(), "h", true)
            .await
            .unwrap();
        let project = Project {
            id: ProjectId::new(),
            owner_id: user.id,
            name: "p".into(),
            path: "/nonexistent/p".into(),
            git_dir: "/nonexistent/p/.git".into(),
            bare: false,
            default_branch: "main".into(),
            created_at: 0,
        };
        store.projects().create(&project).await.unwrap();
        let bus = EventBus::new();
        let tasks = TaskService::new(store.clone(), bus.clone());
        let dir = tempfile::tempdir().unwrap();
        let secrets = SecretBox::open(&dir.path().join("secret.key")).unwrap();
        let imports = ImportService::new(store.clone(), bus, tasks, secrets)
            .unwrap()
            .with_trackers(crate::testing::shipped_trackers());
        // Signed in with "me:right" (basic auth), page 42 is at version 7.
        let signed = |h: &HeaderMap| h.get("authorization").and_then(|v| v.to_str().ok()) == Some("Basic bWU6cmlnaHQ=");
        let app = axum::Router::new()
            .route(
                "/rest/api/user/current",
                get(move |h: HeaderMap| async move {
                    if signed(&h) {
                        axum::Json(serde_json::json!({ "displayName": "Me" }))
                    } else {
                        axum::Json(serde_json::json!({ "type": "anonymous" }))
                    }
                }),
            )
            .route(
                "/rest/api/content/{id}",
                get(move |UrlPath(id): UrlPath<String>, h: HeaderMap| async move {
                    if !signed(&h) {
                        return Err(StatusCode::UNAUTHORIZED);
                    }
                    if id != "42" {
                        return Err(StatusCode::NOT_FOUND);
                    }
                    Ok(axum::Json(serde_json::json!({
                        "title": "Login limits",
                        "version": { "number": 7 },
                        "body": { "storage": { "value": "<p>Five a minute.</p>" } }
                    })))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let input = |tracker: &str, token: &str| crate::services::PageSiteInput {
            tracker: tracker.into(),
            url: format!("{site}/"),
            username: "me".into(),
            token: token.into(),
        };
        // Only a tracker whose plugin reads pages (`[tracker.pages]`): Jira's, not GitHub's.
        let listed = imports.page_sites(project.id).await.unwrap();
        let providers: Vec<&str> = listed.providers.iter().map(|p| p.tracker.as_str()).collect();
        assert!(
            providers.contains(&"jira") && providers.contains(&"jira-server"),
            "{providers:?}"
        );
        assert!(!providers.contains(&"github"), "{providers:?}");
        let none = imports
            .save_page_site(project.id, input("github", "right"))
            .await
            .unwrap_err();
        assert!(none.to_string().contains("reads pages"), "{none}");
        let wrong = imports
            .save_page_site(project.id, input("jira", "wrong"))
            .await
            .unwrap_err();
        assert!(wrong.to_string().contains("didn't sign in"), "{wrong}");
        assert_eq!(
            imports
                .save_page_site(project.id, input("jira", "right"))
                .await
                .unwrap(),
            "Signed in as Me."
        );
        let sites = imports.page_sites(project.id).await.unwrap().sites;
        assert_eq!(sites.len(), 1);
        assert_eq!(
            (sites[0].url.as_str(), sites[0].tracker.as_str()),
            (site.as_str(), "jira")
        );
        // The token is kept sealed.
        let stored = store.page_sites().list_for_project(project.id).await.unwrap();
        assert!(stored[0].token.starts_with("v2.") && !stored[0].token.contains("right"));

        let page = imports
            .site_page(project.id, &format!("{site}/spaces/ENG/pages/42/Login+limits"))
            .await
            .unwrap()
            .flatten()
            .unwrap();
        assert_eq!((page.title.as_str(), page.version), ("Login limits", 7));
        let gone = imports
            .site_page(project.id, &format!("{site}/spaces/ENG/pages/43/Old"))
            .await
            .unwrap();
        assert_eq!(gone, Some(None));
        // Another site's page isn't this one's.
        assert_eq!(
            imports
                .site_page(project.id, "https://elsewhere.example/pages/42/x")
                .await
                .unwrap(),
            None
        );
        // Jira Data Center's plugin reads the same site (Confluence beside it).
        imports
            .save_page_site(project.id, input("jira-server", "right"))
            .await
            .unwrap();
        let sites = imports.page_sites(project.id).await.unwrap().sites;
        assert_eq!(sites.len(), 1, "the same address again replaces it");
        assert_eq!(sites[0].tracker, "jira-server");
        let page = imports
            .site_page(project.id, &format!("{site}/spaces/ENG/pages/42/Login+limits"))
            .await
            .unwrap()
            .flatten()
            .unwrap();
        assert_eq!(page.version, 7);
        imports.delete_page_site(project.id, sites[0].id).await.unwrap();
        assert!(imports.page_sites(project.id).await.unwrap().sites.is_empty());
    }

    #[tokio::test]
    async fn sync_is_idempotent_and_keeps_local_edits() {
        use stithy_core::Username;
        let store = Store::connect("sqlite::memory:").await.unwrap();
        store.migrate().await.unwrap();
        let user = store
            .users()
            .create(&Username::parse("u").unwrap(), "h", true)
            .await
            .unwrap();
        let project = Project {
            id: ProjectId::new(),
            owner_id: user.id,
            name: "p".into(),
            path: "/nonexistent/p".into(),
            git_dir: "/nonexistent/p/.git".into(),
            bare: false,
            default_branch: "main".into(),
            created_at: 0,
        };
        store.projects().create(&project).await.unwrap();
        let bus = EventBus::new();
        let tasks = TaskService::new(store.clone(), bus.clone());
        let dir = tempfile::tempdir().unwrap();
        let secrets = SecretBox::open(&dir.path().join("secret.key")).unwrap();
        let imports = ImportService::new(store.clone(), bus, tasks.clone(), secrets)
            .unwrap()
            .with_trackers(crate::testing::shipped_trackers());

        let upstream = Arc::new(Mutex::new(vec![
            issue(1, "First", "one", "To Do", &["ui"]),
            issue(2, "Second", "two", "To Do", &[]),
        ]));
        let base = mock_jira(upstream.clone()).await;
        let source = imports
            .create(
                &project,
                SourceInput {
                    tracker: "jira".into(),
                    name: "Jira".into(),
                    base_url: base,
                    username: "me@acme.test".into(),
                    token: Some("secret-token".into()),
                    query: "assignee = currentUser()".into(),
                    options: ImportOptions::default(),
                    target_state: None,
                    workflow_rules: Vec::new(),
                    label_map: Vec::new(),
                    import_labels: true,
                    extra_labels: vec!["jira".into()],
                    poll_minutes: 0,
                    enabled: true,
                },
            )
            .await
            .unwrap();
        // The token is stored encrypted.
        let sealed = store.imports().secret(source.id).await.unwrap().unwrap();
        assert!(sealed.starts_with("v2.") && !sealed.contains("secret-token"));

        let synced = imports.sync(&project, &source).await.unwrap();
        assert_eq!(
            (synced.last_result.as_deref(), synced.last_error.as_deref()),
            (Some("2 new"), None)
        );
        // Without the Jira plugin the source waits: kept, and not synced.
        let without = ImportService::new(
            store.clone(),
            EventBus::new(),
            tasks.clone(),
            SecretBox::open(&dir.path().join("secret.key")).unwrap(),
        )
        .unwrap();
        assert_eq!(without.unserved(&source), Some(Unserved::Plugin("jira".into())));
        let err = without.sync(&project, &source).await.unwrap_err();
        assert!(
            matches!(&err, ServiceError::Conflict(m) if m.contains("in the marketplace")),
            "{err:?}"
        );
        let list = tasks.list(project.id).await.unwrap();
        assert_eq!(list.len(), 2);
        let first = list.iter().find(|t| t.title == "First").unwrap().clone();
        assert_eq!(first.labels, ["ui", "jira"]);
        assert_eq!(
            (first.source.as_str(), first.external_ref.as_deref()),
            ("jira", Some("ENG-1"))
        );
        assert_eq!(first.links.len(), 1);
        assert_eq!(
            (first.links[0].kind, first.links[0].state.as_str()),
            (LinkKind::Ticket, "To Do")
        );

        // Nothing changed upstream: nothing changes here.
        let again = imports.sync(&project, &source).await.unwrap();
        assert_eq!(again.last_result.as_deref(), Some("Up to date"));
        assert_eq!(tasks.list(project.id).await.unwrap().len(), 2);
        // What the sync before found stays in sight.
        assert_eq!(
            (again.last_change.as_deref(), again.last_change_at),
            (Some("2 new"), synced.last_sync_at)
        );

        // A second source on the same issues: they're the first one's tasks, not new ones.
        let twin = imports
            .create(
                &project,
                SourceInput {
                    tracker: "jira".into(),
                    name: "Jira again".into(),
                    base_url: source.base_url.clone(),
                    username: "me@acme.test".into(),
                    token: Some("secret-token".into()),
                    query: "assignee = currentUser()".into(),
                    options: ImportOptions::default(),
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
        let twin = imports.sync(&project, &twin).await.unwrap();
        assert_eq!(twin.last_result.as_deref(), Some("Up to date"));
        assert_eq!(tasks.list(project.id).await.unwrap().len(), 2);
        imports.delete(&twin).await.unwrap();

        // A local title edit survives an upstream title change; the rest follows upstream.
        tasks
            .update(&first, Some("My title"), None, None, "user:u")
            .await
            .unwrap();
        *upstream.lock().unwrap() = vec![
            issue(1, "First, renamed", "one, more", "In Progress", &["ui", "api"]),
            issue(2, "Second", "two", "To Do", &[]),
        ];
        let after = imports.sync(&project, &source).await.unwrap();
        assert_eq!(after.last_result.as_deref(), Some("1 updated"));
        let first = tasks.get(first.id).await.unwrap();
        assert_eq!(first.title, "My title");
        assert_eq!(first.description, "one, more");
        assert_eq!(first.labels, ["ui", "jira", "api"]);
        assert_eq!(first.links[0].state, "In Progress");

        // A task deleted here isn't imported again.
        let second = tasks
            .list(project.id)
            .await
            .unwrap()
            .into_iter()
            .find(|t| t.title == "Second")
            .unwrap();
        tasks.delete(&second).await.unwrap();
        imports.sync(&project, &source).await.unwrap();
        assert_eq!(tasks.list(project.id).await.unwrap().len(), 1);

        // Errors are recorded on the source.
        upstream.lock().unwrap().clear();
        let mut broken = source.clone();
        broken.base_url = "http://127.0.0.1:1".into();
        store.imports().update(&broken).await.unwrap();
        let failed = imports.sync(&project, &broken).await.unwrap();
        assert!(failed.last_error.unwrap().contains("could not reach Jira"));
        assert_eq!(
            failed.last_result.as_deref(),
            Some("Up to date"),
            "keeps the last good summary"
        );

        // Failing for an hour, the admins are told; a sync that works ends it.
        let mut told = imports.subscribe_failing();
        let hour_ago = now_unix() - FAILING_TOLD_AFTER_SECS - 5;
        store
            .imports()
            .record_sync(broken.id, hour_ago, None, Some("down"), false)
            .await
            .unwrap();
        assert!(told.try_recv().is_err(), "not before a sync fails");
        // A run of failures that began an hour ago, after one that worked.
        begin_failing(&store, &broken, hour_ago).await;
        imports.sync(&project, &broken).await.unwrap();
        let failing = told.try_recv().unwrap();
        assert_eq!((failing.source, failing.since), (broken.id, hour_ago));
        assert!(failing.error.contains("could not reach Jira"), "{}", failing.error);
    }

    /// Makes `source` a run of failures that began at `since`: one that
    /// worked before it, then one failure then.
    async fn begin_failing(store: &Store, source: &ImportSource, since: i64) {
        let imports = store.imports();
        imports
            .record_sync(source.id, since - 1, Some("Up to date"), None, false)
            .await
            .unwrap();
        imports
            .record_sync(source.id, since, None, Some("down"), false)
            .await
            .unwrap();
    }

    fn person(id: &str, name: &str, email: Option<&str>) -> serde_json::Value {
        serde_json::json!({ "accountId": id, "displayName": name, "emailAddress": email })
    }

    fn comment(id: &str, author: &str, body: &str, at: &str) -> serde_json::Value {
        serde_json::json!({ "id": id, "author": person(author, &capital(author), None), "body": body,
                            "created": at, "updated": at })
    }

    fn capital(id: &str) -> String {
        let name = id.trim_start_matches("acc-");
        name[..1].to_uppercase() + &name[1..]
    }

    /// An issue with an assignee, a time it changed and comments.
    fn full_issue(
        id: u64,
        title: &str,
        assignee: Option<serde_json::Value>,
        updated: &str,
        comments: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        let mut i = issue(id, title, "desc", "To Do", &[]);
        i["fields"]["assignee"] = assignee.unwrap_or(serde_json::Value::Null);
        i["fields"]["updated"] = serde_json::json!(updated);
        i["fields"]["comment"] = serde_json::json!({ "total": comments.len(), "comments": comments });
        i
    }

    #[tokio::test]
    async fn assignees_and_comments_follow_the_tracker() {
        use stithy_core::{ProjectRole, Username};
        let store = Store::connect("sqlite::memory:").await.unwrap();
        store.migrate().await.unwrap();
        let users = store.users();
        let me = users.create(&Username::parse("u").unwrap(), "h", true).await.unwrap();
        let dana = users
            .create(&Username::parse("dana").unwrap(), "h", false)
            .await
            .unwrap();
        store
            .emails()
            .set_address(dana.id, Some("Dana@Acme.test"))
            .await
            .unwrap();
        let project = Project {
            id: ProjectId::new(),
            owner_id: me.id,
            name: "p".into(),
            path: "/nonexistent/p".into(),
            git_dir: "/nonexistent/p/.git".into(),
            bare: false,
            default_branch: "main".into(),
            created_at: 0,
        };
        store.projects().create(&project).await.unwrap();
        store
            .members()
            .set(project.id, dana.id, ProjectRole::Member)
            .await
            .unwrap();
        let bus = EventBus::new();
        let tasks = TaskService::new(store.clone(), bus.clone());
        let dir = tempfile::tempdir().unwrap();
        let secrets = SecretBox::open(&dir.path().join("secret.key")).unwrap();
        let imports = ImportService::new(store.clone(), bus, tasks.clone(), secrets)
            .unwrap()
            .with_trackers(crate::testing::shipped_trackers());
        let mut commented = imports.subscribe_commented();

        let dana_upstream = person("acc-dana", "Dana Smith", Some("dana@acme.test"));
        let first = comment("1", "acc-bob", "Crashes here too.", "2024-05-01T10:00:00.000+0000");
        let upstream = Arc::new(Mutex::new(vec![
            full_issue(
                1,
                "One",
                Some(dana_upstream.clone()),
                "2024-05-01T10:00:00.000+0000",
                vec![first.clone()],
            ),
            full_issue(
                2,
                "Two",
                Some(person("acc-zed", "Zed", None)),
                "2024-05-01T10:00:00.000+0000",
                vec![],
            ),
        ]));
        let base = mock_jira(upstream.clone()).await;
        let source = imports
            .create(
                &project,
                SourceInput {
                    tracker: "jira".into(),
                    name: "Jira".into(),
                    base_url: base,
                    username: "me@acme.test".into(),
                    token: Some("t".into()),
                    query: "project = ENG".into(),
                    options: ImportOptions::default(),
                    target_state: None,
                    workflow_rules: Vec::new(),
                    label_map: Vec::new(),
                    import_labels: true,
                    extra_labels: vec![],
                    poll_minutes: 0,
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let synced = imports.sync(&project, &source).await.unwrap();
        assert_eq!(synced.last_result.as_deref(), Some("2 new, 1 comment"));
        let by_title = |title: &'static str| {
            let tasks = tasks.clone();
            let project = project.id;
            async move {
                tasks
                    .list(project)
                    .await
                    .unwrap()
                    .into_iter()
                    .find(|t| t.external_ref.as_deref() == Some(title))
                    .unwrap()
            }
        };
        // Dana by her email; Zed isn't anyone here.
        let one = by_title("ENG-1").await;
        assert_eq!(one.assignee_id, Some(dana.id));
        assert_eq!(by_title("ENG-2").await.assignee_id, None);
        let people = imports.people(&source).await.unwrap();
        let of = |id: &str| people.iter().find(|p| p.external_id == id).unwrap().clone();
        assert_eq!(
            (of("acc-dana").user_id, of("acc-dana").matched_by),
            (Some(dana.id), Some(MatchedBy::Email))
        );
        assert_eq!((of("acc-zed").user_id, of("acc-bob").user_id), (None, None));
        // The comments of the first import aren't news.
        let comments = tasks.tracker_comments(one.id).await.unwrap();
        assert_eq!((comments.len(), comments[0].author_name.as_str()), (1, "Bob"));
        assert!(commented.try_recv().is_err());

        // Mapping Zed to Dana assigns what follows Zed upstream, at once.
        imports
            .map_person(
                &project,
                &source,
                "acc-zed",
                PersonMapping::Hand(Some(dana.id)),
                "user:u",
            )
            .await
            .unwrap();
        assert_eq!(by_title("ENG-2").await.assignee_id, Some(dana.id));
        // Back to automatic: Zed matches nobody, so ENG-2 is nobody's again.
        let zed = imports
            .map_person(&project, &source, "acc-zed", PersonMapping::Auto, "user:u")
            .await
            .unwrap();
        assert_eq!((zed.user_id, zed.matched_by), (None, None));
        assert_eq!(by_title("ENG-2").await.assignee_id, None);
        imports
            .map_person(
                &project,
                &source,
                "acc-zed",
                PersonMapping::Hand(Some(dana.id)),
                "user:u",
            )
            .await
            .unwrap();

        // Edited here: the task keeps its own, with a note when upstream changes it too.
        tasks.assign(&one, Some(&me), "user:u").await.unwrap();
        let one = tasks.update(&one, Some("Mine"), None, None, "user:u").await.unwrap();
        let second = comment("2", "acc-bob", "And on start.", "2024-05-02T10:00:00.000+0000");
        let mut edited = first.clone();
        edited["body"] = serde_json::json!("Crashes here too, on Linux.");
        edited["updated"] = serde_json::json!("2024-05-02T09:00:00.000+0000");
        *upstream.lock().unwrap() = vec![
            full_issue(
                1,
                "One, renamed",
                Some(person("acc-yann", "Yann", None)),
                "2024-05-02T10:00:00.000+0000",
                vec![edited, second],
            ),
            full_issue(
                2,
                "Two",
                Some(person("acc-zed", "Zed", None)),
                "2024-05-01T10:00:00.000+0000",
                vec![],
            ),
        ];
        imports.sync(&project, &source).await.unwrap();
        let after = tasks.get(one.id).await.unwrap();
        assert_eq!((after.title.as_str(), after.assignee_id), ("Mine", Some(me.id)));
        let view = imports.upstream(&project, &after).await.unwrap().unwrap();
        let held: Vec<_> = view.held.iter().map(|h| (h.field, h.value.as_str())).collect();
        assert_eq!(
            held,
            [(SyncedField::Title, "One, renamed"), (SyncedField::Assignee, "")]
        );
        let notes: Vec<_> = tasks
            .events(one.id)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == TaskEventKind::Note)
            .map(|e| e.message)
            .collect();
        assert!(notes.contains(&"ENG-1's title changed upstream to “One, renamed”; kept yours.".to_owned()));
        assert!(notes.contains(
            &"ENG-1 was assigned to Yann upstream, who isn't one of the project's people; kept yours.".to_owned()
        ));
        // Comments: one edited, one new (news now), none gone.
        let (task, text) = commented.try_recv().unwrap();
        assert_eq!((task, text.as_str()), (one.id, "Bob on ENG-1:\nAnd on start."));
        let comments = tasks.tracker_comments(one.id).await.unwrap();
        assert_eq!(
            comments.iter().map(|c| c.body.as_str()).collect::<Vec<_>>(),
            ["Crashes here too, on Linux.", "And on start."]
        );

        // Take theirs for the title: it follows upstream again; keep mine for the assignee.
        imports
            .settle(&project, &after, SyncedField::Title, true, "user:u")
            .await
            .unwrap();
        let after = tasks.get(one.id).await.unwrap();
        imports
            .settle(&project, &after, SyncedField::Assignee, false, "user:u")
            .await
            .unwrap();
        let after = tasks.get(one.id).await.unwrap();
        assert_eq!((after.title.as_str(), after.assignee_id), ("One, renamed", Some(me.id)));
        assert!(
            imports
                .upstream(&project, &after)
                .await
                .unwrap()
                .unwrap()
                .held
                .is_empty()
        );
        // Unchanged since: nothing held again, no new notes.
        imports.sync(&project, &source).await.unwrap();
        let after = tasks.get(one.id).await.unwrap();
        assert!(
            imports
                .upstream(&project, &after)
                .await
                .unwrap()
                .unwrap()
                .held
                .is_empty()
        );
        assert!(commented.try_recv().is_err());
    }

    #[test]
    fn people_match_by_email_then_login_then_name() {
        use stithy_core::Username;
        let user = |name: &str, display: Option<&str>| User {
            id: UserId::new(),
            username: Username::parse(name).unwrap(),
            display_name: display.map(str::to_owned),
            is_admin: false,
            disabled: false,
            service: false,
            created_at: 0,
        };
        let (ann, bob, other_ann) = (
            user("ann", Some("Ann Lee")),
            user("bob", None),
            user("anna", Some("Ann Lee")),
        );
        let people = vec![
            (ann.clone(), Some("ann@acme.test".to_owned())),
            (bob.clone(), None),
            (other_ann.clone(), None),
        ];
        let p = |name: &str, login: Option<&str>, email: Option<&str>| ExternalPerson {
            id: "x".into(),
            name: name.into(),
            login: login.map(str::to_owned),
            email: email.map(str::to_owned),
        };
        assert_eq!(
            match_person(&p("?", Some("bob"), Some("ANN@acme.test")), &people),
            Some((ann.id, MatchedBy::Email))
        );
        assert_eq!(
            match_person(&p("?", Some("Bob"), None), &people),
            Some((bob.id, MatchedBy::Login))
        );
        assert_eq!(
            match_person(&p("bob", None, None), &people),
            Some((bob.id, MatchedBy::Name))
        );
        // Two people are called Ann Lee: neither.
        assert_eq!(match_person(&p("Ann Lee", None, None), &people), None);
        assert_eq!(match_person(&p("", None, Some("")), &people), None);
    }

    #[test]
    fn titles_and_labels_are_cleaned() {
        assert_eq!(clean_title("  ", "ENG-1"), "ENG-1");
        assert_eq!(clean_title(&"x".repeat(400), "K").len(), 300);
        assert_eq!(clean_labels(&s(&["a", "A", " ", "b"])), s(&["a", "b"]));
    }
}
