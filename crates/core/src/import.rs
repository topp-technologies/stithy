//! Imports from issue trackers and the items tasks link to (tickets, pull
//! requests). Trackers plug in through [`Importer`], so more of them (EE,
//! plugins) only add an implementation.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    ImportSourceId, NewPullRequest, ProjectId, PullRequestActivity, ReplyTo, TaskId, TaskLinkId, UserId, WorkflowId,
};

/// What a task link points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    PullRequest,
    Ticket,
}

impl LinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PullRequest => "pull_request",
            Self::Ticket => "ticket",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pull_request" => Some(Self::PullRequest),
            "ticket" => Some(Self::Ticket),
            _ => None,
        }
    }
}

/// A ticket or pull/merge request a task is linked to, shown as a badge on its card.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct TaskLink {
    pub id: TaskLinkId,
    pub task_id: TaskId,
    pub kind: LinkKind,
    /// "jira", "github", "gitlab", or "web" for links nothing refreshes.
    pub provider: String,
    /// Unique per provider: `ENG-926`, `owner/repo#12`, `group/project!7`.
    pub external_id: String,
    pub url: String,
    pub title: String,
    /// Pull requests: open, draft, merged or closed. Tickets: the tracker's status name.
    pub state: String,
    /// Tickets: todo, active or done (the status' category), for the badge color.
    #[ts(type = r#""todo" | "active" | "done" | null"#)]
    pub phase: Option<String>,
    /// Pull requests: success, failure or pending, when the forge reports checks.
    #[ts(type = r#""success" | "failure" | "pending" | null"#)]
    pub ci: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// What an integration reports for a link; the store adds identity and times.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExternalLink {
    pub kind: LinkKind,
    pub provider: String,
    pub external_id: String,
    pub url: String,
    pub title: String,
    pub state: String,
    pub phase: Option<String>,
    pub ci: Option<String>,
}

/// What a tracker plugin is, from its manifest's `[tracker]`: which tracker,
/// what its connections do, and how their form is filled in. What it knows
/// of its tracker's references, repositories and webhooks is its code's
/// ([`Importer`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct TrackerInfo {
    /// Which tracker it is (`github`, `jira-server`): a connection names it,
    /// and one plugin at a time is it.
    pub id: String,
    /// Its short name, in the list of trackers and on a connection ("Jira
    /// Data Center").
    pub label: String,
    /// Whether its issues become tasks: always, as a connection chooses, or
    /// never (it only has pull requests).
    #[serde(default)]
    pub issues: IssueImport,
    /// Its issues have types: rules and label renames may use them.
    #[serde(default)]
    pub issue_types: bool,
    /// What a connection may filter the issues it imports by (`[[tracker.filters]]`:
    /// a forge's assignee, labels and state), kept in its options' `filters`.
    #[serde(default)]
    pub filters: Vec<FilterField>,
    /// It hosts code: pull requests of task branches are found, opened and
    /// watched there.
    #[serde(default)]
    pub pull_requests: bool,
    /// What its pull requests are called ("merge request").
    #[serde(default = "pull_request")]
    pub pull_request: String,
    /// Between a repository and a pull request's number in a link (`acme/app#12`, GitLab's `!`).
    #[serde(default = "hash")]
    pub pr_separator: String,
    /// Where a connection's webhook is set up there, for its settings; none:
    /// it takes no webhooks.
    #[serde(default)]
    pub webhooks: Option<String>,
    /// The connection's address (an API's or a site's).
    pub address: FormField,
    /// Who signs in, when the tracker asks (Jira Cloud's email).
    #[serde(default)]
    pub username: Option<FormField>,
    /// What is imported: a query (JQL), or a repository.
    pub query: FormField,
    /// The token's field: what kind of token, with which rights.
    pub token: FormField,
    /// It also reads pages of sites a project signs in to (Confluence).
    #[serde(default)]
    pub pages: Option<PagesInfo>,
}

fn pull_request() -> String {
    "pull request".into()
}

fn hash() -> String {
    "#".into()
}

