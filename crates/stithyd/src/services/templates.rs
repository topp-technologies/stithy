//! The library of workflows: templates (a whole workflow) and blocks (some
//! columns) a person saves to use in their other projects, and to carry to
//! another server as a file. An entry is its owner's alone; the team library
//! (http/routes/team_library.rs) shares entries, publishes versions of them
//! and merges updates.

use serde::{Deserialize, Serialize};
use stithy_core::{
    BlockFragment, BlockIssue, BlockResult, HarnessId, Node, Origin, ProjectId, TemplateId, User, Workflow, now_unix,
};
use stithy_store::{StoreError, Template};
use ts_rs::TS;

use super::{ServiceError, ServiceResult};
use crate::http::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "LibraryKind")]
pub enum Kind {
    /// A whole workflow.
    Workflow,
    /// Columns to add to a workflow.
    Block,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workflow => "workflow",
            Self::Block => "block",
        }
    }

    /// `None` for a kind only the team library keeps (a plugin's item).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "workflow" => Some(Self::Workflow),
            "block" => Some(Self::Block),
            _ => None,
        }
    }

    /// What the UI calls it.
    fn word(self) -> &'static str {
        match self {
            Self::Workflow => "workflow",
            Self::Block => "block",
        }
    }
}

/// What an entry holds.
pub enum Spec {
    Workflow(Workflow),
    Block(BlockFragment),
}

impl Spec {
    /// An entry's JSON, as the store keeps it.
    pub fn parse(kind: Kind, json: &str) -> ServiceResult<Self> {
        let bad = |e: serde_json::Error| ServiceError::Internal(anyhow::anyhow!("library entry: {e}"));
        Ok(match kind {
            Kind::Workflow => Self::Workflow(serde_json::from_str(json).map_err(bad)?),
            Kind::Block => Self::Block(serde_json::from_str(json).map_err(bad)?),
        })
    }

    pub fn json(&self) -> String {
        match self {
            Self::Workflow(w) => serde_json::to_string(w),
            Self::Block(b) => serde_json::to_string(b),
        }
        .expect("workflows serialize")
    }

    /// The names of its columns.
    pub fn columns(&self) -> Vec<String> {
        let states = match self {
            Self::Workflow(w) => &w.states,
            Self::Block(b) => &b.states,
        };
        states.iter().map(|s| s.name.clone()).collect()
    }

    pub fn nodes(&self) -> &[Node] {
        match self {
            Self::Workflow(w) => &w.nodes,
            Self::Block(b) => &b.nodes,
        }
    }

    /// The kinds of node of plugins it uses (`slack-ping/post`), each once.
    pub fn plugin_kinds(&self) -> Vec<String> {
        let mut kinds: Vec<String> = self
            .nodes()
            .iter()
            .filter_map(|n| match &n.step {
                stithy_core::workflow::Step::Plugin(p) => Some(p.kind.clone()),
                _ => None,
            })
            .collect();
        kinds.sort();
        kinds.dedup();
        kinds
    }
}

/// An entry of the library.
#[derive(Debug, Serialize, TS)]
pub struct LibraryEntry {
    pub id: TemplateId,
    pub kind: Kind,
    pub name: String,
    pub description: String,
    /// The column names it holds.
    pub columns: Vec<String>,
    pub updated_at: i64,
    /// The user may rename or remove it.
    pub can_edit: bool,
    /// Not the user's own: one shared in the team library.
    pub shared: bool,
}

/// A workflow to save, or columns of it for a block.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "LibrarySave")]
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
    /// Takes the place of the user's entry of that name; without it a taken
    /// name is refused.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub replace: bool,
    /// Only say what saving would leave behind; save nothing.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub dry_run: bool,
}

/// An entry as saved, and what of the columns stays in their workflow.
#[derive(Debug, Serialize, TS)]
pub struct LibrarySaved {
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<LibraryEntry>,
    pub issues: Vec<BlockIssue>,
}

/// A new name, description, or both.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "LibraryChange")]
pub struct Change {
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub description: Option<String>,
}

