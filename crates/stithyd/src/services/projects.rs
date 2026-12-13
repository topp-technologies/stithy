use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use stithy_core::{
    Event, Project, ProjectId, ProjectRole, ProjectSandbox, TaskEvent, TaskEventId, TaskEventKind, User, UserId,
    Worktree, WorktreeId, now_unix,
};
use stithy_store::{Member, Store};
use ts_rs::TS;

use super::{EventBus, ServiceError, ServiceResult};

fn repo(project: &Project) -> stithy_git::Repo {
    stithy_git::Repo {
        root: project.path.clone(),
        git_dir: project.git_dir.clone(),
        bare: project.bare,
    }
}

#[derive(Clone)]
pub struct ProjectService {
    store: Store,
    bus: EventBus,
    allowed_roots: Vec<PathBuf>,
}

fn can_manage(user: &User, role: Option<ProjectRole>) -> bool {
    user.is_admin || role == Some(ProjectRole::Owner)
}

/// A project as listed for one user.
#[derive(Debug, Serialize, TS)]
pub struct ProjectView {
    #[serde(flatten)]
    pub project: Project,
    /// None for admins who are not members.
    pub role: Option<ProjectRole>,
    /// May manage members and remove the project.
    pub can_manage: bool,
    /// The tutorial's example project.
    pub tutorial: bool,
}

#[derive(Debug, Serialize, TS)]
pub struct WorktreeView {
    #[serde(flatten)]
    pub worktree: Worktree,
    pub status: Option<stithy_git::Status>,
}

#[derive(Debug, Serialize, TS)]
#[ts(rename = "FolderEntry")]
pub struct DirEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_repo: bool,
}

#[derive(Debug, Serialize, TS)]
pub struct DirListing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub roots: Vec<PathBuf>,
    /// Folders inside, without those already added as projects.
    pub entries: Vec<DirEntry>,
    /// The listed folder is a repository that is not a project yet.
    pub can_add: bool,
}

async fn is_repo_root(path: &Path) -> bool {
    tokio::fs::try_exists(path.join(".git")).await.unwrap_or(false)
        || tokio::fs::try_exists(path.join(".bare")).await.unwrap_or(false)
}

impl ProjectService {
    pub fn new(store: Store, bus: EventBus, allowed_roots: Vec<PathBuf>) -> Self {
        Self {
            store,
            bus,
            allowed_roots,
        }
    }

    /// Roots the directory picker may browse: configured roots, else the home directory.
    fn roots(&self) -> Vec<PathBuf> {
        if self.allowed_roots.is_empty() {
            std::env::var_os("HOME").map(PathBuf::from).into_iter().collect()
        } else {
            self.allowed_roots.clone()
        }
    }

    fn is_allowed(&self, path: &Path) -> bool {
        // Without configured roots, admins may add any repository.
        self.allowed_roots.is_empty()
            || self
                .allowed_roots
                .iter()
                .filter_map(|r| r.canonicalize().ok())
                .any(|root| path.starts_with(root))
    }

    /// Loads a project the user may work in: one they are a member of, or any
    /// project for admins. Everyone else gets NotFound, so a project's existence
    /// does not leak. Every route that takes a project, worktree, task or session
    /// id checks access through here.
    pub async fn get_owned(&self, user: &User, id: ProjectId) -> ServiceResult<Project> {
        Ok(self.access(user, id).await?.0)
    }

    /// The project's sandbox settings (the defaults until changed).
    pub async fn sandbox(&self, user: &User, id: ProjectId) -> ServiceResult<ProjectSandbox> {
        self.access(user, id).await?;
        Ok(self.store.projects().sandbox(id).await?.unwrap_or_default())
    }

