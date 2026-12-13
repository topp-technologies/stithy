//! Plugins: what one says it is and brings (its manifest), what it
//! asks to be allowed, and what an admin granted it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::flow::{FlowContext, KindGroup, KindInfo};

/// `stithy-plugin.toml`: who the plugin is and what it brings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Lower case letters, digits and `-`: the first half of its kinds' ids
    /// (`github/pr_approved`).
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub author: Option<String>,
    /// Where the marketplace lists it, one category; left out, it follows
    /// from what it brings (a harness, a tracker, a channel, steps, a board
    /// view, tools: `categoryOf` in the web's marketplace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub category: Option<PluginCategory>,
    /// The kinds of node it brings: steps and gates.
    #[serde(default)]
    pub kinds: Vec<KindSpec>,
    #[serde(default)]
    pub permissions: Permissions,
    /// It is a coding agent's harness (world `harness`) instead of bringing kinds.
    #[serde(default)]
    pub harness: bool,
    /// It is a tracker (world `tracker`): which, and how its connections
    /// are filled in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tracker: Option<crate::TrackerInfo>,
    /// It is a notification channel (world `channel`): what each person who
    /// uses it fills in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub channel: Option<ChannelSpec>,
    /// The tools it offers coding agents (world `tool`).
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    /// What it shows in Stithy's pages: a board view, a tab on a task, a
    /// page of a project. Any plugin may bring them.
    #[serde(default)]
    pub views: Vec<ViewSpec>,
    /// It is long-lived (world `app`): one `call(op, request)` answers its
    /// events, timers, webhooks, hooks, what agents start with, and its
    /// steps, gates, tools and views' calls.
    #[serde(default)]
    pub app: bool,
    /// Tables it keeps in the server's database, made from this
    /// description on either backend (an app).
    #[serde(default)]
    pub tables: Vec<TableSpec>,
    /// It ships its own SQL (`migrations/sqlite/*.sql` and
    /// `migrations/postgres/*.sql` in its package) and sends SQL (an app).
    #[serde(default)]
    pub sql: bool,
    /// Hooks it offers other plugins: they implement them to change or
    /// refuse what it does.
    #[serde(default)]
    pub hooks: Vec<HookSpec>,
    /// Other plugins' hooks it implements.
    #[serde(default)]
    pub implements: Vec<HookUse>,
    /// What other plugins may ask of it (`hooks.send`): answered by its
    /// `request` op.
    #[serde(default)]
    pub requests: Vec<HookSpec>,
    /// Other plugins' requests it sends.
    #[serde(default)]
    pub sends: Vec<RequestUse>,
    /// The version of Stithy's plugin interface it is made for (`0.1`):
    /// before 1.0 it runs only where the interface is that version, from 1.0
    /// where the major version is the same and the minor one at least this
    /// ([`crate::catalog::runs_here`]).
    #[serde(default = "default_interface")]
    pub interface: String,
    /// Categories it adds to the marketplace: catalogs offer items of them
    /// (`automations/automation`), and adding one hands it to the plugin
    /// (an app's `catalog-item` call).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub catalog: Vec<CatalogCategory>,
}

/// What a plugin is for: the one category the marketplace lists it under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginCategory {
    /// Coding agents' harnesses.
    Agents,
    /// Trackers projects import issues from.
    Trackers,
    /// Workflows and automations: steps, gates, what runs them.
    Automation,
    /// The board and tasks: board views, lists of tasks.
    Board,
    /// What agents know and may call while they work.
    Knowledge,
    /// Costs, usage and how the work goes.
    Insight,
    /// Ways for people to be told.
    Notifications,
    Other,
}

/// A category of the marketplace a plugin adds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CatalogCategory {
    /// Lowercase letters, digits and `-`; catalogs name it `<plugin>/<name>`.
    pub name: String,
    /// What the marketplace calls it (`Automations`).
    pub label: String,
    /// What its items are, in a sentence.
    #[serde(default)]
    pub about: String,
    /// An item goes into a project, picked when adding it.
    #[serde(default)]
    pub project: bool,
    /// What the team library keeps of one of the plugin's things, and what
    /// adding it from there does: said where it is saved and added (the
    /// plugin answers `catalog-export`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(as = "Option<String>", optional)]
    pub shared: String,
}

fn default_interface() -> String {
    crate::catalog::DEFAULT_INTERFACE.to_owned()
}

/// A table a plugin keeps: every row has a text `id` besides its columns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct TableSpec {
    /// Lowercase letters, digits and `_`, starting with a letter.
    pub name: String,
    pub columns: std::collections::BTreeMap<String, ColumnType>,
    /// Columns looked up together, each list an index.
    #[serde(default)]
    pub indexes: Vec<Vec<String>>,
    /// Columns no two rows share, each list together.
    #[serde(default)]
    pub unique: Vec<Vec<String>>,
    /// Text columns searched by words (`search`).
    #[serde(default)]
    pub search: Vec<String>,
}

/// What a declared table's column holds; every column may be empty (null).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ColumnType {
    Text,
    /// A 64-bit integer.
    Int,
    Real,
    Bool,
    /// Any JSON value, kept as text.
    Json,
    Bytes,
}

/// A hook a plugin offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct HookSpec {
    /// Lowercase letters, digits and `_`.
    pub name: String,
    /// What it is asked and what an answer does.
    #[serde(default)]
    pub description: String,
}

/// Another plugin's request a plugin sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RequestUse {
    pub plugin: String,
    pub request: String,
}

/// Another plugin's hook a plugin implements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct HookUse {
    pub plugin: String,
    pub hook: String,
}

/// What a plugin may be told of (`events` in its permissions): the event's
/// name, and the part of the API it needs, since an event says as much.
pub const PLUGIN_EVENTS: [(&str, ApiScope); 17] = [
    ("project.removed", ApiScope::TasksRead),
    ("task.created", ApiScope::TasksRead),
    ("task.changed", ApiScope::TasksRead),
    ("task.removed", ApiScope::TasksRead),
    ("session.ended", ApiScope::AgentsRead),
    ("issue.imported", ApiScope::TasksRead),
    ("issue.closed", ApiScope::TasksRead),
    ("issue.commented", ApiScope::TasksRead),
    ("question.answered", ApiScope::TasksRead),
    // Where tasks are held up.
    ("task.moved", ApiScope::TasksRead),
    ("step.failed", ApiScope::TasksRead),
    ("gate.refused", ApiScope::TasksRead),
    ("rounds.used_up", ApiScope::TasksRead),
    ("terminal.closed", ApiScope::TasksRead),
    ("task.feedback", ApiScope::TasksRead),
    ("session.stuck", ApiScope::AgentsRead),
    ("usage.recorded", ApiScope::AgentsRead),
];

