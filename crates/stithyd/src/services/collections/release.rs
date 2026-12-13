//! Releasing a plugin of a collection: the person's branch, with
//! the collection's main merged in, becomes main at a new version, tagged
//! `<plugin>/v<version>`; its package goes into the collection's catalog,
//! the orphan branch `stithy-catalog` (`index.json` and the packages), so
//! everyone who reaches the collection can install it. Each step is done
//! only when it isn't yet, so a release that stopped half-way is finished
//! by releasing again.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use stithy_core::catalog::{CATALOG_FORMAT, CatalogEntry, CatalogIndex, CatalogVersion, EntryKind, compare_versions};
use stithy_core::plugin::Manifest;
use stithy_core::{PluginCollection, SessionState, User};
use stithy_git::remote::{self, Access, Merged};
use ts_rs::TS;

use super::{Collections, MAIN, identity};
use crate::services::plugins::{PluginService, package};
use crate::services::sessions::SessionManager;
use crate::services::{ServiceError, ServiceResult};

/// The branch the collection's catalog is on.
pub const CATALOG_BRANCH: &str = "stithy-catalog";

#[derive(Debug, Deserialize, TS)]
#[ts(rename = "ReleasePlugin")]
pub struct Release {
    pub version: String,
    /// What changed, for those who update.
    #[serde(default)]
    #[ts(optional)]
    pub notes: Option<String>,
}

/// A release done.
#[derive(Debug, Serialize, TS)]
#[ts(rename = "PluginReleased")]
pub struct Released {
    pub version: String,
    pub tag: String,
    /// Pushed to the collection's remote (none: it has none).
    pub pushed: bool,
    /// The plugin installed on this server was updated to it.
    pub installed: bool,
}

/// `text` (a manifest) with its version set to `version`.
fn with_version(text: &str, version: &str) -> Option<String> {
    let mut done = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            done = true;
        }
        let key = trimmed.split('=').next().map(str::trim);
        if !done && key == Some("version") && trimmed.contains('=') {
            out.push_str(&format!("version = \"{version}\"\n"));
            done = true;
            continue;
        }
        out.push_str(line);
    }
    // Written as Stithy read it, or not at all.
    Manifest::parse(&out).ok().filter(|m| m.version == version).map(|_| out)
}

