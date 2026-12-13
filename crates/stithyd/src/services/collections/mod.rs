//! Plugin collections: git repositories of plugins, one folder each,
//! that Stithy keeps in step with their remote with a deploy key of its own.
//! A collection's repository is the folder of a project nobody sees as one,
//! so its worktrees and sessions are that project's.

pub mod dev;
pub mod keys;
pub mod release;
pub mod sync;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use stithy_core::plugin::Manifest;
use stithy_core::{PluginCollection, PluginCollectionId, ProjectId, User, UserGroupId, now_unix};
use stithy_git::remote::{self, Access};
use stithy_store::Store;
use ts_rs::TS;

use super::reach::Reach;
use super::{ProjectService, ServiceError, ServiceResult};

/// The branch collections are released from.
pub const MAIN: &str = "main";

/// `stithy-collection.toml`: what makes a repository a collection.
#[derive(Debug, Serialize, Deserialize)]
struct CollectionFile {
    name: String,
}

const COLLECTION_FILE: &str = "stithy-collection.toml";

/// A plugin in a collection: its folder and what its manifest says.
#[derive(Debug, Clone, Serialize, TS)]
pub struct CollectionPlugin {
    /// The folder, which is the plugin's id.
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// What's wrong with its manifest, if it can't be read.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// On the collection's main branch: released at least once.
    pub released: bool,
    /// The version released last (its version on main).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub released_version: Option<String>,
    /// The person looking develops it (a branch of theirs for it); its
    /// name and version are then their branch's.
    pub developing: bool,
    /// They see their working copy instead of the installed version.
    pub live: bool,
    /// Why only the server can run it, for everyone (none: a person can,
    /// for themselves).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_only: Option<String>,
    /// Commits on the person's branch that main doesn't have.
    pub unreleased: u64,
    /// Merging main into their branch conflicts in these files (its agent
    /// is asked to merge).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict: Option<Vec<String>>,
    /// Its working copy is installed for everyone to try.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial: Option<CollectionTrial>,
}

/// A plugin tried on the server: by whom, and why its last install failed.
#[derive(Debug, Clone, Serialize, TS)]
pub struct CollectionTrial {
    pub by: String,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A collection as one person sees it.
#[derive(Debug, Clone, Serialize, TS)]
pub struct CollectionView {
    #[serde(flatten)]
    pub collection: PluginCollection,
    /// Its plugins: those on its main branch, and those the person looking
    /// develops.
    pub plugins: Vec<CollectionPlugin>,
    /// Who it is for, in words: "Only you", "Everyone", the group's or the project's name.
    pub scope_name: String,
    /// They may connect it, share it and remove it (who made it, or an admin).
    pub can_manage: bool,
}

/// A merge of main that would conflict: the files, and the main it was with.
type Conflict = (Vec<String>, String);

#[derive(Clone)]
pub struct Collections {
    store: Store,
    projects: ProjectService,
    /// Where collections live: `<base>/<id>/repo` and `<base>/<id>/deploy_key`.
    base: Option<PathBuf>,
    /// One git operation per collection at a time.
    git_locks: Arc<std::sync::Mutex<HashMap<PluginCollectionId, Arc<tokio::sync::Mutex<()>>>>>,
    /// Merges of main that would conflict, by worktree: the files, and the
    /// main they were with (its agent is told once per main).
    conflicts: Arc<std::sync::Mutex<HashMap<stithy_core::WorktreeId, Conflict>>>,
}

/// The name and email Stithy commits with for `user`.
pub async fn identity(store: &Store, user: &User) -> ServiceResult<(String, String)> {
    let name = user.display_name.clone().unwrap_or_else(|| user.username.to_string());
    let email = store
        .emails()
        .address(user.id)
        .await?
        .unwrap_or_else(|| format!("{}@stithy.invalid", user.username));
    Ok((name, email))
}

impl Collections {
    pub fn new(store: Store, projects: ProjectService, base: Option<PathBuf>) -> Self {
        Self {
            store,
            projects,
            base,
            git_locks: Arc::default(),
            conflicts: Arc::default(),
        }
    }

