//! Git on its own: what is changed in a plugin's worktree is
//! committed after each turn of its agent, as the person, and pushed; the
//! remote is fetched every few minutes and before a session starts, and the
//! collection's main branch is merged into everyone's branches. A merge that
//! conflicts is handed to the plugin's agent.

use std::time::Duration;

use stithy_core::{AgentSession, PluginCollection, SessionState, Worktree};
use stithy_git::remote::{self, Access, Merged};
use tokio::sync::broadcast;

use super::{Collections, MAIN, identity};
use crate::services::plugins::PluginService;
use crate::services::sessions::SessionManager;
use crate::services::{ServiceError, ServiceResult};

/// How often the remotes are fetched.
pub const FETCH_EVERY: Duration = Duration::from_secs(300);

/// What a commit is called: the first line of what the agent was last
/// asked, or else which plugin it worked on.
fn commit_message(prompt: Option<&str>, plugin: &str) -> String {
    let line = prompt
        .and_then(|p| p.lines().map(str::trim).find(|l| !l.is_empty()))
        .map(|l| {
            if l.chars().count() > 72 {
                format!("{}…", l.chars().take(71).collect::<String>().trim_end())
            } else {
                l.to_owned()
            }
        });
    line.unwrap_or_else(|| format!("Work on {plugin}"))
}