    pub async fn set_sandbox(
        &self,
        user: &User,
        id: ProjectId,
        sandbox: ProjectSandbox,
    ) -> ServiceResult<ProjectSandbox> {
        if !self.can_manage(user, id).await? {
            return Err(ServiceError::Denied(
                "only the project's owners change its sandbox".into(),
            ));
        }
        let clean = |paths: Vec<String>| -> ServiceResult<Vec<String>> {
            let mut out = Vec::new();
            for p in paths {
                let p = p.trim().trim_start_matches("~/").trim_end_matches('/').to_owned();
                if p.is_empty() {
                    continue;
                }
                stithy_core::sandbox::check_home_path(&p).map_err(ServiceError::Invalid)?;
                if !out.contains(&p) {
                    out.push(p);
                }
            }
            Ok(out)
        };
        let sandbox = ProjectSandbox {
            enabled: sandbox.enabled,
            home_read: clean(sandbox.home_read)?,
            home_write: clean(sandbox.home_write)?,
        };
        self.store.projects().set_sandbox(id, &sandbox).await?;
        self.bus.publish(Event::ProjectsChanged);
        Ok(sandbox)
    }

    /// Whether the user may change the project's settings (owners and admins).
    pub async fn can_manage(&self, user: &User, id: ProjectId) -> ServiceResult<bool> {
        let (_, role) = self.access(user, id).await?;
        Ok(can_manage(user, role))
    }

    /// Like [`Self::can_manage`] for someone who isn't asking: false, not an
    /// error, for a user who can't see the project. For lists of whom to tell.
    pub async fn manages(&self, user: &User, id: ProjectId) -> ServiceResult<bool> {
        match self.can_manage(user, id).await {
            Err(ServiceError::NotFound) => Ok(false),
            other => other,
        }
    }

    /// The project and the user's role in it (None for admins who are not members).
    pub async fn access(&self, user: &User, id: ProjectId) -> ServiceResult<(Project, Option<ProjectRole>)> {
        let project = self.store.projects().get(id).await?.ok_or(ServiceError::NotFound)?;
        let role = self.store.members().role(id, user.id).await?;
        if role.is_none() && !user.is_admin && !self.reaches_collection(user, id).await? {
            return Err(ServiceError::NotFound);
        }
        Ok((project, role))
    }

    /// Like [`Self::get_owned`], for actions reserved to the project's owners
    /// and admins: removing it and managing its members.
    pub async fn get_managed(&self, user: &User, id: ProjectId) -> ServiceResult<Project> {
        let (project, role) = self.access(user, id).await?;
        if !can_manage(user, role) {
            return Err(ServiceError::Forbidden);
        }
        Ok(project)
    }

    /// The projects `user` sees as projects: a plugin collection's repository
    /// is a project nobody sees as one.
    pub async fn list(&self, user: &User) -> ServiceResult<Vec<Project>> {
        let hidden: HashSet<ProjectId> = self
            .store
            .plugin_collections()
            .project_ids()
            .await?
            .into_iter()
            .collect();
        let all = if user.is_admin {
            self.store.projects().list_all().await?
        } else {
            self.store.projects().list_for_member(user.id).await?
        };
        Ok(all.into_iter().filter(|p| !hidden.contains(&p.id)).collect())
    }

    /// Whether `project` is the repository of a plugin collection `user` reaches.
    async fn reaches_collection(&self, user: &User, project: ProjectId) -> ServiceResult<bool> {
        let Some(c) = self.store.plugin_collections().of_project(project).await? else {
            return Ok(false);
        };
        let reach = super::reach::Reach::of(&self.store, user).await?;
        Ok(c.reaches(user.id, user.is_admin, &reach.groups, &reach.projects))
    }

    /// Registers a plugin collection's repository as its project (which no
    /// list of projects shows).
    pub async fn add_collection_repo(&self, user: &User, path: &Path, name: &str) -> ServiceResult<Project> {
        let repo = stithy_git::discover(path).await?;
        let mut project = self.register(user, repo).await?;
        if project.name != name {
            self.store.projects().rename(project.id, name).await?;
            project.name = name.to_owned();
        }
        Ok(project)
    }

