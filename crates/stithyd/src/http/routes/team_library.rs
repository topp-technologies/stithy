//! The team library: what the library of templates and blocks
//! (`crate::services::templates`) gets once a second person signs in.
//! Entries are shared with everyone on the server, one group of users, or
//! one project's members; those it's for may add and use them, their author
//! or an admin changes or removes them. Every published version is kept, so
//! a workflow made from one can take a newer version later with a three-way
//! merge: what you changed stays, and where the new version changed the same
//! thing it's said. Items of the categories plugins add to the marketplace
//! (automations) are shared here too ([`crate::services::catalog_items`]).

use std::collections::{BTreeSet, HashMap};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, AppState};
use crate::services::ServiceError;
use crate::services::reach::Reach;
use crate::services::templates::{self as lib, FILE_FORMAT, can_edit};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use stithy_core::{
    BlockIssue, BlockResult, HarnessId, Node, Origin, ProjectId, TemplateId, User, UserGroupId, UserId, Workflow,
    now_unix,
};
use stithy_store::Template;
use ts_rs::TS;

/// The routes for the team library, under `/api`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/team-library", get(list).post(create))
        .route("/team-library/updates", post(updates))
        .route("/team-library/{id}", put(change).delete(remove))
        .route("/team-library/{id}/use", post(use_entry))
        .route("/team-library/{id}/update", post(update))
        .route("/team-library/items", post(save_item))
        .route("/team-library/category", get(category))
        .route("/team-library/{id}/add-item", post(add_item))
        .route("/team-library/import", post(import))
        .route("/team-library/{id}/export", get(export))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "TeamEntryKind")]
pub enum Kind {
    /// A whole workflow.
    Workflow,
    /// Columns to add to a workflow.
    Block,
    /// An item of a category a plugin adds to the marketplace (an
    /// automation), handed to that plugin to add.
    Item,
    /// A person's own plugin, shared: those it's for may turn it on.
    Plugin,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Workflow => "workflow",
            Self::Block => "block",
            Self::Item => "item",
            Self::Plugin => "plugin",
        }
    }

    fn parse(s: &str) -> Result<Self, ApiError> {
        match s {
            "workflow" => Ok(Self::Workflow),
            "block" => Ok(Self::Block),
            "item" => Ok(Self::Item),
            "plugin" => Ok(Self::Plugin),
            other => Err(ApiError::Internal(anyhow::anyhow!(
                "team library entry of kind {other:?}"
            ))),
        }
    }

    /// The core's kind; none for a plugin's item or a plugin.
    fn flow(self) -> Option<lib::Kind> {
        match self {
            Self::Workflow => Some(lib::Kind::Workflow),
            Self::Block => Some(lib::Kind::Block),
            Self::Item | Self::Plugin => None,
        }
    }
}

/// An entry of the team library.
#[derive(Debug, Clone, Serialize, TS)]
pub struct TeamEntry {
    pub id: TemplateId,
    pub kind: Kind,
    pub name: String,
    pub description: String,
    pub version: u32,
    /// Who added it.
    pub author: String,
    /// The column names it holds.
    pub columns: Vec<String>,
    /// A plugin's item or a plugin, in words (an automation's triggers and steps).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// A plugin's item: its category (`automations/automation`).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub updated_at: i64,
    /// The user may change or remove it (its author or an admin).
    pub can_edit: bool,
    /// Who it's for, and in words: "Everyone", the group's or the project's name.
    pub scope: Scope,
    pub scope_name: String,
}

/// Who an entry is for: everyone on the server (neither set), one group of
/// users, or one project's members.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(rename = "TeamScope")]
pub struct Scope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub group: Option<UserGroupId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project: Option<ProjectId>,
}

/// What a user sees of the library (see [`Reach`]).
struct Viewer(Reach);

impl Viewer {
    async fn of(state: &AppState, user: &User) -> Result<Self, ApiError> {
        Ok(Self(Reach::of(state.store(), user).await?))
    }

    fn sees(&self, t: &Template) -> bool {
        self.0.sees(t.owner_id, t.group_id, t.project_id)
    }