/// Where to use an entry: a template in a project, a block in a workflow.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "LibraryUse")]
pub struct Use {
    /// The project it's for (the tutorial's runs it with the demo agent).
    #[serde(default)]
    #[ts(optional)]
    pub project: Option<ProjectId>,
    /// For a block: the workflow it goes into, after which column, and where
    /// Request changes goes back to (else the nearest column that builds).
    #[serde(default)]
    #[ts(optional)]
    pub workflow: Option<Workflow>,
    #[serde(default)]
    #[ts(optional)]
    pub after: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub back_to: Option<String>,
}

/// An entry as a file, to carry it to another server.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(rename = "LibraryFile")]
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

/// The version of the file format this server writes and reads.
pub const FILE_FORMAT: u32 = 1;

/// A file to add as an entry.
#[derive(Debug, Deserialize, TS)]
#[ts(rename = "LibraryImport")]
pub struct Import {
    pub file: EntryFile,
    /// Its name here; the file's when left out.
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    /// Takes the place of the user's entry of that name.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub replace: bool,
}

/// An entry's name, trimmed and checked.
pub fn name(raw: &str) -> ServiceResult<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(ServiceError::Invalid("Give it a name.".into()));
    }
    if name.chars().count() > 80 {
        return Err(ServiceError::Invalid(
            "The name is too long (80 characters at most).".into(),
        ));
    }
    Ok(name.to_owned())
}

/// What's kept of a workflow: all of it without where it came from, or the
/// columns `first` to `last` cut out, with what of them stays behind.
pub fn spec_of(
    kind: Kind,
    workflow: &Workflow,
    first: Option<&str>,
    last: Option<&str>,
) -> ServiceResult<(Spec, Vec<BlockIssue>)> {
    // Saved before, so its plugins' kinds were checked then.
    workflow.validate_saved().map_err(|e| ServiceError::Invalid(e.0))?;
    match kind {
        Kind::Workflow => {
            let mut w = workflow.clone();
            w.origins.clear();
            Ok((Spec::Workflow(w), Vec::new()))
        }
        Kind::Block => {
            let (Some(first), Some(last)) = (first, last) else {
                return Err(ServiceError::Invalid("A block needs its first and last column.".into()));
            };
            let (frag, issues) = workflow
                .extract_block(first, last)
                .map_err(|e| ServiceError::Invalid(e.0))?;
            Ok((Spec::Block(frag), issues))
        }
    }
}

/// Refuses a file of a format this server doesn't read.
pub fn check_format(format: u32) -> ServiceResult<()> {
    if format == FILE_FORMAT {
        Ok(())
    } else {
        Err(ServiceError::Invalid(format!(
            "This file is of a newer format ({format}); this server reads format {FILE_FORMAT}."
        )))
    }
}

/// What a file holds, checked as an entry of its kind.
pub fn spec_from_file(kind: Kind, spec: &serde_json::Value) -> ServiceResult<Spec> {
    let bad = |e: serde_json::Error| {
        ServiceError::Invalid(format!("The file's entry doesn't read as a {}: {e}", kind.as_str()))
    };
    let spec = match kind {
        Kind::Workflow => Spec::Workflow(serde_json::from_value(spec.clone()).map_err(bad)?),
        Kind::Block => Spec::Block(serde_json::from_value(spec.clone()).map_err(bad)?),
    };
    match &spec {
        Spec::Workflow(w) => w
            .validate()
            .map_err(|e| ServiceError::Invalid(format!("The file's workflow isn't valid: {}", e.0)))?,
        Spec::Block(b) if b.states.is_empty() => {
            return Err(ServiceError::Invalid("The file's block has no columns.".into()));
        }
        Spec::Block(_) => {}
    }
    Ok(spec)
}

/// The user's own, or a shared one they added; an admin every shared one.
pub fn can_edit(user: &User, t: &Template) -> bool {
    match t.owner_id {
        Some(owner) => owner == user.id,
        None => user.is_admin || t.created_by == user.id,
    }
}

/// What the plain library shows: the user's own entries, and of the shared
/// ones those for everyone (a group's or a project's only to who added them
/// and to an admin; the team library shows the rest).
fn sees(user: &User, t: &Template) -> bool {
    can_edit(user, t) || (t.owner_id.is_none() && t.group_id.is_none() && t.project_id.is_none())
}