/// The words Postgres reserves, which can't name a column there unquoted
/// (and Stithy's SQL doesn't quote): a plugin's columns avoid them, so its
/// tables are the same on both backends.
const SQL_RESERVED: &[&str] = &[
    "all",
    "analyse",
    "analyze",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "asymmetric",
    "authorization",
    "binary",
    "both",
    "case",
    "cast",
    "check",
    "collate",
    "collation",
    "column",
    "concurrently",
    "constraint",
    "create",
    "cross",
    "current_catalog",
    "current_date",
    "current_role",
    "current_schema",
    "current_time",
    "current_timestamp",
    "current_user",
    "default",
    "deferrable",
    "desc",
    "distinct",
    "do",
    "else",
    "end",
    "except",
    "false",
    "fetch",
    "for",
    "foreign",
    "freeze",
    "from",
    "full",
    "grant",
    "group",
    "having",
    "ilike",
    "in",
    "initially",
    "inner",
    "intersect",
    "into",
    "is",
    "isnull",
    "join",
    "lateral",
    "leading",
    "left",
    "like",
    "limit",
    "localtime",
    "localtimestamp",
    "natural",
    "not",
    "notnull",
    "null",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "outer",
    "overlaps",
    "placing",
    "primary",
    "references",
    "returning",
    "right",
    "select",
    "session_user",
    "similar",
    "some",
    "symmetric",
    "system_user",
    "table",
    "tablesample",
    "then",
    "to",
    "trailing",
    "true",
    "union",
    "unique",
    "user",
    "using",
    "variadic",
    "verbose",
    "when",
    "where",
    "window",
    "with",
];

/// The physical name of a plugin's table, the same on both backends.
pub fn plugin_table(plugin: &str, table: &str) -> String {
    format!("p_{}__{}", plugin.replace('-', "_"), table)
}

/// The longest a table's physical name may be (PostgreSQL's identifiers).
pub const MAX_TABLE_NAME: usize = 63;

/// Where a view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ViewPlace {
    /// A view of a project's board, picked above it (Whose turn and Table are such views).
    Board,
    /// A tab on a task's page.
    Task,
    /// A section of a task's Details (beside its timeline), below Stithy's
    /// own: as tall as what it shows, and hidden while it shows nothing.
    TaskDetails,
    /// A page of its own in a project, in the header.
    Page,
    /// The plugin's own settings, on its marketplace page for admins: not a
    /// project's, so it reaches no project's API, only its WebAssembly.
    Settings,
    /// A section of a project's settings, below Stithy's own.
    ProjectSettings,
    /// A page outside projects, in the menu: not a project's, so what it
    /// reaches of the API is whatever the person looking may see.
    Home,
    /// Above the project assistant's conversation, while its `badge` says
    /// it has something to show (a proposal of the plugin's to look at).
    Assistant,
    /// In Stithy's own dialog, opened by a view (`stithy.dialog`): another
    /// plugin's page may offer it (knowledge's entries' buttons), with what
    /// to show as its `at`.
    Dialog,
    /// In a workflow's editor: a button in its bar (with the `badge`) opens
    /// it beside the canvas, for that workflow (`stithy.workflow`).
    Workflow,
}

impl ViewPlace {
    /// It shows in a project (and its calls are that project's).
    pub fn in_project(self) -> bool {
        !matches!(self, Self::Settings | Self::Home)
    }
}

/// A view a plugin brings: its own page from the package's `view/` folder,
/// shown in a sandboxed frame that reaches Stithy only through the bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ViewSpec {
    /// Lowercase letters, digits and `-`, unique among the plugin's views.
    pub id: String,
    /// What the switch, the tab or the header calls it.
    pub name: String,
    pub place: ViewPlace,
    /// Its page in the package's `view/` folder; default `index.html`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub entry: Option<String>,
    /// A page or task tab: a call of its plugin's WebAssembly (`view` op
    /// or `handle`) answering a number, shown beside its name when above
    /// zero ("3 to review"); asked again when the plugin says its views
    /// changed. Beside the assistant: whether it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub badge: Option<String>,
    /// A page: words in Stithy's texts (a task's description, an agent's
    /// answer) that lead to it, as a regular expression (`\bK\d+\b`): they
    /// become links to the page with the words as its `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub links: Option<String>,
    /// A page: its icon in the menu, one of [`VIEW_ICONS`]; a puzzle piece
    /// when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon: Option<String>,
    /// Shown only on a server where more than one person signs in: what
    /// is about other people (their budgets, say).
    #[serde(default)]
    pub several_people: bool,
}

/// The icons a plugin's page may have in the menu.
pub const VIEW_ICONS: &[&str] = &[
    "book",
    "bot",
    "calendar",
    "chart",
    "clock",
    "flag",
    "gauge",
    "inbox",
    "lightbulb",
    "list",
    "map",
    "puzzle",
    "rocket",
    "shield",
    "star",
    "zap",
];

/// A file's path under a package's `view/` folder, if it is one: relative,
/// without `..`, of plain names.
pub fn view_path(path: &str) -> Option<&str> {
    let ok = !path.is_empty()
        && path.len() <= 200
        && !path.starts_with('/')
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        });
    ok.then_some(path)
}

impl Manifest {
    /// It brings views and nothing that runs: its package needs no
    /// `plugin.wasm`.
    pub fn views_only(&self) -> bool {
        !self.views.is_empty()
            && self.kinds.is_empty()
            && self.tools.is_empty()
            && !self.harness
            && self.tracker.is_none()
            && self.channel.is_none()
            && !self.app
    }

    /// What keeps it from being a person's own plugin: only views and
    /// agent tools act as one person; steps, gates, harnesses, trackers
    /// and channels are everyone's. None: it may be.
    pub fn not_personal(&self) -> Option<&'static str> {
        if self.app {
            Some("a long-lived plugin (tables, events, hooks) is for everyone")
        } else if !self.kinds.is_empty() {
            Some("its steps and gates are for everyone's workflows")
        } else if self.harness {
            Some("a harness is for everyone")
        } else if self.tracker.is_some() {
            Some("a tracker is for everyone")
        } else if self.channel.is_some() {
            Some("a notification channel is for everyone")
        } else if self.views.is_empty() && self.tools.is_empty() {
            Some("it brings no views or tools")
        } else if !self.permissions.files.is_empty() || !self.permissions.programs.is_empty() {
            Some("only a harness reaches agents' files and programs")
        } else {
            None
        }
    }
}

impl ViewSpec {
    /// The file the frame opens, under `view/`.
    pub fn entry(&self) -> &str {
        self.entry.as_deref().unwrap_or("index.html")
    }
}