    fn may_share(&self, scope: Scope) -> Result<(), ApiError> {
        Ok(self.0.may_share(scope.group, scope.project)?)
    }
}

/// Names for entries: their authors, and the groups and projects they're for.
struct Names {
    authors: HashMap<UserId, String>,
    groups: HashMap<UserGroupId, String>,
    projects: HashMap<ProjectId, String>,
}

async fn names(state: &AppState) -> Result<Names, ApiError> {
    let store = state.store();
    Ok(Names {
        authors: authors(state).await?,
        groups: store
            .user_groups()
            .list()
            .await
            .map_err(store_err)?
            .into_iter()
            .map(|g| (g.id, g.name))
            .collect(),
        projects: store
            .projects()
            .list_all()
            .await
            .map_err(store_err)?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect(),
    })
}

pub(crate) fn scope_of(t: &Template) -> Scope {
    Scope {
        group: t.group_id,
        project: t.project_id,
    }
}

/// What an entry holds, as published.
enum Spec {
    /// A template or a block, as the library keeps them.
    Flow(lib::Spec),
    Item(SharedItem),
    Plugin(crate::http::routes::own_plugins::Shared),
}

impl Spec {
    fn parse(kind: Kind, json: &str) -> Result<Self, ApiError> {
        let read = |e: serde_json::Error| ApiError::Internal(anyhow::anyhow!("team library entry: {e}"));
        Ok(match (kind, kind.flow()) {
            (_, Some(kind)) => Self::Flow(lib::Spec::parse(kind, json)?),
            (Kind::Plugin, None) => Self::Plugin(serde_json::from_str(json).map_err(read)?),
            (_, None) => Self::Item(serde_json::from_str(json).map_err(read)?),
        })
    }

    fn json(&self) -> String {
        match self {
            Self::Flow(f) => f.json(),
            Self::Item(i) => serde_json::to_string(i).expect("items serialize"),
            Self::Plugin(p) => serde_json::to_string(p).expect("plugins serialize"),
        }
    }

    fn columns(&self) -> Vec<String> {
        match self {
            Self::Flow(f) => f.columns(),
            Self::Item(_) | Self::Plugin(_) => Vec::new(),
        }
    }

    fn nodes(&self) -> &[Node] {
        match self {
            Self::Flow(f) => f.nodes(),
            Self::Item(_) | Self::Plugin(_) => &[],
        }
    }
}