/// Whether a tracker's issues become tasks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IssueImport {
    #[default]
    Always,
    /// A connection chooses (a forge: maybe only its pull requests).
    Optional,
    Never,
}

/// A field of a connection's form, as a tracker plugin describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields, default)]
pub struct FormField {
    pub label: String,
    pub hint: String,
    pub placeholder: String,
    /// What a new connection starts with; an address left empty is this one.
    pub default: String,
    pub required: bool,
    /// Several lines (a query).
    pub multiline: bool,
    /// An email address.
    pub email: bool,
    /// In a fixed-width font (code, a repository).
    pub code: bool,
}

/// A filter a tracker's connections may set on the issues they import
/// (a forge's assignee): a text, or one of its `choices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct FilterField {
    /// Lowercase letters, digits and `_`: its key in the options' `filters`.
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub placeholder: String,
    /// What a connection has when it sets none (a choice's value).
    #[serde(default)]
    pub default: String,
    /// The values it may have, in order; none: any text.
    #[serde(default)]
    pub choices: Vec<FilterChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct FilterChoice {
    pub value: String,
    pub label: String,
}

/// What a source imports, stored as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ImportOptions {
    /// The tracker's filters by their key ([`TrackerInfo::filters`]), as
    /// the connection sets them: only those it has, never empty.
    pub filters: std::collections::BTreeMap<String, String>,
    /// Create tasks from issues (off: a forge's pull requests only).
    pub issues: bool,
    /// Forges: link pull/merge requests of task branches.
    pub pull_requests: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            filters: Default::default(),
            issues: true,
            pull_requests: true,
        }
    }
}

impl ImportOptions {
    /// A filter's value, when the connection sets it.
    pub fn filter(&self, key: &str) -> Option<&str> {
        self.filters
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
    }

    /// Keeps the filters the tracker has, each a value it may take (its
    /// default instead of one it may not, or of none).
    pub fn fit(&mut self, fields: &[FilterField]) {
        let mut kept = std::collections::BTreeMap::new();
        for f in fields {
            let value = self
                .filters
                .get(&f.key)
                .map(|v| v.trim().to_owned())
                .unwrap_or_default();
            let allowed = f.choices.is_empty() || f.choices.iter().any(|c| c.value == value);
            let value = if value.is_empty() || !allowed {
                f.default.clone()
            } else {
                value
            };
            if !value.is_empty() {
                kept.insert(f.key.clone(), value);
            }
        }
        self.filters = kept;
    }
}

/// A tracker the project imports tasks from (and, for forges, finds pull requests in).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ImportSource {
    pub id: ImportSourceId,
    pub project_id: ProjectId,
    /// The tracker plugin that serves it ([`TrackerInfo::id`]).
    pub tracker: String,
    pub name: String,
    /// Jira: the site (`https://acme.atlassian.net`); forges: the API host.
    pub base_url: String,
    /// Who signs in, where the tracker asks (Jira Cloud's email); else
    /// empty, and the token is sent alone.
    pub username: String,
    /// The token is write-only: clients only learn whether one is stored.
    pub has_token: bool,
    /// Jira: JQL. Forges: the repository, `owner/repo` or `group/project`.
    pub query: String,
    pub options: ImportOptions,
    /// Workflow state new tasks start in; None means the workflow's initial state.
    pub target_state: Option<String>,
    /// Which workflow its tasks go to: the first rule that matches an item;
    /// none matches, the project's default.
    #[serde(default)]
    pub workflow_rules: Vec<WorkflowRule>,
    /// New names for the tracker's labels, the first that matches.
    #[serde(default)]
    pub label_map: Vec<LabelRename>,
    /// Copy the tracker's labels onto the tasks.
    pub import_labels: bool,
    /// Added to every imported task, e.g. `jira`.
    pub extra_labels: Vec<String>,
    /// 0 syncs only on demand.
    pub poll_minutes: i64,
    pub enabled: bool,
    pub last_sync_at: Option<i64>,
    /// Summary of the last successful sync, e.g. "2 new, 1 updated".
    pub last_result: Option<String>,
    pub last_error: Option<String>,
    /// What the last sync that found anything found, and when: a later
    /// "Up to date" doesn't hide that a sync just brought something.
    #[serde(default)]
    pub last_change: Option<String>,
    #[serde(default)]
    pub last_change_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ImportSource {
    pub fn api_base(&self) -> &str {
        self.base_url.trim().trim_end_matches('/')
    }
}