    /// The user's projects with their role in each.
    pub async fn list_with_roles(&self, user: &User) -> ServiceResult<Vec<ProjectView>> {
        let roles: HashMap<ProjectId, ProjectRole> = self
            .store
            .members()
            .roles_for_user(user.id)
            .await?
            .into_iter()
            .collect();
        let tutorials = self.store.projects().tutorial_ids().await?;
        Ok(self
            .list(user)
            .await?
            .into_iter()
            .map(|project| {
                let role = roles.get(&project.id).copied();
                ProjectView {
                    can_manage: can_manage(user, role),
                    role,
                    tutorial: tutorials.contains(&project.id),
                    project,
                }
            })
            .collect())
    }

    pub async fn members(&self, project: &Project) -> ServiceResult<Vec<Member>> {
        Ok(self.store.members().list(project.id).await?)
    }

    /// Adds a member or changes their role, keeping at least one owner.
    pub async fn set_member(&self, project: &Project, user: &User, role: ProjectRole) -> ServiceResult<()> {
        if user.disabled {
            return Err(ServiceError::Invalid(format!("{} is disabled", user.username)));
        }
        if role == ProjectRole::Member {
            self.ensure_other_owner(project, user.id).await?;
        }
        self.store.members().set(project.id, user.id, role).await?;
        self.bus.publish(Event::ProjectsChanged);
        Ok(())
    }

    pub async fn remove_member(&self, project: &Project, user: UserId) -> ServiceResult<()> {
        self.ensure_other_owner(project, user).await?;
        if !self.store.members().remove(project.id, user).await? {
            return Err(ServiceError::NotFound);
        }
        // An admin keeps access, and their tasks.
        let admin = self.store.users().get(user).await?.is_some_and(|u| u.is_admin);
        if !admin {
            let name = self.store.users().get(user).await?.map(|u| u.username.to_string());
            let now = now_unix();
            for id in self.store.tasks().clear_assignee(project.id, user, now).await? {
                let message = match &name {
                    Some(name) => format!("Unassigned: {name} left the project"),
                    None => "Unassigned: they left the project".to_owned(),
                };
                self.store
                    .tasks()
                    .add_event(&TaskEvent {
                        id: TaskEventId::new(),
                        task_id: id,
                        kind: TaskEventKind::Edited,
                        message,
                        actor: "stithy".into(),
                        session_id: None,
                        created_at: now,
                    })
                    .await?;
                if let Some(task) = self.store.tasks().get(id).await? {
                    self.bus.publish(Event::Task { task });
                }
            }
        }
        self.bus.publish(Event::ProjectsChanged);
        Ok(())
    }

    /// The people a task of the project can be assigned to: the enabled
    /// users with access to it (its members and the admins), oldest first;
    /// no service account. Whether they may sign in is the caller's to check.
    pub async fn people(&self, project: &Project) -> ServiceResult<Vec<User>> {
        let mut people = Vec::new();
        for id in self.store.emails().recipients(project.id).await? {
            if let Some(user) = self.store.users().get(id).await?
                && !user.service
            {
                people.push(user);
            }
        }
        Ok(people)
    }

    /// Refuses to take away `user`'s ownership when nobody else owns the project.
    async fn ensure_other_owner(&self, project: &Project, user: UserId) -> ServiceResult<()> {
        let members = self.store.members().list(project.id).await?;
        let owner = |m: &Member| m.role == ProjectRole::Owner;
        let is_owner = members.iter().any(|m| m.user.id == user && owner(m));
        let other_owner = members.iter().any(|m| m.user.id != user && owner(m));
        if is_owner && !other_owner {
            return Err(ServiceError::Conflict("a project needs at least one owner".into()));
        }
        Ok(())
    }

    /// The projects whose events reach `user`: theirs, and the repositories of
    /// the plugin collections they reach.
    pub async fn visible_ids(&self, user: &User) -> ServiceResult<HashSet<ProjectId>> {
        let mut ids: HashSet<ProjectId> = self.list(user).await?.into_iter().map(|p| p.id).collect();
        let reach = super::reach::Reach::of(&self.store, user).await?;
        for c in self.store.plugin_collections().list().await? {
            if c.reaches(user.id, user.is_admin, &reach.groups, &reach.projects) {
                ids.insert(c.project_id);
            }
        }
        Ok(ids)
    }