fn version(v: i64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

fn store_err(e: stithy_store::StoreError) -> ApiError {
    match e {
        stithy_store::StoreError::Conflict => {
            ApiError::Conflict("The team library already has an entry of that name.".into())
        }
        e => ServiceError::from(e).into(),
    }
}

async fn authors(state: &AppState) -> Result<HashMap<UserId, String>, ApiError> {
    let users = state.store().users().list().await.map_err(store_err)?;
    Ok(users
        .into_iter()
        .map(|u| (u.id, u.display_name.unwrap_or_else(|| u.username.to_string())))
        .collect())
}

fn view(t: &Template, user: &User, names: &Names) -> Result<TeamEntry, ApiError> {
    let kind = Kind::parse(&t.kind)?;
    let spec = Spec::parse(kind, &t.spec)?;
    Ok(TeamEntry {
        id: t.id,
        kind,
        name: t.name.clone(),
        description: t.description.clone(),
        version: version(t.version),
        author: names
            .authors
            .get(&t.created_by)
            .cloned()
            .unwrap_or_else(|| "a former user".into()),
        columns: spec.columns(),
        summary: match &spec {
            Spec::Item(i) => Some(i.summary.clone()).filter(|s| !s.is_empty()),
            Spec::Plugin(p) => Some(p.summary()),
            Spec::Flow(_) => None,
        },
        category: match &spec {
            Spec::Item(i) => Some(i.category.clone()),
            _ => None,
        },
        updated_at: t.updated_at,
        can_edit: can_edit(user, t),
        scope: scope_of(t),
        scope_name: match (t.group_id, t.project_id) {
            (Some(g), _) => names.groups.get(&g).cloned().unwrap_or_else(|| "a group".into()),
            (None, Some(p)) => names.projects.get(&p).cloned().unwrap_or_else(|| "a project".into()),
            (None, None) => "Everyone".into(),
        },
    })
}

/// The entry, if the user sees it.
async fn entry(state: &AppState, user: &User, id: TemplateId) -> Result<Template, ApiError> {
    let t = state
        .store()
        .templates()
        .get(id)
        .await
        .map_err(store_err)?
        .ok_or(ApiError::NotFound)?;
    if Viewer::of(state, user).await?.sees(&t) {
        Ok(t)
    } else {
        Err(ApiError::NotFound)
    }
}

/// The shared entries the user sees, templates first; their own are listed by `/api/templates`.
async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<TeamEntry>>, ApiError> {
    let names = names(&state).await?;
    let viewer = Viewer::of(&state, &current.user).await?;
    let all = state.store().templates().list().await.map_err(store_err)?;
    let mut out = all
        .iter()
        .filter(|t| t.owner_id.is_none() && viewer.sees(t))
        .map(|t| view(t, &current.user, &names))
        .collect::<Result<Vec<_>, _>>()?;
    // Templates, then blocks, then plugins' items and plugins.
    out.sort_by_key(|e| (e.kind as u8, e.name.to_lowercase()));
    Ok(Json(out))
}

/// A workflow to save, or columns of it for a block.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "TeamEntrySave")]
pub struct Save {
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
    pub workflow: Workflow,
    /// For a block: its first and last column.
    #[serde(default)]
    #[ts(optional)]
    pub first: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub last: Option<String>,
    /// Who it's for; everyone when left out.
    #[serde(default)]
    #[ts(optional)]
    pub scope: Option<Scope>,
    /// Only say what saving would leave behind; save nothing.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub dry_run: bool,
}

/// An entry as saved, and what of the columns stays in their workflow.
#[derive(Debug, Serialize, TS)]
pub struct TeamEntrySaved {
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<TeamEntry>,
    pub issues: Vec<BlockIssue>,
}

fn name(raw: &str) -> Result<String, ApiError> {
    Ok(lib::name(raw)?)
}

/// What's published: a workflow without where it came from, or the columns cut out.
fn spec_of(
    kind: Kind,
    workflow: &Workflow,
    first: Option<&str>,
    last: Option<&str>,
) -> Result<(Spec, Vec<BlockIssue>), ApiError> {
    let Some(kind) = kind.flow() else {
        return Err(ApiError::BadRequest(
            "A plugin's item is saved to the team library from its plugin's page.".into(),
        ));
    };
    let (spec, issues) = lib::spec_of(kind, workflow, first, last)?;
    Ok((Spec::Flow(spec), issues))
}

async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<Save>,
) -> Result<(StatusCode, Json<TeamEntrySaved>), ApiError> {
    let (spec, issues) = spec_of(req.kind, &req.workflow, req.first.as_deref(), req.last.as_deref())?;
    if req.dry_run {
        return Ok((StatusCode::OK, Json(TeamEntrySaved { entry: None, issues })));
    }
    let scope = req.scope.unwrap_or_default();
    Viewer::of(&state, &current.user).await?.may_share(scope)?;
    let now = now_unix();
    let t = Template {
        id: TemplateId::new(),
        kind: req.kind.as_str().into(),
        name: name(&req.name)?,
        description: req.description.unwrap_or_default().trim().to_owned(),
        version: 1,
        spec: spec.json(),
        created_by: current.user.id,
        created_at: now,
        updated_at: now,
        group_id: scope.group,
        project_id: scope.project,
        owner_id: None,
    };
    state.store().templates().create(&t).await.map_err(store_err)?;
    let entry = view(&t, &current.user, &names(&state).await?)?;
    Ok((
        StatusCode::CREATED,
        Json(TeamEntrySaved {
            entry: Some(entry),
            issues,
        }),
    ))
}

/// A new name or description, a new version, or both.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "TeamEntryChange")]
pub struct Change {
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
    /// Published as the next version (for a block, with `first` and `last`).
    #[serde(default)]
    #[ts(optional)]
    pub workflow: Option<Workflow>,
    #[serde(default)]
    #[ts(optional)]
    pub first: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub last: Option<String>,
    /// Who it's for from now on; one of the user's own is shared with this.
    #[serde(default)]
    #[ts(optional)]
    pub scope: Option<Scope>,
}