/// `owner/repo` (or `group/sub/project`) from what people paste: a path or a web URL.
pub fn repo_path(raw: &str) -> Option<String> {
    let mut s = raw.trim().trim_end_matches('/');
    if let Some(rest) = s.split_once("://").map(|(_, r)| r) {
        s = rest.split_once('/').map(|(_, path)| path)?;
    } else if let Some((_, path)) = s.split_once(':').filter(|(host, _)| host.contains('@')) {
        // git@host:owner/repo.git
        s = path;
    }
    let s = s.trim_end_matches(".git").trim_matches('/');
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() < 2
        || parts
            .iter()
            .any(|p| p.is_empty() || p.starts_with('.') || p.contains(char::is_whitespace))
    {
        return None;
    }
    Some(s.to_owned())
}

/// Bitbucket Data Center's `PROJECT/repo` (or `~USER/repo`) from what people paste: the pair, a
/// browser URL (`…/projects/PRJ/repos/app/browse`) or a clone URL (`…/scm/prj/app.git`).
pub fn bitbucket_repo(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('/');
    let path = match s.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map_or("", |(_, p)| p),
        None => s,
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let segments: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let pair = if let Some(at) = segments.iter().position(|p| p.eq_ignore_ascii_case("projects")) {
        let project = segments.get(at + 1)?;
        let repos = segments.get(at + 2)?;
        if !repos.eq_ignore_ascii_case("repos") {
            return None;
        }
        (project.to_string(), segments.get(at + 3)?.to_string())
    } else if let Some(at) = segments.iter().position(|p| p.eq_ignore_ascii_case("users")) {
        // A personal repository: …/users/<name>/repos/<repo>.
        (format!("~{}", segments.get(at + 1)?), segments.get(at + 3)?.to_string())
    } else {
        let tail = match segments.iter().position(|p| *p == "scm") {
            Some(at) => &segments[at + 1..],
            None => &segments[..],
        };
        match tail {
            [project, repo] => (project.to_string(), repo.trim_end_matches(".git").to_owned()),
            _ => return None,
        }
    };
    let ok = |p: &str| !p.is_empty() && !p.starts_with('.') && !p.contains(char::is_whitespace) && !p.contains(':');
    (ok(&pair.0) && ok(&pair.1)).then(|| format!("{}/{}", pair.0, pair.1))
}

/// A page of a site a tracker plugin reads (a Confluence page) as it is
/// now, for knowledge that cites it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SitePage {
    pub title: String,
    /// Grows with each change of the page.
    pub version: u64,
    /// The page's body as the site stores it (Confluence's storage format, XHTML).
    pub body: String,
}

/// What a tracker plugin says of the sites whose pages it reads, signed in
/// (`[tracker.pages]`: Confluence for Jira): a project adds such sites
/// under Project settings → Connections, and plugins read their pages
/// (`connections.page`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PagesInfo {
    /// What the sites are ("Confluence"): the section's title.
    pub label: String,
    /// The site's address, as people open it.
    pub address: FormField,
    /// Who signs in, when the site asks.
    #[serde(default)]
    pub username: Option<FormField>,
    pub token: FormField,
}

/// Credentials of a source, decrypted only for the request (and passed to
/// the tracker's plugin with each call).
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub token: Option<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("token", &self.token.as_ref().map(|_| "…"))
            .finish()
    }
}