    /// Lists a folder for the project picker. `taken` are paths of existing
    /// projects; they and everything inside them are left out.
    pub async fn list_dirs(&self, path: Option<&Path>, taken: &[PathBuf]) -> ServiceResult<DirListing> {
        let roots = self.roots();
        let dir = match path {
            Some(p) => p.canonicalize().map_err(|_| ServiceError::NotFound)?,
            None => roots.first().cloned().ok_or(ServiceError::NotFound)?,
        };
        let canonical_roots: Vec<PathBuf> = roots.iter().filter_map(|r| r.canonicalize().ok()).collect();
        if !canonical_roots.iter().any(|root| dir.starts_with(root)) {
            return Err(ServiceError::Forbidden);
        }
        let mut entries = Vec::new();
        let mut reader = tokio::fs::read_dir(&dir)
            .await
            .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        while let Some(entry) = reader.next_entry().await.map_err(anyhow::Error::from)? {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !entry.file_type().await.is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path();
            if taken.iter().any(|t| path.starts_with(t)) {
                continue;
            }
            let is_repo = is_repo_root(&path).await;
            entries.push(DirEntry { name, path, is_repo });
        }
        entries.sort_by_key(|e| e.name.to_lowercase());
        let parent = dir
            .parent()
            .filter(|p| canonical_roots.iter().any(|root| p.starts_with(root)))
            .map(Path::to_path_buf);
        let can_add = !taken.iter().any(|t| dir.starts_with(t)) && is_repo_root(&dir).await;
        Ok(DirListing {
            path: dir,
            parent,
            roots,
            entries,
            can_add,
        })
    }

    pub async fn add(&self, user: &User, path: &Path) -> ServiceResult<Project> {
        let path = path
            .canonicalize()
            .map_err(|_| ServiceError::Invalid(format!("{} does not exist", path.display())))?;
        let repo = stithy_git::discover(&path).await?;
        if !self.is_allowed(&repo.root) {
            return Err(ServiceError::Invalid(format!(
                "{} is outside the allowed project roots",
                repo.root.display()
            )));
        }
        self.register(user, repo).await
    }

    /// Adds the tutorial's example project, which Stithy made: the folder is
    /// its choice, so it isn't checked against the allowed roots.
    pub async fn add_example(&self, user: &User, path: &Path) -> ServiceResult<Project> {
        let repo = stithy_git::discover(path).await?;
        let project = self.register(user, repo).await?;
        self.store.projects().set_tutorial(project.id).await?;
        self.bus.publish(Event::ProjectsChanged);
        Ok(project)
    }

    async fn register(&self, user: &User, repo: stithy_git::Repo) -> ServiceResult<Project> {
        let project = Project {
            id: ProjectId::new(),
            owner_id: user.id,
            name: repo
                .root
                .file_name()
                .map_or_else(|| "project".into(), |n| n.to_string_lossy().into_owned()),
            default_branch: stithy_git::default_branch(repo.command_dir()).await?,
            path: repo.root,
            git_dir: repo.git_dir,
            bare: repo.bare,
            created_at: now_unix(),
        };
        self.store.projects().create(&project).await.map_err(|e| match e {
            stithy_store::StoreError::Conflict => ServiceError::Conflict("project already added".into()),
            other => other.into(),
        })?;
        self.sync_worktrees(&project).await?;
        self.bus.publish(Event::ProjectsChanged);
        Ok(project)
    }

    /// Whether the project is a tutorial's example project.
    pub async fn is_example(&self, project: ProjectId) -> ServiceResult<bool> {
        Ok(self.store.projects().tutorial_ids().await?.contains(&project))
    }