async fn change(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
    Json(req): Json<Change>,
) -> Result<Json<TeamEntrySaved>, ApiError> {
    let t = entry(&state, &current.user, id).await?;
    if !can_edit(&current.user, &t) {
        return Err(ApiError::Denied(
            "Only who added it, or an admin, can change it.".into(),
        ));
    }
    let lib = state.store().templates();
    let now = now_unix();
    let mut issues = Vec::new();
    if let Some(workflow) = &req.workflow {
        let (spec, found) = spec_of(
            Kind::parse(&t.kind)?,
            workflow,
            req.first.as_deref(),
            req.last.as_deref(),
        )?;
        issues = found;
        lib.publish(id, &spec.json(), now)
            .await
            .map_err(store_err)?
            .ok_or(ApiError::NotFound)?;
    }
    if req.name.is_some() || req.description.is_some() {
        let new_name = match &req.name {
            Some(n) => name(n)?,
            None => t.name.clone(),
        };
        let description = req
            .description
            .as_deref()
            .map_or(t.description.clone(), |d| d.trim().to_owned());
        lib.rename(id, &new_name, &description, now).await.map_err(store_err)?;
    }
    if let Some(scope) = req.scope {
        Viewer::of(&state, &current.user).await?.may_share(scope)?;
        lib.set_scope(id, scope.group, scope.project, now)
            .await
            .map_err(store_err)?;
        if let Some(plugin) = plugin_of(&t) {
            crate::http::routes::own_plugins::prune(&state, &plugin).await?;
        }
    }
    let t = entry(&state, &current.user, id).await?;
    Ok(Json(TeamEntrySaved {
        entry: Some(view(&t, &current.user, &names(&state).await?)?),
        issues,
    }))
}

/// A shared plugin's entry, as people see it.
pub(crate) struct PluginEntry {
    pub template: Template,
    pub view: TeamEntry,
    pub shared: crate::http::routes::own_plugins::Shared,
}

/// The shared plugins' entries: all of them, and whether `user` sees each.
pub(crate) async fn plugin_entries(state: &AppState, user: &User) -> Result<Vec<(PluginEntry, bool)>, ApiError> {
    let names = names(state).await?;
    let viewer = Viewer::of(state, user).await?;
    let all = state.store().templates().list().await.map_err(store_err)?;
    let mut out = Vec::new();
    for t in all
        .into_iter()
        .filter(|t| t.owner_id.is_none() && t.kind == Kind::Plugin.as_str())
    {
        let Spec::Plugin(shared) = Spec::parse(Kind::Plugin, &t.spec)? else {
            continue;
        };
        let sees = viewer.sees(&t);
        out.push((
            PluginEntry {
                view: view(&t, user, &names)?,
                template: t,
                shared,
            },
            sees,
        ));
    }
    Ok(out)
}

/// Shares a plugin as an entry, or publishes its next version, for `scope`.
pub(crate) async fn share_plugin(
    state: &AppState,
    user: &User,
    existing: Option<&Template>,
    name_: &str,
    description: &str,
    scope: Scope,
    shared: crate::http::routes::own_plugins::Shared,
) -> Result<(), ApiError> {
    Viewer::of(state, user).await?.may_share(scope)?;
    let lib = state.store().templates();
    let now = now_unix();
    let spec = Spec::Plugin(shared);
    match existing {
        Some(t) => {
            lib.publish(t.id, &spec.json(), now)
                .await
                .map_err(store_err)?
                .ok_or(ApiError::NotFound)?;
            lib.set_scope(t.id, scope.group, scope.project, now)
                .await
                .map_err(store_err)?;
        }
        None => {
            let t = Template {
                id: TemplateId::new(),
                kind: Kind::Plugin.as_str().into(),
                name: name(name_)?,
                description: description.trim().to_owned(),
                version: 1,
                spec: spec.json(),
                created_by: user.id,
                created_at: now,
                updated_at: now,
                group_id: scope.group,
                project_id: scope.project,
                owner_id: None,
            };
            lib.create(&t).await.map_err(store_err)?;
        }
    }
    Ok(())
}