/// An issue as the tracker reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExternalItem {
    /// Stable id within the source (Jira's issue id survives moving the issue).
    pub external_id: String,
    /// What people call it: `ENG-926`, `owner/repo#12`.
    pub key: String,
    pub title: String,
    pub description: String,
    pub labels: Vec<String>,
    /// The tracker's kind of item, e.g. Jira's issue type (`Story`, `Bug`);
    /// empty where it has none.
    pub issue_type: String,
    pub status: String,
    /// todo, active or done.
    pub phase: String,
    pub url: String,
    /// Who it's assigned to (the first, where a tracker allows several).
    pub assignee: Option<ExternalPerson>,
    /// When it last changed upstream (a new comment counts), Unix seconds;
    /// 0 when unknown.
    pub updated_at: i64,
    /// How many comments it has, where the tracker says so without a request.
    pub comment_count: Option<u32>,
    /// Its comments, where the tracker sends them along (Jira); None means
    /// they're fetched with [`Importer::comments`] when needed.
    pub comments: Option<Vec<ExternalComment>>,
}

/// A person on a tracker: an assignee or a comment's author.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExternalPerson {
    /// Stable within the source: Jira's account id (or user name on
    /// Server/DC), the forges' login.
    pub id: String,
    /// What people see.
    pub name: String,
    /// The login, where it differs from the name.
    pub login: Option<String>,
    pub email: Option<String>,
}

/// A comment on a tracker's issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalComment {
    /// Unique within the source.
    pub external_id: String,
    pub author: ExternalPerson,
    pub body: String,
    pub url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ExternalItem {
    /// The ticket link an imported task gets.
    pub fn link(&self, tracker: &str) -> ExternalLink {
        ExternalLink {
            kind: LinkKind::Ticket,
            provider: tracker.into(),
            external_id: self.key.clone(),
            url: self.url.clone(),
            title: self.title.clone(),
            state: self.status.clone(),
            phase: Some(self.phase.clone()),
            ci: None,
        }
    }
}

/// A comment on an imported task's issue, as the last sync saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct TaskComment {
    pub source_id: ImportSourceId,
    pub external_id: String,
    pub task_id: TaskId,
    /// The tracker's id of the author ([`ExternalPerson::id`]).
    pub author_id: String,
    pub author_name: String,
    /// The Stithy user the author is, when the source maps them.
    pub user_id: Option<UserId>,
    pub body: String,
    pub url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// How a tracker's person was matched to a Stithy user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    Email,
    Login,
    Name,
    /// Chosen by a person; syncs keep it.
    Hand,
}

impl MatchedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Login => "login",
            Self::Name => "name",
            Self::Hand => "hand",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "email" => Some(Self::Email),
            "login" => Some(Self::Login),
            "name" => Some(Self::Name),
            "hand" => Some(Self::Hand),
            _ => None,
        }
    }
}

/// A person a source's tracker named (an assignee or comment author), and
/// the Stithy user they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ImportPerson {
    pub source_id: ImportSourceId,
    pub external_id: String,
    pub name: String,
    pub login: Option<String>,
    /// Kept for matching; not sent to clients.
    #[serde(skip)]
    pub email: Option<String>,
    pub user_id: Option<UserId>,
    /// None: not matched (or, with a user of None and `Hand`, set to nobody).
    pub matched_by: Option<MatchedBy>,
    pub seen_at: i64,
}

/// A field of an imported task that follows its tracker while unedited here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SyncedField {
    Title,
    Description,
    Assignee,
}

impl SyncedField {
    pub fn label(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Description => "description",
            Self::Assignee => "assignee",
        }
    }
}