/// A part of Stithy's API a plugin's views may use, through the page's
/// bridge and as the person viewing them. A `write` (or `start`, `drive`)
/// scope also reads its part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
pub enum ApiScope {
    /// The board, the workflows, tasks and everything on them.
    #[serde(rename = "tasks.read")]
    TasksRead,
    /// Create, edit, move (gates apply), note, label, link and delete tasks.
    #[serde(rename = "tasks.write")]
    TasksWrite,
    /// The project's agents: their state, chat and output.
    #[serde(rename = "agents.read")]
    AgentsRead,
    /// Start agents on tasks.
    #[serde(rename = "agents.start")]
    AgentsStart,
    /// Prompt, answer, stop, resume and fork agents.
    #[serde(rename = "agents.drive")]
    AgentsDrive,
    /// Worktrees, their changes, diffs, files and review comments.
    #[serde(rename = "code.read")]
    CodeRead,
    /// Review comments, and creating and removing worktrees.
    #[serde(rename = "code.write")]
    CodeWrite,
    /// The people who may sign in, their names and pictures.
    #[serde(rename = "people.read")]
    PeopleRead,
    /// Propose a change to a workflow, which a person who may change it
    /// applies or discards (the proposal card of the workflow editor).
    #[serde(rename = "workflows.propose")]
    WorkflowsPropose,
}

impl ApiScope {
    pub const ALL: [ApiScope; 9] = [
        ApiScope::TasksRead,
        ApiScope::TasksWrite,
        ApiScope::AgentsRead,
        ApiScope::AgentsStart,
        ApiScope::AgentsDrive,
        ApiScope::CodeRead,
        ApiScope::CodeWrite,
        ApiScope::PeopleRead,
        ApiScope::WorkflowsPropose,
    ];

    /// Its name in a manifest: `tasks.read`.
    pub fn as_str(self) -> &'static str {
        match self {
            ApiScope::TasksRead => "tasks.read",
            ApiScope::TasksWrite => "tasks.write",
            ApiScope::AgentsRead => "agents.read",
            ApiScope::AgentsStart => "agents.start",
            ApiScope::AgentsDrive => "agents.drive",
            ApiScope::CodeRead => "code.read",
            ApiScope::CodeWrite => "code.write",
            ApiScope::PeopleRead => "people.read",
            ApiScope::WorkflowsPropose => "workflows.propose",
        }
    }

    /// Whether having `self` allows `scope` (a write scope reads too).
    pub fn covers(self, scope: ApiScope) -> bool {
        self == scope || self.reads() == scope
    }

    /// The read scope a stronger one includes.
    pub fn reads(self) -> ApiScope {
        match self {
            ApiScope::TasksWrite | ApiScope::WorkflowsPropose => ApiScope::TasksRead,
            ApiScope::AgentsStart | ApiScope::AgentsDrive => ApiScope::AgentsRead,
            ApiScope::CodeWrite => ApiScope::CodeRead,
            other => other,
        }
    }
}

/// A tool a plugin offers coding agents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ToolSpec {
    /// Its name among the plugin's: lowercase letters, digits and `_`.
    pub name: String,
    /// What it does, for the agent to know when to call it.
    pub description: String,
    /// Its arguments, as a JSON Schema object; none: it takes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Record<string, unknown>")]
    pub input: Option<serde_json::Value>,
}

/// A plugin's tools as agents in its projects get them (`GET /api/agent-tools`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AgentToolGroup {
    /// The plugin's id: in a `leave_out` list, all of its tools.
    pub plugin: String,
    pub name: String,
    /// The projects it is used in; none: all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub projects: Option<Vec<crate::ProjectId>>,
    pub tools: Vec<AgentToolEntry>,
}

/// One view of a running plugin, with what it was allowed
/// (`GET /api/plugin-views`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PluginView {
    pub plugin: String,
    /// The plugin's name.
    pub plugin_name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub author: Option<String>,
    pub view: ViewSpec,
    /// The plugin comes with Stithy (from its official catalog): its views
    /// show as Stithy's own, without a plugin's by-line.
    #[serde(default)]
    pub official: bool,
    /// The parts of the API it was allowed, as the viewer.
    pub api: Vec<ApiScope>,
    /// The viewer's working copy of the plugin, which they develop,
    /// in place of the installed version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dev: Option<DevVersion>,
}

/// Where a plugin's working copy is, for the one who develops it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DevVersion {
    /// Names its files: `/plugins/<id>/dev/<token>/<file>`.
    pub token: String,
    /// The worktree it is in: a change there reloads its views.
    pub worktree_id: crate::WorktreeId,
    pub collection_id: crate::PluginCollectionId,
    /// Why its WebAssembly doesn't run, if it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub problem: Option<String>,
}

/// One of a plugin's tools, by the name agents call it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AgentToolEntry {
    /// `<plugin>_<tool>`, `-` as `_`: what a `leave_out` list names.
    pub name: String,
    /// Its name among the plugin's.
    pub tool: String,
    pub description: String,
}

/// A notification channel's part of the manifest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ChannelSpec {
    /// A person's settings for it (where to send: a name, a channel, an
    /// address), as a JSON Schema object like a kind's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Record<string, unknown>")]
    pub schema: Option<serde_json::Value>,
}

/// In a tracker's `http`: the host of each connection's address (a Jira
/// site, a self-hosted GitLab), as an admin or project owner sets it up.
pub const CONNECTION_HOST: &str = "{connection}";

/// In `http`: every host on the internet (a plugin that follows links
/// people give it, such as the pages knowledge cites).
pub const ANY_HOST: &str = "*";

/// A kind of node a plugin brings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct KindSpec {
    /// Its id within the plugin (`pr_approved`).
    pub id: String,
    /// `action` (a step) or `gate`.
    pub group: KindGroup,
    pub label: String,
    #[serde(default)]
    pub hint: String,
    /// Where it may be used; by default a step anywhere, a gate in workflows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contexts: Vec<FlowContext>,
    /// A step that can fail (it calls a service, an agent may give up): it
    /// gets "If it fails" in the editors. Without it, only "Then".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub can_fail: bool,
    /// Its settings, as a JSON Schema object (`properties` of strings,
    /// numbers, booleans and choices); the editors draw a form from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Record<string, unknown>")]
    pub schema: Option<serde_json::Value>,
}