    pub async fn remove(&self, project: &Project) -> ServiceResult<()> {
        self.store.projects().delete(project.id).await?;
        // A tutorial on the example project ends with it.
        for (user, value) in self.store.prefs().named("tutorial").await? {
            let on = serde_json::from_str::<serde_json::Value>(&value)
                .ok()
                .and_then(|v| v.get("project_id").and_then(|p| p.as_str()).map(str::to_owned));
            if on.as_deref() == Some(project.id.to_string().as_str()) {
                self.store.prefs().delete(user, "tutorial").await?;
            }
        }
        self.bus.publish(Event::ProjectRemoved { project_id: project.id });
        self.bus.publish(Event::ProjectsChanged);
        Ok(())
    }

    /// Makes the worktree table match `git worktree list`.
    pub async fn sync_worktrees(&self, project: &Project) -> ServiceResult<Vec<Worktree>> {
        let entries = stithy_git::worktree_list(repo(project).command_dir()).await?;
        let known = self.store.worktrees().list_for_project(project.id).await?;
        let mut changed = false;

        for entry in entries.iter().filter(|e| !e.prunable) {
            match known.iter().find(|w| w.path == entry.path) {
                Some(wt) if wt.branch != entry.branch => {
                    self.store
                        .worktrees()
                        .update_branch(wt.id, entry.branch.as_deref())
                        .await?;
                    changed = true;
                }
                Some(_) => {}
                None => {
                    let name = if entry.is_main {
                        "main".to_owned()
                    } else {
                        entry
                            .path
                            .file_name()
                            .map_or_else(|| "worktree".into(), |n| n.to_string_lossy().into_owned())
                    };
                    let wt = Worktree {
                        id: WorktreeId::new(),
                        project_id: project.id,
                        name,
                        path: entry.path.clone(),
                        branch: entry.branch.clone(),
                        base_ref: None,
                        is_main: entry.is_main,
                        created_at: now_unix(),
                    };
                    match self.store.worktrees().create(&wt).await {
                        // The path may belong to another project's record; skip it.
                        Ok(()) | Err(stithy_store::StoreError::Conflict) => {}
                        Err(e) => return Err(e.into()),
                    }
                    changed = true;
                }
            }
        }
        for wt in &known {
            if !entries.iter().any(|e| e.path == wt.path && !e.prunable) {
                self.store.worktrees().delete(wt.id).await?;
                changed = true;
            }
        }
        if changed {
            self.bus.publish(Event::WorktreesChanged { project_id: project.id });
        }
        Ok(self.store.worktrees().list_for_project(project.id).await?)
    }

    pub async fn worktrees(&self, project: &Project) -> ServiceResult<Vec<WorktreeView>> {
        let worktrees = self.store.worktrees().list_for_project(project.id).await?;
        let statuses = futures::future::join_all(worktrees.iter().map(|w| stithy_git::status(&w.path))).await;
        Ok(worktrees
            .into_iter()
            .zip(statuses)
            .map(|(worktree, status)| WorktreeView {
                worktree,
                status: status.ok(),
            })
            .collect())
    }

    pub async fn project(&self, id: ProjectId) -> ServiceResult<Project> {
        self.store.projects().get(id).await?.ok_or(ServiceError::NotFound)
    }

    /// Worktrees without git status (cheap).
    pub async fn worktree_list(&self, project: &Project) -> ServiceResult<Vec<Worktree>> {
        Ok(self.store.worktrees().list_for_project(project.id).await?)
    }

    pub async fn get_worktree(&self, project: &Project, id: WorktreeId) -> ServiceResult<Worktree> {
        let wt = self.store.worktrees().get(id).await?.ok_or(ServiceError::NotFound)?;
        if wt.project_id != project.id {
            return Err(ServiceError::NotFound);
        }
        Ok(wt)
    }

    /// Refuses branch names git would reject, including ones that collide
    /// with an existing branch (`feature` vs. `feature/x`).
    pub async fn check_branch(&self, project: &Project, branch: &str) -> ServiceResult<()> {
        let dir = repo(project).command_dir().to_owned();
        if !stithy_git::is_valid_branch_name(&dir, branch).await {
            return Err(ServiceError::Invalid(format!("invalid branch name {branch:?}")));
        }
        if let Some(other) = stithy_git::clashing_branch(&dir, branch).await? {
            return Err(ServiceError::Invalid(format!(
                "git can't create branch {branch:?} while branch {other:?} exists; \
                 pick another name, e.g. {:?}",
                branch.replace('/', "-"),
            )));
        }
        Ok(())
    }