    fn base(&self) -> ServiceResult<&Path> {
        self.base.as_deref().ok_or_else(|| {
            ServiceError::Invalid(
                "there is no folder for plugin collections: set plugin_collections_dir in the config, or HOME".into(),
            )
        })
    }

    pub fn dir(&self, id: PluginCollectionId) -> ServiceResult<PathBuf> {
        Ok(self.base()?.join(id.to_string()))
    }

    /// The collection's own checkout (of [`MAIN`]).
    pub fn repo(&self, id: PluginCollectionId) -> ServiceResult<PathBuf> {
        Ok(self.dir(id)?.join("repo"))
    }

    pub fn key(&self, id: PluginCollectionId) -> ServiceResult<PathBuf> {
        Ok(self.dir(id)?.join("deploy_key"))
    }

    /// Runs `f` with the collection's deploy key.
    pub async fn with_key<T, F, Fut>(&self, id: PluginCollectionId, f: F) -> ServiceResult<T>
    where
        F: FnOnce(PathBuf, Access<'_>) -> Fut,
        Fut: std::future::Future<Output = stithy_git::Result<T>>,
    {
        let key = self.key(id)?;
        let repo = self.repo(id)?;
        Ok(f(repo, Access::key(&key)).await?)
    }

    /// The collection, if `user` reaches it.
    pub async fn get(&self, user: &User, id: PluginCollectionId) -> ServiceResult<PluginCollection> {
        let c = self
            .store
            .plugin_collections()
            .get(id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        let reach = Reach::of(&self.store, user).await?;
        if !c.reaches(user.id, user.is_admin, &reach.groups, &reach.projects) {
            return Err(ServiceError::NotFound);
        }
        Ok(c)
    }

    /// Like [`Self::get`], for who may manage it.
    pub async fn get_managed(&self, user: &User, id: PluginCollectionId) -> ServiceResult<PluginCollection> {
        let c = self.get(user, id).await?;
        if !(user.is_admin || c.created_by == Some(user.id) || c.owner_id == Some(user.id)) {
            return Err(ServiceError::Denied(
                "Only who made the collection, or an admin, can change it.".into(),
            ));
        }
        Ok(c)
    }

    /// The collection whose repository is `project`, if `user` reaches it.
    pub async fn of_project(&self, user: &User, project: ProjectId) -> ServiceResult<Option<PluginCollection>> {
        let Some(c) = self.store.plugin_collections().of_project(project).await? else {
            return Ok(None);
        };
        let reach = Reach::of(&self.store, user).await?;
        Ok(c.reaches(user.id, user.is_admin, &reach.groups, &reach.projects)
            .then_some(c))
    }

    /// A person, by id.
    pub async fn person(&self, id: stithy_core::UserId) -> ServiceResult<User> {
        self.store.users().get(id).await?.ok_or(ServiceError::NotFound)
    }

    /// The ids of the collections' catalogs `user` doesn't reach: the
    /// marketplace neither shows nor installs what they offer.
    pub async fn hidden_catalogs(
        &self,
        catalogs: &crate::services::catalogs::Catalogs,
        user: &User,
    ) -> ServiceResult<Vec<String>> {
        let reach = Reach::of(&self.store, user).await?;
        let reached: Vec<PluginCollectionId> = self
            .store
            .plugin_collections()
            .list()
            .await?
            .into_iter()
            .filter(|c| c.reaches(user.id, user.is_admin, &reach.groups, &reach.projects))
            .map(|c| c.id)
            .collect();
        Ok(catalogs.hidden(|c| reached.contains(&c)))
    }

    pub async fn list(&self, user: &User) -> ServiceResult<Vec<CollectionView>> {
        let reach = Reach::of(&self.store, user).await?;
        let mut out = Vec::new();
        for c in self.store.plugin_collections().list().await? {
            if c.reaches(user.id, user.is_admin, &reach.groups, &reach.projects) {
                out.push(self.view(user, c).await?);
            }
        }
        Ok(out)
    }

    pub async fn view(&self, user: &User, c: PluginCollection) -> ServiceResult<CollectionView> {
        let mut plugins = match self.repo(c.id) {
            Ok(repo) => plugins_in(&repo),
            Err(_) => Vec::new(),
        };
        for p in &mut plugins {
            p.released = true;
            p.released_version = Some(p.version.clone());
        }
        let mine = format!("dev/{}/", super::slugify(&user.username.to_string()));
        for wt in self.store.worktrees().list_for_project(c.project_id).await? {
            let Some(id) = wt.branch.as_deref().and_then(|b| b.strip_prefix(&mine)) else {
                continue;
            };
            let Some(mut dev) = plugins_in(&wt.path).into_iter().find(|p| p.id == id) else {
                continue;
            };
            if let Some(branch) = &wt.branch {
                dev.unreleased = stithy_git::merge::commits_ahead(&wt.path, MAIN, branch)
                    .await
                    .unwrap_or(0);
            }
            dev.conflict = self.conflict(wt.id);
            match plugins.iter_mut().find(|p| p.id == id) {
                Some(p) => {
                    *p = CollectionPlugin {
                        released: true,
                        released_version: p.released_version.take(),
                        developing: true,
                        ..dev
                    };
                }
                None => plugins.push(CollectionPlugin {
                    developing: true,
                    ..dev
                }),
            }
        }
        let live: Vec<String> = self
            .store
            .plugin_devs()
            .of_user(user.id)
            .await?
            .into_iter()
            .filter(|d| d.collection_id == c.id)
            .map(|d| d.plugin_id)
            .collect();
        let trials = self.store.plugin_trials().all().await?;
        for p in &mut plugins {
            p.live = live.contains(&p.id);
            if let Some(t) = trials.iter().find(|t| t.plugin_id == p.id && t.collection_id == c.id) {
                let by = match self.store.users().get(t.user_id).await? {
                    Some(u) => u.display_name.unwrap_or_else(|| u.username.to_string()),
                    None => String::new(),
                };
                p.trial = Some(CollectionTrial {
                    by,
                    problem: t.problem.clone(),
                });
            }
        }
        plugins.sort_by(|a, b| a.id.cmp(&b.id));
        let scope_name = if c.owner_id.is_some() {
            "Only you".to_owned()
        } else if let Some(g) = c.group_id {
            self.store
                .user_groups()
                .get(g)
                .await?
                .map_or_else(|| "A group".into(), |g| g.name)
        } else if let Some(p) = c.scope_project_id {
            self.store
                .projects()
                .get(p)
                .await?
                .map_or_else(|| "A project's members".into(), |p| format!("{}'s members", p.name))
        } else {
            "Everyone".to_owned()
        };
        let can_manage = user.is_admin || c.created_by == Some(user.id) || c.owner_id == Some(user.id);
        Ok(CollectionView {
            collection: c,
            plugins,
            scope_name,
            can_manage,
        })
    }

    /// A new collection on this server alone, with the template's files in
    /// its first commit: for `user` alone (`only_me`), else shared with
    /// everyone, `group` or `project`'s members.
    pub async fn create(
        &self,
        user: &User,
        name: &str,
        only_me: bool,
        group: Option<UserGroupId>,
        project: Option<ProjectId>,
    ) -> ServiceResult<PluginCollection> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(ServiceError::Invalid(
                "Give the collection a name (at most 80 characters).".into(),
            ));
        }
        if !only_me {
            Reach::of(&self.store, user).await?.may_share(group, project)?;
        }
        let id = PluginCollectionId::new();
        let dir = self.dir(id)?;
        let made = self.make(user, id, &dir, name).await;
        let (project_row, deploy_key) = match made {
            Ok(done) => done,
            Err(e) => {
                let _ = tokio::fs::remove_dir_all(&dir).await;
                return Err(e);
            }
        };
        let c = PluginCollection {
            id,
            name: name.to_owned(),
            project_id: project_row,
            remote: None,
            owner_id: only_me.then_some(user.id),
            group_id: if only_me { None } else { group },
            scope_project_id: if only_me { None } else { project },
            created_by: Some(user.id),
            deploy_key,
            writable: true,
            created_at: now_unix(),
        };
        self.store.plugin_collections().insert(&c).await?;
        Ok(c)
    }