/// What a plugin asks to be allowed, besides its log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    /// Keys and values of its own, up to this many KiB.
    #[serde(default)]
    pub storage_kib: u32,
    /// Hosts it may send HTTP requests to: `api.github.com`, `*.atlassian.net`;
    /// a tracker also [`CONNECTION_HOST`].
    #[serde(default)]
    pub http: Vec<String>,
    /// Those hosts may be in private networks (an on-premises server).
    #[serde(default)]
    pub private_network: bool,
    /// A harness: places in its agents' accounts it reads and writes, and
    /// its agents may change in a sandbox: `~/.claude`, `$CLAUDE_CONFIG_DIR`.
    #[serde(default)]
    pub files: Vec<String>,
    /// A harness: programs it runs in its agents' accounts, by name (`claude`).
    #[serde(default)]
    pub programs: Vec<String>,
    /// Its views: the parts of Stithy's API they may use, as the viewer.
    #[serde(default)]
    pub api: Vec<ApiScope>,
    /// Its tables and SQL in the server's database, up to this many KiB.
    #[serde(default)]
    pub database_kib: u32,
    /// What it is told of (`task.created`, …, see [`PLUGIN_EVENTS`]).
    #[serde(default)]
    pub events: Vec<String>,
    /// Addresses others may send it requests to
    /// (`/api/plugins/<id>/hooks/<name>`), by name; it checks who sent them.
    #[serde(default)]
    pub webhooks: Vec<String>,
    /// It adds to what agents start with (their first prompt).
    #[serde(default)]
    pub agent_context: bool,
    /// What it may ask people to let it do as them in the background (with
    /// no one looking): the parts of the API, each person choosing.
    #[serde(default)]
    pub act_as: Vec<ApiScope>,
    /// It reads issues and pages through the projects' connections (their
    /// trackers and pages sites), with their accounts.
    #[serde(default)]
    pub connections: bool,
    /// It lists and calls the tools of the projects' MCP servers, in the
    /// project's sandbox, as the account of the person it names.
    #[serde(default)]
    pub mcp: bool,
    /// It reads the projects' repositories: files on a branch or in a
    /// task's working copy, and what a task changed.
    #[serde(default)]
    pub repository: bool,
    /// It runs steps of the catalog (create a task, start an agent, run a
    /// command…) in the projects, as people who let it act as them; each
    /// kind also needs its part of the API.
    #[serde(default)]
    pub steps: bool,
    /// It tells people that something needs them, among their needs and as
    /// they chose to hear of them.
    #[serde(default)]
    pub needs: bool,
    /// It pauses agents (a project's, a task's, a person's) until it lets
    /// them go on: running ones stop, new ones don't start.
    #[serde(default)]
    pub holds: bool,
    /// It sends e-mail, the way the server sends its own (its `[email]`).
    #[serde(default)]
    pub mail: bool,
}

impl Permissions {
    /// Asks for nothing an admin has to think about.
    pub fn is_empty(&self) -> bool {
        self.storage_kib == 0
            && self.http.is_empty()
            && !self.private_network
            && self.files.is_empty()
            && self.programs.is_empty()
            && self.api.is_empty()
            && self.database_kib == 0
            && self.events.is_empty()
            && self.webhooks.is_empty()
            && !self.agent_context
            && self.act_as.is_empty()
            && !self.connections
            && !self.mcp
            && !self.repository
            && !self.steps
            && !self.needs
            && !self.holds
            && !self.mail
    }

    /// Whether its views may use `scope` (a write scope reads too).
    pub fn allows_api(&self, scope: ApiScope) -> bool {
        self.api.iter().any(|s| *s == scope || s.reads() == scope)
    }

    /// Whether it may ask people to let it use `scope` as them.
    pub fn allows_act_as(&self, scope: ApiScope) -> bool {
        self.act_as.iter().any(|s| *s == scope || s.reads() == scope)
    }

    /// Asks for nothing beyond `other`.
    pub fn asks_no_more_than(&self, other: &Permissions) -> bool {
        self.within(other) == *self
    }

    /// Only what both allow: a grant never adds to what was asked.
    pub fn within(&self, asked: &Permissions) -> Permissions {
        Permissions {
            storage_kib: self.storage_kib.min(asked.storage_kib),
            http: self.http.iter().filter(|h| asked.http.contains(h)).cloned().collect(),
            private_network: self.private_network && asked.private_network,
            files: self.files.iter().filter(|f| asked.files.contains(f)).cloned().collect(),
            programs: self
                .programs
                .iter()
                .filter(|p| asked.programs.contains(p))
                .cloned()
                .collect(),
            api: self.api.iter().filter(|s| asked.allows_api(**s)).copied().collect(),
            database_kib: self.database_kib.min(asked.database_kib),
            events: self
                .events
                .iter()
                .filter(|e| asked.events.contains(e))
                .cloned()
                .collect(),
            webhooks: self
                .webhooks
                .iter()
                .filter(|w| asked.webhooks.contains(w))
                .cloned()
                .collect(),
            agent_context: self.agent_context && asked.agent_context,
            act_as: self
                .act_as
                .iter()
                .filter(|s| asked.allows_act_as(**s))
                .copied()
                .collect(),
            connections: self.connections && asked.connections,
            mcp: self.mcp && asked.mcp,
            repository: self.repository && asked.repository,
            steps: self.steps && asked.steps,
            needs: self.needs && asked.needs,
            holds: self.holds && asked.holds,
            mail: self.mail && asked.mail,
        }
    }

    /// Whether `host` may be reached (`*.x.com` covers `a.x.com`, not
    /// `x.com`; `*` covers every host, on private networks only with
    /// `private_network`); `connection` is the host of the
    /// address the call is for, when the plugin may reach its connections.
    pub fn allows_host(&self, host: &str) -> bool {
        self.allows_host_for(host, None)
    }

    pub fn allows_host_for(&self, host: &str, connection: Option<&str>) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.http.iter().any(|pattern| match pattern.strip_prefix("*.") {
            _ if pattern == ANY_HOST => true,
            _ if pattern == CONNECTION_HOST => {
                connection.is_some_and(|c| c.trim_end_matches('.').eq_ignore_ascii_case(&host))
            }
            Some(domain) => host.ends_with(&format!(".{domain}")),
            None => host == pattern.to_ascii_lowercase(),
        })
    }
}

/// Whether a plugin runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginState {
    /// Installed, waiting for an admin to grant what it asks.
    NeedsGrant,
    Running,
    /// Turned off by an admin.
    Disabled,
    /// Stopped after failing too often; Restart brings it back.
    Stopped,
    /// Removed, its data kept: installed again, it has it back.
    Removed,
}

/// What removing a plugin does: each part it adds, where it is used, and
/// what becomes of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct RemovalReport {
    pub parts: Vec<RemovedPart>,
    /// Why it can't be removed now (a harness's sessions still run).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub blocked: Option<String>,
    /// It keeps data (what it stored, its tables): kept unless asked to delete it.
    pub keeps_data: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct RemovedPart {
    /// "Node type “Post to Slack”", "Page “Backlog”".
    pub name: String,
    pub effect: Effect,
    /// What it does to the uses: "Their steps stop working".
    pub says: String,
    pub uses: Vec<PartUse>,
}

/// What becomes of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Something uses it and stops working.
    Breaks,
    /// It goes; nothing that stays depends on it.
    Disappears,
    /// It stays (what it kept).
    Stays,
}