/// One tracker integration.
#[async_trait::async_trait]
pub trait Importer: Send + Sync {
    /// Tries the connection and credentials; returns what it reached ("Signed in as …").
    async fn check(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<String>;

    /// The issues matching the source's query.
    async fn fetch(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<Vec<ExternalItem>>;

    /// The current state of the given issues (by `ExternalItem::external_id`),
    /// whatever the source's filter, e.g. ones closed since they were imported.
    /// Ones that no longer exist are left out.
    async fn items(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _ids: &[String],
    ) -> anyhow::Result<Vec<ExternalItem>> {
        Ok(Vec::new())
    }

    /// The comments of an issue, oldest first (where [`ExternalItem::comments`] is None).
    async fn comments(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _item: &ExternalItem,
    ) -> anyhow::Result<Vec<ExternalComment>> {
        Ok(Vec::new())
    }

    /// Moves the issue (by [`ExternalItem::external_id`]) to the status with
    /// this name: a Jira transition that leads there, the forges' open or
    /// closed.
    async fn set_status(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _external_id: &str,
        _status: &str,
    ) -> anyhow::Result<()> {
        anyhow::bail!("this tracker's issues have no status Stithy can set")
    }

    /// Pull/merge requests from `branch` (forges only).
    async fn pull_requests(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _branch: &str,
    ) -> anyhow::Result<Vec<ExternalLink>> {
        Ok(Vec::new())
    }

    /// The current state of one pull/merge request by number (forges only).
    async fn pull_request(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _number: u64,
    ) -> anyhow::Result<Option<ExternalLink>> {
        Ok(None)
    }

    /// Opens a pull request (forges only).
    async fn open_pull_request(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _pr: &NewPullRequest,
    ) -> anyhow::Result<ExternalLink> {
        anyhow::bail!("this tracker can't open pull requests")
    }

    /// A pull request's state, head commit and comments (forges only).
    async fn pull_request_activity(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _number: u64,
    ) -> anyhow::Result<Option<PullRequestActivity>> {
        Ok(None)
    }

    /// The checks (CI) on a commit of the source's repository, none when
    /// nothing ran (forges only).
    async fn commit_checks(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _sha: &str,
    ) -> anyhow::Result<Option<crate::Checks>> {
        Ok(None)
    }

    /// Replies to a comment of a pull request; returns the reply's id (in
    /// the form of [`crate::ForgeComment::external_id`]).
    async fn reply(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _number: u64,
        _to: ReplyTo<'_>,
        _body: &str,
    ) -> anyhow::Result<String> {
        anyhow::bail!("this tracker can't reply on pull requests")
    }

    /// What people typed as the connection's query, as it is kept (a
    /// repository from its address, say), or why it can't be.
    async fn query(&self, query: &str) -> anyhow::Result<String> {
        let query = query.trim();
        anyhow::ensure!(!query.is_empty(), "say what to import");
        Ok(query.to_owned())
    }

    /// The address of the tracker's API that hosts a git remote (`git@github.com:acme/app.git`
    /// → `https://api.github.com`), when it is this tracker's.
    async fn address(&self, _remote: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }

    /// The repository a git remote or a link names, as a connection's query
    /// names it (forges only).
    async fn repository(&self, _url: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }

    /// What an address on this tracker is, when it is an issue's or a pull
    /// request's: its kind and its id as links name it (`ENG-12`,
    /// `acme/app#12`, GitLab's `grp/app!3`).
    async fn link(&self, _url: &str) -> anyhow::Result<Option<(LinkKind, String)>> {
        Ok(None)
    }

    /// The issue a reference names (a Jira key, `acme/app#12`, `#12` when
    /// `alone`: the project's only connection that numbers issues so), with
    /// its address when there is one: None when it isn't this connection's,
    /// Some(None) when it is and the issue isn't there.
    async fn issue(
        &self,
        _source: &ImportSource,
        _creds: &Credentials,
        _reference: &str,
        _url: Option<&str>,
        _alone: bool,
    ) -> anyhow::Result<Option<Option<ExternalItem>>> {
        Ok(None)
    }

    /// Who the account signs in to the pages site `site` as ("Signed in as
    /// …"), for a tracker with `[tracker.pages]`.
    async fn page_check(&self, _site: &str, _creds: &Credentials) -> anyhow::Result<String> {
        anyhow::bail!("this tracker reads no pages")
    }

    /// The page at `url` on the site `site` as it is now; None when it isn't
    /// there (any more).
    async fn page(&self, _site: &str, _creds: &Credentials, _url: &str) -> anyhow::Result<Option<SitePage>> {
        anyhow::bail!("this tracker reads no pages")
    }

    /// Reads a webhook delivery from the tracker: whether it carries the
    /// connection's secret (a signature, or the secret itself), and what
    /// happened. Nothing is fetched; Stithy syncs afterwards.
    async fn webhook(
        &self,
        _source: &ImportSource,
        _secret: &str,
        _delivery: &WebhookDelivery,
    ) -> anyhow::Result<WebhookOutcome> {
        anyhow::bail!("this tracker doesn't take webhooks")
    }
}

/// A webhook delivery as it arrived: its headers (names in lower case) and body.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookDelivery {
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// What a tracker made of a webhook delivery.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookOutcome {
    /// It carries the connection's secret; otherwise it is refused.
    pub verified: bool,
    /// Something changed that a sync would see (not, say, a ping).
    #[serde(default)]
    pub sync: bool,
    /// What happened, for the connection's line ("pull_request_review
    /// (approved) on #212").
    #[serde(default)]
    pub summary: String,
}

/// Sends imported items that match to one of the project's workflows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WorkflowRule {
    pub field: RuleField,
    /// Compared without regard to case.
    pub value: String,
    pub workflow_id: WorkflowId,
}