fn valid_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    (1..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn io(e: std::io::Error) -> ServiceError {
    ServiceError::Internal(e.into())
}

impl Collections {
    /// Releases `user`'s working copy of `plugin` as `version`. `manager`:
    /// they may install for everyone, so an installed copy here is updated.
    #[allow(clippy::too_many_arguments)]
    pub async fn release(
        &self,
        sessions: &SessionManager,
        plugins: &PluginService,
        user: &User,
        manager: bool,
        c: &PluginCollection,
        plugin: &str,
        request: &Release,
    ) -> ServiceResult<Released> {
        let version = request.version.trim();
        if !valid_version(version) {
            return Err(ServiceError::Invalid(format!(
                "“{version}” isn't a version: numbers with dots, like 1.2.0"
            )));
        }
        if !c.writable {
            return Err(ServiceError::Denied(
                "The collection's remote doesn't take pushes from its deploy key: give the key write access to release here."
                    .into(),
            ));
        }
        let wt = self.dev_worktree(user, c, plugin).await?;
        let busy = self
            .store
            .sessions()
            .list_for_project(c.project_id)
            .await?
            .into_iter()
            .any(|s| s.worktree_id == wt.id && s.state == SessionState::Working);
        if busy {
            return Err(ServiceError::Conflict(
                "Its agent is in the middle of a turn: release once it's done.".into(),
            ));
        }
        // Teammates' work first: fetched, and main merged into the branch.
        self.sync(sessions, c).await?;
        if let Some(files) = self.conflict(wt.id) {
            return Err(ServiceError::Conflict(format!(
                "Teammates' changes conflict with yours in {}: merge them first (its agent was asked to).",
                files.join(", ")
            )));
        }
        let repo = self.repo(c.id)?;
        let released = super::plugins_in(&repo).into_iter().find(|p| p.id == plugin);
        if let Some(old) = released.as_ref().filter(|p| p.problem.is_none()) {
            if compare_versions(version, &old.version) != std::cmp::Ordering::Greater {
                return Err(ServiceError::Invalid(format!(
                    "{version} isn't newer than the released {}",
                    old.version
                )));
            }
            // Nothing of theirs since: it would be the same plugin under a new number.
            let branch = wt.branch.as_deref().unwrap_or_default();
            let ahead = stithy_git::merge::commits_ahead(&wt.path, MAIN, branch)
                .await
                .unwrap_or(1);
            let dirty = stithy_git::review::has_uncommitted(&wt.path).await.unwrap_or(true);
            if ahead == 0 && !dirty {
                return Err(ServiceError::Invalid(format!(
                    "Nothing changed since {}: have its agent change something first.",
                    old.version
                )));
            }
        }

        let _one = self.locked(c).await;
        let who = identity(&self.store, user).await?;
        let who = (who.0.as_str(), who.1.as_str());
        let dir = wt.path.join(plugin);
        let manifest_path = dir.join("stithy-plugin.toml");
        let text = tokio::fs::read_to_string(&manifest_path)
            .await
            .map_err(|_| ServiceError::NotFound)?;
        let manifest = Manifest::parse(&text).map_err(|e| ServiceError::Invalid(format!("its manifest: {e}")))?;
        let name = manifest.name.clone();
        if manifest.version != version {
            let text = with_version(&text, version).ok_or_else(|| {
                ServiceError::Invalid(
                    "its manifest's version couldn't be changed: write `version = \"…\"` near its top".into(),
                )
            })?;
            tokio::fs::write(&manifest_path, text).await.map_err(io)?;
        }
        if !manifest.views_only() && !dir.join("plugin.wasm").is_file() {
            return Err(ServiceError::Invalid(
                "It has a WebAssembly part but no plugin.wasm in its folder: have its agent build it first.".into(),
            ));
        }
        stithy_git::merge::commit_all_by(&wt.path, &format!("Release {name} {version}"), who).await?;
        let branch = wt.branch.clone().unwrap_or_default();
        if let Merged::Conflict(files) = remote::merge(&wt.path, MAIN, "Merge the collection's main", who).await? {
            return Err(ServiceError::Conflict(format!(
                "Teammates' changes conflict with yours in {}: merge them first.",
                files.join(", ")
            )));
        }

        // The package: checked as an upload would be.
        let packed = package::pack_dir(&dir).map_err(ServiceError::Invalid)?;
        package::unpack(&packed).map_err(ServiceError::Invalid)?;

        // Main is the branch now, tagged.
        remote::fast_forward(&repo, &branch).await?;
        let tag = format!("{plugin}/v{version}");
        if !remote::has_tag(&repo, &tag).await? {
            let message = request.notes.as_deref().filter(|n| !n.trim().is_empty()).map_or_else(
                || format!("{name} {version}"),
                |n| format!("{name} {version}\n\n{}", n.trim()),
            );
            remote::tag(&repo, &tag, MAIN, &message, who).await?;
        }

        // Into the catalog.
        let catalog = self.dir(c.id)?.join("catalog");
        if !catalog.exists() {
            remote::worktree_orphan(&repo, &catalog, CATALOG_BRANCH).await?;
        }
        let file = write_catalog(&catalog, c, &packed, request.notes.as_deref())?;
        stithy_git::merge::commit_all_by(&catalog, &format!("Release {name} {version} ({file})"), who).await?;

        let pushed = match &c.remote {
            Some(_) => {
                let key = self.key(c.id)?;
                let specs = [
                    format!("refs/heads/{MAIN}:refs/heads/{MAIN}"),
                    format!("refs/tags/{tag}:refs/tags/{tag}"),
                    format!("refs/heads/{CATALOG_BRANCH}:refs/heads/{CATALOG_BRANCH}"),
                    format!("refs/heads/{branch}:refs/heads/{branch}"),
                ];
                let specs: Vec<&str> = specs.iter().map(String::as_str).collect();
                remote::push(&repo, &specs, Access::key(&key)).await?;
                true
            }
            None => false,
        };
        drop(_one);

        // Here: what is installed of it is updated; a trial of it ends.
        let installed = self.install_released(plugins, user, manager, plugin, &packed).await?;
        Ok(Released {
            version: version.to_owned(),
            tag,
            pushed,
            installed,
        })
    }

    async fn install_released(
        &self,
        plugins: &PluginService,
        user: &User,
        manager: bool,
        plugin: &str,
        packed: &[u8],
    ) -> ServiceResult<bool> {
        let trial = self
            .store
            .plugin_trials()
            .all()
            .await?
            .into_iter()
            .any(|t| t.plugin_id == plugin);
        if trial {
            self.stop_trying(plugin).await?;
        }
        let by = format!("user:{}", user.username);
        match plugins.get(plugin).await {
            // From a catalog (this collection's): updated from there, by the usual rules.
            Ok(info) if info.catalog.is_some() => Ok(false),
            Ok(info) if info.owner == Some(user.id) => {
                plugins.install_own(packed, user).await?;
                Ok(true)
            }
            Ok(info) if info.owner.is_none() && manager => {
                plugins.install(packed, &by).await?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

/// Puts the package into the catalog's folder and its index. Its file name.
fn write_catalog(dir: &Path, c: &PluginCollection, packed: &[u8], notes: Option<&str>) -> ServiceResult<String> {
    let manifest = package::unpack(packed).map_err(ServiceError::Invalid)?.manifest;
    let index_path = dir.join("index.json");
    let mut index = match std::fs::read(&index_path) {
        Ok(bytes) => CatalogIndex::parse(&bytes).map_err(ServiceError::Invalid)?,
        Err(_) => CatalogIndex {
            format: CATALOG_FORMAT,
            id: format!("{}{}", crate::services::catalogs::COLLECTION_CATALOG, c.id),
            name: c.name.clone(),
            entries: Vec::new(),
        },
    };
    index.name.clone_from(&c.name);
    let file = format!("{}-{}.stithy", manifest.id, manifest.version);
    std::fs::write(dir.join(&file), packed).map_err(io)?;
    let version = CatalogVersion {
        version: manifest.version.clone(),
        file: file.clone(),
        sha256: Sha256::digest(packed).iter().map(|b| format!("{b:02x}")).collect(),
        manifest: Some(manifest.clone()),
        needs: Vec::new(),
        notes: notes.map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned),
    };
    match index
        .entries
        .iter_mut()
        .find(|e| e.kind == EntryKind::Plugin && e.id == manifest.id)
    {
        Some(entry) => {
            entry.versions.retain(|v| v.version != version.version);
            entry.versions.push(version);
            entry.name.clone_from(&manifest.name);
            entry.description.clone_from(&manifest.description);
        }
        None => index.entries.push(CatalogEntry {
            id: manifest.id.clone(),
            kind: EntryKind::Plugin,
            name: manifest.name.clone(),
            description: manifest.description.clone(),
            author: manifest.author.clone(),
            category: None,
            default: false,
            versions: vec![version],
        }),
    }
    index.entries.sort_by(|a, b| a.id.cmp(&b.id));
    let bytes = serde_json::to_vec_pretty(&index).map_err(|e| ServiceError::Internal(e.into()))?;
    std::fs::write(&index_path, bytes).map_err(io)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_set_where_the_manifest_has_it() {
        let text =
            "id = \"a\"\nname = \"A\"\nversion = \"0.1.0\"\n\n[[views]]\nid = \"m\"\nname = \"M\"\nplace = \"page\"\n";
        let out = with_version(text, "1.0.0").unwrap();
        assert!(out.contains("version = \"1.0.0\"\n"));
        assert!(valid_version("1.2.3") && valid_version("2") && !valid_version("1.x") && !valid_version("1..2"));
    }
}
