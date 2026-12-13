//! Developing a collection's plugins: each person works on a plugin in a
//! worktree of their own, on `dev/<person>/<plugin>`, where its sessions run.

use std::path::{Path, PathBuf};

use stithy_core::collection::PLUGIN_DEV_ROLE;
use stithy_core::plugin::Manifest;
use stithy_core::plugin::PluginInfo;
use stithy_core::{AgentSession, HarnessId, PluginCollection, PluginDev, PluginTrial, Project, User, UserId, Worktree};

use super::{Collections, MAIN, identity, plugins_in};
use crate::services::plugins::PluginService;
use crate::services::sessions::SessionManager;
use crate::services::{EventBus, NewSession, ServiceError, ServiceResult, slugify};

/// The branch `user` develops `plugin` on.
pub fn dev_branch(user: &User, plugin: &str) -> String {
    format!("dev/{}/{plugin}", slugify(&user.username.to_string()))
}

impl Collections {
    async fn project_of(&self, c: &PluginCollection) -> ServiceResult<Project> {
        self.store
            .projects()
            .get(c.project_id)
            .await?
            .ok_or(ServiceError::NotFound)
    }

    /// The worktree `user` develops `plugin` in, made on first use from the
    /// collection's main branch.
    pub async fn dev_worktree(&self, user: &User, c: &PluginCollection, plugin: &str) -> ServiceResult<Worktree> {
        let project = self.project_of(c).await?;
        let branch = dev_branch(user, plugin);
        if let Some(wt) = self
            .projects
            .worktree_list(&project)
            .await?
            .into_iter()
            .find(|w| w.branch.as_deref() == Some(branch.as_str()))
        {
            return Ok(wt);
        }
        let name = format!("dev-{}-{plugin}", slugify(&user.username.to_string()));
        self.projects
            .create_worktree(&project, &name, Some(&branch), Some(MAIN))
            .await
    }

    /// A new plugin `name` in the collection: a view of its own to start
    /// from, committed on `user`'s branch for it. Its id, and the worktree.
    pub async fn new_plugin(
        &self,
        user: &User,
        c: &PluginCollection,
        name: &str,
        description: Option<&str>,
    ) -> ServiceResult<(String, Worktree)> {
        if !c.writable {
            return Err(ServiceError::Denied(
                "The collection's remote doesn't take pushes from its deploy key: give the key write access to develop here."
                    .into(),
            ));
        }
        let name = name.trim();
        let id = slugify(name)
            .chars()
            .take(40)
            .collect::<String>()
            .trim_end_matches('-')
            .to_owned();
        if id.is_empty() {
            return Err(ServiceError::Invalid(
                "Give the plugin a name with letters or digits.".into(),
            ));
        }
        let repo = self.repo(c.id)?;
        if plugins_in(&repo).iter().any(|p| p.id == id) || repo.join(&id).exists() {
            return Err(ServiceError::Conflict(format!(
                "The collection has a plugin “{id}” already."
            )));
        }
        let wt = self.dev_worktree(user, c, &id).await?;
        let dir = wt.path.join(&id);
        if dir.exists() {
            return Err(ServiceError::Conflict(format!(
                "You are making a plugin “{id}” already."
            )));
        }
        write_new_plugin(&dir, &id, name, description).await?;
        let who = identity(&self.store, user).await?;
        stithy_git::merge::commit_all_by(&wt.path, &format!("Start the plugin {name}"), (&who.0, &who.1)).await?;
        if let Some(branch) = &wt.branch {
            self.push_branch(c, branch).await;
        }
        Ok((id, wt))
    }
}

/// A working copy someone develops, as it is now.
pub struct Developed {
    pub dev: PluginDev,
    /// The plugin's folder in the worktree.
    pub dir: PathBuf,
    pub manifest: Manifest,
}

fn new_token() -> ServiceResult<String> {
    use base64::Engine as _;
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| ServiceError::Internal(anyhow::anyhow!("no randomness: {e}")))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