/// A tracker's label, or issue type, as a label here: e.g. the issue type
/// `Story` as `type::story`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LabelRename {
    #[serde(default = "label_field")]
    pub field: RuleField,
    /// The tracker's name, compared without regard to case.
    pub from: String,
    /// The label here; empty leaves a label out (an issue type gives none
    /// unless named).
    pub to: String,
}

fn label_field() -> RuleField {
    RuleField::Label
}

/// The labels an item gets here: its tracker's labels renamed (or left
/// out) by the map, then the labels the map gives its issue type.
pub fn map_labels(map: &[LabelRename], item: &ExternalItem) -> Vec<String> {
    let entry = |field: RuleField, name: &str| {
        map.iter()
            .find(|r| r.field == field && r.from.trim().eq_ignore_ascii_case(name.trim()))
            .map(|r| r.to.trim().to_owned())
    };
    let mut out: Vec<String> = item
        .labels
        .iter()
        .filter_map(|l| match entry(RuleField::Label, l) {
            Some(to) if to.is_empty() => None,
            Some(to) => Some(to),
            None => Some(l.clone()),
        })
        .collect();
    if let Some(to) = entry(RuleField::IssueType, &item.issue_type).filter(|t| !t.is_empty())
        && !item.issue_type.trim().is_empty()
    {
        out.push(to);
    }
    out
}

/// What of an imported item a rule looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RuleField {
    /// The tracker's kind of item, e.g. Jira's Story or Bug.
    IssueType,
    /// One of its labels.
    Label,
}

impl WorkflowRule {
    pub fn matches(&self, item: &ExternalItem) -> bool {
        let value = self.value.trim();
        match self.field {
            RuleField::IssueType => item.issue_type.eq_ignore_ascii_case(value),
            RuleField::Label => item.labels.iter().any(|l| l.eq_ignore_ascii_case(value)),
        }
    }
}

