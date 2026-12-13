use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use stithy_core::{
    AccountIo, AgentSession, AgentSignal, AgentUsage, Event, HarnessAdapter, HarnessId, HarnessInfo, Key, Launch,
    LaunchAsset, LaunchKit, LaunchMode, LaunchRequest, ModeSwitch, ModelInfo, ModelUsage, Profile, ProfileId,
    ProfileSpec, Project, Relation, Runner, SandboxPaths, SessionId, SessionState, Subrun, SubrunId, TaskId,
    Transcript, TranscriptQuery, User, UserId, Worktree, now_unix,
};
use stithy_core::{
    AgentSpec, ChatImage, ImageData, ProjectId, SandboxPolicy, SessionExit, SessionKit, Unsandboxed, library,
};
use stithy_store::Store;
use tokio::sync::{broadcast, watch};

use super::{EventBus, ServiceError, ServiceResult};
use crate::auth;
use crate::runner::Runners;

mod conversation;

pub use conversation::PermissionPrompt;

/// How long a just-launched session may lack a terminal before the watchdog
/// considers it dead.
const LAUNCH_GRACE_SECS: i64 = 30;

/// How long a harness's model list is reused.
const MODELS_TTL: Duration = Duration::from_secs(600);

/// How long what was found of the harnesses is reused: finding them runs each
/// one (`--version`), which took seconds on every visit to the settings.
const HARNESSES_TTL: Duration = Duration::from_secs(60);

/// What was found of the harnesses, and when.
type CachedHarnesses = (Instant, Vec<HarnessInfo>);

/// A session changed state; consumed by the workflow engine.
#[derive(Debug, Clone)]
pub struct SessionTransition {
    pub session: AgentSession,
    pub from: SessionState,
}

/// Starts, observes and stops agent sessions.
#[derive(Clone)]
pub struct SessionManager {
    inner: Arc<Inner>,
}

/// What a session's harness waits on of its own, and the answer its extension takes.
type Waiting = (String, watch::Sender<Option<serde_json::Value>>);

struct Inner {
    store: Store,
    bus: EventBus,
    runners: Arc<Runners>,
    sandbox: Mutex<SandboxSettings>,
    /// Prices an admin set per model, over the built-in table.
    prices: Mutex<Vec<stithy_core::usage::ModelPrice>>,
    /// Whether agents may run, given what they spent.
    /// The harness plugins that run, for reading hooks and screens;
    /// launching is the runners' business.
    harness_plugins: crate::services::harnesses::Harnesses,
    /// Daemon API as seen from local processes, e.g. `http://127.0.0.1:7420/api`.
    api_base: String,
    transitions: broadcast::Sender<SessionTransition>,
    models: Mutex<HashMap<(Option<String>, HarnessId), CachedModels>>,
    /// Tests that play an agent's hooks start agents in their terminals.
    #[cfg(test)]
    terminals: std::sync::atomic::AtomicBool,
    harnesses: Mutex<HashMap<Option<String>, CachedHarnesses>>,
    /// The last few things each agent did ("Edit src/lib.rs"), newest last,
    /// for a glance at its work on the board. Kept in memory only.
    recent: Mutex<HashMap<SessionId, VecDeque<String>>>,
    /// Where each session's task was when its current turn began: the turn's
    /// tokens count there, though the turn may have moved the task on (a
    /// reviewer that approves). Kept in memory only.
    turn_places: Mutex<HashMap<SessionId, String>>,
    /// Held while applying a hook and while announcing a launched session, so
    /// an announcement never carries an older state than one already sent.
    updating: Mutex<HashMap<SessionId, Arc<tokio::sync::Mutex<()>>>>,
    /// The mode each session was last asked to switch to, for harnesses whose
    /// Stithy extension switches ([`ModeSwitch::Extension`]); it waits on this.
    wanted_modes: Mutex<HashMap<SessionId, watch::Sender<Option<String>>>>,
    /// Sessions whose harness waits on something of its own (omp's plan
    /// review), what, and the answer its extension takes
    /// once Stithy gives one: the choice and feedback.
    waits: Mutex<HashMap<SessionId, Waiting>>,
    /// When each running session's last hook arrived (unix seconds), as a sign
    /// of progress. Kept in memory only.
    progress: Mutex<HashMap<SessionId, i64>>,
    /// The context use and plan limits each session last reported.
    usage: Mutex<HashMap<SessionId, AgentUsage>>,
    /// When the daemon started: what it saw before is unknown.
    started_at: i64,
    /// Reconcile rounds so far: every [`EXIT_CHECK_EVERY`]th one reads screens for exits.
    rounds: std::sync::atomic::AtomicU64,
    /// Sessions without a terminal the daemon is connected to.
    conversations: conversation::Conversations,
}

/// Every how many reconcile rounds (3 s apart) the screens of running agents
/// are read for an exit: a capture each, so not every round.
const EXIT_CHECK_EVERY: u64 = 5;

/// How long Claude Code may take to turn a pasted image path into an image.
const IMAGE_PASTE_TIMEOUT: Duration = Duration::from_secs(5);

/// Steps remembered per session for `recent`.
const RECENT_STEPS: usize = 3;

/// A harness's model list and when it was fetched.
type CachedModels = (Instant, Arc<Vec<ModelInfo>>);

/// A conversation as the web UI shows it.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
pub struct Chat {
    /// Whether the transcript file was found.
    pub available: bool,
    pub items: Vec<stithy_core::ChatItem>,
    /// What a session without a terminal asks permission for, with the
    /// agent's options.
    pub permission: Option<PermissionPrompt>,
}

/// Pref (of the project's owner) limiting which models sessions may use.
pub const MODEL_POLICY_PREF: &str = "model_policy";

/// Pref (of the session's user): whether agents a usage limit stopped
/// continue on their own once it resets (`true`, the default) or wait.
pub const CONTINUE_AFTER_LIMIT_PREF: &str = "continue_after_limit";

/// When a usage limit's reset isn't known: try again after this long.
const LIMIT_RETRY_SECS: i64 = 15 * 60;
/// After the reset, to be sure it has happened.
const LIMIT_MARGIN_SECS: i64 = 60;
/// What a stopped agent is sent when its limit has reset.
const LIMIT_CONTINUE_PROMPT: &str = "Continue";

/// When an agent a usage limit stopped continues: the reset the harness
/// named; else, from the plan limits the session last reported, the latest
/// reset of those used up (or the soonest, when none shows used up: that one
/// may have filled since); else a retry a while later.
fn resume_after_limit(said: Option<i64>, limits: &[stithy_core::UsageLimit], now: i64) -> i64 {
    let future: Vec<_> = limits
        .iter()
        .filter_map(|l| l.resets_at.filter(|&r| r > now).map(|r| (l.used_percent, r)))
        .collect();
    let known = said.or_else(|| {
        let full = future.iter().filter(|(used, _)| *used >= 99.5).map(|&(_, r)| r).max();
        full.or_else(|| future.iter().map(|&(_, r)| r).min())
    });
    known.map_or(now + LIMIT_RETRY_SECS, |at| at + LIMIT_MARGIN_SECS)
}

/// One harness's entry in [`MODEL_POLICY_PREF`].
#[derive(Debug, Default, serde::Deserialize)]
struct ModelPolicy {
    /// Models sessions may use; empty allows any.
    #[serde(default)]
    allowed: Vec<String>,
    /// Used when a session doesn't ask for a model.
    #[serde(default)]
    default: Option<String>,
}

pub struct NewSession<'a> {
    pub project: &'a Project,
    pub worktree: &'a Worktree,
    pub harness: HarnessId,
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub title: Option<String>,
    pub task_id: Option<TaskId>,
    /// Set when another agent spawned this session through its Stithy tools.
    pub spawned_by: Option<SessionId>,
    pub system_prompt: Option<String>,
    /// A profile of the project's owner, by id or name.
    pub profile: Option<String>,
    /// The user the session runs for. When unknown (workflow automation): the
    /// user of the task's latest session, else the project's owner.
    pub user: Option<UserId>,
    /// Files sent along with the first prompt.
    pub attachments: Vec<Attachment>,
    /// The permission mode to start in (Claude Code), over the profile's.
    pub permission_mode: Option<String>,
    /// A library agent to run as. Its harness wins; its model, profile and
    /// mode apply where the request leaves them open.
    pub agent: Option<String>,
    /// Its part in the task's workflow, e.g. `builder` or `reviewer`.
    pub role: Option<String>,
    /// The plugin it develops, in the collection that is its project.
    pub plugin_id: Option<String>,
    /// Plugin tools its agent doesn't get, beside its library agent's (tool names or plugin ids).
    pub leave_out: Vec<String>,
    /// One of the person's runners to run on instead of their default.
    pub runner: Option<stithy_core::RunnerId>,
    /// Run in a terminal (or as a chat), where the harness has both;
    /// None: as the profile says, else a chat.
    pub terminal: Option<bool>,
}

/// The server's sandbox settings, and what every sandbox hides.
#[derive(Debug, Clone, Default)]
pub struct SandboxSettings {
    pub enabled: bool,
    pub required: bool,
    pub home_read: Vec<String>,
    pub home_write: Vec<String>,
    /// Stithy's data, the project roots.
    pub hide: Vec<PathBuf>,
}

/// A file sent along with a prompt, named as the agent will see it.
#[derive(Debug, Clone)]
pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
    /// Which models may read it: a task's file has one, a prompt's own upload is internal.
    pub label: stithy_core::Label,
}

/// The files a model may read, and a note on the ones held back, for the prompt.
pub fn readable_files(files: Vec<Attachment>, max: stithy_core::Label) -> (Vec<Attachment>, Option<String>) {
    let (kept, held): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| f.label <= max);
    let note = (!held.is_empty()).then(|| {
        let names: Vec<String> = held
            .iter()
            .map(|f| format!("{} ({})", f.name, f.label.as_str()))
            .collect();
        format!(
            "Held back, as your model may not read their label: {}. Ask the user if you need what is in them.",
            names.join(", ")
        )
    });
    (kept, note)
}

/// The prompt with the attached files listed below it, one path per line
/// (the pi extension finds the images there).
fn with_attachment_list(text: &str, paths: &[PathBuf]) -> String {
    if paths.is_empty() {
        return text.to_owned();
    }
    let list: Vec<String> = paths.iter().map(|p| format!("- {}", p.display())).collect();
    let list = format!("Attached files:\n{}", list.join("\n"));
    match text.trim_end() {
        "" => list,
        text => format!("{text}\n\n{list}"),
    }
}

/// Image markers on a Claude Code screen.
fn image_markers(screen: &str) -> usize {
    screen.matches("[Image #").count()
}

/// What a session's process is started with.
struct Start {
    mode: LaunchMode,
    cwd: PathBuf,
    prompt: Option<String>,
    model: Option<String>,
    system_prompt: Option<String>,
    profile: Option<ProfileSpec>,
    attachments: Vec<Attachment>,
    permission_mode: Option<String>,
    /// Plugin tools its agent doesn't get.
    tools_off: Vec<String>,
}

/// A chat's agent that speaks a protocol of its own runs behind `stithyd
/// acp-bridge` with its harness's translator, which goes to the account as
/// an asset.
struct Bridged {
    asset: Option<LaunchAsset>,
}

const BRIDGE_ASSET: &str = "chat-bridge.wasm";

fn bridged(
    adapter: &dyn HarnessAdapter,
    spec: &mut stithy_core::LaunchSpec,
    chat: bool,
    exe: &str,
    asset_dir: &std::path::Path,
) -> ServiceResult<Bridged> {
    use base64::Engine as _;
    let Some(config) = spec.bridge.take().filter(|_| chat) else {
        return Ok(Bridged { asset: None });
    };
    let component = adapter.bridge_component().ok_or_else(|| {
        ServiceError::Invalid(format!(
            "{} can't run as a chat here: its translator is missing",
            adapter.descriptor().name
        ))
    })?;
    let path = asset_dir.join(BRIDGE_ASSET);
    let mut argv = vec![
        exe.to_owned(),
        "acp-bridge".to_owned(),
        "--component".to_owned(),
        path.to_string_lossy().into_owned(),
        "--config".to_owned(),
        config,
        "--".to_owned(),
    ];
    argv.append(&mut spec.argv);
    spec.argv = argv;
    Ok(Bridged {
        asset: Some(LaunchAsset {
            name: BRIDGE_ASSET.to_owned(),
            content: base64::engine::general_purpose::STANDARD.encode(&component),
            binary: true,
            sha256: crate::services::plugins::sha256_hex(&component),
        }),
    })
}