impl Collections {
    /// From now on `user` sees their working copy of `plugin` instead of
    /// the installed version, wherever its views show.
    pub async fn start_developing(&self, user: &User, c: &PluginCollection, plugin: &str) -> ServiceResult<PluginDev> {
        let wt = self.dev_worktree(user, c, plugin).await?;
        let devs = self.store.plugin_devs();
        if let Some(d) = devs
            .of_user(user.id)
            .await?
            .into_iter()
            .find(|d| d.plugin_id == plugin && d.worktree_id == wt.id)
        {
            return Ok(d);
        }
        let d = PluginDev {
            user_id: user.id,
            plugin_id: plugin.to_owned(),
            collection_id: c.id,
            worktree_id: wt.id,
            token: new_token()?,
            created_at: stithy_core::now_unix(),
        };
        devs.set(&d).await?;
        Ok(d)
    }

    /// Back to the installed version, if there is one.
    pub async fn stop_developing(&self, user: UserId, plugin: &str) -> ServiceResult<bool> {
        Ok(self.store.plugin_devs().remove(user, plugin).await?)
    }

    /// The working copies `user` develops whose manifest reads.
    pub async fn developed(&self, user: UserId) -> ServiceResult<Vec<Developed>> {
        let mut out = Vec::new();
        for dev in self.store.plugin_devs().of_user(user).await? {
            if let Some(d) = self.developed_one(dev).await? {
                out.push(d);
            }
        }
        Ok(out)
    }

    /// The working copy whose files `token` names.
    pub async fn developed_by_token(&self, token: &str) -> ServiceResult<Option<Developed>> {
        match self.store.plugin_devs().by_token(token).await? {
            Some(dev) => self.developed_one(dev).await,
            None => Ok(None),
        }
    }

    /// Runs a working copy's WebAssembly for its developer as it is now,
    /// or stops it when it no longer reads.
    pub async fn run_working_copy(&self, plugins: &PluginService, dev: PluginDev) {
        match self.developed_one(dev.clone()).await {
            Ok(Some(d)) => {
                let wasm = tokio::fs::read(d.dir.join("plugin.wasm")).await.ok();
                plugins.run_dev(d.dev.user_id, d.manifest, wasm).await;
            }
            _ => plugins.stop_dev(dev.user_id, &dev.plugin_id),
        }
    }

    /// Installs `user`'s working copy of `plugin` for everyone, and again
    /// whenever it changes, until they stop: for plugins only the server
    /// can run (a plugin manager's to do).
    pub async fn try_on_server(
        &self,
        plugins: &PluginService,
        user: &User,
        c: &PluginCollection,
        plugin: &str,
    ) -> ServiceResult<PluginInfo> {
        let wt = self.dev_worktree(user, c, plugin).await?;
        let info = install_trial(plugins, &wt.path.join(plugin), user).await?;
        self.store
            .plugin_trials()
            .set(&PluginTrial {
                plugin_id: plugin.to_owned(),
                user_id: user.id,
                collection_id: c.id,
                worktree_id: wt.id,
                problem: None,
                created_at: stithy_core::now_unix(),
            })
            .await?;
        Ok(info)
    }

    /// No more installs of the working copy; what is installed stays.
    pub async fn stop_trying(&self, plugin: &str) -> ServiceResult<()> {
        Ok(self.store.plugin_trials().remove(plugin).await?)
    }

    /// Installs a trial's working copy again, noting why it didn't install.
    async fn renew_trial(&self, plugins: &PluginService, trial: &PluginTrial) {
        let user = match self.store.users().get(trial.user_id).await {
            Ok(Some(user)) => user,
            _ => return,
        };
        let Ok(Some(wt)) = self.store.worktrees().get(trial.worktree_id).await else {
            return;
        };
        let problem = install_trial(plugins, &wt.path.join(&trial.plugin_id), &user)
            .await
            .err()
            .map(|e| e.to_string());
        let _ = self
            .store
            .plugin_trials()
            .set_problem(&trial.plugin_id, problem.as_deref())
            .await;
    }