/// The workflow the first matching rule names, if any.
pub fn workflow_for_item(rules: &[WorkflowRule], item: &ExternalItem) -> Option<WorkflowId> {
    rules.iter().find(|r| r.matches(item)).map(|r| r.workflow_id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn repo_paths() {
        assert_eq!(repo_path("acme/app").as_deref(), Some("acme/app"));
        assert_eq!(
            repo_path("https://github.com/acme/app.git").as_deref(),
            Some("acme/app")
        );
        assert_eq!(
            repo_path("git@gitlab.com:grp/sub/app.git").as_deref(),
            Some("grp/sub/app")
        );
        assert_eq!(repo_path("app"), None);
        assert_eq!(repo_path("acme/../x"), None);
    }

    #[test]
    fn bitbucket_repositories() {
        assert_eq!(bitbucket_repo("PRJ/app").as_deref(), Some("PRJ/app"));
        assert_eq!(
            bitbucket_repo("https://bb.acme.com/projects/PRJ/repos/app/browse").as_deref(),
            Some("PRJ/app")
        );
        assert_eq!(
            bitbucket_repo("https://bb.acme.com/scm/prj/app.git").as_deref(),
            Some("prj/app")
        );
        assert_eq!(
            bitbucket_repo("ssh://git@bb.acme.com:7999/prj/app.git").as_deref(),
            Some("prj/app")
        );
        assert_eq!(
            bitbucket_repo("https://bb.acme.com/users/tom/repos/dots/browse").as_deref(),
            Some("~tom/dots")
        );
        assert_eq!(bitbucket_repo("app"), None);
    }

    use super::*;

    #[test]
    fn options_keep_the_trackers_filters_with_values_they_may_take() {
        let text = |key: &str| FilterField {
            key: key.into(),
            label: key.into(),
            hint: String::new(),
            placeholder: String::new(),
            default: String::new(),
            choices: Vec::new(),
        };
        let state = FilterField {
            default: "open".into(),
            choices: ["open", "closed", "all"]
                .map(|v| FilterChoice {
                    value: v.into(),
                    label: v.into(),
                })
                .into(),
            ..text("state")
        };
        let mut o = ImportOptions {
            filters: [
                ("assignee", " ann "),
                ("labels", ""),
                ("state", "merged"),
                ("team", "x"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
            ..ImportOptions::default()
        };
        o.fit(&[text("assignee"), text("labels"), state]);
        // Trimmed, empty ones gone, a value it may not take is its default, unknown ones dropped.
        let kept: Vec<(&str, &str)> = o.filters.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(kept, [("assignee", "ann"), ("state", "open")]);
        assert_eq!(o.filter("assignee"), Some("ann"));
        assert_eq!(o.filter("labels"), None);
    }

    #[test]
    fn the_first_rule_that_matches_picks_the_workflow() {
        let (planning, dev) = (WorkflowId::new(), WorkflowId::new());
        let rules = [
            WorkflowRule {
                field: RuleField::IssueType,
                value: "story".into(),
                workflow_id: planning,
            },
            WorkflowRule {
                field: RuleField::Label,
                value: "Bug ".into(),
                workflow_id: dev,
            },
        ];
        let item = |issue_type: &str, labels: &[&str]| ExternalItem {
            external_id: "1".into(),
            key: "ENG-1".into(),
            title: "t".into(),
            description: String::new(),
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            issue_type: issue_type.into(),
            status: String::new(),
            phase: "todo".into(),
            url: String::new(),
            assignee: None,
            updated_at: 0,
            comment_count: None,
            comments: None,
        };
        assert_eq!(workflow_for_item(&rules, &item("Story", &["bug"])), Some(planning));
        assert_eq!(workflow_for_item(&rules, &item("Task", &["bug"])), Some(dev));
        assert_eq!(workflow_for_item(&rules, &item("Task", &[])), None);
    }

    #[test]
    fn labels_and_issue_types_map_to_labels() {
        let rename = |field, from: &str, to: &str| LabelRename {
            field,
            from: from.into(),
            to: to.into(),
        };
        let map = [
            rename(RuleField::Label, "Backend", "area::backend"),
            rename(RuleField::Label, "wontfix", ""),
            rename(RuleField::IssueType, "story", "type::story"),
        ];
        let mut item = ExternalItem {
            external_id: "1".into(),
            key: "ENG-1".into(),
            title: "t".into(),
            description: String::new(),
            labels: vec!["backend".into(), "WONTFIX".into(), "ui".into()],
            issue_type: "Story".into(),
            status: String::new(),
            phase: "todo".into(),
            url: String::new(),
            assignee: None,
            updated_at: 0,
            comment_count: None,
            comments: None,
        };
        assert_eq!(map_labels(&map, &item), ["area::backend", "ui", "type::story"]);
        item.issue_type = "Bug".into();
        assert_eq!(map_labels(&map, &item), ["area::backend", "ui"]);
        assert_eq!(map_labels(&[], &item), ["backend", "WONTFIX", "ui"]);
    }
}