    pub async fn create_worktree(
        &self,
        project: &Project,
        name: &str,
        branch: Option<&str>,
        base: Option<&str>,
    ) -> ServiceResult<Worktree> {
        let slug = slugify(name);
        if slug.is_empty() {
            return Err(ServiceError::Invalid("worktree name needs letters or digits".into()));
        }
        let repo = repo(project);
        let branch = branch
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .unwrap_or(&slug)
            .to_owned();
        self.check_branch(project, &branch).await?;
        let base = base
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .unwrap_or(&project.default_branch)
            .to_owned();
        let path = repo.worktree_path(&slug);
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Err(ServiceError::Conflict(format!("{} already exists", path.display())));
        }
        if !repo.bare {
            ensure_excluded(&repo.git_dir).await?;
        }
        stithy_git::worktree_add(repo.command_dir(), &path, &branch, &base).await?;
        let wt = Worktree {
            id: WorktreeId::new(),
            project_id: project.id,
            name: slug,
            path,
            branch: Some(branch),
            base_ref: Some(base),
            is_main: false,
            created_at: now_unix(),
        };
        self.store.worktrees().create(&wt).await?;
        self.bus.publish(Event::WorktreesChanged { project_id: project.id });
        Ok(wt)
    }

    /// Deletes a branch, e.g. a merged part's.
    pub async fn delete_branch(&self, project: &Project, branch: &str) -> ServiceResult<()> {
        stithy_git::merge::delete_branch(repo(project).command_dir(), branch).await?;
        Ok(())
    }

    /// Deletes a removed worktree's branch, unless it is the project's default branch.
    pub async fn delete_worktree_branch(&self, project: &Project, wt: &Worktree) -> ServiceResult<()> {
        let Some(branch) = wt.branch.as_deref() else {
            return Ok(());
        };
        if branch == project.default_branch {
            return Err(ServiceError::Invalid(format!(
                "{branch} is the project's default branch: it is kept"
            )));
        }
        self.delete_branch(project, branch).await
    }

    pub async fn remove_worktree(&self, project: &Project, wt: &Worktree, force: bool) -> ServiceResult<()> {
        if wt.is_main {
            return Err(ServiceError::Invalid("the main worktree cannot be removed".into()));
        }
        let running = self
            .store
            .sessions()
            .list_running()
            .await?
            .into_iter()
            .any(|s| s.worktree_id == wt.id);
        if running {
            return Err(ServiceError::Conflict(
                "stop the sessions in this worktree first".into(),
            ));
        }
        stithy_git::worktree_remove(repo(project).command_dir(), &wt.path, force).await?;
        self.store.worktrees().delete(wt.id).await?;
        self.bus.publish(Event::WorktreesChanged { project_id: project.id });
        Ok(())
    }
}

pub fn slugify(name: &str) -> String {
    let mut slug = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').chars().take(60).collect()
}

/// Keeps `.stithy/` (where linked worktrees of a normal repository live) out of
/// `git status` without touching the tracked `.gitignore`.
async fn ensure_excluded(git_dir: &Path) -> ServiceResult<()> {
    let exclude = git_dir.join("info/exclude");
    let current = tokio::fs::read_to_string(&exclude).await.unwrap_or_default();
    if !current.lines().any(|l| l.trim() == "/.stithy/") {
        if let Some(dir) = exclude.parent() {
            tokio::fs::create_dir_all(dir).await.map_err(anyhow::Error::from)?;
        }
        let mut updated = current;
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str("/.stithy/\n");
        tokio::fs::write(&exclude, updated).await.map_err(anyhow::Error::from)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("API-9 OAuth flow!"), "api-9-oauth-flow");
        assert_eq!(slugify("  --x__y--  "), "x-y");
        assert_eq!(slugify("!!!"), "");
    }
}