    async fn developed_one(&self, dev: PluginDev) -> ServiceResult<Option<Developed>> {
        let Some(wt) = self.store.worktrees().get(dev.worktree_id).await? else {
            return Ok(None);
        };
        let dir = wt.path.join(&dev.plugin_id);
        let Ok(text) = tokio::fs::read_to_string(dir.join("stithy-plugin.toml")).await else {
            return Ok(None);
        };
        let Ok(manifest) = Manifest::parse(&text) else {
            return Ok(None);
        };
        if manifest.id != dev.plugin_id {
            return Ok(None);
        }
        Ok(Some(Developed { dev, dir, manifest }))
    }
}

impl Collections {
    /// Starts a development session of `user`'s on `plugin`: teammates'
    /// work merged in first, their working copy shown and run.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_session(
        &self,
        sessions: &SessionManager,
        plugins: &PluginService,
        user: &User,
        c: &PluginCollection,
        plugin: &str,
        harness: HarnessId,
        prompt: Option<String>,
        model: Option<String>,
    ) -> ServiceResult<AgentSession> {
        if !c.writable {
            return Err(ServiceError::Denied(
                "The collection's remote doesn't take pushes from its deploy key: give the key write access to develop here."
                    .into(),
            ));
        }
        let project = self.projects.get_owned(user, c.project_id).await?;
        let worktree = self.dev_worktree(user, c, plugin).await?;
        // Teammates' work first, as far as the remote can be reached.
        if let Err(e) = self.sync(sessions, c).await {
            tracing::warn!(collection = %c.id, error = %e, "syncing before a session failed");
        }
        let text = std::fs::read_to_string(worktree.path.join(plugin).join("stithy-plugin.toml"))
            .map_err(|_| ServiceError::NotFound)?;
        let name = Manifest::parse(&text).map_or_else(|_| plugin.to_owned(), |m| m.name);
        let dev = self.start_developing(user, c, plugin).await?;
        self.run_working_copy(plugins, dev).await;
        sessions
            .start(NewSession {
                terminal: None,
                project: &project,
                worktree: &worktree,
                harness,
                prompt: prompt.filter(|p| !p.trim().is_empty()),
                model: model.filter(|m| !m.trim().is_empty()),
                title: None,
                task_id: None,
                spawned_by: None,
                system_prompt: Some(system_prompt(c, plugin, &name, user)),
                profile: None,
                user: Some(user.id),
                attachments: Vec::new(),
                permission_mode: None,
                agent: None,
                role: Some(PLUGIN_DEV_ROLE.to_owned()),
                plugin_id: Some(plugin.to_owned()),
                leave_out: Vec::new(),
                runner: None,
            })
            .await
    }

    /// `user`'s development sessions of `plugin`, newest first.
    pub async fn sessions_of(
        &self,
        user: &User,
        c: &PluginCollection,
        plugin: &str,
    ) -> ServiceResult<Vec<AgentSession>> {
        let mut out: Vec<AgentSession> = self
            .store
            .sessions()
            .list_for_project(c.project_id)
            .await?
            .into_iter()
            .filter(|s| s.plugin_id.as_deref() == Some(plugin) && s.user_id == Some(user.id))
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        Ok(out)
    }
}