/// A place a part is used, with a link to it in the web UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PartUse {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub link: Option<String>,
}

/// An installed plugin, as the marketplace shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PluginInfo {
    pub manifest: Manifest,
    /// What it may do: at most what its manifest asks.
    pub granted: Permissions,
    pub state: PluginState,
    /// Why it was stopped, or what didn't load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub problem: Option<String>,
    /// The catalog it was installed from (`stithy`, the official one);
    /// none: uploaded. Its catalog's newer versions update it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub catalog: Option<String>,
    /// The version it had before its last update, kept to go back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub previous: Option<String>,
    /// A newer version people said "not now" to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub skipped: Option<String>,
    /// Used only in the projects it is turned on for; none: in all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub projects: Option<Vec<crate::ProjectId>>,
    /// The harness it is, while it runs (a harness plugin).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub harness: Option<crate::HarnessId>,
    /// The SHA-256 of its WebAssembly.
    pub sha256: String,
    /// A person's own plugin: theirs. None: for everyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub owner: Option<crate::UserId>,
    /// Everyone's plugin whose views and tools only these groups' members
    /// use (none: nobody); left out: everyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub groups: Option<Vec<crate::UserGroupId>>,
    pub installed_at: i64,
    pub updated_at: i64,
}

/// A person who turned a person's own plugin on: what they allowed it and
/// where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PluginUse {
    pub user: crate::UserId,
    /// At most what its manifest asks.
    pub granted: Permissions,
    /// What it asked when they last allowed it.
    pub asked: Permissions,
    /// Used only in these of their projects; none: in all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub projects: Option<Vec<crate::ProjectId>>,
    pub turned_on_at: i64,
}

impl PluginUse {
    /// An update asks for more than they allowed it before: until they
    /// allow it again, it runs with what it had.
    pub fn asks_more(&self, now_asked: &Permissions) -> bool {
        !now_asked.asks_no_more_than(&self.asked)
    }
}

/// What kind of thing a plugin did, for the audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AuditKind {
    /// Changed something through Stithy's API (a view, its WebAssembly).
    Change,
    /// Started, prompted or stopped an agent.
    Start,
    /// A request to another host.
    Request,
    /// Someone allowed it something, turned it on or off, or limited it.
    Grant,
    /// It was refused: not allowed, or the policy.
    Refused,
    /// An agent called one of its tools.
    Tool,
    /// The organisation's plugin policy changed (no plugin).
    Policy,
}

impl AuditKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Change => "change",
            Self::Start => "start",
            Self::Request => "request",
            Self::Grant => "grant",
            Self::Refused => "refused",
            Self::Tool => "tool",
            Self::Policy => "policy",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "change" => Self::Change,
            "start" => Self::Start,
            "request" => Self::Request,
            "grant" => Self::Grant,
            "refused" => Self::Refused,
            "tool" => Self::Tool,
            "policy" => Self::Policy,
            _ => return None,
        })
    }
}

/// One line of what plugins did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PluginAuditLine {
    pub at: i64,
    /// None: about no one plugin (the policy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plugin: Option<String>,
    /// Whom it acted as, or who did it (a grant); none: the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub actor: Option<crate::UserId>,
    pub kind: AuditKind,
    /// In words: "PATCH /projects/…/tasks/…", "GET https://deploy.internal/status".
    pub what: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project: Option<crate::ProjectId>,
    /// "done", "200", "not allowed: …".
    pub result: String,
}

/// Reads through a plugin on one day, counted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PluginAuditReads {
    /// YYYY-MM-DD, UTC.
    pub day: String,
    pub plugin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub actor: Option<crate::UserId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project: Option<crate::ProjectId>,
    pub count: i64,
}

/// One line of a plugin's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PluginLogLine {
    pub at: i64,
    /// `debug`, `info`, `warn`, `error`; `failure` for a call that crashed,
    /// timed out or ran out of memory.
    pub level: String,
    pub message: String,
}

const MAX_ID: usize = 40;

impl Manifest {
    pub fn parse(toml_text: &str) -> Result<Self, String> {
        let manifest: Self = toml::from_str(toml_text).map_err(|e| format!("stithy-plugin.toml: {e}"))?;
        manifest.check()?;
        Ok(manifest)
    }