/// The plugin a shared plugin's entry is for.
fn plugin_of(t: &Template) -> Option<String> {
    match Spec::parse(Kind::parse(&t.kind).ok()?, &t.spec).ok()? {
        Spec::Plugin(p) => Some(p.plugin),
        _ => None,
    }
}

/// Removed with its versions; workflows made from it keep their copy.
async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
) -> Result<StatusCode, ApiError> {
    let t = entry(&state, &current.user, id).await?;
    if !can_edit(&current.user, &t) {
        return Err(ApiError::Denied(
            "Only who added it, or an admin, can remove it.".into(),
        ));
    }
    state.store().templates().delete(id).await.map_err(store_err)?;
    // Those it was shared with no longer use the plugin.
    if let Some(plugin) = plugin_of(&t) {
        crate::http::routes::own_plugins::prune(&state, &plugin).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The workflow with the entry used (not saved), and what to check.
async fn use_entry(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
    Json(req): Json<lib::Use>,
) -> Result<Json<BlockResult>, ApiError> {
    let t = entry(&state, &current.user, id).await?;
    match Spec::parse(Kind::parse(&t.kind)?, &t.spec)? {
        Spec::Flow(spec) => Ok(Json(lib::apply(&state, &current.user, &t, spec, req).await?)),
        Spec::Item(_) => Err(ApiError::BadRequest(
            "It is added from its plugin's page (an automation from Automations).".into(),
        )),
        Spec::Plugin(_) => Err(ApiError::BadRequest(
            "A plugin is turned on in Settings → Plugins → Shared with you.".into(),
        )),
    }
}

#[derive(Debug, Deserialize, TS)]
#[ts(rename = "TeamUpdatesQuery")]
pub struct UpdatesQuery {
    pub workflow: Workflow,
}

/// A template or block a workflow was made from that has changed.
#[derive(Debug, Serialize, TS)]
pub struct TeamUpdate {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// The version the workflow has, and the newest.
    pub from: u32,
    pub to: u32,
    /// What the newer versions changed, in a few words.
    pub summary: String,
}

/// How many steps were added, changed and removed, in words.
fn summary(old: &[Node], new: &[Node], columns: (&[String], &[String])) -> String {
    let content = |n: &Node| Node {
        x: 0.0,
        y: 0.0,
        ..n.clone()
    };
    let old_by: HashMap<&str, Node> = old.iter().map(|n| (n.id.as_str(), content(n))).collect();
    let new_ids: BTreeSet<&str> = new.iter().map(|n| n.id.as_str()).collect();
    let added = new.iter().filter(|n| !old_by.contains_key(n.id.as_str())).count();
    let changed = new
        .iter()
        .filter(|n| old_by.get(n.id.as_str()).is_some_and(|o| *o != content(n)))
        .count();
    let removed = old.iter().filter(|n| !new_ids.contains(n.id.as_str())).count();
    let steps = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("1 step {what}")),
        n => Some(format!("{n} steps {what}")),
    };
    let mut parts: Vec<String> = [
        steps(added, "added"),
        steps(changed, "changed"),
        steps(removed, "removed"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let (oc, nc) = columns;
    if oc != nc {
        parts.insert(0, format!("columns now {}", nc.join(", ")));
    }
    if parts.is_empty() {
        "Arranged differently.".into()
    } else {
        capitalize(&parts.join(", ")) + "."
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// What the workflow was made from that has a newer version.
async fn updates(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<UpdatesQuery>,
) -> Result<Json<Vec<TeamUpdate>>, ApiError> {
    let lib = state.store().templates();
    let viewer = Viewer::of(&state, &current.user).await?;
    let mut out = Vec::new();
    for origin in &req.workflow.origins {
        let Ok(id) = origin.id().parse::<TemplateId>() else {
            continue;
        };
        let Some(t) = lib.get(id).await.map_err(store_err)?.filter(|t| viewer.sees(t)) else {
            continue;
        };
        if version(t.version) <= origin.version() {
            continue;
        }
        let kind = Kind::parse(&t.kind)?;
        let new = Spec::parse(kind, &t.spec)?;
        let summary = match lib.version(id, i64::from(origin.version())).await.map_err(store_err)? {
            Some(old) => {
                let old = Spec::parse(kind, &old)?;
                summary(old.nodes(), new.nodes(), (&old.columns(), &new.columns()))
            }
            None => String::new(),
        };
        out.push(TeamUpdate {
            id: t.id.to_string(),
            kind,
            name: t.name,
            from: origin.version(),
            to: version(t.version),
            summary,
        });
    }
    Ok(Json(out))
}

#[derive(Debug, Deserialize, TS)]
#[ts(rename = "TeamUpdateRequest")]
pub struct UpdateRequest {
    pub workflow: Workflow,
    /// The project it's for (the tutorial's runs with the demo agent).
    #[serde(default)]
    #[ts(optional)]
    pub project: Option<ProjectId>,
}

/// The workflow with the newest version of what it was made from merged in
/// (not saved), and where both changed the same thing.
async fn update(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
    Json(req): Json<UpdateRequest>,
) -> Result<Json<BlockResult>, ApiError> {
    let t = entry(&state, &current.user, id).await?;
    let kind = Kind::parse(&t.kind)?;
    let key = t.id.to_string();
    let Some(at) = req.workflow.origins.iter().position(|o| o.id() == key) else {
        return Err(ApiError::BadRequest("This workflow wasn't made from it.".into()));
    };
    let from = req.workflow.origins[at].version();
    let old = state
        .store()
        .templates()
        .version(id, i64::from(from))
        .await
        .map_err(store_err)?
        .ok_or_else(|| ApiError::BadRequest(format!("Version {from} isn't in the team library any more.")))?;
    let demo = lib::demo(&state, &current.user, req.project).await?;
    let to = version(t.version);
    let bad = |e: stithy_core::WorkflowError| ApiError::BadRequest(format!("The update doesn't fit: {}", e.0));
    let (mut workflow, issues) = match (Spec::parse(kind, &old)?, Spec::parse(kind, &t.spec)?) {
        (Spec::Flow(lib::Spec::Workflow(mut base)), Spec::Flow(lib::Spec::Workflow(mut theirs))) => {
            if demo {
                base = base.with_harness(HarnessId::DEMO);
                theirs = theirs.with_harness(HarnessId::DEMO);
            }
            base.origins = req.workflow.origins.clone();
            theirs.origins = req.workflow.origins.clone();
            let (merged, issues) = req.workflow.merge3(&base, &theirs, &t.name).map_err(bad)?;
            (merged, issues)
        }
        (Spec::Flow(lib::Spec::Block(old)), Spec::Flow(lib::Spec::Block(new))) => {
            let Origin::Block { place, .. } = &req.workflow.origins[at] else {
                return Err(ApiError::BadRequest("This workflow wasn't made from it.".into()));
            };
            let (merged, issues, place) = req.workflow.update_block(place, &old, &new, &t.name).map_err(bad)?;
            let mut merged = merged;
            if let Origin::Block { place: p, .. } = &mut merged.origins[at] {
                *p = place;
            }
            (merged, issues)
        }
        _ => return Err(ApiError::Internal(anyhow::anyhow!("team library entry changed kind"))),
    };
    match &mut workflow.origins[at] {
        Origin::Workflow { version, name, .. } | Origin::Block { version, name, .. } => {
            *version = to;
            name.clone_from(&t.name);
        }
        // Its id is empty: never the entry's.
        Origin::Builtin { .. } => {}
    }
    Ok(Json(BlockResult {
        workflow,
        issues,
        back_to: None,
    }))
}

/// A plugin's item, as the library keeps it: its category, in words, and
/// the item as the plugin gave it (without what belongs to one project).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedItem {
    /// `<plugin>/<name>` (`automations/automation`).
    pub category: String,
    #[serde(default)]
    pub summary: String,
    pub item: serde_json::Value,
}

/// One of a plugin's things to save to the library, as an item of its category.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "TeamItemSave")]
pub struct ItemSave {
    /// `<plugin>/<name>` (`automations/automation`).
    pub category: String,
    /// The thing's id in its plugin.
    pub id: String,
    /// Its name in the library; the plugin's when none.
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
    /// Publishes it as the next version of this entry instead of a new one.
    #[serde(default)]
    #[ts(optional)]
    pub entry: Option<TemplateId>,
    /// Who a new entry is for; everyone when left out.
    #[serde(default)]
    #[ts(optional)]
    pub scope: Option<Scope>,
}

/// Saves a plugin's thing the user can see to the library (the plugin
/// answers `catalog-export`), new or as a new version.
async fn save_item(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<ItemSave>,
) -> Result<(StatusCode, Json<TeamEntry>), ApiError> {
    let exported = crate::services::catalog_items::export(&state, &current.user, &req.category, &req.id).await?;
    let spec = Spec::Item(SharedItem {
        category: req.category.clone(),
        summary: exported.summary,
        item: exported.item,
    });
    let lib = state.store().templates();
    let now = now_unix();
    if let Some(id) = req.entry {
        let t = entry(&state, &current.user, id).await?;
        let same = matches!(Spec::parse(Kind::parse(&t.kind)?, &t.spec)?, Spec::Item(i) if i.category == req.category);
        if !can_edit(&current.user, &t) || !same {
            return Err(ApiError::Denied(
                "Only who added it, or an admin, can change it.".into(),
            ));
        }
        lib.publish(id, &spec.json(), now)
            .await
            .map_err(store_err)?
            .ok_or(ApiError::NotFound)?;
        let t = entry(&state, &current.user, id).await?;
        return Ok((StatusCode::OK, Json(view(&t, &current.user, &names(&state).await?)?)));
    }
    let scope = req.scope.unwrap_or_default();
    Viewer::of(&state, &current.user).await?.may_share(scope)?;
    let t = Template {
        id: TemplateId::new(),
        kind: Kind::Item.as_str().into(),
        name: name(req.name.as_deref().unwrap_or(&exported.name))?,
        description: req.description.unwrap_or_default().trim().to_owned(),
        version: 1,
        spec: spec.json(),
        created_by: current.user.id,
        created_at: now,
        updated_at: now,
        group_id: scope.group,
        project_id: scope.project,
        owner_id: None,
    };
    lib.create(&t).await.map_err(store_err)?;
    Ok((
        StatusCode::CREATED,
        Json(view(&t, &current.user, &names(&state).await?)?),
    ))
}

#[derive(Debug, Deserialize, TS)]
#[ts(rename = "TeamItemUse")]
pub struct ItemUse {
    /// The project it goes into, for a category whose items go into one.
    #[serde(default)]
    #[ts(optional)]
    pub project: Option<ProjectId>,
}

/// Where an item added from the library is.
#[derive(Debug, Serialize, TS)]
#[ts(rename = "TeamItemAdded")]
pub struct ItemAdded {
    /// The page to open, as its plugin said.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CategoryQuery {
    /// `<plugin>/<name>`.
    pub name: String,
}

/// A category of a plugin's items, for the library's pages of its items.
#[derive(Debug, Serialize, TS)]
#[ts(rename = "TeamItemCategory")]
pub struct ItemCategory {
    /// Its plugin's name.
    pub plugin: String,
    pub spec: stithy_core::plugin::CatalogCategory,
}

/// A category of a plugin the user uses.
async fn category(
    State(state): State<AppState>,
    current: CurrentUser,
    axum::extract::Query(q): axum::extract::Query<CategoryQuery>,
) -> Result<Json<ItemCategory>, ApiError> {
    let (info, spec) = crate::services::catalog_items::category(&state, &current.user, &q.name).await?;
    Ok(Json(ItemCategory {
        plugin: info.manifest.name,
        spec,
    }))
}

/// Hands a library item to its plugin (`catalog-item`), which adds it.
async fn add_item(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
    Json(req): Json<ItemUse>,
) -> Result<(StatusCode, Json<ItemAdded>), ApiError> {
    let t = entry(&state, &current.user, id).await?;
    let Spec::Item(shared) = Spec::parse(Kind::parse(&t.kind)?, &t.spec)? else {
        return Err(ApiError::BadRequest("It isn't a plugin's item.".into()));
    };
    let link = crate::services::catalog_items::add(
        &state,
        &current.user,
        &shared.category,
        req.project,
        &t.name,
        shared.item,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(ItemAdded { link })))
}

/// An entry as a file, to carry it to another server.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(rename = "TeamEntryFile")]
pub struct EntryFile {
    /// The file format's version: 1.
    pub stithy_team_library: u32,
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The entry's JSON, as the library keeps it.
    #[ts(type = "unknown")]
    pub spec: serde_json::Value,
}

/// The entry as a file.
async fn export(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<TemplateId>,
) -> Result<Json<EntryFile>, ApiError> {
    let t = entry(&state, &current.user, id).await?;
    Ok(Json(EntryFile {
        stithy_team_library: FILE_FORMAT,
        kind: Kind::parse(&t.kind)?,
        name: t.name,
        description: t.description,
        spec: serde_json::from_str(&t.spec).map_err(|e| ApiError::Internal(e.into()))?,
    }))
}

/// A file to add as an entry, or as the next version of one.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "TeamEntryImport")]
pub struct Import {
    pub file: EntryFile,
    /// Its name here; the file's when left out.
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    /// Publishes it as the next version of this entry (of the same kind).
    #[serde(default)]
    #[ts(optional)]
    pub entry: Option<TemplateId>,
    /// Who a new entry is for; everyone when left out.
    #[serde(default)]
    #[ts(optional)]
    pub scope: Option<Scope>,
}

/// What a file holds, checked as an entry of its kind.
fn spec_from_file(file: &EntryFile) -> Result<Spec, ApiError> {
    lib::check_format(file.stithy_team_library)?;
    if file.kind == Kind::Plugin {
        return Err(ApiError::BadRequest(
            "A plugin is shared from Settings → Plugins, with its package.".into(),
        ));
    }
    match file.kind.flow() {
        Some(kind) => Ok(Spec::Flow(lib::spec_from_file(kind, &file.spec)?)),
        None => {
            let item: SharedItem = serde_json::from_value(file.spec.clone())
                .map_err(|e| ApiError::BadRequest(format!("The file's entry doesn't read as a plugin's item: {e}")))?;
            if !item.category.contains('/') {
                return Err(ApiError::BadRequest(format!(
                    "The file's item names no category: “{}”",
                    item.category
                )));
            }
            Ok(Spec::Item(item))
        }
    }
}

async fn import(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(req): Json<Import>,
) -> Result<(StatusCode, Json<TeamEntry>), ApiError> {
    let spec = spec_from_file(&req.file)?;
    let lib = state.store().templates();
    let now = now_unix();
    if let Some(id) = req.entry {
        let t = entry(&state, &current.user, id).await?;
        if !can_edit(&current.user, &t) {
            return Err(ApiError::Denied(
                "Only who added it, or an admin, can change it.".into(),
            ));
        }
        if Kind::parse(&t.kind)? != req.file.kind {
            return Err(ApiError::BadRequest(format!(
                "The file holds a {}; “{}” is a {}.",
                req.file.kind.as_str(),
                t.name,
                t.kind
            )));
        }
        lib.publish(id, &spec.json(), now)
            .await
            .map_err(store_err)?
            .ok_or(ApiError::NotFound)?;
        let t = entry(&state, &current.user, id).await?;
        return Ok((StatusCode::OK, Json(view(&t, &current.user, &names(&state).await?)?)));
    }
    let scope = req.scope.unwrap_or_default();
    Viewer::of(&state, &current.user).await?.may_share(scope)?;
    let t = Template {
        id: TemplateId::new(),
        kind: req.file.kind.as_str().into(),
        name: name(req.name.as_deref().unwrap_or(&req.file.name))?,
        description: req.file.description.trim().to_owned(),
        version: 1,
        spec: spec.json(),
        created_by: current.user.id,
        created_at: now,
        updated_at: now,
        group_id: scope.group,
        project_id: scope.project,
        owner_id: None,
    };
    lib.create(&t).await.map_err(store_err)?;
    Ok((
        StatusCode::CREATED,
        Json(view(&t, &current.user, &names(&state).await?)?),
    ))
}