impl Collections {
    /// One git operation on a collection at a time.
    pub(super) async fn locked(&self, c: &PluginCollection) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = self
            .git_locks
            .lock()
            .map(|mut l| l.entry(c.id).or_default().clone())
            .unwrap_or_default();
        lock.lock_owned().await
    }

    /// After a turn of a plugin's development session: commits its worktree
    /// as the person, and pushes the branch. The new commit, if any.
    pub async fn after_turn(&self, sessions: &SessionManager, session: &AgentSession) -> ServiceResult<Option<String>> {
        let Some(plugin) = &session.plugin_id else {
            return Ok(None);
        };
        let Some(c) = self.store.plugin_collections().of_project(session.project_id).await? else {
            return Ok(None);
        };
        let Some(wt) = self.store.worktrees().get(session.worktree_id).await? else {
            return Ok(None);
        };
        let Some(user) = (match session.user_id {
            Some(id) => self.store.users().get(id).await?,
            None => None,
        }) else {
            return Ok(None);
        };
        let prompt = sessions.chat(session, None).await.ok().and_then(|chat| {
            chat.items.into_iter().rev().find_map(|i| match i {
                stithy_core::ChatItem::User { text, .. } => Some(text),
                _ => None,
            })
        });
        let who = identity(&self.store, &user).await?;
        let _one = self.locked(&c).await;
        let commit =
            stithy_git::merge::commit_all_by(&wt.path, &commit_message(prompt.as_deref(), plugin), (&who.0, &who.1))
                .await?;
        if commit.is_some()
            && let Some(branch) = &wt.branch
        {
            self.push_branch(&c, branch).await;
        }
        Ok(commit)
    }

    /// Pushes a branch when the collection has a remote that takes it.
    pub(super) async fn push_branch(&self, c: &PluginCollection, branch: &str) {
        if c.remote.is_none() || !c.writable {
            return;
        }
        let spec = format!("refs/heads/{branch}:refs/heads/{branch}");
        let pushed = match (self.repo(c.id), self.key(c.id)) {
            (Ok(repo), Ok(key)) => remote::push(&repo, &[&spec], Access::key(&key))
                .await
                .map_err(|e| e.to_string()),
            (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        };
        if let Err(e) = pushed {
            tracing::warn!(collection = %c.id, %branch, error = %e, "pushing a plugin's branch failed");
        }
    }

    /// Brings the collection up to date: fetches its remote and moves main to
    /// the remote's, then merges main into every person's branch whose agent
    /// isn't in a turn. A merge that would conflict is undone and handed to
    /// the plugin's latest session, once per state of main.
    pub async fn sync(&self, sessions: &SessionManager, c: &PluginCollection) -> ServiceResult<()> {
        let _one = self.locked(c).await;
        let repo = self.repo(c.id)?;
        if c.remote.is_some() {
            let key = self.key(c.id)?;
            remote::fetch(&repo, Access::key(&key)).await?;
            let theirs = format!("origin/{MAIN}");
            if stithy_git::merge::rev_exists(&repo, &theirs).await {
                if stithy_git::merge::is_ancestor(&repo, &theirs, MAIN).await? {
                    // Ours is ahead (a push that failed): try again.
                    if !stithy_git::merge::is_ancestor(&repo, MAIN, &theirs).await? {
                        self.push_branch(c, MAIN).await;
                    }
                } else if let Err(e) = remote::fast_forward(&repo, &theirs).await {
                    tracing::warn!(collection = %c.id, error = %e, "main and the remote's main went apart");
                }
            }
        }
        self.follow_catalog(c, &repo).await;
        let main = stithy_git::merge::head(&repo).await?;
        let all = self.store.sessions().list_for_project(c.project_id).await?;
        for wt in self.store.worktrees().list_for_project(c.project_id).await? {
            if !wt.branch.as_deref().is_some_and(|b| b.starts_with("dev/")) {
                continue;
            }
            let here: Vec<&AgentSession> = all.iter().filter(|s| s.worktree_id == wt.id).collect();
            if here.iter().any(|s| s.state == SessionState::Working) {
                continue;
            }
            self.merge_main(sessions, c, &wt, &here, &main).await;
        }
        Ok(())
    }

    /// Moves the catalog's worktree to the remote's `stithy-catalog`,
    /// making it when the remote has one first.
    async fn follow_catalog(&self, c: &PluginCollection, repo: &std::path::Path) {
        let theirs = format!("origin/{}", super::release::CATALOG_BRANCH);
        if c.remote.is_none() || !stithy_git::merge::rev_exists(repo, &theirs).await {
            return;
        }
        let Ok(dir) = self.dir(c.id).map(|d| d.join("catalog")) else {
            return;
        };
        let followed = if dir.exists() {
            remote::fast_forward(&dir, &theirs).await
        } else {
            remote::worktree_orphan(repo, &dir, super::release::CATALOG_BRANCH).await
        };
        if let Err(e) = followed {
            tracing::warn!(collection = %c.id, error = %e, "following the collection's catalog failed");
        }
    }

    /// Tells the marketplace where the collections' catalogs are, and reads
    /// them again; updates what is installed of them by the usual rules.
    pub async fn publish_catalogs(&self, plugins: &PluginService) {
        let mut dirs = Vec::new();
        for c in self.store.plugin_collections().list().await.unwrap_or_default() {
            if let Ok(dir) = self.dir(c.id).map(|d| d.join("catalog"))
                && dir.join("index.json").is_file()
            {
                dirs.push((c.id, dir));
            }
        }
        plugins.catalogs().set_collections(dirs);
        plugins.catalogs().refresh_collections().await;
        plugins.update_all().await;
    }

    async fn merge_main(
        &self,
        sessions: &SessionManager,
        c: &PluginCollection,
        wt: &Worktree,
        here: &[&AgentSession],
        main: &str,
    ) {
        let latest = here.iter().max_by_key(|s| s.created_at).copied();
        // Whose branch it is: the person developing it, else its latest agent's.
        let owner = match self.store.plugin_devs().all().await {
            Ok(devs) => devs.into_iter().find(|d| d.worktree_id == wt.id).map(|d| d.user_id),
            Err(_) => None,
        }
        .or_else(|| latest.and_then(|s| s.user_id));
        let Some(Ok(Some(user))) = (match owner {
            Some(id) => Some(self.store.users().get(id).await),
            None => None,
        }) else {
            return;
        };
        let Ok(who) = identity(&self.store, &user).await else {
            return;
        };
        let plugin = latest
            .and_then(|s| s.plugin_id.clone())
            .unwrap_or_else(|| wt.name.clone());
        // What is left uncommitted goes first, or the merge would refuse.
        let left = stithy_git::merge::commit_all_by(&wt.path, &format!("Work on {plugin}"), (&who.0, &who.1)).await;
        if let Err(e) = left {
            tracing::warn!(worktree = %wt.path.display(), error = %e, "committing before a merge failed");
            return;
        }
        let merged = remote::merge(&wt.path, MAIN, "Merge the collection's main", (&who.0, &who.1)).await;
        match merged {
            Ok(Merged::UpToDate) => self.set_conflict(wt.id, None),
            Ok(Merged::Done(_)) => {
                self.set_conflict(wt.id, None);
                if let Some(branch) = &wt.branch {
                    self.push_branch(c, branch).await;
                }
            }
            Ok(Merged::Conflict(files)) => {
                let told = self.conflict_told(wt.id, main);
                self.set_conflict(wt.id, Some((files.clone(), main.to_owned())));
                if let Some(session) = latest.filter(|s| s.state != SessionState::Exited && !told) {
                    let prompt = format!(
                        "Teammates changed the collection's main branch, and it conflicts with this branch in: {}. \
                         Run `git merge {MAIN}`, resolve the conflicts keeping what both sides meant, and commit \
                         the merge (this once, you commit yourself).",
                        files.join(", ")
                    );
                    if let Err(e) = sessions.send_prompt(session, &prompt, true).await {
                        tracing::warn!(error = %e, "handing a merge to the plugin's agent failed");
                    }
                }
            }
            Err(e) => tracing::warn!(worktree = %wt.path.display(), error = %e, "merging main failed"),
        }
    }

    fn set_conflict(&self, worktree: stithy_core::WorktreeId, conflict: Option<(Vec<String>, String)>) {
        if let Ok(mut c) = self.conflicts.lock() {
            match conflict {
                Some(v) => c.insert(worktree, v),
                None => c.remove(&worktree),
            };
        }
    }

    /// Whether the agent was told of a conflict with this state of main.
    fn conflict_told(&self, worktree: stithy_core::WorktreeId, main: &str) -> bool {
        self.conflicts
            .lock()
            .ok()
            .and_then(|c| c.get(&worktree).map(|(_, at)| at == main))
            .unwrap_or(false)
    }

    /// The files a merge of main into this worktree's branch conflicts in.
    pub fn conflict(&self, worktree: stithy_core::WorktreeId) -> Option<Vec<String>> {
        self.conflicts
            .lock()
            .ok()
            .and_then(|c| c.get(&worktree).map(|(files, _)| files.clone()))
    }
}