    /// Its id and its kinds' are well formed, its kinds are steps or gates and
    /// none twice, a gate only in workflows.
    pub fn check(&self) -> Result<(), String> {
        let id_ok = |id: &str, extra: char| {
            !id.is_empty()
                && id.len() <= MAX_ID
                && id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == extra)
        };
        if !id_ok(&self.id, '-') {
            return Err(format!(
                "the id “{}” must be lower case letters, digits and -, starting with a letter",
                self.id
            ));
        }
        if self.name.trim().is_empty() || self.version.trim().is_empty() {
            return Err("a plugin needs a name and a version".into());
        }
        if !crate::catalog::runs_here(&self.interface) {
            return Err(format!(
                "it is made for Stithy's plugin interface {}; this Stithy offers {}.{}",
                self.interface,
                crate::catalog::INTERFACE_MAJOR,
                crate::catalog::INTERFACE_MINOR
            ));
        }
        if self.harness && !self.kinds.is_empty() {
            return Err("a harness plugin brings no kinds of node".into());
        }
        if let Some(tracker) = &self.tracker {
            let id = &tracker.id;
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                return Err(format!(
                    "a tracker's id is lower case letters, digits and dashes (“{id}” isn't)"
                ));
            }
            if tracker.label.trim().is_empty() {
                return Err("a tracker needs a label".into());
            }
            for (i, f) in tracker.filters.iter().enumerate() {
                let key = &f.key;
                if key.is_empty()
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                {
                    return Err(format!(
                        "a tracker filter's key is lower case letters, digits and _ (“{key}” isn't)"
                    ));
                }
                if tracker.filters[..i].iter().any(|o| &o.key == key) {
                    return Err(format!("the tracker has two filters “{key}”"));
                }
                if !f.default.is_empty() && !f.choices.is_empty() && !f.choices.iter().any(|c| c.value == f.default) {
                    return Err(format!(
                        "the tracker filter “{key}” has a default that isn't one of its choices"
                    ));
                }
            }
            if let Some(pages) = &tracker.pages
                && pages.label.trim().is_empty()
            {
                return Err("a tracker's pages need a label".into());
            }
            if self.harness || !self.kinds.is_empty() {
                return Err("a tracker plugin is neither a harness nor brings kinds of node".into());
            }
        }
        if let Some(channel) = &self.channel {
            if self.harness || self.tracker.is_some() || !self.kinds.is_empty() {
                return Err(
                    "a notification channel is neither a harness nor a tracker, and brings no kinds of node".into(),
                );
            }
            if channel
                .schema
                .as_ref()
                .is_some_and(|s| s.get("properties").is_some_and(|p| !p.is_object()))
            {
                return Err("the channel's schema's properties must be an object".into());
            }
        }
        let mut views = std::collections::HashSet::new();
        for view in &self.views {
            if !id_ok(&view.id, '-') {
                return Err(format!(
                    "the view id “{}” must be lower case letters, digits and -, starting with a letter",
                    view.id
                ));
            }
            if !views.insert((view.place, view.id.as_str())) {
                return Err(format!("the view “{}” is there twice", view.id));
            }
            if view.name.trim().is_empty() {
                return Err(format!("the view “{}” needs a name", view.id));
            }
            if let Some(links) = &view.links
                && (view.place != ViewPlace::Page || links.is_empty() || links.len() > 100)
            {
                return Err(format!(
                    "the view “{}”'s links: a page's, a regular expression of at most 100 characters",
                    view.id
                ));
            }
            if view.place == ViewPlace::Assistant && view.badge.is_none() {
                return Err(format!(
                    "the view “{}” beside the assistant needs a badge: it shows while that is above zero",
                    view.id
                ));
            }
            if let Some(icon) = &view.icon
                && !VIEW_ICONS.contains(&icon.as_str())
            {
                return Err(format!(
                    "the view “{}”'s icon “{icon}” isn't one of {}",
                    view.id,
                    VIEW_ICONS.join(", ")
                ));
            }
            if crate::plugin::view_path(view.entry()).is_none() {
                return Err(format!(
                    "the view “{}”'s entry “{}” isn't a file in view/",
                    view.id,
                    view.entry()
                ));
            }
        }
        self.check_app()?;
        if !self.catalog.is_empty() && !self.app {
            return Err("only a long-lived plugin (app = true) adds categories to the marketplace".into());
        }
        for (i, c) in self.catalog.iter().enumerate() {
            let good = !c.name.is_empty()
                && c.name.len() <= 40
                && c.name.starts_with(|ch: char| ch.is_ascii_lowercase())
                && c.name
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-');
            if !good {
                return Err(format!(
                    "the category name “{}” isn't one: lowercase letters, digits and -, starting with a letter",
                    c.name
                ));
            }
            if c.label.trim().is_empty() {
                return Err(format!("the category “{}” has no label", c.name));
            }
            if self.catalog[..i].iter().any(|o| o.name == c.name) {
                return Err(format!("the category “{}” is there twice", c.name));
            }
        }
        if !self.tools.is_empty() {
            if self.harness || self.tracker.is_some() || self.channel.is_some() || (!self.kinds.is_empty() && !self.app)
            {
                return Err(
                    "a plugin with tools is neither a harness, a tracker nor a channel, and brings no kinds of node"
                        .into(),
                );
            }
            let mut seen = std::collections::HashSet::new();
            for tool in &self.tools {
                let good = tool.name.len() <= 40
                    && tool.name.starts_with(|c: char| c.is_ascii_lowercase())
                    && tool
                        .name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                if !good {
                    return Err(format!(
                        "the tool name “{}” isn't one: lowercase letters, digits and _, starting with a letter",
                        tool.name
                    ));
                }
                if !seen.insert(tool.name.as_str()) {
                    return Err(format!("the tool “{}” is there twice", tool.name));
                }
                if tool.description.trim().is_empty() {
                    return Err(format!("the tool “{}” says nothing of what it does", tool.name));
                }
                if tool
                    .input
                    .as_ref()
                    .is_some_and(|s| s.get("type").and_then(|t| t.as_str()) != Some("object"))
                {
                    return Err(format!("the tool “{}”'s input must be a JSON Schema object", tool.name));
                }
            }
        }
        let account = &self.permissions;
        if !self.harness && !(account.files.is_empty() && account.programs.is_empty()) {
            return Err("only a harness plugin can ask for files and programs".into());
        }
        for place in &account.files {
            crate::fence::check_place(place)?;
        }
        for program in &account.programs {
            crate::fence::check_program(program)?;
        }
        let mut seen = std::collections::HashSet::new();
        for kind in &self.kinds {
            if !id_ok(&kind.id, '_') {
                return Err(format!(
                    "the kind “{}” must be lower case letters, digits and _, starting with a letter",
                    kind.id
                ));
            }
            if !seen.insert(&kind.id) {
                return Err(format!("the kind “{}” is there twice", kind.id));
            }
            match kind.group {
                KindGroup::Action | KindGroup::Gate => {}
                KindGroup::Trigger | KindGroup::Move => {
                    return Err(format!(
                        "the kind “{}”: plugins bring steps and gates (triggers come with integrations)",
                        kind.id
                    ));
                }
            }
            if kind.group == KindGroup::Gate && kind.contexts.contains(&FlowContext::Project) {
                return Err(format!(
                    "the gate “{}”: gates guard a task's states, so only in workflows",
                    kind.id
                ));
            }
            if let Some(schema) = &kind.schema
                && schema.get("properties").is_some_and(|p| !p.is_object())
            {
                return Err(format!(
                    "the kind “{}”: its schema's properties must be an object",
                    kind.id
                ));
            }
        }
        for host in &self.permissions.http {
            if host == CONNECTION_HOST {
                if self.tracker.is_none() {
                    return Err(format!("only a tracker plugin can ask for {CONNECTION_HOST}"));
                }
                continue;
            }
            if host == ANY_HOST {
                continue;
            }
            let bare = host.strip_prefix("*.").unwrap_or(host);
            if bare.is_empty() || bare.contains(['/', ':', '*', ' ']) {
                return Err(format!(
                    "“{host}” isn't a host (e.g. api.github.com or *.atlassian.net)"
                ));
            }
        }
        Ok(())
    }

    /// What only a long-lived plugin (world `app`) has is well formed, and
    /// only there.
    fn check_app(&self) -> Result<(), String> {
        let name_ok = |name: &str| {
            !name.is_empty()
                && name.len() <= 40
                && name.starts_with(|c: char| c.is_ascii_lowercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        };
        let asked = &self.permissions;
        if !self.app {
            let only_app = !self.tables.is_empty()
                || self.sql
                || !self.hooks.is_empty()
                || !self.implements.is_empty()
                || !self.requests.is_empty()
                || !self.sends.is_empty()
                || asked.database_kib > 0
                || !asked.events.is_empty()
                || !asked.webhooks.is_empty()
                || asked.agent_context
                || !asked.act_as.is_empty()
                || asked.connections
                || asked.mcp
                || asked.repository
                || asked.steps
                || asked.needs
                || asked.holds
                || asked.mail;
            if only_app {
                return Err(
                    "tables, SQL, hooks, events, webhooks, agent context, acting as people, connections, \
                            MCP, the repository, steps, needs, holds and mail need `app = true`"
                        .into(),
                );
            }
            return Ok(());
        }
        if self.harness || self.tracker.is_some() || self.channel.is_some() {
            return Err("a long-lived plugin (app) is neither a harness, a tracker nor a channel".into());
        }
        if (!self.tables.is_empty() || self.sql) && asked.database_kib == 0 {
            return Err("tables and SQL need `database_kib` in its permissions".into());
        }
        let mut tables = std::collections::HashSet::new();
        for table in &self.tables {
            if !name_ok(&table.name) {
                return Err(format!(
                    "the table name “{}” isn't one: lowercase letters, digits and _, starting with a letter",
                    table.name
                ));
            }
            if !tables.insert(table.name.as_str()) {
                return Err(format!("the table “{}” is there twice", table.name));
            }
            if plugin_table(&self.id, &table.name).len() > MAX_TABLE_NAME {
                return Err(format!(
                    "the table “{}”: with the plugin's id its name is longer than {MAX_TABLE_NAME}",
                    table.name
                ));
            }
            if table.columns.is_empty() {
                return Err(format!("the table “{}” has no columns", table.name));
            }
            for column in table.columns.keys() {
                if !name_ok(column) || column == "id" || column.starts_with("search_") {
                    return Err(format!(
                        "the table “{}”: “{column}” can't be a column's name (lowercase letters, digits and _; not id, not search_…)",
                        table.name
                    ));
                }
                if SQL_RESERVED.contains(&column.as_str()) {
                    return Err(format!(
                        "the table “{}”: “{column}” is a word SQL reserves (in Postgres): name the column otherwise",
                        table.name
                    ));
                }
            }
            for list in table.indexes.iter().chain(&table.unique) {
                if list.is_empty() {
                    return Err(format!("the table “{}” has an index of no columns", table.name));
                }
                if let Some(missing) = list.iter().find(|c| *c != "id" && !table.columns.contains_key(*c)) {
                    return Err(format!("the table “{}” has no column “{missing}”", table.name));
                }
            }
            for column in &table.search {
                if table.columns.get(column) != Some(&ColumnType::Text) {
                    return Err(format!(
                        "the table “{}”: only its text columns can be searched (“{column}”)",
                        table.name
                    ));
                }
            }
        }
        let mut hooks = std::collections::HashSet::new();
        for hook in &self.hooks {
            if !name_ok(&hook.name) || !hooks.insert(hook.name.as_str()) {
                return Err(format!("the hook “{}” is badly named or there twice", hook.name));
            }
        }
        let mut requests = std::collections::HashSet::new();
        for r in &self.requests {
            if !name_ok(&r.name) || !requests.insert(r.name.as_str()) {
                return Err(format!("the request “{}” is badly named or there twice", r.name));
            }
        }
        for used in &self.sends {
            if used.plugin == self.id || !name_ok(&used.request) {
                return Err(format!(
                    "“{}/{}” isn't another plugin's request",
                    used.plugin, used.request
                ));
            }
        }
        for used in &self.implements {
            if used.plugin == self.id || !name_ok(&used.hook) {
                return Err(format!("“{}/{}” isn't another plugin's hook", used.plugin, used.hook));
            }
        }
        for event in &asked.events {
            if !PLUGIN_EVENTS.iter().any(|(name, _)| name == event) {
                return Err(format!("“{event}” isn't an event a plugin can be told of"));
            }
        }
        for hook in &asked.webhooks {
            if !name_ok(hook) {
                return Err(format!(
                    "the webhook “{hook}” must be lowercase letters, digits and _, starting with a letter"
                ));
            }
        }
        Ok(())
    }

    /// Its kinds as the editors offer them, with ids `<plugin>/<kind>`.
    pub fn kind_infos(&self) -> Vec<KindInfo> {
        self.kinds
            .iter()
            .map(|k| KindInfo {
                id: format!("{}/{}", self.id, k.id),
                group: k.group,
                contexts: if k.contexts.is_empty() {
                    match k.group {
                        KindGroup::Gate => vec![FlowContext::Task],
                        _ => vec![FlowContext::Task, FlowContext::Project],
                    }
                } else {
                    k.contexts.clone()
                },
                label: k.label.clone(),
                hint: k.hint.clone(),
                plugin: Some(self.id.clone()),
                plugin_name: Some(self.name.clone()),
                schema: k.schema.clone(),
                can_fail: k.can_fail,
            })
            .collect()
    }
}