/// What a development session is told: which plugin, where, and how its
/// work reaches people.
pub fn system_prompt(c: &PluginCollection, plugin: &str, name: &str, user: &User) -> String {
    let person = user.display_name.clone().unwrap_or_else(|| user.username.to_string());
    format!(
        "You develop the Stithy plugin “{name}” (id `{plugin}`), in the folder `{plugin}/` of this repository: the \
         plugin collection “{collection}”. `AGENTS.md` at the repository's root is the guide to writing plugins; \
         read it first, and stay inside `{plugin}/` unless asked otherwise.\n\n\
         {person} sees your working copy at once wherever its views show, reloaded whenever a file changes. Views \
         need no build. A WebAssembly part is a Rust crate in `{plugin}/` built with `cargo build --release \
         --target wasm32-wasip2`; copy the component to `{plugin}/plugin.wasm` (git ignores it) and Stithy runs \
         it for {person} alone, again whenever it changes.\n\n\
         You work on the branch of {person}, who talks to you. Stithy commits what you changed after each of your \
         turns and pushes it: don't commit or push yourself. Releasing a version is {person}'s to do in Stithy, not \
         yours; keep `version` in the manifest as it is.",
        collection = c.name,
    )
}

/// What a new plugin's description says after its name until someone writes one
/// (the Release dialog points it out).
pub const PLACEHOLDER: &str = ": what it does, in a sentence.";

async fn write_new_plugin(dir: &Path, id: &str, name: &str, description: Option<&str>) -> ServiceResult<()> {
    let toml_str = |s: &str| toml::Value::String(s.to_owned()).to_string();
    let manifest = format!(
        "id = {id}\nname = {name}\nversion = \"0.1.0\"\ndescription = {description}\n\n[[views]]\nid = \"main\"\nname = {name}\nplace = \"page\"\n\n[permissions]\napi = [\"tasks.read\"]\n",
        id = toml_str(id),
        name = toml_str(name),
        description = toml_str(
            &description
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map_or_else(|| format!("{name}{PLACEHOLDER}"), str::to_owned)
        ),
    );
    let html = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{title}</title>\n<link rel=\"stylesheet\" href=\"/plugin-sdk/stithy.css\">\n<script src=\"/plugin-sdk/stithy.js\"></script>\n<script src=\"app.js\" defer></script>\n</head><body>\n<h1>{title}</h1>\n<p id=\"msg\" class=\"stithy-muted\" role=\"status\">Loading…</p>\n</body></html>\n",
        title = html_escape(name),
    );
    let js = "// The plugin's page: what it shows, from Stithy's API, as the person looking at it.\n(async () => {\n  const stithy = await Stithy.connect();\n  const board = await stithy.get(`/projects/${stithy.project}/board`);\n  document.getElementById(\"msg\").textContent = `${board.tasks.length} tasks in this project.`;\n})();\n";
    for (path, text) in [
        ("stithy-plugin.toml", manifest.as_str()),
        ("view/index.html", html.as_str()),
        ("view/app.js", js),
    ] {
        let path = dir.join(path);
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

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

async fn install_trial(plugins: &PluginService, dir: &Path, user: &User) -> ServiceResult<PluginInfo> {
    let package = crate::services::plugins::package::pack_dir(dir).map_err(ServiceError::Invalid)?;
    plugins
        .install_trial(&package, &format!("user:{}", user.username))
        .await
}

/// Runs the working copies people develop, and again whenever a file in
/// their worktree changes (a new `plugin.wasm`, a changed manifest); installs
/// the ones tried on the server again.
pub fn spawn_runner(collections: Collections, plugins: PluginService, bus: &EventBus) {
    let mut events = bus.subscribe();
    tokio::spawn(async move {
        for dev in collections.store.plugin_devs().all().await.unwrap_or_default() {
            collections.run_working_copy(&plugins, dev).await;
        }
        loop {
            match events.recv().await {
                Ok(stithy_core::Event::WorktreeChanged { worktree_id, .. }) => {
                    let devs = collections.store.plugin_devs().all().await.unwrap_or_default();
                    for dev in devs.into_iter().filter(|d| d.worktree_id == worktree_id) {
                        collections.run_working_copy(&plugins, dev).await;
                    }
                    let trials = collections.store.plugin_trials().all().await.unwrap_or_default();
                    for trial in trials.iter().filter(|t| t.worktree_id == worktree_id) {
                        collections.renew_trial(&plugins, trial).await;
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}