/// Commits after each turn of a development session, and syncs every
/// collection every [`FETCH_EVERY`].
pub fn spawn(collections: Collections, sessions: SessionManager, plugins: PluginService) {
    let mut transitions = sessions.subscribe_transitions();
    let (c, s) = (collections.clone(), sessions.clone());
    tokio::spawn(async move {
        loop {
            match transitions.recv().await {
                Ok(change) => {
                    let session = &change.session;
                    let turn_over = matches!(
                        (change.from, session.state),
                        (SessionState::Working, SessionState::Idle | SessionState::Waiting)
                            | (SessionState::Working | SessionState::Waiting, SessionState::Exited)
                    );
                    if turn_over
                        && session.plugin_id.is_some()
                        && let Err(e) = c.after_turn(&s, session).await
                    {
                        tracing::warn!(session = %session.id, error = %e, "committing a plugin's work failed");
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });
    tokio::spawn(async move {
        let mut every = tokio::time::interval(FETCH_EVERY);
        loop {
            every.tick().await;
            let all = collections.store.plugin_collections().list().await.unwrap_or_default();
            for c in all {
                match collections.sync(&sessions, &c).await {
                    Ok(()) | Err(ServiceError::NotFound) => {}
                    Err(e) => tracing::warn!(collection = %c.id, error = %e, "syncing a plugin collection failed"),
                }
            }
            collections.publish_catalogs(&plugins).await;
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_commit_is_called_after_the_first_line_of_the_prompt() {
        assert_eq!(
            super::commit_message(Some("\n  Show the queue\nmore"), "q"),
            "Show the queue"
        );
        assert_eq!(super::commit_message(None, "queue"), "Work on queue");
        let long = "x".repeat(100);
        assert_eq!(super::commit_message(Some(&long), "q").chars().count(), 72);
    }
}