    async fn make(
        &self,
        user: &User,
        id: PluginCollectionId,
        dir: &Path,
        name: &str,
    ) -> ServiceResult<(ProjectId, String)> {
        let internal = |e: std::io::Error| ServiceError::Internal(e.into());
        tokio::fs::create_dir_all(dir).await.map_err(internal)?;
        let (private, public) =
            keys::new_key(&format!("stithy plugin collection {id}")).map_err(ServiceError::Internal)?;
        let key = dir.join("deploy_key");
        tokio::fs::write(&key, private).await.map_err(internal)?;
        tokio::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))
            .await
            .map_err(internal)?;

        let repo = dir.join("repo");
        remote::init(&repo, MAIN).await?;
        write_template(&repo, name).await?;
        let who = identity(&self.store, user).await?;
        stithy_git::merge::commit_all_by(&repo, &format!("Start the plugin collection {name}"), (&who.0, &who.1))
            .await?;
        let project = self.projects.add_collection_repo(user, &repo, name).await?;
        Ok((project.id, public))
    }

    /// Connects `url` as the collection's remote, with its deploy key. An
    /// empty repository gets the collection; a repository that holds a
    /// collection already is joined, when this one has no plugins yet.
    pub async fn connect(&self, user: &User, id: PluginCollectionId, url: &str) -> ServiceResult<PluginCollection> {
        let c = self.get_managed(user, id).await?;
        let url = url.trim();
        if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_whitespace) {
            return Err(ServiceError::Invalid("That isn't a git address.".into()));
        }
        let repo = self.repo(id)?;
        let key = self.key(id)?;
        let access = Access::key(&key);
        let before = stithy_git::remote_url(&repo, "origin").await?;
        remote::set_origin(&repo, url).await?;
        let unreachable = |e: stithy_git::GitError| {
            ServiceError::Invalid(format!(
                "Stithy can't reach {url} with the collection's deploy key. Add the key to the repository \
                 (as a deploy key, with write access to develop in it), then connect again. ({e})"
            ))
        };
        let restore = async || {
            match &before {
                Some(old) => remote::set_origin(&repo, old).await.ok(),
                None => stithy_git::command(&repo)
                    .args(["remote", "remove", "origin"])
                    .output()
                    .await
                    .ok()
                    .map(|_| ()),
            };
        };
        let branches = match remote::remote_branches(&repo, access).await {
            Ok(b) => b,
            Err(e) => {
                restore().await;
                return Err(unreachable(e));
            }
        };
        let mut name = c.name.clone();
        if branches.is_empty() {
            if let Err(e) = remote::push(&repo, &[MAIN], access).await {
                restore().await;
                return Err(ServiceError::Invalid(format!(
                    "Stithy reaches {url}, but can't push to it: give the deploy key write access. ({e})"
                )));
            }
        } else {
            if let Err(e) = remote::fetch(&repo, access).await {
                restore().await;
                return Err(unreachable(e));
            }
            let theirs = format!("origin/{MAIN}");
            let Some(file) = stithy_git::show_file(&repo, &theirs, COLLECTION_FILE).await? else {
                restore().await;
                return Err(ServiceError::Invalid(format!(
                    "{url} isn't a plugin collection (it has no {MAIN} branch with {COLLECTION_FILE}). Use an empty \
                     repository, or one a Stithy made a collection of."
                )));
            };
            if !plugins_in(&repo).is_empty() {
                restore().await;
                return Err(ServiceError::Conflict(
                    "That repository holds a collection already, and this one has plugins of its own: make a new \
                     collection to join it."
                        .into(),
                ));
            }
            stithy_git::command(&repo)
                .args(["reset", "--quiet", "--hard", &theirs])
                .output()
                .await
                .map_err(|e| ServiceError::Internal(e.into()))?;
            stithy_git::command(&repo)
                .args(["branch", "--quiet", "--set-upstream-to", &theirs])
                .output()
                .await
                .map_err(|e| ServiceError::Internal(e.into()))?;
            if let Ok(found) = toml::from_str::<CollectionFile>(&file) {
                name = found.name;
            }
        }
        let writable = remote::can_push(&repo, MAIN, access).await;
        self.store
            .plugin_collections()
            .set_remote(id, &name, Some(url), writable)
            .await?;
        self.store.projects().rename(c.project_id, &name).await?;
        self.store
            .plugin_collections()
            .get(id)
            .await?
            .ok_or(ServiceError::NotFound)
    }

    /// Removes the collection from Stithy: its repository here and its deploy
    /// key go; the remote keeps what was pushed. Its sessions were stopped by
    /// the caller.
    pub async fn remove(&self, c: &PluginCollection) -> ServiceResult<()> {
        if let Some(project) = self.store.projects().get(c.project_id).await? {
            self.projects.remove(&project).await?;
        }
        self.store.plugin_collections().delete(c.id).await?;
        let dir = self.dir(c.id)?;
        let _ = tokio::fs::remove_dir_all(&dir).await;
        Ok(())
    }
}