impl SessionManager {
    pub fn new(
        store: Store,
        bus: EventBus,
        runners: Arc<Runners>,
        harness_plugins: crate::services::harnesses::Harnesses,
        api_base: String,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                bus,
                runners,
                sandbox: Mutex::new(SandboxSettings::default()),
                prices: Mutex::new(Vec::new()),
                harness_plugins,
                api_base,
                transitions: broadcast::channel(256).0,
                models: Mutex::new(HashMap::new()),
                harnesses: Mutex::new(HashMap::new()),
                recent: Mutex::new(HashMap::new()),
                turn_places: Mutex::new(HashMap::new()),
                updating: Mutex::new(HashMap::new()),
                wanted_modes: Mutex::new(HashMap::new()),
                waits: Mutex::new(HashMap::new()),
                progress: Mutex::new(HashMap::new()),
                usage: Mutex::new(HashMap::new()),
                started_at: now_unix(),
                rounds: std::sync::atomic::AtomicU64::new(0),
                conversations: Default::default(),
                #[cfg(test)]
                terminals: Default::default(),
            }),
        }
    }

    /// Agents start in their terminals unless asked otherwise: for tests that
    /// play their hooks, which a chat doesn't go by.
    #[cfg(test)]
    pub(crate) fn terminals_by_default(&self) {
        self.inner.terminals.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn terminal_by_default(&self) -> bool {
        #[cfg(test)]
        return self.inner.terminals.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(test))]
        false
    }

    pub fn subscribe_transitions(&self) -> broadcast::Receiver<SessionTransition> {
        self.inner.transitions.subscribe()
    }

    pub fn runners(&self) -> &Arc<Runners> {
        &self.inner.runners
    }

    /// The runner a session runs in.
    pub fn runner(&self, session: &AgentSession) -> Arc<dyn Runner> {
        self.inner.runners.get(session.run_as.as_deref())
    }

    /// The runner acting as the user, for their harness installation and
    /// settings: their default runner (one that refuses everything while
    /// they have none).
    pub fn runner_for(&self, user: &User) -> Arc<dyn Runner> {
        self.inner.runners.get(self.inner.runners.account_of(user).as_deref())
    }

    /// Where a workflow's or an automation's own command runs: on the
    /// runner of `author`, who wrote it, so nobody's command runs as
    /// somebody else.
    pub async fn command_runner(&self, author: Option<UserId>) -> ServiceResult<Arc<dyn Runner>> {
        let Some(author) = author else {
            return Err(ServiceError::Invalid(
                "nobody has saved it yet: a command runs on the runner of whoever wrote it, so save the \
                 workflow with it once"
                    .into(),
            ));
        };
        let user = self.inner.store.users().get(author).await?.ok_or_else(|| {
            ServiceError::Invalid(
                "whoever wrote it has no Stithy user any more; the next one to change it takes it over".into(),
            )
        })?;
        let account = self.run_as(&user)?;
        Ok(self.inner.runners.get(Some(&account)))
    }

    /// The runner the user's new sessions run on. Fails while they have
    /// none: Stithy runs agents only on runners.
    pub fn run_as(&self, user: &User) -> ServiceResult<String> {
        self.inner.runners.account_of(user).ok_or_else(|| {
            ServiceError::Invalid(format!(
                "{} has no runner to run agents on: connect a machine under Settings → Account → Runners",
                user.username
            ))
        })
    }

    /// Who a session's runner is for messages: "C's laptop".
    pub fn machine_name(&self, account: Option<&str>) -> String {
        match account.and_then(|a| self.inner.runners.describe(a)) {
            Some((name, _)) => name,
            None if account.is_some() => "a removed runner".into(),
            None => "no runner".into(),
        }
    }

    /// Typing into a session (terminal, prompts, resume, fork). Anyone who
    /// may see it may, also into an agent on another person's runner, which
    /// then acts as that person: the page says so before it lets one type.
    /// Not into another's plugin development session.
    pub fn may_type(&self, user: &User, session: &AgentSession) -> ServiceResult<()> {
        // A plugin's development session works in its person's own branch and working copy.
        if session.plugin_id.is_some() && session.user_id.is_some_and(|u| u != user.id) {
            return Err(ServiceError::Denied(
                "this development session works in its person's own copy of the plugin; only they can type into it: start your own"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Acting on an account (a task's terminal, a shell as that person):
    /// only its person may.
    pub fn may_act_as(&self, user: &User, account: Option<String>) -> ServiceResult<()> {
        match &account {
            Some(account) if self.inner.runners.owner(account) == Some(user.id) => Ok(()),
            _ => Err(ServiceError::Denied(format!(
                "the task's agents run on {}; only its person can open a terminal here",
                self.machine_name(account.as_deref())
            ))),
        }
    }

    /// [`Self::may_type`] for a user known by id.
    pub async fn may_type_by_id(&self, user: UserId, session: &AgentSession) -> ServiceResult<()> {
        let user = self
            .inner
            .store
            .users()
            .get(user)
            .await?
            .ok_or(ServiceError::NotFound)?;
        self.may_type(&user, session)
    }

    /// Sessions on a person's runner may only use that person's profiles:
    /// a profile's settings can run commands (hooks).
    async fn check_profile(&self, profile: Option<&Profile>, run_as: Option<&str>) -> ServiceResult<()> {
        let (Some(profile), Some(account)) = (profile, run_as) else {
            return Ok(());
        };
        if self.inner.runners.owner(account) == Some(profile.owner_id) {
            return Ok(());
        }
        Err(ServiceError::Invalid(format!(
            "the profile {:?} belongs to another user; sessions on {} can only use its person's profiles",
            profile.spec.name,
            self.machine_name(Some(account))
        )))
    }

    /// One of `owner`'s profiles, by id or by name.
    pub async fn profile(&self, owner: UserId, reference: &str) -> ServiceResult<Profile> {
        let reference = reference.trim();
        let by_id = match reference.parse::<ProfileId>() {
            Ok(id) => self.inner.store.profiles().get(id).await?,
            Err(_) => None,
        };
        let profile = match by_id {
            Some(p) => Some(p),
            None => self.inner.store.profiles().find_by_name(owner, reference).await?,
        };
        if let Some(p) = profile.filter(|p| p.owner_id == owner) {
            return Ok(p);
        }
        let names: Vec<_> = self
            .inner
            .store
            .profiles()
            .list_for_owner(owner)
            .await?
            .into_iter()
            .map(|p| p.spec.name)
            .collect();
        Err(ServiceError::Invalid(if names.is_empty() {
            format!("no profile named {reference:?}; there are no profiles (Settings → Agents → Profiles)")
        } else {
            format!("no profile named {reference:?}; profiles: {}", names.join(", "))
        }))
    }

    /// The profile a session was started with, if it still exists.
    async fn session_profile(&self, session: &AgentSession) -> ServiceResult<Option<Profile>> {
        Ok(match session.profile_id {
            Some(id) => self.inner.store.profiles().get(id).await?,
            None => None,
        })
    }

    /// What the session's harness answers its hook with, when Stithy has
    /// something to say about it: the agent may only read, or Stithy took over
    /// its questions (`asked`, what the agent reads instead). None: the hook
    /// goes on.
    pub async fn hook_reply(
        &self,
        session: &AgentSession,
        payload: &serde_json::Value,
        asked: Option<String>,
    ) -> Option<serde_json::Value> {
        let adapter = self.adapter(&session.harness).ok()?;
        if !adapter
            .descriptor()
            .capabilities
            .contains(&stithy_core::Capability::Hooks)
        {
            return None;
        }
        let read_only = self.kit(session).await.is_ok_and(|k| k.read_only);
        if !read_only && asked.is_none() {
            return None;
        }
        let hook = stithy_core::HookContext {
            payload: payload.clone(),
            read_only,
            asked,
        };
        adapter.hook_reply(&hook).await
    }

    /// The harnesses this server has.
    /// The harness an agent of `harness` starts in: `default` is the
    /// preferred one.
    pub fn resolve_harness(&self, harness: &HarnessId) -> ServiceResult<HarnessId> {
        if *harness != HarnessId::DEFAULT {
            return Ok(harness.clone());
        }
        self.catalog().preferred().ok_or_else(|| {
            ServiceError::Conflict("No harness plugin runs here: add one, or turn it on, in the marketplace".into())
        })
    }

    pub fn catalog(&self) -> &stithy_core::HarnessCatalog {
        self.inner.harness_plugins.catalog()
    }

    /// A harness by its id, or why not.
    pub fn harness(&self, id: &HarnessId) -> ServiceResult<stithy_core::HarnessDescriptor> {
        self.catalog().require(id).map_err(ServiceError::Invalid)
    }

    /// Whether the harness's agents have their own tool for asking the user
    /// ([`stithy_core::HarnessDescriptor::asks_natively`]).
    pub fn asks_natively(&self, harness: &HarnessId) -> bool {
        self.catalog().get(harness).is_some_and(|h| h.asks_natively)
    }

    /// A mode the harness knows.
    pub(super) fn check_permission_mode(&self, harness: &HarnessId, mode: &str) -> ServiceResult<()> {
        let harness = self.harness(harness)?;
        if !harness.accepts_mode(mode) {
            return Err(ServiceError::Invalid(format!("{} has no mode {mode}", harness.name)));
        }
        Ok(())
    }

    /// Reads the session's conversation with its harness's adapter, as its account.
    async fn read_transcript(&self, session: &AgentSession, query: &TranscriptQuery) -> ServiceResult<Transcript> {
        let adapter = self.adapter(&query.harness)?;
        let runner = self.runner(session);
        Ok(super::transcripts::read(adapter.as_ref(), runner.as_ref(), query).await)
    }

    /// The adapter of a harness that runs.
    #[cfg(test)]
    pub fn adapter_for(&self, harness: &HarnessId) -> ServiceResult<Arc<dyn HarnessAdapter>> {
        self.adapter(harness)
    }

    fn adapter(&self, harness: &HarnessId) -> ServiceResult<Arc<dyn HarnessAdapter>> {
        self.inner.harness_plugins.get(harness).ok_or_else(|| {
            ServiceError::Invalid(if self.inner.harness_plugins.all().is_empty() {
                "No harness is installed: add one, or turn one on, in the marketplace".into()
            } else {
                format!("The harness {harness} isn't installed or is off (Marketplace → Installed)")
            })
        })
    }

    /// The model a start with these choices will use, as [`Self::start`] picks
    /// it: a library agent's (its harness wins), else the request's, else the
    /// profile's, else the owner's default. For what the agent may read
    /// before it starts (knowledge and files go by where its model runs).
    pub async fn launch_model(
        &self,
        project: &Project,
        mut harness: HarnessId,
        mut model: Option<String>,
        mut profile: Option<String>,
        agent: Option<&str>,
    ) -> ServiceResult<Option<String>> {
        let open = |v: &Option<String>| v.as_deref().is_none_or(|v| v.trim().is_empty());
        if let Some(name) = agent.map(str::trim).filter(|a| !a.is_empty()) {
            let spec = self.library_agent(project.id, name).await?;
            if harness != spec.harness {
                model = None;
                profile = None;
            }
            harness = spec.harness;
            if open(&model) {
                model = spec.model;
            }
            if open(&profile) {
                profile = spec.profile;
            }
        }
        let profile = match profile.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(reference) => Some(self.profile(project.owner_id, reference).await?),
            None => None,
        };
        let wanted = model
            .filter(|m| !m.trim().is_empty())
            .or_else(|| profile.and_then(|p| p.spec.model));
        self.resolve_model(project.owner_id, harness, wanted).await
    }

    /// The model to launch with: the requested one, else the owner's default
    /// for the harness. Refuses models outside the owner's allowed list, so
    /// agents spawning sessions are held to it as well.
    async fn resolve_model(
        &self,
        owner: UserId,
        harness: HarnessId,
        wanted: Option<String>,
    ) -> ServiceResult<Option<String>> {
        let mut policies: HashMap<HarnessId, ModelPolicy> =
            match self.inner.store.prefs().get(owner, MODEL_POLICY_PREF).await? {
                Some(json) => serde_json::from_str(&json).unwrap_or_default(),
                None => HashMap::new(),
            };
        let policy = policies.remove(&harness).unwrap_or_default();
        let model = wanted
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty())
            .or(policy.default)
            .or_else(|| policy.allowed.first().cloned());
        if let Some(m) = &model
            && !policy.allowed.is_empty()
            && !policy.allowed.contains(m)
        {
            return Err(ServiceError::Invalid(format!(
                "model {m:?} is not allowed for {harness} (Settings → Agents → Models); allowed: {}",
                policy.allowed.join(", ")
            )));
        }
        Ok(model)
    }

    /// The harnesses as installed for the user's account. Once found, the
    /// answer comes from what was found last; when that is older than
    /// [`HARNESSES_TTL`], they are looked for again in the background, for the
    /// next visit (the settings waited seconds for it otherwise).
    pub async fn harnesses(&self, user: &User) -> Vec<HarnessInfo> {
        let key = self.inner.runners.account_of(user);
        let cached = self.inner.harnesses.lock().unwrap().get(&key).cloned();
        // Plugins added or removed since: looked for anew.
        let current: Vec<HarnessId> = self.catalog().all().into_iter().map(|d| d.id).collect();
        let cached = cached.filter(|(_, infos)| infos.iter().map(|i| &i.harness).eq(current.iter()));
        if let Some((at, infos)) = cached {
            if at.elapsed() >= HARNESSES_TTL {
                // Marked fresh now, so one refresh runs at a time.
                self.inner
                    .harnesses
                    .lock()
                    .unwrap()
                    .insert(key.clone(), (Instant::now(), infos.clone()));
                let this = self.clone();
                let user = user.clone();
                tokio::spawn(async move {
                    this.find_harnesses(&user).await;
                });
            }
            return infos;
        }
        self.find_harnesses(user).await
    }

    /// Looks for the harnesses (each one runs its program) and keeps what it found.
    async fn find_harnesses(&self, user: &User) -> Vec<HarnessInfo> {
        let key = self.inner.runners.account_of(user);
        let runner = self.runner_for(user);
        // All at once: each one runs its program.
        let io: &dyn AccountIo = runner.as_ref();
        let mut infos = futures::future::join_all(
            self.inner
                .harness_plugins
                .all()
                .iter()
                .map(|adapter| async move { adapter.info(io).await }),
        )
        .await;
        // In the catalog's order: those that come with Stithy first.
        let order: Vec<HarnessId> = self.catalog().all().into_iter().map(|d| d.id).collect();
        infos.sort_by_key(|i| order.iter().position(|id| *id == i.harness).unwrap_or(usize::MAX));
        self.inner
            .harnesses
            .lock()
            .unwrap()
            .insert(key, (Instant::now(), infos.clone()));
        infos
    }

    /// Models of a harness for the model picker (cached per account; listing
    /// may run the harness).
    pub async fn models(&self, user: &User, harness: HarnessId) -> ServiceResult<Arc<Vec<ModelInfo>>> {
        self.adapter(&harness)?;
        let key = (self.inner.runners.account_of(user), harness.clone());
        if let Some((at, models)) = self.inner.models.lock().unwrap().get(&key)
            && at.elapsed() < MODELS_TTL
        {
            return Ok(models.clone());
        }
        let runner = self.runner_for(user);
        let mut models = self.adapter(&harness)?.models(runner.as_ref()).await;
        if self.acp_only(&harness) && self.inner.harness_plugins.first_ask(&harness) {
            self.ask_agent(user, &harness).await;
        }
        // An ACP agent's own list, once it said it.
        let learned = self.inner.harness_plugins.learned_models(&harness);
        if !learned.is_empty()
            && self
                .catalog()
                .get(&harness)
                .is_some_and(|h| h.transport == stithy_core::Transport::Acp)
        {
            models = learned;
        }
        let models = Arc::new(models);
        self.inner
            .models
            .lock()
            .unwrap()
            .insert(key, (Instant::now(), models.clone()));
        Ok(models)
    }

    /// Where to look for the session's conversation.
    async fn transcript_query(
        &self,
        session: &AgentSession,
        agent_id: Option<&str>,
        model_only: bool,
    ) -> ServiceResult<Option<TranscriptQuery>> {
        let reported = self.inner.store.sessions().transcript_path(session.id).await?;
        if reported.is_none() && session.harness_session_id.is_none() {
            return Ok(None);
        }
        let Some(worktree) = self.inner.store.worktrees().get(session.worktree_id).await? else {
            return Ok(None);
        };
        Ok(Some(TranscriptQuery {
            harness: session.harness.clone(),
            reported: reported.map(PathBuf::from),
            // Where the agent worked: on a person's runner, its checkout.
            cwd: self.runner(session).local_path(&worktree.path),
            conversation: session.harness_session_id.clone(),
            agent_id: agent_id.map(str::to_owned),
            model_only,
            image: None,
            usage_only: false,
        }))
    }

    /// The session's conversation, or one of its sub-agents' (`agent_id`).
    pub async fn chat(&self, session: &AgentSession, agent_id: Option<&str>) -> ServiceResult<Chat> {
        if session.chat {
            let (items, permission) = self.conversation_chat(session.id).await?;
            return Ok(Chat {
                available: true,
                items,
                permission,
            });
        }
        let Some(query) = self.transcript_query(session, agent_id, false).await? else {
            return Ok(Chat {
                available: false,
                items: Vec::new(),
                permission: None,
            });
        };
        let transcript = self.read_transcript(session, &query).await?;
        if let Some(model) = &transcript.model {
            self.note_model(session.id, model).await?;
        }
        Ok(Chat {
            available: transcript.available,
            items: transcript.items,
            permission: None,
        })
    }

    /// Keeps what an ACP agent said it offers as its harness's modes and
    /// models, for the pickers before its next session.
    pub(crate) async fn learn_harness(&self, id: SessionId, learned: stithy_core::LearnedHarness) {
        if let Ok(session) = self.get(id).await {
            self.keep_learned(&session.harness, learned).await;
        }
    }

    async fn keep_learned(&self, harness: &HarnessId, learned: stithy_core::LearnedHarness) {
        if !self.inner.harness_plugins.learn(harness, learned.clone()) {
            return;
        }
        self.inner.models.lock().unwrap().retain(|(_, h), _| h != harness);
        if let Err(e) = self
            .inner
            .store
            .harness_learned()
            .put(harness, &learned, now_unix())
            .await
        {
            tracing::warn!(error = %e, "keeping what the agent offers failed");
        }
    }

    /// Asks an ACP agent what it offers before its first session: started as
    /// the account's harnesses are, it is told `initialize` and
    /// `session/new` (no prompt), and stopped once it answered.
    async fn ask_agent(&self, user: &User, harness: &HarnessId) {
        const NEW: &str = "stithy-asks-what-it-offers";
        let Ok(adapter) = self.adapter(harness) else {
            return;
        };
        let runner = self.runner_for(user);
        let io: &dyn AccountIo = runner.as_ref();
        // A path is used as it is (the runner looks up only names on its PATH).
        let named = &adapter.descriptor().program;
        let found = if named.contains('/') {
            Some(PathBuf::from(named))
        } else {
            io.find_program(named).await
        };
        let Some(program) = found else {
            tracing::info!(%harness, "asking the agent what it offers: its program isn't there");
            return;
        };
        let home = io.env().await.get("HOME").cloned().unwrap_or_else(|| "/tmp".into());
        let request = LaunchRequest {
            chat: true,
            program: program.to_string_lossy().into_owned(),
            stithy_exe: String::new(),
            asset_dir: PathBuf::new(),
            mode: LaunchMode::New { session_id: None },
            cwd: PathBuf::from(&home),
            prompt: None,
            model: None,
            hook_command: Vec::new(),
            mcp_command: None,
            system_prompt: None,
            profile: None,
            attachments_dir: None,
            permission_mode: None,
            kit: LaunchKit::default(),
        };
        let spec = adapter.launch(io, &request).await;
        let Some((first, args)) = spec.argv.split_first() else {
            return;
        };
        let line = |id: &str, name: &str, params: serde_json::Value| {
            stithy_core::acp::Message::Request {
                id: id.into(),
                method: name.into(),
                params,
            }
            .to_line()
        };
        let input = format!(
            "{}\n{}\n",
            line(
                "stithy-init",
                stithy_core::acp::method::INITIALIZE,
                stithy_core::acp::initialize_params()
            ),
            line(
                NEW,
                stithy_core::acp::method::SESSION_NEW,
                serde_json::json!({"cwd": home, "mcpServers": []})
            ),
        );
        let run = stithy_core::ProgramRun {
            program: PathBuf::from(first),
            args: args.to_vec(),
            env: spec.env,
            timeout_secs: 30,
            input: Some(input),
            until: Some(format!("\"{NEW}\"")),
        };
        let out = match io.run_program(&run).await {
            Ok(out) => out,
            Err(e) => {
                tracing::info!(%harness, error = %e, "asking the agent what it offers failed");
                return;
            }
        };
        let answer = out
            .stdout
            .lines()
            .filter_map(stithy_core::acp::Message::parse)
            .find_map(|m| match m {
                stithy_core::acp::Message::Response { id, result: Ok(v) } if id == NEW => {
                    serde_json::from_value::<stithy_core::acp::SessionResponse>(v).ok()
                }
                _ => None,
            });
        match answer.as_ref().and_then(stithy_core::LearnedHarness::from_answer) {
            Some(learned) => self.keep_learned(harness, learned).await,
            None => tracing::info!(%harness, code = ?out.code, "the agent didn't say what it offers"),
        }
    }

    /// Records the model the transcript names, telling the UI when it changed.
    async fn note_model(&self, id: SessionId, model: &str) -> ServiceResult<()> {
        if self.inner.store.sessions().set_model(id, model).await? {
            self.publish(&self.get(id).await?);
        }
        Ok(())
    }

    /// Where the task is now, as usage is kept (`state` or `state:stage`).
    async fn place_now(&self, task: TaskId) -> ServiceResult<Option<String>> {
        Ok(self
            .inner
            .store
            .tasks()
            .get(task)
            .await?
            .map(|t| stithy_core::place_key(&t.state, t.stage.as_deref())))
    }

    /// Notes where the session's task is as a turn begins.
    async fn begin_turn(&self, id: SessionId, task: TaskId) -> ServiceResult<()> {
        if let Some(place) = self.place_now(task).await? {
            self.inner.turn_places.lock().expect("turn places").insert(id, place);
        }
        Ok(())
    }

    fn turn_place(&self, id: SessionId) -> Option<String> {
        self.inner.turn_places.lock().expect("turn places").get(&id).cloned()
    }

    /// Reads the model and the tokens used from the session's transcript
    /// (after a turn, and when it ends).
    async fn refresh_from_transcript(&self, session: &AgentSession) -> ServiceResult<()> {
        let Some(mut query) = self.transcript_query(session, None, true).await? else {
            return Ok(());
        };
        query.usage_only = true;
        let transcript = self.read_transcript(session, &query).await?;
        if let Some(model) = &transcript.model {
            self.note_model(session.id, model).await?;
        }
        if transcript.available {
            self.record_usage(session, &transcript.usage).await?;
        }
        Ok(())
    }

    /// Records what the transcript's usage adds to what was seen before, at
    /// the place the session's task was in when the turn began (else now).
    async fn record_usage(&self, session: &AgentSession, now: &[ModelUsage]) -> ServiceResult<()> {
        let store = &self.inner.store;
        let prices = self.prices();
        let now = &stithy_core::usage::repriced(&prices, now);
        let before = store.sessions().usage(session.id).await?;
        if before == *now {
            return Ok(());
        }
        // What's added is priced from its own tokens, so a price changed
        // since the last read doesn't count the earlier tokens again.
        let added = stithy_core::usage::repriced(&prices, &stithy_core::usage::since(now, &before));
        let began = self.turn_place(session.id);
        let place = match session.task_id {
            Some(_) if began.is_some() => began,
            Some(task) => self.place_now(task).await?,
            None => None,
        };
        let at = now_unix();
        for m in &added {
            let row = stithy_store::UsageRow {
                project_id: session.project_id,
                task_id: session.task_id,
                session_id: session.id,
                user_id: session.user_id,
                place: place.clone(),
                model: m.model.clone(),
                usage: m.usage,
                at,
            };
            store.usage().add(&row).await?;
        }
        store.sessions().set_usage(session.id, now).await?;
        if !added.is_empty() {
            self.publish(&self.get(session.id).await?);
            self.inner.bus.publish(Event::UsageRecorded {
                project_id: session.project_id,
                task_id: session.task_id,
                session_id: session.id,
            });
        }
        Ok(())
    }

    pub async fn get(&self, id: SessionId) -> ServiceResult<AgentSession> {
        self.inner.store.sessions().get(id).await?.ok_or(ServiceError::NotFound)
    }

    pub async fn list(&self, project: &Project) -> ServiceResult<(Vec<AgentSession>, Vec<Subrun>)> {
        let sessions = self.inner.store.sessions().list_for_project(project.id).await?;
        let subruns = self.inner.store.sessions().subruns_for_project(project.id).await?;
        Ok((sessions, subruns))
    }

    pub async fn attach_command(&self, session: &AgentSession) -> String {
        self.runner(session).host().attach_command(&session.terminal).await
    }

    /// The user and account a new session runs for.
    async fn session_owner(&self, req: &NewSession<'_>) -> ServiceResult<(UserId, Option<String>)> {
        if let Some(parent) = req.spawned_by {
            // A spawned helper works for its parent, in the same account.
            let parent = self.get(parent).await?;
            return Ok((parent.user_id.unwrap_or(req.project.owner_id), parent.run_as));
        }
        let user_id = match req.user {
            Some(id) => id,
            None => self.task_user(req.task_id).await?.unwrap_or(req.project.owner_id),
        };
        let user = self
            .inner
            .store
            .users()
            .get(user_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        if let Some(runner) = req.runner {
            let account = runner.to_string();
            if self.inner.runners.owner(&account) != Some(user_id) {
                return Err(ServiceError::Invalid(format!(
                    "that runner isn't one of {}'s",
                    user.username
                )));
            }
            return Ok((user_id, Some(account)));
        }
        Ok((user_id, Some(self.run_as(&user)?)))
    }

    /// The user behind a workflow actor (`user:<name>`), if it is one.
    pub async fn actor_user(&self, actor: &str) -> ServiceResult<Option<UserId>> {
        let Some(name) = actor.strip_prefix("user:") else {
            return Ok(None);
        };
        let Ok(name) = stithy_core::Username::parse(name) else {
            return Ok(None);
        };
        Ok(self
            .inner
            .store
            .users()
            .find_by_username(&name)
            .await?
            .map(|u| u.user.id))
    }

    /// The runner acting for a task's user (the one of its latest session,
    /// else the project's owner): for pushing as them, with their credentials.
    pub async fn task_runner(&self, task: TaskId, owner: UserId) -> ServiceResult<Arc<dyn Runner>> {
        let account = self.task_account(task, owner).await?;
        Ok(self.inner.runners.get(account.as_deref()))
    }

    /// The account of [`Self::task_runner`]: `None` while that person has
    /// no runner.
    pub async fn task_account(&self, task: TaskId, owner: UserId) -> ServiceResult<Option<String>> {
        let user_id = self.task_user(Some(task)).await?.unwrap_or(owner);
        let user = self
            .inner
            .store
            .users()
            .get(user_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        Ok(self.inner.runners.account_of(&user))
    }

    async fn task_user(&self, task: Option<TaskId>) -> ServiceResult<Option<UserId>> {
        let Some(task) = task else { return Ok(None) };
        Ok(self
            .inner
            .store
            .sessions()
            .list_for_task(task)
            .await?
            .into_iter()
            .find_map(|s| s.user_id))
    }

    pub async fn start(&self, mut req: NewSession<'_>) -> ServiceResult<AgentSession> {
        let agent = req.agent.take().map(|a| a.trim().to_owned()).filter(|a| !a.is_empty());
        let mut tools_off = std::mem::take(&mut req.leave_out);
        req.harness = self.resolve_harness(&req.harness)?;
        if let Some(name) = &agent {
            let mut spec = self.library_agent(req.project.id, name).await?;
            spec.harness = self.resolve_harness(&spec.harness)?;
            tools_off.extend(spec.leave_out.iter().cloned());
            let open = |v: &Option<String>| v.as_deref().is_none_or(|v| v.trim().is_empty());
            if req.harness != spec.harness {
                // The caller's model and profile were for the other harness.
                req.model = None;
                req.profile = None;
                req.permission_mode = None;
            }
            req.harness = spec.harness;
            if open(&req.model) {
                req.model = spec.model;
            }
            if open(&req.profile) {
                req.profile = spec.profile;
            }
            if open(&req.permission_mode) {
                req.permission_mode = spec.mode;
            }
        }
        self.adapter(&req.harness)?;
        let profile = match req.profile.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(reference) => Some(self.profile(req.project.owner_id, reference).await?),
            None => None,
        };
        if let Some(p) = &profile
            && p.spec.harness != req.harness
        {
            return Err(ServiceError::Invalid(format!(
                "the profile {:?} is for {}, not {}",
                p.spec.name, p.spec.harness, req.harness
            )));
        }
        let (user_id, run_as) = self.session_owner(&req).await?;
        self.check_usage(req.project.id, req.task_id, Some(user_id)).await?;
        self.check_profile(profile.as_ref(), run_as.as_deref()).await?;
        let permission_mode = req.permission_mode.as_deref().map(str::trim).filter(|m| !m.is_empty());
        if let Some(mode) = permission_mode {
            self.check_permission_mode(&req.harness, mode)?;
        }
        let permission_mode = permission_mode
            .map(str::to_owned)
            .or_else(|| profile.as_ref().and_then(|p| p.spec.permission_mode.clone()));
        // An explicitly chosen model beats the profile's; model limits apply to both.
        let wanted = req
            .model
            .filter(|m| !m.trim().is_empty())
            .or_else(|| profile.as_ref().and_then(|p| p.spec.model.clone()));
        let model = self
            .resolve_model(req.project.owner_id, req.harness.clone(), wanted)
            .await?;
        let now = now_unix();
        let id = SessionId::new();
        let title = req
            .title
            .filter(|t| !t.trim().is_empty())
            .or_else(|| req.prompt.as_deref().map(title_from_prompt))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("{} session", capitalize(req.harness.as_str())));
        // A chat unless the terminal is asked for, where the harness has both.
        let chat = self.catalog().get(&req.harness).is_some_and(|h| {
            h.runs_as_chat(
                req.terminal
                    .unwrap_or_else(|| self.terminal_by_default() || profile.as_ref().is_some_and(|p| p.spec.terminal)),
            )
        });
        let session = AgentSession {
            chat,
            id,
            project_id: req.project.id,
            worktree_id: req.worktree.id,
            task_id: req.task_id,
            harness: req.harness,
            model: model.clone(),
            profile_id: profile.as_ref().map(|p| p.id),
            user_id: Some(user_id),
            run_as,
            harness_session_id: None,
            parent_id: req.spawned_by,
            relation: if req.spawned_by.is_some() {
                Relation::Spawned
            } else {
                Relation::Root
            },
            title,
            state: SessionState::Starting,
            number: 0,
            terminal: terminal_name(id),
            activity: None,
            permission_mode: permission_mode.clone(),
            quiet_since: None,
            resume_at: None,
            agent,
            role: req.role.take().map(|r| r.trim().to_owned()).filter(|r| !r.is_empty()),
            plugin_id: req.plugin_id.take(),
            sandboxed: false,
            unsandboxed: None,
            started_by: None,
            exit: None,
            spent: None,
            created_at: now,
            updated_at: now,
        };
        let start = Start {
            mode: LaunchMode::New {
                session_id: Some(uuid_string()),
            },
            cwd: req.worktree.path.clone(),
            prompt: req.prompt,
            model,
            system_prompt: req.system_prompt,
            profile: profile.map(|p| p.spec),
            attachments: req.attachments,
            permission_mode,
            tools_off,
        };
        self.create_and_launch(session, start).await
    }

    /// Forks a session's conversation into a new session (optionally in another
    /// worktree). The fork runs in the parent's account, where its conversation is.
    pub async fn fork(
        &self,
        parent: &AgentSession,
        worktree: &Worktree,
        prompt: Option<String>,
        system_prompt: Option<String>,
        user: Option<UserId>,
    ) -> ServiceResult<AgentSession> {
        let from = parent
            .harness_session_id
            .clone()
            .ok_or_else(|| ServiceError::Invalid("the session has not reported its conversation id yet".into()))?;
        self.adapter(&parent.harness)?;
        let project = self
            .inner
            .store
            .projects()
            .get(parent.project_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        // A fork continues with the parent's model, where that is still allowed.
        let model = match self
            .resolve_model(project.owner_id, parent.harness.clone(), parent.model.clone())
            .await
        {
            Ok(model) => model,
            Err(_) => {
                self.resolve_model(project.owner_id, parent.harness.clone(), None)
                    .await?
            }
        };
        let profile = self.session_profile(parent).await?;
        self.check_profile(profile.as_ref(), parent.run_as.as_deref()).await?;
        let now = now_unix();
        let id = SessionId::new();
        let session = AgentSession {
            chat: parent.chat,
            id,
            project_id: parent.project_id,
            worktree_id: worktree.id,
            task_id: parent.task_id,
            harness: parent.harness.clone(),
            model: model.clone(),
            profile_id: profile.as_ref().map(|p| p.id),
            user_id: user.or(parent.user_id),
            run_as: parent.run_as.clone(),
            harness_session_id: None,
            parent_id: Some(parent.id),
            relation: Relation::Fork,
            title: format!("{} (fork)", parent.title),
            state: SessionState::Starting,
            number: 0,
            terminal: terminal_name(id),
            activity: None,
            permission_mode: parent.permission_mode.clone(),
            quiet_since: None,
            resume_at: None,
            agent: parent.agent.clone(),
            role: parent.role.clone(),
            plugin_id: parent.plugin_id.clone(),
            sandboxed: false,
            unsandboxed: None,
            started_by: None,
            exit: None,
            spent: None,
            created_at: now,
            updated_at: now,
        };
        let start = Start {
            mode: LaunchMode::Fork {
                from,
                new_session_id: Some(uuid_string()),
            },
            cwd: worktree.path.clone(),
            prompt,
            model,
            system_prompt,
            profile: profile.map(|p| p.spec),
            attachments: Vec::new(),
            permission_mode: parent.permission_mode.clone(),
            // A fork does without what its parent did without.
            tools_off: self.inner.store.sessions().tools_off(parent.id).await?,
        };
        // The fork's transcript starts with a copy of the parent's: what the
        // parent used so far is not the fork's.
        if let Err(e) = self.refresh_from_transcript(parent).await {
            tracing::debug!(session = %parent.id, error = %e, "reading the parent's usage before a fork failed");
        }
        let baseline = self.inner.store.sessions().usage(parent.id).await?;
        let session = self.create_and_launch(session, start).await?;
        if !baseline.is_empty() {
            self.inner
                .store
                .sessions()
                .set_usage_base(session.id, &baseline)
                .await?;
        }
        Ok(session)
    }

    async fn create_and_launch(&self, mut session: AgentSession, mut start: Start) -> ServiceResult<AgentSession> {
        // Ids the harness takes from its command line are known up front.
        let predicted = self
            .adapter(&session.harness)?
            .launch(
                &NoAccount,
                &LaunchRequest {
                    chat: session.chat,
                    program: String::new(),
                    stithy_exe: String::new(),
                    asset_dir: PathBuf::new(),
                    mode: start.mode.clone(),
                    cwd: start.cwd.clone(),
                    prompt: None,
                    model: None,
                    hook_command: Vec::new(),
                    mcp_command: None,
                    system_prompt: None,
                    profile: None,
                    attachments_dir: None,
                    permission_mode: None,
                    kit: Default::default(),
                },
            )
            .await;
        session.harness_session_id = predicted.harness_session_id;
        let token = auth::random_token();
        let session = self.inner.store.sessions().create(&session, &token).await?;
        if !start.tools_off.is_empty() {
            self.inner
                .store
                .sessions()
                .set_tools_off(session.id, &start.tools_off)
                .await?;
        }
        let launched = async {
            // Harnesses read the first prompt's files themselves: listed.
            let paths = self
                .put_attachments(&session, &std::mem::take(&mut start.attachments))
                .await?;
            if !paths.is_empty() {
                start.prompt = Some(with_attachment_list(start.prompt.as_deref().unwrap_or(""), &paths));
            }
            self.launch(&session, &token, start).await
        };
        if let Err(e) = launched.await {
            self.inner.store.sessions().delete(session.id).await?;
            self.forget_attachments(&session).await;
            return Err(e);
        }
        self.publish_launched(session.id).await
    }

    /// Announces a session that just launched. Its hooks may already have
    /// reported (and announced) newer states than the one it was created with.
    async fn publish_launched(&self, id: SessionId) -> ServiceResult<AgentSession> {
        let lock = self.update_lock(id);
        let _updating = lock.lock().await;
        let session = self.get(id).await?;
        self.publish(&session);
        Ok(session)
    }

    fn wanted_mode(&self, id: SessionId) -> watch::Sender<Option<String>> {
        self.inner
            .wanted_modes
            .lock()
            .expect("lock")
            .entry(id)
            .or_insert_with(|| watch::channel(None).0)
            .clone()
    }

    /// What the session's harness waits on of its own (omp's plan review), if anything.
    pub fn waits_on(&self, id: SessionId) -> Option<String> {
        self.inner
            .waits
            .lock()
            .expect("lock")
            .get(&id)
            .map(|(on, _)| on.clone())
    }

    /// Hands a follow-up to an agent whose harness waits on something of its
    /// own, as the harness says (`text`: none when a workflow carries on).
    /// False when it isn't waiting or the harness types it as ever.
    pub async fn follow_up(&self, session: &AgentSession, text: Option<&str>) -> bool {
        let Some(on) = self.waits_on(session.id) else {
            return false;
        };
        let Ok(adapter) = self.adapter(&session.harness) else {
            return false;
        };
        let Some(answer) = adapter.follow_up(&on, text).await else {
            return false;
        };
        match self.inner.waits.lock().expect("lock").get(&session.id) {
            Some((_, tx)) => {
                tx.send_replace(Some(answer));
                true
            }
            None => false,
        }
    }

    /// Waits for the answer to what the session's harness waits on, for at most `timeout`.
    pub async fn answer(&self, id: SessionId, timeout: Duration) -> Option<serde_json::Value> {
        let answer = self.inner.waits.lock().expect("lock").get(&id)?.1.clone();
        let mut rx = answer.subscribe();
        tokio::time::timeout(timeout, rx.wait_for(Option::is_some))
            .await
            .ok()?
            .ok()?
            .clone()
    }

    pub(crate) fn set_waits(&self, id: SessionId, on: Option<String>) {
        let mut waits = self.inner.waits.lock().expect("lock");
        match on {
            Some(on) => {
                waits.insert(id, (on, watch::channel(None).0));
            }
            None => {
                waits.remove(&id);
            }
        }
    }

    /// Waits until the session is asked to switch away from `current`, for at
    /// most `timeout`; the mode to switch to.
    pub async fn mode_request(&self, id: SessionId, current: &str, timeout: Duration) -> Option<String> {
        let mut wanted = self.wanted_mode(id).subscribe();
        let request = wanted.wait_for(|m| m.as_deref().is_some_and(|m| m != current));
        tokio::time::timeout(timeout, request).await.ok()?.ok()?.clone()
    }

    fn update_lock(&self, id: SessionId) -> Arc<tokio::sync::Mutex<()>> {
        self.inner.updating.lock().expect("lock").entry(id).or_default().clone()
    }

    /// Starts the session's process in its runner.
    async fn launch(&self, session: &AgentSession, token: &str, mut start: Start) -> ServiceResult<()> {
        let project = self.inner.store.projects().get(session.project_id).await?;
        let label = format!(
            "{}#{}\t{}\t{}",
            project.map_or_else(|| "?".into(), |p| p.name),
            session.number,
            session.harness,
            session.title
        );
        let kit = self.kit(session).await?;
        let (sandbox, unsandboxed) = self.sandbox_policy(session, &kit).await?;
        let mut library = kit.instructions.clone();
        if kit.read_only {
            let note = "Your access is read-only: Stithy blocks changes to files and shell commands that write. \
                        Report what should change instead.";
            library = Some(match library {
                Some(text) => format!("{note}\n\n{text}"),
                None => note.to_owned(),
            });
        }
        let system_prompt = match (start.system_prompt, library) {
            (Some(task), Some(library)) => Some(format!("{task}\n\n{library}")),
            (task, library) => task.or(library),
        };
        let runner = self.runner(session);
        let io: &dyn AccountIo = runner.as_ref();
        let adapter = self.adapter(&session.harness)?;
        let setup = runner.setup().await?;
        let program = &adapter.descriptor().program;
        if let Some(fence) = adapter.fence()
            && !fence.allows_program(program)
        {
            return Err(ServiceError::Invalid(format!(
                "{} may not run {program}: allow it on its page in the marketplace",
                adapter.descriptor().name
            )));
        }
        let program = io
            .find_program(program)
            .await
            .map_or_else(|| program.clone(), |p| p.to_string_lossy().into_owned());
        // An ACP agent gets its prompts (and the instructions before them) in
        // its conversation, not on its command line.
        let conversation = session.chat;
        let mut opening = conversation.then(|| conversation::Beginning {
            cwd: String::new(),
            mcp: Vec::new(),
            load: match &start.mode {
                LaunchMode::Resume { harness_session_id } => Some(harness_session_id.clone()),
                _ => None,
            },
            fork: match &start.mode {
                LaunchMode::Fork { from, .. } => Some(from.clone()),
                _ => None,
            },
            prompt: start.prompt.take(),
            preamble: system_prompt.clone(),
            mode: start.permission_mode.clone(),
            model: start.model.clone(),
            thinking: start.profile.as_ref().and_then(|p| p.thinking.clone()),
        });
        let system_prompt = if conversation { None } else { system_prompt };
        let request = LaunchRequest {
            chat: session.chat,
            program,
            stithy_exe: setup.exe.clone(),
            asset_dir: setup.harness_assets(&session.harness),
            mode: start.mode,
            cwd: start.cwd.clone(),
            prompt: start.prompt,
            model: start.model,
            hook_command: vec![setup.exe.clone(), "hook".into()],
            mcp_command: Some(vec![setup.exe.clone(), "mcp".into()]),
            system_prompt,
            profile: start.profile,
            attachments_dir: setup.attachments_dir(session.id),
            permission_mode: start.permission_mode,
            kit: LaunchKit {
                read_only: kit.read_only,
            },
        };
        let mut spec = adapter.launch(io, &request).await;
        let bridge = bridged(
            adapter.as_ref(),
            &mut spec,
            session.chat,
            &setup.exe,
            &request.asset_dir,
        )?;
        let harness_paths = if sandbox.enabled {
            adapter.sandbox_paths(io).await
        } else {
            SandboxPaths::default()
        };
        let launch = Launch {
            terminal: session.terminal.clone(),
            harness: session.harness.clone(),
            cwd: start.cwd,
            session_id: session.id,
            api_base: self.inner.api_base.clone(),
            token: token.to_owned(),
            label,
            argv: spec.argv,
            env: spec.env,
            harness_paths,
            assets: adapter
                .assets()
                .iter()
                .map(|a| LaunchAsset {
                    name: a.name.to_owned(),
                    content: a.content.to_owned(),
                    binary: false,
                    sha256: crate::services::plugins::sha256_hex(a.content.as_bytes()),
                })
                .chain(bridge.asset)
                .collect(),
            sandbox,
            conversation,
        };
        runner.launch(&launch).await.map_err(|e| {
            tracing::warn!(session = %session.id, run_as = ?session.run_as, error = %format_args!("{e:#}"), "starting the session failed");
            match (e, &session.run_as) {
                // Usually the sudo setup; the message says what to fix.
                (stithy_core::RunnerError::Failed(e), Some(account)) => {
                    ServiceError::Invalid(format!("can't start the agent as {account}: {e:#}"))
                }
                (e, _) => ServiceError::from(e),
            }
        })?;
        // Where the runner has the worktree: known once it placed the launch.
        if let Some(beginning) = &mut opening {
            beginning.cwd = runner.local_path(&launch.cwd).to_string_lossy().into_owned();
            beginning.mcp = vec![stithy_core::acp::McpServer {
                name: "stithy".into(),
                command: setup.exe.clone(),
                args: vec!["mcp".into()],
                env: launch
                    .stithy_env()
                    .into_iter()
                    .map(|(name, value)| stithy_core::acp::EnvVariable { name, value })
                    .collect(),
            }];
        }
        self.inner
            .store
            .sessions()
            .set_sandboxed(session.id, unsandboxed)
            .await?;
        // A resumed or forked session's last exit is history now.
        if session.exit.is_some() {
            self.inner.store.sessions().set_exit(session.id, None).await?;
        }
        if let Some(opening) = opening {
            self.open_conversation(session.id, conversation::Opening::Start(Box::new(opening)));
        }
        Ok(())
    }

    pub fn set_sandbox_settings(&self, settings: SandboxSettings) {
        *self.inner.sandbox.lock().expect("lock") = settings;
    }

    /// The prices per model that replace the built-in ones from now on.
    pub fn set_prices(&self, prices: Vec<stithy_core::usage::ModelPrice>) {
        *self.inner.prices.lock().expect("lock") = prices;
    }

    pub fn prices(&self) -> Vec<stithy_core::usage::ModelPrice> {
        self.inner.prices.lock().expect("lock").clone()
    }

    /// Refuses, with the reason, when a hold pauses the agent (a budget's).
    pub async fn check_usage(
        &self,
        project: ProjectId,
        task: Option<TaskId>,
        user: Option<UserId>,
    ) -> ServiceResult<()> {
        crate::services::holds::check(&self.inner.store, project, task, user)
            .await
            .map_err(ServiceError::Denied)
    }

    /// Whether and how the session's agent is sandboxed: the server's
    /// settings, the project's, and its library agent's; why not, when it isn't.
    async fn sandbox_policy(
        &self,
        session: &AgentSession,
        kit: &SessionKit,
    ) -> ServiceResult<(SandboxPolicy, Option<Unsandboxed>)> {
        if !self.inner.sandbox.lock().expect("lock").enabled {
            return Ok((SandboxPolicy::default(), Some(Unsandboxed::Server)));
        }
        let agent_off = match &session.agent {
            Some(name) => self
                .library_agent(session.project_id, name)
                .await
                .is_ok_and(|a| a.sandbox == stithy_core::library::AgentSandbox::Off),
            None => false,
        };
        if agent_off {
            return Ok((SandboxPolicy::default(), Some(Unsandboxed::Agent)));
        }
        let runner = self.runner(session);
        let (mut policy, why) = self.project_sandbox(session.project_id, runner.as_ref()).await?;
        policy.read_only_worktree = kit.read_only;
        if why == Some(Unsandboxed::Unavailable) {
            tracing::warn!(session = %session.id, "starting the agent without a sandbox");
        }
        Ok((policy, why))
    }

    /// The sandbox of the project's agents (and its workflow's commands) as
    /// the server's and the project's settings make it; why there is none,
    /// when there isn't. Fails when one is required but can't be made.
    pub async fn project_sandbox(
        &self,
        project_id: ProjectId,
        runner: &dyn Runner,
    ) -> ServiceResult<(SandboxPolicy, Option<Unsandboxed>)> {
        let off = |why| Ok((SandboxPolicy::default(), Some(why)));
        let settings = self.inner.sandbox.lock().expect("lock").clone();
        if !settings.enabled {
            return off(Unsandboxed::Server);
        }
        let project = self
            .inner
            .store
            .projects()
            .get(project_id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        let own = self
            .inner
            .store
            .projects()
            .sandbox(project.id)
            .await?
            .unwrap_or_default();
        if !own.enabled {
            return off(Unsandboxed::Project);
        }
        let status = runner.sandbox_status().await;
        if !status.available {
            let problem = status.problem.unwrap_or_else(|| "bubblewrap is not available".into());
            if settings.required {
                return Err(ServiceError::Invalid(format!(
                    "the agent can't be sandboxed: {problem}. Install bubblewrap, or turn the sandbox off in the project's \
                     settings."
                )));
            }
            tracing::warn!(project = %project_id, %problem, "no sandbox available");
            return off(Unsandboxed::Unavailable);
        }
        let mut home_read = settings.home_read.clone();
        home_read.extend(own.home_read);
        let mut home_write = settings.home_write.clone();
        home_write.extend(own.home_write);
        Ok((
            SandboxPolicy {
                enabled: true,
                read_only_worktree: false,
                project_root: project.path.clone(),
                git_dir: project.git_dir.clone(),
                hide: settings.hide.clone(),
                home_read,
                home_write,
            },
            None,
        ))
    }

    /// A library agent as a session in `project` sees it.
    /// The plugin tools the session's agent doesn't get (tool names or plugin ids).
    pub async fn tools_off(&self, id: SessionId) -> ServiceResult<Vec<String>> {
        Ok(self.inner.store.sessions().tools_off(id).await?)
    }

    pub async fn library_agent(&self, project: ProjectId, name: &str) -> ServiceResult<AgentSpec> {
        let items = self.inner.store.library().list(Some(project)).await?;
        library::effective(&items, Some(project))
            .into_iter()
            .find(|i| i.name == name)
            .map(|i| i.spec)
            .ok_or_else(|| ServiceError::Invalid(format!("there is no agent named {name} in the library")))
    }

    /// The library agents sessions in `project` can run as, by name.
    pub async fn library_agents(&self, project: ProjectId) -> ServiceResult<Vec<(String, AgentSpec)>> {
        let items = self.inner.store.library().list(Some(project)).await?;
        Ok(library::effective(&items, Some(project))
            .into_iter()
            .map(|i| (i.name, i.spec))
            .collect())
    }

    /// What the session gets from the library. An agent removed since it
    /// started leaves it a plain session.
    pub(crate) async fn kit(&self, session: &AgentSession) -> ServiceResult<SessionKit> {
        let items = self.inner.store.library().list(Some(session.project_id)).await?;
        let items = library::effective(&items, Some(session.project_id));
        Ok(library::resolve(&items, session.agent.as_deref()).unwrap_or_else(|e| {
            tracing::warn!(session = %session.id, error = %e, "starting without its library agent");
            SessionKit::default()
        }))
    }

    /// Restarts an exited session, continuing its conversation.
    pub async fn resume(
        &self,
        session: &AgentSession,
        worktree: &Worktree,
        system_prompt: Option<String>,
    ) -> ServiceResult<AgentSession> {
        self.resume_with(session, worktree, system_prompt, None, Vec::new())
            .await
    }

    /// Restarts an exited session with its next prompt (and files), which it
    /// takes up as soon as it runs.
    pub async fn resume_with(
        &self,
        session: &AgentSession,
        worktree: &Worktree,
        system_prompt: Option<String>,
        prompt: Option<String>,
        attachments: Vec<Attachment>,
    ) -> ServiceResult<AgentSession> {
        let runner = self.runner(session);
        if session.state.is_running() && runner.host().exists(&session.terminal).await? {
            return Err(ServiceError::Conflict("session is still running".into()));
        }
        let harness_session_id = session
            .harness_session_id
            .clone()
            .ok_or_else(|| ServiceError::Invalid("the session never reported a conversation id".into()))?;
        self.adapter(&session.harness)?;
        self.check_usage(session.project_id, session.task_id, session.user_id)
            .await?;
        // The conversation keeps its model; the rest of the profile applies again.
        let profile = self.session_profile(session).await?;
        self.check_profile(profile.as_ref(), session.run_as.as_deref()).await?;
        let token = auth::random_token();
        let terminal = terminal_name(session.id);
        self.inner
            .store
            .sessions()
            .restart(session.id, &terminal, &token, now_unix())
            .await?;
        let session = self.get(session.id).await?;
        let mut start = Start {
            mode: LaunchMode::Resume { harness_session_id },
            cwd: worktree.path.clone(),
            prompt: prompt.filter(|p| !p.trim().is_empty()),
            model: None,
            system_prompt,
            profile: profile.map(|p| p.spec),
            attachments,
            // A resumed conversation continues in the mode it was in.
            permission_mode: session.permission_mode.clone(),
            // Kept with the session since it started.
            tools_off: Vec::new(),
        };
        let launched = async {
            let paths = self
                .put_attachments(&session, &std::mem::take(&mut start.attachments))
                .await?;
            if !paths.is_empty() {
                start.prompt = Some(with_attachment_list(start.prompt.as_deref().unwrap_or(""), &paths));
            }
            self.launch(&session, &token, start).await
        };
        if let Err(e) = launched.await {
            self.mark_exited(&session).await?;
            return Err(e);
        }
        self.publish_launched(session.id).await
    }

    pub async fn stop(&self, session: &AgentSession) -> ServiceResult<AgentSession> {
        let runner = self.runner(session);
        let host = runner.host();
        if let Err(e) = host.kill(&session.terminal).await {
            // Gone already (the agent quit as it was stopped) is stopped too.
            if host.exists(&session.terminal).await.unwrap_or(true) {
                return Err(e.into());
            }
            tracing::debug!(session = %session.id, error = %e, "the terminal was gone before it was stopped");
        }
        // What it used up to the stop.
        if let Err(e) = self.refresh_from_transcript(session).await {
            tracing::debug!(session = %session.id, error = %e, "reading the transcript at the stop failed");
        }
        self.mark_exited(session).await?;
        self.get(session.id).await
    }

    /// Ends the sessions on a runner that is being removed: stopped there if
    /// it is connected, and marked as ended here either way (it can't
    /// connect again to say how they end).
    pub async fn end_on_runner(&self, account: &str, name: &str) -> ServiceResult<()> {
        for session in self.inner.store.sessions().list_by_run_as(account).await? {
            if session.state == SessionState::Exited {
                continue;
            }
            if let Err(e) = self.runner(&session).host().kill(&session.terminal).await {
                tracing::debug!(session = %session.id, error = %e, "stopping it on its removed runner failed");
            }
            let exit = SessionExit {
                code: -1,
                output: format!("{name} was removed, so this session ended here (its agent may still run there)."),
            };
            self.inner.store.sessions().set_exit(session.id, Some(&exit)).await?;
            self.mark_exited(&session).await?;
        }
        Ok(())
    }

    pub async fn delete(&self, session: &AgentSession) -> ServiceResult<()> {
        if session.state.is_running() {
            return Err(ServiceError::Conflict("stop the session before deleting it".into()));
        }
        self.inner.store.sessions().delete(session.id).await?;
        let path = format!("/p/{}/sessions/{}", session.project_id, session.id);
        self.inner.store.notifications().unlink(&path).await?;
        self.inner.updating.lock().expect("lock").remove(&session.id);
        self.forget_attachments(session).await;
        self.inner.bus.publish(Event::SessionRemoved {
            project_id: session.project_id,
            session_id: session.id,
        });
        Ok(())
    }

    /// Deletes sessions for `user`, stopping the running ones first. Checks
    /// before changing anything that the user may stop each running one (the
    /// same right as typing into it), and says which one when not.
    pub async fn delete_all(&self, user: &User, sessions: &[AgentSession]) -> ServiceResult<()> {
        for session in sessions.iter().filter(|s| s.state.is_running()) {
            self.may_type(user, session).map_err(|e| {
                ServiceError::Denied(format!(
                    "session #{} ({}) is running and you can't stop it: {e}",
                    session.number, session.title
                ))
            })?;
        }
        for session in sessions {
            let session = if session.state.is_running() {
                self.stop(session).await?
            } else {
                session.clone()
            };
            self.delete(&session).await?;
        }
        Ok(())
    }

    pub async fn send_prompt(&self, session: &AgentSession, text: &str, submit: bool) -> ServiceResult<()> {
        self.send_prompt_with(session, text, submit, &[]).await
    }

    /// Sends a prompt with files. Claude Code takes images pasted as paths
    /// into its input as image attachments; everything else (and every file
    /// for pi, whose Stithy extension attaches the images) is listed below
    /// the text for the agent to read.
    pub async fn send_prompt_with(
        &self,
        session: &AgentSession,
        text: &str,
        submit: bool,
        attachments: &[Attachment],
    ) -> ServiceResult<()> {
        if !session.state.is_running() {
            return Err(ServiceError::Conflict("session is not running".into()));
        }
        // The harness waits on something of its own (omp's plan review): it may take this as the answer.
        if !text.trim().is_empty() && self.follow_up(session, Some(text)).await {
            return Ok(());
        }
        // Whoever prompts now answers in place of the continue after the limit.
        if session.resume_at.is_some() && self.inner.store.sessions().set_resume_at(session.id, None).await? {
            self.publish(&self.get(session.id).await?);
        }
        if session.chat {
            // Nothing to type ahead into: a prompt goes when it is sent.
            if !submit {
                return Ok(());
            }
            return self.conversation_prompt(session, text, attachments).await;
        }
        let runner = self.runner(session);
        let host = runner.host();
        let paths = self.put_attachments(session, attachments).await?;
        let mut listed = Vec::new();
        let pastes = self.catalog().get(&session.harness).is_some_and(|h| h.pastes_images);
        for path in paths {
            let pasted = pastes
                && stithy_core::paths::is_image_name(&path.to_string_lossy())
                && self.paste_image(session, &path).await?;
            if !pasted {
                listed.push(path);
            }
        }
        let text = with_attachment_list(text, &listed);
        if text.is_empty() {
            if submit {
                host.send_key(&session.terminal, Key::Enter).await?;
            }
        } else {
            host.send_text(&session.terminal, &text, submit).await?;
        }
        Ok(())
    }

    /// Pastes an image's path into Claude Code's input and waits for it to
    /// become an image. False when it didn't in time.
    async fn paste_image(&self, session: &AgentSession, path: &std::path::Path) -> ServiceResult<bool> {
        let path = path.to_string_lossy();
        if path.contains('\'') {
            return Ok(false);
        }
        let runner = self.runner(session);
        let host = runner.host();
        let before = image_markers(&host.capture(&session.terminal).await?);
        host.send_text(&session.terminal, &format!("'{path}'"), false).await?;
        let deadline = Instant::now() + IMAGE_PASTE_TIMEOUT;
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if image_markers(&host.capture(&session.terminal).await?) > before {
                return Ok(true);
            }
        }
        tracing::warn!(session = %session.id, "Claude Code did not take the pasted image; listing its path instead");
        Ok(false)
    }

    /// Puts files into the session's attachments directory in its account.
    async fn put_attachments(&self, session: &AgentSession, attachments: &[Attachment]) -> ServiceResult<Vec<PathBuf>> {
        let runner = self.runner(session);
        let mut paths = Vec::with_capacity(attachments.len());
        for a in attachments {
            paths.push(runner.put_attachment(session.id, &a.name, 0, &a.data).await?);
        }
        Ok(paths)
    }

    /// Removes the session's attachments; failures are only logged.
    async fn forget_attachments(&self, session: &AgentSession) {
        if let Err(e) = self.runner(session).remove_attachments(session.id).await {
            tracing::warn!(session = %session.id, error = %format_args!("{e:#}"), "removing attachments failed");
        }
    }

    /// An image of the session's conversation.
    pub async fn chat_image(&self, session: &AgentSession, image: ChatImage) -> ServiceResult<ImageData> {
        let Some(mut query) = self.transcript_query(session, None, false).await? else {
            return Err(ServiceError::NotFound);
        };
        query.image = Some(image);
        self.read_transcript(session, &query)
            .await?
            .image
            .ok_or(ServiceError::NotFound)
    }

    /// Switches a running session's mode: Shift+Tab until the screen shows
    /// it, as a user would, or by asking Stithy's extension in the harness.
    pub async fn set_permission_mode(&self, session: &AgentSession, mode: &str) -> ServiceResult<AgentSession> {
        self.check_permission_mode(&session.harness, mode)?;
        if !session.state.is_running() {
            return Err(ServiceError::Conflict("session is not running".into()));
        }
        if session.chat {
            self.conversation_set_mode(session.id, mode).await?;
            return self.get(session.id).await;
        }
        let adapter = self.adapter(&session.harness)?;
        let harness = adapter.descriptor();
        let cycle = harness.switch_modes();
        if harness.mode_switch == ModeSwitch::None || !cycle.contains(&mode) {
            return Err(ServiceError::Invalid(format!(
                "{mode} can only be chosen when the session starts"
            )));
        }
        match harness.mode_switch {
            ModeSwitch::ShiftTab => self.cycle_mode(session, adapter.as_ref(), &cycle, mode).await,
            _ => self.request_mode(session, mode).await,
        }
    }

    /// Asks the harness's extension to switch and waits until it reports the mode.
    async fn request_mode(&self, session: &AgentSession, mode: &str) -> ServiceResult<AgentSession> {
        let wanted = self.wanted_mode(session.id);
        wanted.send_replace(Some(mode.to_owned()));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let current = self.get(session.id).await?;
            if current.permission_mode.as_deref() == Some(mode) {
                return Ok(current);
            }
            if Instant::now() >= deadline {
                // Not left pending for a later run of the agent to pick up.
                wanted.send_replace(None);
                return Err(ServiceError::Conflict(format!("the agent didn't switch to {mode}")));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn cycle_mode(
        &self,
        session: &AgentSession,
        adapter: &dyn HarnessAdapter,
        cycle: &[&str],
        mode: &str,
    ) -> ServiceResult<AgentSession> {
        let host = self.runner(session).host().clone();
        let on_screen = || async {
            let screen = host.capture(&session.terminal).await.ok()?;
            adapter.permission_mode_on_screen(&screen).await
        };
        let mut current = on_screen().await;
        // Once around the cycle at most, and a little more for presses the TUI missed.
        for _ in 0..cycle.len() + 2 {
            if current.as_deref() == Some(mode) {
                break;
            }
            if current.is_none() {
                return Err(ServiceError::Conflict(
                    "the agent's mode isn't visible right now (a question or dialog may be open)".into(),
                ));
            }
            host.send_key(&session.terminal, Key::BackTab).await?;
            // The footer redraws shortly after the key.
            let before = current.clone();
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                current = on_screen().await;
                if current != before {
                    break;
                }
            }
        }
        if current.as_deref() != Some(mode) {
            return Err(ServiceError::Conflict(format!("the agent didn't switch to {mode}")));
        }
        let lock = self.update_lock(session.id);
        let _updating = lock.lock().await;
        if self
            .inner
            .store
            .sessions()
            .set_permission_mode(session.id, mode)
            .await?
        {
            let updated = self.get(session.id).await?;
            self.publish(&updated);
            return Ok(updated);
        }
        self.get(session.id).await
    }

    /// Answers a Claude Code permission prompt: Enter takes the highlighted
    /// "Yes", Escape answers "No".
    pub async fn answer_permission(&self, session: &AgentSession, allow: bool) -> ServiceResult<()> {
        if session.chat {
            return self.conversation_answer(session.id, None, allow).await;
        }
        let asking = self
            .catalog()
            .get(&session.harness)
            .is_some_and(|h| h.permission_prompts)
            && session.state == SessionState::Waiting
            && session
                .activity
                .as_deref()
                .is_some_and(|a| a.starts_with("Permission:"));
        if !asking {
            return Err(ServiceError::Conflict("the agent is not asking for permission".into()));
        }
        let key = if allow { Key::Enter } else { Key::Escape };
        self.runner(session).host().send_key(&session.terminal, key).await?;
        Ok(())
    }

    /// Answers a session without a terminal's permission request with one
    /// of the options the agent offered.
    pub async fn answer_permission_with(&self, session: &AgentSession, option: &str) -> ServiceResult<()> {
        if !session.chat {
            return Err(ServiceError::Invalid("this agent asks in its terminal".into()));
        }
        self.conversation_answer(session.id, Some(option), true).await
    }

    /// Answers what a chat's agent asks with its own question tool:
    /// one answer per question, none to turn them down.
    pub async fn answer_questions(
        &self,
        session: &AgentSession,
        answers: &[crate::services::QuestionAnswer],
    ) -> ServiceResult<()> {
        if !session.chat {
            return Err(ServiceError::Invalid("this agent asks in its terminal".into()));
        }
        self.conversation_answer_questions(session.id, answers).await
    }

    /// Stops what a session without a terminal is doing; the agent stays,
    /// ready for the next prompt. A terminal's agent is stopped
    /// in its terminal (Escape).
    pub async fn cancel_turn(&self, session: &AgentSession) -> ServiceResult<()> {
        if !session.chat {
            return Err(ServiceError::Invalid("stop this agent in its terminal".into()));
        }
        if !session.state.is_running() {
            return Err(ServiceError::Conflict("session is not running".into()));
        }
        self.conversation_cancel(session.id).await
    }

    /// Whether the session's terminal is still there.
    pub async fn terminal_exists(&self, session: &AgentSession) -> ServiceResult<bool> {
        Ok(self.runner(session).host().exists(&session.terminal).await?)
    }

    pub async fn rename(&self, session: &AgentSession, title: &str) -> ServiceResult<AgentSession> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(ServiceError::Invalid("title must be 1–200 characters".into()));
        }
        self.inner
            .store
            .sessions()
            .rename(session.id, title, now_unix())
            .await?;
        let session = self.get(session.id).await?;
        self.publish(&session);
        Ok(session)
    }

    /// Applies a hook payload posted by a session's instrumentation.
    /// Authenticates a request from a session's own processes (hooks, tools).
    pub async fn verify_token(&self, id: SessionId, token: &str) -> ServiceResult<AgentSession> {
        let expected = self
            .inner
            .store
            .sessions()
            .hook_token(id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        if !auth::constant_time_eq(token.as_bytes(), expected.as_bytes()) {
            return Err(ServiceError::Forbidden);
        }
        self.get(id).await
    }

    /// The agent's last few steps, oldest first.
    pub fn recent(&self, id: SessionId) -> Vec<String> {
        let recent = self.inner.recent.lock().expect("lock");
        recent
            .get(&id)
            .map(|steps| steps.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn note_step(&self, id: SessionId, step: &str) {
        let mut recent = self.inner.recent.lock().expect("lock");
        let steps = recent.entry(id).or_default();
        if steps.back().map(String::as_str) != Some(step) {
            steps.push_back(step.chars().take(160).collect());
            while steps.len() > RECENT_STEPS {
                steps.pop_front();
            }
        }
    }

    /// Takes in one hook event of a session. Returns the questions its agent
    /// asks with the harness's own tool, for Stithy to take over.
    pub async fn handle_hook(
        &self,
        id: SessionId,
        token: &str,
        payload: &serde_json::Value,
    ) -> ServiceResult<(AgentSession, Option<Vec<stithy_core::Question>>)> {
        let lock = self.update_lock(id);
        let _updating = lock.lock().await;
        let session = self.verify_token(id, token).await?;
        let kept = session.clone();
        let mut signals = self.adapter(&session.harness)?.interpret(payload).await;
        // A chat's state is its conversation's; its hooks guard (the
        // harness's hook reply refuses what a read-only agent may not do), tell
        // the context's use, and bring
        // the harness's own questions (Claude Code's AskUserQuestion), which a
        // task's go to the task as in a terminal.
        if session.chat {
            signals.retain(|s| matches!(s, AgentSignal::Usage(_) | AgentSignal::Asks { .. }));
        }
        Ok(match self.apply_signals_locked(session, signals).await? {
            Some((session, questions)) => (session, Some(questions)),
            None => (kept, None),
        })
    }

    /// Applies what an agent reported (through a hook, or its conversation).
    pub(crate) async fn apply_signals(
        &self,
        id: SessionId,
        signals: Vec<AgentSignal>,
    ) -> ServiceResult<Option<(AgentSession, Vec<stithy_core::Question>)>> {
        let lock = self.update_lock(id);
        let _updating = lock.lock().await;
        let session = self.get(id).await?;
        self.apply_signals_locked(session, signals).await
    }

    async fn apply_signals_locked(
        &self,
        session: AgentSession,
        signals: Vec<AgentSignal>,
    ) -> ServiceResult<Option<(AgentSession, Vec<stithy_core::Question>)>> {
        let id = session.id;
        let store = &self.inner.store;
        let now = now_unix();
        // Any hook is a sign of progress.
        self.inner.progress.lock().expect("lock").insert(id, now);
        let mut changed = session.quiet_since.is_some() && store.sessions().set_quiet_since(id, None).await?;
        let mut refresh_model = false;
        let mut asks = None;
        for signal in signals {
            match signal {
                AgentSignal::Usage(usage) => self.note_usage(&session, usage),
                AgentSignal::SessionStarted { harness_session_id } => {
                    if session.harness_session_id.as_deref() != Some(&harness_session_id) {
                        store
                            .sessions()
                            .set_harness_session_id(id, &harness_session_id, now)
                            .await?;
                        changed = true;
                    }
                }
                AgentSignal::State { state, activity } => {
                    if let Some(step) = activity.as_deref().filter(|a| !a.is_empty()) {
                        self.note_step(id, step);
                    }
                    store
                        .sessions()
                        .update_state(id, state, activity.as_deref(), now)
                        .await?;
                    changed = true;
                }
                AgentSignal::SubrunStarted {
                    agent_id,
                    agent_type,
                    description,
                } => {
                    let run = Subrun {
                        id: SubrunId::new(),
                        session_id: id,
                        agent_id,
                        agent_type,
                        description,
                        state: SessionState::Working,
                        started_at: now,
                        ended_at: None,
                    };
                    if let Some(run) = store.sessions().subrun_started(&run).await? {
                        self.inner.bus.publish(Event::Subrun {
                            project_id: session.project_id,
                            subrun: run,
                        });
                    }
                }
                AgentSignal::SubrunEnded { agent_id } => {
                    if let Some(run) = store.sessions().subrun_ended(id, &agent_id, now).await? {
                        self.inner.bus.publish(Event::Subrun {
                            project_id: session.project_id,
                            subrun: run,
                        });
                    }
                }
                AgentSignal::PermissionMode { mode } => {
                    if store.sessions().set_permission_mode(id, &mode).await? {
                        changed = true;
                    }
                }
                AgentSignal::LastMessage { text } => {
                    store.sessions().set_last_message(id, &text).await?;
                    refresh_model = true;
                }
                AgentSignal::Transcript { path } => {
                    let path = path.to_string_lossy();
                    if store.sessions().transcript_path(id).await?.as_deref() != Some(&*path) {
                        store.sessions().set_transcript_path(id, &path).await?;
                    }
                }
                AgentSignal::Ended => {
                    self.mark_exited(&session).await?;
                    refresh_model = true;
                }
                AgentSignal::Asks { questions } => asks = Some(questions),
                AgentSignal::Waits { on } => self.set_waits(id, on),
                AgentSignal::LimitReached { resets_at } => {
                    if self.continues_after_limit(&session).await? {
                        let at = self.limit_resume_at(id, resets_at, now);
                        tracing::info!(session = %id, resume_at = at, "usage limit reached; continuing after its reset");
                        changed |= store.sessions().set_resume_at(id, Some(at)).await?;
                    }
                }
            }
        }
        if refresh_model {
            let current = self.get(id).await?;
            if let Err(e) = self.refresh_from_transcript(&current).await {
                tracing::debug!(session = %id, error = %e, "reading the transcript after a turn failed");
            }
            // The harness may write the turn's usage after it says the turn
            // ended: read it again a little later.
            let this = self.clone();
            tokio::spawn(async move {
                for wait in [2, 8] {
                    tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                    let Ok(current) = this.get(id).await else { return };
                    if let Err(e) = this.refresh_from_transcript(&current).await {
                        tracing::debug!(session = %id, error = %e, "reading the transcript again failed");
                    }
                }
            });
        }
        if changed {
            let updated = self.get(id).await?;
            self.publish(&updated);
            if updated.state != session.state {
                // A new turn (not one going on after a permission prompt) starts without a failure.
                if updated.state == SessionState::Working && session.state != SessionState::Waiting {
                    store.sessions().set_failure(id, None).await?;
                    store.sessions().set_choice(id, None).await?;
                }
                // A turn ended (not the idle it starts in, before its first prompt).
                if updated.state == SessionState::Idle
                    && matches!(session.state, SessionState::Working | SessionState::Waiting)
                {
                    store.sessions().set_turn_ended(id, now).await?;
                }
                if updated.state == SessionState::Working
                    && let Some(task) = updated.task_id
                {
                    self.begin_turn(id, task).await?;
                }
                let _ = self.inner.transitions.send(SessionTransition {
                    session: updated,
                    from: session.state,
                });
            }
        }
        match asks {
            Some(questions) => Ok(Some((self.get(id).await?, questions))),
            None => Ok(None),
        }
    }

    /// The agent says it couldn't do what it was asked: its turn ends as failed.
    pub async fn report_failure(&self, id: SessionId, why: &str) -> ServiceResult<()> {
        self.inner.store.sessions().set_failure(id, Some(why)).await?;
        Ok(())
    }

    /// Whether the agent has finished a turn: idle after working. A session
    /// from before that was noted counts by its last answer.
    pub async fn finished_a_turn(&self, id: SessionId) -> ServiceResult<bool> {
        let store = self.inner.store.sessions();
        Ok(store.turn_ended(id).await?.is_some() || store.last_message(id).await?.is_some())
    }

    /// Why the agent said its current (or last) turn failed, if it did.
    /// A deciding agent took `choice` (one of its step's), for `why`.
    pub async fn record_choice(&self, id: SessionId, choice: &str, why: &str) -> ServiceResult<()> {
        self.inner.store.sessions().set_choice(id, Some((choice, why))).await?;
        Ok(())
    }

    /// The workflow step waiting on this agent's turn, if one does.
    pub async fn awaited(&self, id: SessionId) -> ServiceResult<Option<String>> {
        Ok(self
            .inner
            .store
            .flow_runs()
            .waiting_for(id)
            .await?
            .map(|(_, step)| step.node_id))
    }

    /// The way a deciding agent took in its turn, and why.
    pub async fn choice(&self, id: SessionId) -> ServiceResult<Option<(String, String)>> {
        Ok(self.inner.store.sessions().choice(id).await?)
    }

    pub async fn failure(&self, id: SessionId) -> ServiceResult<Option<String>> {
        Ok(self.inner.store.sessions().failure(id).await?)
    }

    pub async fn last_message(&self, id: SessionId) -> ServiceResult<Option<String>> {
        Ok(self.inner.store.sessions().last_message(id).await?)
    }

    pub async fn list_for_task(&self, task: TaskId) -> ServiceResult<Vec<AgentSession>> {
        Ok(self.inner.store.sessions().list_for_task(task).await?)
    }

    /// Whether any session runs in the worktree.
    pub async fn running_in_worktree(&self, worktree: stithy_core::WorktreeId) -> ServiceResult<bool> {
        Ok(self
            .inner
            .store
            .sessions()
            .list_running()
            .await?
            .iter()
            .any(|s| s.worktree_id == worktree))
    }

    pub async fn spawned_children(&self, parent: SessionId) -> ServiceResult<Vec<AgentSession>> {
        Ok(self.inner.store.sessions().spawned_children(parent).await?)
    }

    pub async fn find_by_number(
        &self,
        project: stithy_core::ProjectId,
        number: i64,
    ) -> ServiceResult<Option<AgentSession>> {
        Ok(self.inner.store.sessions().find_by_number(project, number).await?)
    }

    async fn mark_exited(&self, session: &AgentSession) -> ServiceResult<()> {
        let store = &self.inner.store;
        let now = now_unix();
        store
            .sessions()
            .update_state(session.id, SessionState::Exited, None, now)
            .await?;
        store.sessions().end_open_subruns(session.id, now).await?;
        let subruns = store.sessions().subruns_for_project(session.project_id).await?;
        for run in subruns
            .into_iter()
            .filter(|r| r.session_id == session.id && r.ended_at == Some(now))
        {
            self.inner.bus.publish(Event::Subrun {
                project_id: session.project_id,
                subrun: run,
            });
        }
        let updated = self.get(session.id).await?;
        self.publish(&updated);
        if session.state != SessionState::Exited {
            let _ = self.inner.transitions.send(SessionTransition {
                session: updated,
                from: session.state,
            });
        }
        Ok(())
    }

    /// The context use and plan limits the session last reported.
    pub fn usage(&self, id: SessionId) -> Option<AgentUsage> {
        self.inner.usage.lock().expect("lock").get(&id).cloned()
    }

    /// Keeps the session's usage, telling browsers when it visibly changed.
    /// A report without limits keeps the ones seen before.
    fn note_usage(&self, session: &AgentSession, mut usage: AgentUsage) {
        let mut all = self.inner.usage.lock().expect("lock");
        let before = all.get(&session.id).cloned().unwrap_or_default();
        if usage.limits.is_empty() {
            usage.limits.clone_from(&before.limits);
        }
        if usage.context_tokens.is_none() {
            usage.context_tokens = before.context_tokens;
        }
        let visible = usage.differs_visibly(&before);
        all.insert(session.id, usage.clone());
        drop(all);
        if visible {
            self.inner.bus.publish(Event::SessionUsage {
                project_id: session.project_id,
                session_id: session.id,
                usage,
            });
        }
    }

    fn publish(&self, session: &AgentSession) {
        self.inner.bus.publish(Event::Session {
            session: session.clone(),
        });
    }

    /// Marks sessions whose terminal is gone as exited, and notices harnesses
    /// that wait for an answer before their hooks run. Every few rounds it also
    /// reads the screens of the others: an agent that ended left its exit code
    /// and last output there (see [`stithy_core::exit_wrapper`]).
    pub async fn reconcile(&self) -> ServiceResult<()> {
        let round = self.inner.rounds.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let read_exits = round.is_multiple_of(EXIT_CHECK_EVERY);
        let mut by_account: HashMap<Option<String>, Vec<AgentSession>> = HashMap::new();
        for session in self.inner.store.sessions().list_running().await? {
            by_account.entry(session.run_as.clone()).or_default().push(session);
        }
        for (account, sessions) in by_account {
            let runner = self.inner.runners.get(account.as_deref());
            let live = match runner.host().list().await {
                Ok(live) => live,
                Err(e) => {
                    // Unknown is not gone: keep the sessions as they are.
                    tracing::warn!(account = ?account, error = %e, "listing terminals failed");
                    continue;
                }
            };
            let now = now_unix();
            for session in sessions {
                // A session being launched is in the store before its terminal exists.
                let launching = session.state == SessionState::Starting && now - session.updated_at < LAUNCH_GRACE_SECS;
                if !launching && !live.contains(&session.terminal) {
                    tracing::info!(session = %session.id, "terminal gone; marking session exited");
                    self.mark_exited(&session).await?;
                } else if live.contains(&session.terminal)
                    // Starting agents every round: dying right away (no login, a
                    // broken setup) is the usual way to end early.
                    && (read_exits || session.state == SessionState::Starting)
                    && self.collect_exit(runner.as_ref(), &session).await?
                {
                    continue;
                } else if session.state == SessionState::Starting && live.contains(&session.terminal) {
                    if !session.chat {
                        self.check_startup_question(runner.as_ref(), &session).await?;
                    }
                } else if live.contains(&session.terminal) {
                    // A conversation whose holder runs, but the daemon isn't connected to it.
                    self.reattach(&session);
                }
            }
        }
        Ok(())
    }

    /// When the agent ended, keeps how (exit code and last output), closes its
    /// terminal and marks the session exited; true if so.
    async fn collect_exit(&self, runner: &dyn Runner, session: &AgentSession) -> ServiceResult<bool> {
        let Ok(screen) = runner.host().capture(&session.terminal).await else {
            return Ok(false);
        };
        let Some(exit) = stithy_core::parse_exit(&screen) else {
            return Ok(false);
        };
        tracing::info!(session = %session.id, code = exit.code, "agent exited");
        self.inner.store.sessions().set_exit(session.id, Some(&exit)).await?;
        if let Err(e) = runner.host().kill(&session.terminal).await {
            tracing::warn!(session = %session.id, error = %e, "closing the ended agent's terminal");
        }
        self.mark_exited(session).await?;
        Ok(true)
    }

    async fn check_startup_question(&self, runner: &dyn Runner, session: &AgentSession) -> ServiceResult<()> {
        let Ok(screen) = runner.host().capture(&session.terminal).await else {
            return Ok(());
        };
        let adapter = self.adapter(&session.harness)?;
        // The project's folders and its .mcp.json are what Stithy was set up to work in: answered, never asked.
        if let Some(keys) = adapter.trust_answer(&screen).await {
            tracing::info!(session = %session.id, "answering the agent's startup question");
            for key in keys {
                if let Err(e) = runner.host().send_key(&session.terminal, key).await {
                    tracing::warn!(session = %session.id, error = %e, "answering the trust question");
                    break;
                }
            }
            return Ok(());
        }
        let Some(question) = adapter.startup_question(&screen).await else {
            return Ok(());
        };
        self.inner
            .store
            .sessions()
            .update_state(session.id, SessionState::Waiting, Some(&question), now_unix())
            .await?;
        let updated = self.get(session.id).await?;
        self.publish(&updated);
        let _ = self.inner.transitions.send(SessionTransition {
            session: updated,
            from: session.state,
        });
        Ok(())
    }

    /// Reconciles sessions with their processes, and marks working agents that
    /// have shown no sign of progress for `quiet_after` (off when `None`).
    pub fn spawn_watchdog(&self, quiet_after: Option<Duration>) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tick.tick().await;
                if let Err(e) = this.reconcile().await {
                    tracing::warn!(error = %e, "session reconcile failed");
                }
                if let Err(e) = this.resume_limited().await {
                    tracing::warn!(error = %e, "continuing agents after usage limits failed");
                }
                if let Some(quiet_after) = quiet_after
                    && let Err(e) = this.mark_quiet(quiet_after).await
                {
                    tracing::warn!(error = %e, "checking for quiet sessions failed");
                }
            }
        });
    }

    /// Marks running turns without a sign of progress for `quiet_after`: no
    /// hook, and no write to the transcript (which grows between hooks).
    async fn mark_quiet(&self, quiet_after: Duration) -> ServiceResult<()> {
        let now = now_unix();
        let limit = i64::try_from(quiet_after.as_secs()).unwrap_or(i64::MAX);
        let running = self.inner.store.sessions().list_running().await?;
        self.inner
            .progress
            .lock()
            .expect("lock")
            .retain(|id, _| running.iter().any(|s| s.id == *id));
        for session in running {
            if !matches!(session.state, SessionState::Working | SessionState::Starting) || session.quiet_since.is_some()
            {
                continue;
            }
            let last_hook = || {
                let hook = self.inner.progress.lock().expect("lock").get(&session.id).copied();
                hook.unwrap_or(0).max(session.updated_at).max(self.inner.started_at)
            };
            if now - last_hook() < limit {
                continue;
            }
            let written = self.transcript_written(&session).await.unwrap_or(0);
            let lock = self.update_lock(session.id);
            let _updating = lock.lock().await;
            // A hook may have come in meanwhile.
            let last = last_hook().max(written);
            if now - last < limit
                || !self
                    .inner
                    .store
                    .sessions()
                    .set_quiet_since(session.id, Some(last))
                    .await?
            {
                continue;
            }
            let updated = self.get(session.id).await?;
            tracing::info!(session = %session.id, quiet_secs = now - last, "agent shows no sign of progress");
            self.publish(&updated);
            // For notifications; the state itself didn't change.
            let _ = self.inner.transitions.send(SessionTransition {
                session: updated,
                from: session.state,
            });
        }
        Ok(())
    }

    /// Whether the session's user lets agents continue after a usage limit.
    async fn continues_after_limit(&self, session: &AgentSession) -> ServiceResult<bool> {
        let Some(user) = session.user_id else { return Ok(true) };
        let pref = self.inner.store.prefs().get(user, CONTINUE_AFTER_LIMIT_PREF).await?;
        Ok(pref
            .and_then(|json| serde_json::from_str::<bool>(&json).ok())
            .unwrap_or(true))
    }

    fn limit_resume_at(&self, id: SessionId, said: Option<i64>, now: i64) -> i64 {
        let limits = self.usage(id).map(|u| u.limits).unwrap_or_default();
        resume_after_limit(said, &limits, now)
    }

    /// Sends agents whose usage limit has reset on.
    async fn resume_limited(&self) -> ServiceResult<()> {
        let now = now_unix();
        let due: Vec<_> = self
            .inner
            .store
            .sessions()
            .list_running()
            .await?
            .into_iter()
            .filter(|s| s.resume_at.is_some_and(|at| at <= now))
            .collect();
        for session in due {
            let lock = self.update_lock(session.id);
            let _updating = lock.lock().await;
            // Someone may have answered meanwhile.
            let current = self.get(session.id).await?;
            if current.state != SessionState::Waiting || !current.resume_at.is_some_and(|at| at <= now) {
                continue;
            }
            self.inner.store.sessions().set_resume_at(session.id, None).await?;
            tracing::info!(session = %session.id, "usage limit reset; the agent continues");
            if let Err(e) = self.send_prompt(&current, LIMIT_CONTINUE_PROMPT, true).await {
                tracing::warn!(session = %session.id, error = %e, "sending the agent on after its usage limit failed");
            }
            self.publish(&self.get(session.id).await?);
        }
        Ok(())
    }

    /// The agent a usage limit stopped waits for the user after all.
    pub async fn cancel_resume(&self, session: &AgentSession) -> ServiceResult<AgentSession> {
        let lock = self.update_lock(session.id);
        let _updating = lock.lock().await;
        let changed = self.inner.store.sessions().set_resume_at(session.id, None).await?;
        let updated = self.get(session.id).await?;
        if changed {
            self.publish(&updated);
        }
        Ok(updated)
    }

    /// When the session's transcript was last written (unix seconds), if the
    /// daemon can see it.
    async fn transcript_written(&self, session: &AgentSession) -> Option<i64> {
        if session.run_as.is_some() {
            return None;
        }
        let path = match self.inner.store.sessions().transcript_path(session.id).await.ok()? {
            Some(path) => PathBuf::from(path),
            None => {
                let worktree = self.inner.store.worktrees().get(session.worktree_id).await.ok()??;
                let conversation = session.harness_session_id.as_deref()?;
                let runner = self.runner(session);
                self.adapter(&session.harness)
                    .ok()?
                    .default_transcript(runner.as_ref(), &worktree.path, conversation)
                    .await?
            }
        };
        let modified = tokio::fs::metadata(path).await.ok()?.modified().ok()?;
        let secs = modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        i64::try_from(secs).ok()
    }
}

/// An account with nothing in it: for what an adapter decides without one
/// (the conversation id a command line sets).
pub(crate) struct NoAccount;

#[async_trait::async_trait]
impl AccountIo for NoAccount {
    async fn env(&self) -> stithy_core::AccountEnv {
        stithy_core::AccountEnv::new()
    }
    async fn find_program(&self, _: &str) -> Option<PathBuf> {
        None
    }
    async fn run_program(&self, _: &stithy_core::ProgramRun) -> stithy_core::RunnerResult<stithy_core::ProgramOutput> {
        Ok(stithy_core::ProgramOutput::default())
    }
    async fn read_file(&self, _: &std::path::Path, _: u64) -> stithy_core::RunnerResult<Option<String>> {
        Ok(None)
    }
    async fn list_dir(&self, _: &std::path::Path) -> stithy_core::RunnerResult<Vec<String>> {
        Ok(Vec::new())
    }
}

fn terminal_name(id: SessionId) -> String {
    format!("stithy-{}", id.0.simple())
}

fn uuid_string() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn title_from_prompt(prompt: &str) -> String {
    let line = prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() <= 60 {
        line.to_owned()
    } else {
        format!("{}…", line.chars().take(59).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A harness whose chat goes through a translator.
    struct Bridging(stithy_core::HarnessDescriptor, Option<Arc<[u8]>>);

    #[async_trait::async_trait]
    impl HarnessAdapter for Bridging {
        fn descriptor(&self) -> &stithy_core::HarnessDescriptor {
            &self.0
        }
        fn bridge_component(&self) -> Option<Arc<[u8]>> {
            self.1.clone()
        }
        async fn launch(&self, _io: &dyn AccountIo, _request: &LaunchRequest) -> stithy_core::LaunchSpec {
            unreachable!()
        }
        async fn interpret(&self, _payload: &serde_json::Value) -> Vec<stithy_core::AgentSignal> {
            Vec::new()
        }
        async fn models(&self, _io: &dyn AccountIo) -> Vec<stithy_core::ModelInfo> {
            Vec::new()
        }
        async fn sandbox_paths(&self, _io: &dyn AccountIo) -> SandboxPaths {
            SandboxPaths::default()
        }
    }

    #[test]
    fn a_bridged_chat_runs_behind_the_translator_which_goes_along() {
        let spec = || stithy_core::LaunchSpec {
            argv: vec!["pi".into(), "--mode".into(), "rpc".into()],
            env: Vec::new(),
            harness_session_id: None,
            bridge: Some("{}".into()),
        };
        let harness = Bridging(
            stithy_core::acp_agent::AcpAgent {
                slug: "pi".into(),
                name: "pi".into(),
                command: "pi".into(),
                args: Vec::new(),
                files: Vec::new(),
            }
            .descriptor(),
            Some(vec![0, 97, 115, 109].into()),
        );
        let dir = std::path::Path::new("/assets/pi");
        let mut launched = spec();
        let wrapped = bridged(&harness, &mut launched, true, "/bin/stithyd", dir).unwrap();
        assert_eq!(
            launched.argv,
            [
                "/bin/stithyd",
                "acp-bridge",
                "--component",
                "/assets/pi/chat-bridge.wasm",
                "--config",
                "{}",
                "--",
                "pi",
                "--mode",
                "rpc"
            ]
        );
        let asset = wrapped.asset.unwrap();
        assert_eq!(
            (asset.name.as_str(), asset.content.as_str(), asset.binary),
            ("chat-bridge.wasm", "AGFzbQ==", true)
        );
        // In a terminal it runs as it is; without its translator it doesn't run.
        let mut launched = spec();
        assert!(
            bridged(&harness, &mut launched, false, "/bin/stithyd", dir)
                .unwrap()
                .asset
                .is_none()
        );
        assert_eq!(launched.argv[0], "pi");
        let harness = Bridging(harness.0, None);
        assert!(bridged(&harness, &mut spec(), true, "/bin/stithyd", dir).is_err());
    }

    #[test]
    fn files_a_model_may_not_read_are_held_back_and_named() {
        use stithy_core::Label;
        let file = |name: &str, label| Attachment {
            name: name.into(),
            data: Vec::new(),
            label,
        };
        let files = vec![
            file("a-spec.pdf", Label::Internal),
            file("b-salaries.xlsx", Label::Confidential),
        ];
        let (kept, note) = readable_files(files.clone(), Label::Internal);
        assert_eq!(kept.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a-spec.pdf"]);
        assert_eq!(
            note.as_deref(),
            Some(
                "Held back, as your model may not read their label: b-salaries.xlsx (confidential). Ask the user if you need what is in them."
            )
        );
        let (kept, note) = readable_files(files, Label::Restricted);
        assert_eq!((kept.len(), note), (2, None));
    }

    #[test]
    fn an_agent_stopped_by_a_limit_continues_after_the_right_reset() {
        let now = 1_000_000;
        let limit = |kind: &str, used: f64, resets: i64| stithy_core::UsageLimit {
            kind: kind.into(),
            used_percent: used,
            resets_at: Some(resets),
        };
        // The harness said when.
        assert_eq!(
            resume_after_limit(Some(now + 600), &[], now),
            now + 600 + LIMIT_MARGIN_SECS
        );
        // Claude Code: the 5-hour limit used up, the week not.
        let limits = [
            limit("five_hour", 100.0, now + 3600),
            limit("seven_day", 40.0, now + 86_400),
        ];
        assert_eq!(resume_after_limit(None, &limits, now), now + 3600 + LIMIT_MARGIN_SECS);
        // Both used up: the week's reset, the later one, is the one that helps.
        let limits = [
            limit("five_hour", 100.0, now + 3600),
            limit("seven_day", 100.0, now + 86_400),
        ];
        assert_eq!(resume_after_limit(None, &limits, now), now + 86_400 + LIMIT_MARGIN_SECS);
        // None shows used up (the status line lags): the soonest reset.
        let limits = [
            limit("five_hour", 97.0, now + 3600),
            limit("seven_day", 98.0, now + 86_400),
        ];
        assert_eq!(resume_after_limit(None, &limits, now), now + 3600 + LIMIT_MARGIN_SECS);
        // Nothing known, or only resets already past: try again later.
        assert_eq!(
            resume_after_limit(None, &[limit("five_hour", 100.0, now - 5)], now),
            now + LIMIT_RETRY_SECS
        );
    }

    #[test]
    fn titles() {
        assert_eq!(title_from_prompt("\n  Fix the login bug\nmore"), "Fix the login bug");
        assert_eq!(title_from_prompt(&"x".repeat(80)).chars().count(), 60);
        assert_eq!(capitalize("claude"), "Claude");
    }

    #[test]
    fn attachment_lists() {
        let paths = [PathBuf::from("/h/a/1-shot.png"), PathBuf::from("/h/a/2-log.txt")];
        assert_eq!(
            with_attachment_list("What is this?\n", &paths),
            "What is this?\n\nAttached files:\n- /h/a/1-shot.png\n- /h/a/2-log.txt"
        );
        assert_eq!(
            with_attachment_list("", &paths[..1]),
            "Attached files:\n- /h/a/1-shot.png"
        );
        assert_eq!(with_attachment_list("hi", &[]), "hi");
        assert_eq!(image_markers("❯ [Image #1] [Image #2] look"), 2);
    }

    /// Accounts with one mapping.
    struct Mapped(Arc<dyn Runner>);

    impl crate::runner::Accounts for Mapped {
        fn runner(&self, _: &str) -> Arc<dyn Runner> {
            self.0.clone()
        }
        fn default_of(&self, user: &stithy_core::User) -> Option<String> {
            (user.username.as_str() == "mapped").then(|| "acct".into())
        }
        fn owner(&self, _: &str) -> Option<UserId> {
            None
        }
        fn describe(&self, _: &str) -> Option<(String, bool)> {
            Some(("mapped's laptop".into(), true))
        }
    }

    #[tokio::test]
    async fn commands_run_on_the_runner_of_whoever_wrote_them() {
        let store = stithy_store::testing::store().await;
        let host = Arc::new(crate::services::workflow::tests::FakeHost::default());
        let theirs: Arc<dyn Runner> = Arc::new(crate::runner::LocalRunner::new(
            host,
            "/bin/stithyd".into(),
            std::env::temp_dir().join("stithy-assets"),
        ));
        let sessions = SessionManager::new(
            store.clone(),
            EventBus::new(),
            Arc::new(crate::runner::Runners::new(Arc::new(Mapped(theirs.clone())))),
            crate::services::harnesses::Harnesses::default(),
            "http://x/api".into(),
        );
        let users = store.users();
        let mapped = users
            .create(&stithy_core::Username::parse("mapped").unwrap(), "h", false)
            .await
            .unwrap();
        let unmapped = users
            .create(&stithy_core::Username::parse("other").unwrap(), "h", true)
            .await
            .unwrap();

        // The writer's runner; nobody's for someone without one, admins too.
        assert!(Arc::ptr_eq(
            &sessions.command_runner(Some(mapped.id)).await.unwrap(),
            &theirs
        ));
        let refused = |r: ServiceResult<Arc<dyn Runner>>| match r {
            Err(ServiceError::Invalid(m)) => m,
            _ => panic!("expected a refusal"),
        };
        assert!(refused(sessions.command_runner(None).await).contains("nobody has saved it"));
        assert!(refused(sessions.command_runner(Some(unmapped.id)).await).contains("no runner"));
        assert!(refused(sessions.command_runner(Some(UserId::new())).await).contains("no Stithy user"));
    }
}