fn version(v: i64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

fn store_err(e: StoreError) -> ServiceError {
    match e {
        StoreError::Conflict => ServiceError::Conflict("The library already has an entry of that name.".into()),
        e => e.into(),
    }
}

fn view(user: &User, t: &Template) -> ServiceResult<Option<LibraryEntry>> {
    let Some(kind) = Kind::parse(&t.kind) else {
        return Ok(None);
    };
    Ok(Some(LibraryEntry {
        id: t.id,
        kind,
        name: t.name.clone(),
        description: t.description.clone(),
        columns: Spec::parse(kind, &t.spec)?.columns(),
        updated_at: t.updated_at,
        can_edit: can_edit(user, t),
        shared: t.owner_id.is_none(),
    }))
}

/// The entry and its kind, if the user may see it.
async fn entry(state: &AppState, user: &User, id: TemplateId) -> ServiceResult<(Template, Kind)> {
    let t = state
        .store()
        .templates()
        .get(id)
        .await?
        .filter(|t| sees(user, t))
        .ok_or(ServiceError::NotFound)?;
    let kind = Kind::parse(&t.kind).ok_or(ServiceError::NotFound)?;
    Ok((t, kind))
}

/// The user's library: templates, then blocks, each by name.
pub async fn list(state: &AppState, user: &User) -> ServiceResult<Vec<LibraryEntry>> {
    let all = state.store().templates().list().await?;
    let mut out = Vec::new();
    for t in all.iter().filter(|t| sees(user, t)) {
        out.extend(view(user, t)?);
    }
    out.sort_by_key(|e| (e.kind as u8, e.name.to_lowercase()));
    Ok(out)
}

/// Keeps `spec` as the user's own entry `name`: a new one, or with `replace`
/// in place of theirs of that name (the store keeps what it held as an older
/// version). Returns the entry and whether it is new.
async fn keep(
    state: &AppState,
    user: &User,
    kind: Kind,
    name: String,
    description: Option<String>,
    spec: &Spec,
    replace: bool,
) -> ServiceResult<(LibraryEntry, bool)> {
    let lib = state.store().templates();
    let now = now_unix();
    let description = description.map(|d| d.trim().to_owned());
    let had = lib
        .list()
        .await?
        .into_iter()
        .find(|t| t.owner_id == Some(user.id) && t.kind == kind.as_str() && t.name == name);
    if let Some(had) = had {
        if !replace {
            return Err(ServiceError::Conflict(format!(
                "Your library already has a {} named “{name}”.",
                kind.word()
            )));
        }
        lib.publish(had.id, &spec.json(), now)
            .await
            .map_err(store_err)?
            .ok_or(ServiceError::NotFound)?;
        if let Some(description) = description.filter(|d| *d != had.description) {
            lib.rename(had.id, &had.name, &description, now)
                .await
                .map_err(store_err)?;
        }
        let (t, _) = entry(state, user, had.id).await?;
        let entry = view(user, &t)?.ok_or(ServiceError::NotFound)?;
        return Ok((entry, false));
    }
    let t = Template {
        id: TemplateId::new(),
        kind: kind.as_str().into(),
        name,
        description: description.unwrap_or_default(),
        version: 1,
        spec: spec.json(),
        created_by: user.id,
        created_at: now,
        updated_at: now,
        group_id: None,
        project_id: None,
        owner_id: Some(user.id),
    };
    lib.create(&t).await.map_err(store_err)?;
    let entry = view(user, &t)?.ok_or(ServiceError::NotFound)?;
    Ok((entry, true))
}

/// Saves a workflow, or columns of it, to the user's library. The flag says
/// whether the entry is new.
pub async fn save(state: &AppState, user: &User, req: Save) -> ServiceResult<(LibrarySaved, bool)> {
    let (spec, issues) = spec_of(req.kind, &req.workflow, req.first.as_deref(), req.last.as_deref())?;
    if req.dry_run {
        return Ok((LibrarySaved { entry: None, issues }, false));
    }
    let (entry, new) = keep(
        state,
        user,
        req.kind,
        name(&req.name)?,
        req.description,
        &spec,
        req.replace,
    )
    .await?;
    Ok((
        LibrarySaved {
            entry: Some(entry),
            issues,
        },
        new,
    ))
}

/// A new name or description.
pub async fn change(state: &AppState, user: &User, id: TemplateId, req: Change) -> ServiceResult<LibraryEntry> {
    let (t, _) = entry(state, user, id).await?;
    if !can_edit(user, &t) {
        return Err(ServiceError::Denied(
            "Only who added it, or an admin, can change it.".into(),
        ));
    }
    let new_name = match &req.name {
        Some(n) => name(n)?,
        None => t.name.clone(),
    };
    let description = req.description.map_or(t.description.clone(), |d| d.trim().to_owned());
    state
        .store()
        .templates()
        .rename(id, &new_name, &description, now_unix())
        .await
        .map_err(store_err)?;
    let (t, _) = entry(state, user, id).await?;
    view(user, &t)?.ok_or(ServiceError::NotFound)
}

/// Removed; workflows made from it keep their copy.
pub async fn remove(state: &AppState, user: &User, id: TemplateId) -> ServiceResult<()> {
    let (t, _) = entry(state, user, id).await?;
    if !can_edit(user, &t) {
        return Err(ServiceError::Denied(
            "Only who added it, or an admin, can remove it.".into(),
        ));
    }
    state.store().templates().delete(id).await?;
    Ok(())
}

/// The workflow with the entry `t` (holding `spec`) used, not saved, and
/// what to check: a template as the workflow, a block put into
/// `req.workflow`. The result notes the entry it was made from.
pub async fn apply(state: &AppState, user: &User, t: &Template, spec: Spec, req: Use) -> ServiceResult<BlockResult> {
    match spec {
        Spec::Workflow(mut w) => {
            if demo(state, user, req.project).await? {
                w = w.with_harness(HarnessId::DEMO);
                w.fit_harnesses(state.sessions().catalog());
            }
            w.origins = vec![Origin::Workflow {
                id: t.id.to_string(),
                name: t.name.clone(),
                version: version(t.version),
            }];
            Ok(BlockResult {
                workflow: w,
                issues: Vec::new(),
                back_to: None,
            })
        }
        Spec::Block(frag) => {
            let (Some(workflow), Some(after)) = (req.workflow, req.after) else {
                return Err(ServiceError::Invalid(
                    "Say which workflow and column the block goes after.".into(),
                ));
            };
            let (mut r, place) = workflow
                .insert_block(&frag, &after, req.back_to.as_deref())
                .map_err(|e| ServiceError::Invalid(e.0))?;
            r.workflow.fit_harnesses(state.sessions().catalog());
            r.workflow.origins.push(Origin::Block {
                id: t.id.to_string(),
                name: t.name.clone(),
                version: version(t.version),
                place,
            });
            Ok(r)
        }
    }
}

/// The project is the tutorial's: its agents are the demo agent.
pub async fn demo(state: &AppState, user: &User, project: Option<ProjectId>) -> ServiceResult<bool> {
    match project {
        Some(id) => {
            let p = state.projects().get_owned(user, id).await?;
            state.projects().is_example(p.id).await
        }
        None => Ok(false),
    }
}

/// The workflow with one of the user's entries used.
pub async fn use_entry(state: &AppState, user: &User, id: TemplateId, req: Use) -> ServiceResult<BlockResult> {
    let (t, kind) = entry(state, user, id).await?;
    let spec = Spec::parse(kind, &t.spec)?;
    apply(state, user, &t, spec, req).await
}

/// The entry as a file.
pub async fn export(state: &AppState, user: &User, id: TemplateId) -> ServiceResult<EntryFile> {
    let (t, kind) = entry(state, user, id).await?;
    Ok(EntryFile {
        stithy_team_library: FILE_FORMAT,
        kind,
        name: t.name,
        description: t.description,
        spec: serde_json::from_str(&t.spec).map_err(|e| ServiceError::Internal(e.into()))?,
    })
}

/// Adds a file to the user's library. The flag says whether the entry is new.
pub async fn import(state: &AppState, user: &User, req: Import) -> ServiceResult<(LibraryEntry, bool)> {
    check_format(req.file.stithy_team_library)?;
    let spec = spec_from_file(req.file.kind, &req.file.spec)?;
    let name = name(req.name.as_deref().unwrap_or(&req.file.name))?;
    keep(
        state,
        user,
        req.file.kind,
        name,
        Some(req.file.description),
        &spec,
        req.replace,
    )
    .await
}