/// The template a collection starts from (`plugin-template/`, also a
/// repository of its own to start one outside Stithy). Its `AGENTS.md` is
/// the guide for agents, which a test keeps equal to [`guide::text`].
///
/// [`guide::text`]: super::plugins::guide::text
const TEMPLATE_README: &str = include_str!("../../../../../plugin-template/README.md");
const TEMPLATE_GITIGNORE: &str = include_str!("../../../../../plugin-template/.gitignore");

/// Writes a new collection's files from the template, with its name.
async fn write_template(repo: &Path, name: &str) -> ServiceResult<()> {
    let file =
        toml::to_string(&CollectionFile { name: name.to_owned() }).map_err(|e| ServiceError::Internal(e.into()))?;
    let readme = TEMPLATE_README.replacen("# Stithy plugins", &format!("# {name}"), 1);
    let files: [(&str, &str); 4] = [
        ("AGENTS.md", super::plugins::guide::text()),
        ("README.md", &readme),
        (".gitignore", TEMPLATE_GITIGNORE),
        (COLLECTION_FILE, &file),
    ];
    for (path, text) in files {
        let path = repo.join(path);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ServiceError::Internal(e.into()))?;
        }
        tokio::fs::write(&path, text)
            .await
            .map_err(|e| ServiceError::Internal(e.into()))?;
    }
    Ok(())
}

/// The plugins in a checkout: each folder with a `stithy-plugin.toml`, by id.
pub fn plugins_in(checkout: &Path) -> Vec<CollectionPlugin> {
    let Ok(entries) = std::fs::read_dir(checkout) else {
        return Vec::new();
    };
    let mut plugins: Vec<CollectionPlugin> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(e.path().join("stithy-plugin.toml")).ok()?;
            Some(match Manifest::parse(&text) {
                Ok(m) => CollectionPlugin {
                    problem: (m.id != id).then(|| format!("its manifest says id = \"{}\", not \"{id}\"", m.id)),
                    server_only: m.not_personal().map(str::to_owned),
                    id,
                    name: m.name,
                    version: m.version,
                    description: m.description,
                    released: false,
                    released_version: None,
                    developing: false,
                    live: false,
                    unreleased: 0,
                    conflict: None,
                    trial: None,
                },
                Err(problem) => CollectionPlugin {
                    name: id.clone(),
                    id,
                    version: String::new(),
                    description: String::new(),
                    problem: Some(problem),
                    released: false,
                    released_version: None,
                    developing: false,
                    live: false,
                    unreleased: 0,
                    conflict: None,
                    server_only: None,
                    trial: None,
                },
            })
        })
        .collect();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    plugins
}