/// The key of a secret setting's sealed value: `{"$sealed": "<ciphertext>"}`
/// in place of the text, which only the plugin's call gets.
pub const SEALED: &str = "$sealed";

/// The settings of a JSON Schema object that are secrets: a password field
/// (`"format": "password"`) or one only written (`"writeOnly": true`).
pub fn secret_fields(schema: Option<&serde_json::Value>) -> Vec<String> {
    let Some(properties) = schema.and_then(|s| s.get("properties")).and_then(|p| p.as_object()) else {
        return Vec::new();
    };
    properties
        .iter()
        .filter(|(_, spec)| {
            spec.get("format").and_then(|f| f.as_str()) == Some("password")
                || spec.get("writeOnly").and_then(|w| w.as_bool()) == Some(true)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn api_scopes_are_named_as_in_a_manifest() {
        for s in super::ApiScope::ALL {
            assert_eq!(serde_json::to_value(s).unwrap(), s.as_str());
        }
    }

    use super::*;

    const GITHUB: &str = r#"
id = "github-extras"
name = "GitHub extras"
version = "0.1.0"

[[kinds]]
id = "pr_approved"
group = "gate"
label = "Pull request approved"
schema = { type = "object", properties = { approvals = { type = "integer", default = 1 } } }

[[kinds]]
id = "label_pr"
group = "action"
label = "Label the pull request"

[permissions]
http = ["api.github.com"]
storage_kib = 64
"#;

    #[test]
    fn a_manifest_names_its_kinds_after_itself() {
        let m = Manifest::parse(GITHUB).unwrap();
        let kinds = m.kind_infos();
        assert_eq!(kinds[0].id, "github-extras/pr_approved");
        assert_eq!(kinds[0].contexts, [FlowContext::Task]);
        assert_eq!(kinds[1].contexts, [FlowContext::Task, FlowContext::Project]);
        assert_eq!(kinds[0].plugin.as_deref(), Some("github-extras"));
        assert!(kinds[0].schema.is_some());
    }

    #[test]
    fn a_column_is_not_named_with_a_word_sql_reserves() {
        let manifest = |column: &str| {
            format!(
                "id = \"spells\"\nname = \"Spells\"\nversion = \"1.0.0\"\napp = true\n\n\
                 [[tables]]\nname = \"spells\"\ncolumns = {{ {column} = \"int\" }}\n\n\
                 [permissions]\ndatabase_kib = 64\n"
            )
        };
        assert!(Manifest::parse(&manifest("ended")).is_ok());
        let err = Manifest::parse(&manifest("left")).unwrap_err().to_string();
        assert!(err.contains("“left” is a word SQL reserves"), "{err}");
    }

    #[test]
    fn a_bad_manifest_says_what_is_wrong() {
        let bad = |from: &str, to: &str| Manifest::parse(&GITHUB.replace(from, to)).unwrap_err();
        assert!(bad("github-extras", "GitHub").contains("lower case"));
        assert!(bad("label_pr", "pr_approved").contains("twice"));
        assert!(bad("group = \"action\"", "group = \"trigger\"").contains("integrations"));
        assert!(bad("api.github.com", "https://api.github.com").contains("isn't a host"));
        assert!(bad("version = ", "colour = \"red\"\nversion = ").contains("unknown field"));
    }

    #[test]
    fn views_have_ids_names_and_a_file_in_view() {
        let base = "id = \"deploy-desk\"\nname = \"Deploy desk\"\nversion = \"1.0.0\"\n";
        let m = Manifest::parse(&format!(
            "{base}[[views]]\nid = \"deploys\"\nname = \"Deploys\"\nplace = \"board\"\n\n\
             [[views]]\nid = \"deploys\"\nname = \"Deploy\"\nplace = \"task\"\nentry = \"task/index.html\"\n\n\
             [permissions]\napi = [\"tasks.write\", \"agents.start\"]\n"
        ))
        .unwrap();
        assert_eq!(m.views[0].entry(), "index.html");
        assert_eq!(m.views[1].entry(), "task/index.html");
        assert!(m.permissions.allows_api(ApiScope::TasksWrite) && m.permissions.allows_api(ApiScope::TasksRead));
        assert!(m.permissions.allows_api(ApiScope::AgentsRead) && !m.permissions.allows_api(ApiScope::AgentsDrive));
        assert!(!m.permissions.is_empty());
        // A grant gives at most what was asked.
        let read = Permissions {
            api: vec![ApiScope::TasksRead, ApiScope::TasksWrite],
            ..Default::default()
        };
        assert_eq!(m.permissions.within(&read).api, vec![ApiScope::TasksWrite]);
        // Less than was asked may be granted: reading where writing was asked.
        let less = Permissions {
            api: vec![ApiScope::TasksRead, ApiScope::CodeRead],
            ..Default::default()
        };
        assert_eq!(less.within(&m.permissions).api, vec![ApiScope::TasksRead]);
        assert!(!m.permissions.within(&read).allows_api(ApiScope::AgentsStart));

        let bad = |views: &str| Manifest::parse(&format!("{base}{views}")).unwrap_err();
        assert!(
            bad("[[views]]\nid = \"a\"\nname = \"A\"\nplace = \"page\"\nentry = \"../x.html\"\n")
                .contains("isn't a file in view/")
        );
        assert!(bad("[[views]]\nid = \"a\"\nname = \"A\"\nplace = \"page\"\n[[views]]\nid = \"a\"\nname = \"B\"\nplace = \"page\"\n").contains("twice"));
        assert!(bad("[[views]]\nid = \"a\"\nname = \" \"\nplace = \"page\"\n").contains("needs a name"));
        // Beside the assistant only while its badge says there's something to show.
        assert!(bad("[[views]]\nid = \"a\"\nname = \"A\"\nplace = \"assistant\"\n").contains("needs a badge"));
        assert!(
            Manifest::parse(&format!(
                "{base}[[views]]\nid = \"a\"\nname = \"A\"\nplace = \"assistant\"\nbadge = \"waiting\"\n"
            ))
            .is_ok()
        );
    }

    #[test]
    fn tools_have_names_agents_can_call_and_say_what_they_do() {
        let deploys = r#"
id = "deploys"
name = "Deploys"
version = "1.0.0"

[[tools]]
name = "deploy_status"
description = "Where the last deploy of an environment stands."
input = { type = "object", properties = { env = { type = "string" } }, required = ["env"] }

[permissions]
http = ["deploy.example.com"]
"#;
        let m = Manifest::parse(deploys).unwrap();
        assert_eq!(m.tools[0].name, "deploy_status");
        let bad = |from: &str, to: &str| Manifest::parse(&deploys.replace(from, to)).unwrap_err();
        assert!(bad("deploy_status", "Deploy-Status").contains("isn't one"));
        assert!(bad("Where the last deploy of an environment stands.", " ").contains("says nothing"));
        assert!(bad("type = \"object\", properties", "type = \"string\", properties").contains("JSON Schema object"));
        let twice = deploys.to_owned() + "\n[[tools]]\nname = \"deploy_status\"\ndescription = \"Again.\"\n";
        assert!(Manifest::parse(&twice).unwrap_err().contains("twice"));
        assert!(
            Manifest::parse(&format!("{GITHUB}\n[[tools]]\nname = \"x\"\ndescription = \"y\"\n"))
                .unwrap_err()
                .contains("no kinds")
        );
    }

    #[test]
    fn a_channel_says_what_a_person_fills_in_and_brings_nothing_else() {
        let slack = Manifest::parse(
            r#"
id = "slack-ping"
name = "Slack ping"
version = "0.3.0"

[channel]
schema = { type = "object", properties = { to = { type = "string", title = "Send to" } } }

[permissions]
http = ["hooks.slack.com"]
"#,
        )
        .unwrap();
        assert!(slack.channel.unwrap().schema.is_some());
        let err = Manifest::parse(&format!("{GITHUB}\n[channel]\n")).unwrap_err();
        assert!(err.contains("brings no kinds"), "{err}");
    }

    #[test]
    fn a_grant_is_at_most_what_was_asked_and_hosts_match_exactly() {
        let asked = Manifest::parse(GITHUB).unwrap().permissions;
        let granted = Permissions {
            storage_kib: 1024,
            http: vec!["api.github.com".into(), "evil.example".into()],
            private_network: true,
            ..Permissions::default()
        }
        .within(&asked);
        assert_eq!(granted.storage_kib, 64);
        assert_eq!(granted.http, ["api.github.com"]);
        assert!(!granted.private_network);
        assert!(granted.allows_host("API.github.com"));
        assert!(!granted.allows_host("api.github.com.evil.example"));
        let wild = Permissions {
            http: vec!["*.atlassian.net".into()],
            ..Permissions::default()
        };
        assert!(wild.allows_host("acme.atlassian.net"));
        assert!(!wild.allows_host("atlassian.net"));
        assert!(!wild.allows_host("acme.atlassian.net.evil.example"));
        let any = Permissions {
            http: vec![ANY_HOST.into()],
            ..Permissions::default()
        };
        assert!(any.allows_host("docs.example.org"));
    }
}
