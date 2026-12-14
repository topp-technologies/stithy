//! Installed plugins: their manifests, grants and state, the projects they
//! are used in, their storage and their log.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::plugin::{
    AuditKind, Manifest, Permissions, PluginAuditLine, PluginAuditReads, PluginInfo, PluginLogLine, PluginState,
    PluginUse,
};
use stithy_core::{ProjectId, UserGroupId, UserId};

use crate::{Result, parse_uuid};

/// How many log lines a plugin keeps.
const LOG_KEPT: i64 = 500;

macro_rules! cols {
    () => {
        "id, manifest, sha256, granted, state, problem, shipped, catalog, previous, skipped, some_projects, some_groups, owner_id, installed_at, updated_at"
    };
}

fn state_str(s: PluginState) -> &'static str {
    match s {
        PluginState::NeedsGrant => "needs_grant",
        PluginState::Running => "running",
        PluginState::Disabled => "disabled",
        PluginState::Stopped => "stopped",
        PluginState::Removed => "removed",
    }
}

fn parse_state(s: &str) -> PluginState {
    match s {
        "running" => PluginState::Running,
        "disabled" => PluginState::Disabled,
        "stopped" => PluginState::Stopped,
        "removed" => PluginState::Removed,
        _ => PluginState::NeedsGrant,
    }
}

fn json_err(e: serde_json::Error) -> crate::StoreError {
    crate::StoreError::Corrupt(e.to_string())
}

fn from_row(row: &AnyRow, projects: Option<Vec<ProjectId>>) -> Result<PluginInfo> {
    let manifest: Manifest = serde_json::from_str(&row.try_get::<String, _>("manifest")?).map_err(json_err)?;
    let granted: Option<String> = row.try_get("granted")?;
    let granted: Permissions = match granted {
        Some(g) => serde_json::from_str(&g).map_err(json_err)?,
        None => Permissions::default(),
    };
    Ok(PluginInfo {
        manifest,
        granted,
        state: parse_state(&row.try_get::<String, _>("state")?),
        problem: row.try_get("problem")?,
        catalog: row.try_get("catalog")?,
        previous: row.try_get("previous")?,
        skipped: row.try_get("skipped")?,
        projects,
        harness: None,
        sha256: row.try_get("sha256")?,
        owner: row
            .try_get::<Option<String>, _>("owner_id")?
            .map(|o| parse_uuid(&o).map(UserId))
            .transpose()?,
        groups: None,
        installed_at: row.try_get("installed_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn use_from_row(row: &AnyRow) -> Result<PluginUse> {
    let projects: Option<String> = row.try_get("projects")?;
    Ok(PluginUse {
        user: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
        granted: serde_json::from_str(&row.try_get::<String, _>("granted")?).map_err(json_err)?,
        asked: serde_json::from_str(&row.try_get::<String, _>("asked")?).map_err(json_err)?,
        projects: projects
            .map(|p| serde_json::from_str(&p))
            .transpose()
            .map_err(json_err)?,
        turned_on_at: row.try_get("turned_on_at")?,
    })
}

/// Where a package came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source<'a> {
    /// The catalog of this id.
    Catalog(&'a str),
    /// Uploaded by this person (`user:<name>`).
    Uploaded(&'a str),
}

pub struct Plugins<'a> {
    pool: &'a AnyPool,
}

impl<'a> Plugins<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    async fn projects_of(&self, id: &str) -> Result<Vec<ProjectId>> {
        let rows = sqlx::query("SELECT project_id FROM plugin_projects WHERE plugin_id = $1 ORDER BY project_id")
            .bind(id)
            .fetch_all(self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok(ProjectId(parse_uuid(&r.try_get::<String, _>("project_id")?)?)))
            .collect()
    }

    async fn info(&self, row: &AnyRow) -> Result<PluginInfo> {
        let id: String = row.try_get("id")?;
        let some = row.try_get::<i64, _>("some_projects")? != 0;
        let projects = if some { Some(self.projects_of(&id).await?) } else { None };
        let mut info = from_row(row, projects)?;
        if row.try_get::<i64, _>("some_groups")? != 0 {
            info.groups = Some(self.groups_of(&id).await?);
        }
        Ok(info)
    }

    async fn groups_of(&self, id: &str) -> Result<Vec<UserGroupId>> {
        let rows = sqlx::query("SELECT group_id FROM plugin_groups WHERE plugin_id = $1 ORDER BY group_id")
            .bind(id)
            .fetch_all(self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok(UserGroupId(parse_uuid(&r.try_get::<String, _>("group_id")?)?)))
            .collect()
    }

    /// Who uses an everyone's plugin's views and tools: these groups' members, or (none) everyone.
    pub async fn set_groups(&self, id: &str, groups: Option<&[UserGroupId]>) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query("DELETE FROM plugin_groups WHERE plugin_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for group in groups.unwrap_or_default() {
            sqlx::query("INSERT INTO plugin_groups (plugin_id, group_id) VALUES ($1, $2)")
                .bind(id)
                .bind(group.to_string())
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE plugins SET some_groups = $2 WHERE id = $1")
            .bind(id)
            .bind(i64::from(groups.is_some()))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn list(&self) -> Result<Vec<PluginInfo>> {
        self.list_where(false).await
    }

    /// The plugins removed with their data kept.
    pub async fn list_removed(&self) -> Result<Vec<PluginInfo>> {
        self.list_where(true).await
    }

    async fn list_where(&self, removed: bool) -> Result<Vec<PluginInfo>> {
        let rows = if removed {
            sqlx::query(concat!(
                "SELECT ",
                cols!(),
                " FROM plugins WHERE state = 'removed' ORDER BY id"
            ))
            .fetch_all(self.pool)
            .await?
        } else {
            sqlx::query(concat!(
                "SELECT ",
                cols!(),
                " FROM plugins WHERE state <> 'removed' ORDER BY id"
            ))
            .fetch_all(self.pool)
            .await?
        };
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(self.info(row).await?);
        }
        Ok(out)
    }

    /// An installed plugin (not one removed with its data kept).
    pub async fn get(&self, id: &str) -> Result<Option<PluginInfo>> {
        Ok(self.get_any(id).await?.filter(|p| p.state != PluginState::Removed))
    }

    /// Removes it but keeps its row, and so its data (what it stored, its
    /// tables, its log); installed again, it has them back.
    pub async fn mark_removed(&self, id: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE plugins SET state = 'removed', problem = NULL, updated_at = $2 WHERE id = $1")
            .bind(id)
            .bind(now)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Its row, removed or not.
    pub async fn get_any(&self, id: &str) -> Result<Option<PluginInfo>> {
        let row = sqlx::query(concat!("SELECT ", cols!(), " FROM plugins WHERE id = $1"))
            .bind(id)
            .fetch_optional(self.pool)
            .await?;
        match row {
            Some(row) => Ok(Some(self.info(&row).await?)),
            None => Ok(None),
        }
    }

    /// Installs it, or replaces its manifest and WebAssembly (an update):
    /// what was granted stays, cut down to what the new manifest asks; one
    /// that asks for more than before waits for an admin again. `allow`
    /// grants a new one all it asks, as if an admin had.
    pub async fn put(
        &self,
        manifest: &Manifest,
        sha256: &str,
        source: Source<'_>,
        owner: Option<UserId>,
        allow: bool,
        now: i64,
    ) -> Result<()> {
        let json = serde_json::to_string(manifest).map_err(json_err)?;
        let (shipped, catalog, by) = match source {
            Source::Catalog(catalog) => (1_i64, Some(catalog), None),
            Source::Uploaded(by) => (0, None, Some(by)),
        };
        if self
            .get_any(&manifest.id)
            .await?
            .is_some_and(|p| p.state == PluginState::Removed)
        {
            // Installed again: as a new one, with what it kept.
            let (granted, state) = if manifest.permissions.is_empty() || allow || owner.is_some() {
                (manifest.permissions.clone(), PluginState::Running)
            } else {
                (Permissions::default(), PluginState::NeedsGrant)
            };
            sqlx::query(
                "UPDATE plugins SET manifest = $2, sha256 = $3, granted = $4, state = $5, problem = NULL, shipped = $6, \
                 installed_by = COALESCE($7, installed_by), owner_id = $9, installed_at = $8, updated_at = $8, catalog = $10, \
                 previous = NULL, skipped = NULL WHERE id = $1",
            )
            .bind(&manifest.id)
            .bind(json)
            .bind(sha256)
            .bind(serde_json::to_string(&granted).map_err(json_err)?)
            .bind(state_str(state))
            .bind(shipped)
            .bind(by)
            .bind(now)
            .bind(owner.map(|o| o.to_string()))
            .bind(catalog)
            .execute(self.pool)
            .await?;
            return Ok(());
        }
        match self.get(&manifest.id).await? {
            Some(old) if owner.is_some() => {
                // A person's own: each who turned it on keeps what still
                // applies; what it asked them is cut alike, so asking for a
                // part again later asks them again.
                let mut tx = crate::writing(self.pool).await?;
                let rows = sqlx::query("SELECT user_id, granted, asked FROM plugin_users WHERE plugin_id = $1")
                    .bind(&manifest.id)
                    .fetch_all(&mut *tx)
                    .await?;
                for row in &rows {
                    let cut = |column: &str| -> Result<String> {
                        let p: Permissions =
                            serde_json::from_str(&row.try_get::<String, _>(column)?).map_err(json_err)?;
                        serde_json::to_string(&p.within(&manifest.permissions)).map_err(json_err)
                    };
                    sqlx::query(
                        "UPDATE plugin_users SET granted = $3, asked = $4 WHERE plugin_id = $1 AND user_id = $2",
                    )
                    .bind(&manifest.id)
                    .bind(row.try_get::<String, _>("user_id")?)
                    .bind(cut("granted")?)
                    .bind(cut("asked")?)
                    .execute(&mut *tx)
                    .await?;
                }
                let state = if old.state == PluginState::Stopped {
                    PluginState::Running
                } else {
                    old.state
                };
                sqlx::query(
                    "UPDATE plugins SET manifest = $2, sha256 = $3, state = $4, problem = NULL, updated_at = $5 WHERE id = $1",
                )
                .bind(&manifest.id)
                .bind(json)
                .bind(sha256)
                .bind(state_str(state))
                .bind(now)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
            }
            Some(old) => {
                let granted = if allow {
                    manifest.permissions.clone()
                } else {
                    old.granted.within(&manifest.permissions)
                };
                let state = if allow {
                    PluginState::Running
                } else if !manifest.permissions.asks_no_more_than(&old.manifest.permissions) {
                    PluginState::NeedsGrant
                } else if old.state == PluginState::Stopped {
                    PluginState::Running
                } else {
                    old.state
                };
                sqlx::query(
                    "UPDATE plugins SET manifest = $2, sha256 = $3, granted = $4, state = $5, problem = NULL, shipped = $6, \
                     installed_by = COALESCE($7, installed_by), updated_at = $8, catalog = $9 WHERE id = $1",
                )
                .bind(&manifest.id)
                .bind(json)
                .bind(sha256)
                .bind(serde_json::to_string(&granted).map_err(json_err)?)
                .bind(state_str(state))
                .bind(shipped)
                .bind(by)
                .bind(now)
                .bind(catalog)
                .execute(self.pool)
                .await?;
            }
            None => {
                // Asking for nothing, it runs at once; else it waits for a grant.
                // A person's own runs: each person allows it what they will.
                let (granted, state) = if owner.is_some() {
                    (None, PluginState::Running)
                } else if manifest.permissions.is_empty() || allow {
                    (Some(manifest.permissions.clone()), PluginState::Running)
                } else {
                    (None, PluginState::NeedsGrant)
                };
                let granted = granted
                    .map(|g| serde_json::to_string(&g))
                    .transpose()
                    .map_err(json_err)?;
                sqlx::query(
                    "INSERT INTO plugins (id, manifest, sha256, granted, state, shipped, some_projects, installed_by, owner_id, installed_at, updated_at, catalog) \
                     VALUES ($1, $2, $3, $4, $5, $6, 0, $7, $9, $8, $8, $10)",
                )
                .bind(&manifest.id)
                .bind(json)
                .bind(sha256)
                .bind(granted)
                .bind(state_str(state))
                .bind(shipped)
                .bind(by)
                .bind(now)
                .bind(owner.map(|o| o.to_string()))
                .bind(catalog)
                .execute(self.pool)
                .await?;
            }
        }
        Ok(())
    }

    /// Makes a person's own plugin everyone's (a plugin manager installs it
    /// for everyone): it waits for a grant; those who turned it on lose
    /// their own grants and data.
    pub async fn make_everyones(&self, id: &str, now: i64) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        for delete in [
            "DELETE FROM plugin_users WHERE plugin_id = $1",
            "DELETE FROM plugin_storage WHERE plugin_id = $1",
        ] {
            sqlx::query(delete).bind(id).execute(&mut *tx).await?;
        }
        sqlx::query(
            "UPDATE plugins SET owner_id = NULL, granted = NULL, state = 'needs_grant', problem = NULL, updated_at = $2 WHERE id = $1",
        )
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Who turned a person's own plugin on, and what each allowed.
    pub async fn uses(&self, id: &str) -> Result<Vec<PluginUse>> {
        let rows = sqlx::query(
            "SELECT user_id, granted, asked, projects, turned_on_at FROM plugin_users WHERE plugin_id = $1 ORDER BY turned_on_at, user_id",
        )
        .bind(id)
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(use_from_row).collect()
    }

    /// Every use of every person's own plugin, by plugin.
    pub async fn all_uses(&self) -> Result<Vec<(String, PluginUse)>> {
        let rows = sqlx::query(
            "SELECT plugin_id, user_id, granted, asked, projects, turned_on_at FROM plugin_users ORDER BY plugin_id, turned_on_at, user_id",
        )
        .fetch_all(self.pool)
        .await?;
        rows.iter()
            .map(|r| Ok((r.try_get("plugin_id")?, use_from_row(r)?)))
            .collect()
    }

    /// Turns a person's own plugin on for `user` with what they allow it
    /// (already cut to what it asks), or changes that.
    pub async fn turn_on(&self, id: &str, used: &PluginUse) -> Result<()> {
        let projects = used
            .projects
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(json_err)?;
        sqlx::query(
            "INSERT INTO plugin_users (plugin_id, user_id, granted, asked, projects, turned_on_at) VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (plugin_id, user_id) DO UPDATE SET granted = excluded.granted, asked = excluded.asked, projects = excluded.projects",
        )
        .bind(id)
        .bind(used.user.to_string())
        .bind(serde_json::to_string(&used.granted).map_err(json_err)?)
        .bind(serde_json::to_string(&used.asked).map_err(json_err)?)
        .bind(projects)
        .bind(used.turned_on_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Turns it off for `user`; what it kept for them goes too.
    pub async fn turn_off(&self, id: &str, user: UserId) -> Result<bool> {
        let mut tx = crate::writing(self.pool).await?;
        let done = sqlx::query("DELETE FROM plugin_users WHERE plugin_id = $1 AND user_id = $2")
            .bind(id)
            .bind(user.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM plugin_storage WHERE plugin_id = $1 AND user_id = $2")
            .bind(id)
            .bind(user.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(done.rows_affected() > 0)
    }

    /// Keeps what its package's signature signs, and the signature.
    pub async fn set_signed(&self, id: &str, digest: &str, signature: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE plugins SET digest = $2, signature = $3 WHERE id = $1")
            .bind(id)
            .bind(digest)
            .bind(signature)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Its package's digest and signature, as kept.
    pub async fn signed(&self, id: &str) -> Result<(Option<String>, Option<String>)> {
        let row = sqlx::query("SELECT digest, signature FROM plugins WHERE id = $1")
            .bind(id)
            .fetch_optional(self.pool)
            .await?;
        Ok(match row {
            Some(r) => (r.try_get("digest")?, r.try_get("signature")?),
            None => (None, None),
        })
    }

    /// The organisation's rules for plugins, as JSON.
    pub async fn policy(&self) -> Result<Option<String>> {
        let row = sqlx::query("SELECT policy FROM plugin_policy WHERE id = 1")
            .fetch_optional(self.pool)
            .await?;
        Ok(row.map(|r| r.try_get("policy")).transpose()?)
    }

    pub async fn set_policy(&self, policy: &str, by: Option<UserId>, now: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO plugin_policy (id, policy, updated_by, updated_at) VALUES (1, $1, $2, $3) \
             ON CONFLICT (id) DO UPDATE SET policy = excluded.policy, updated_by = excluded.updated_by, updated_at = excluded.updated_at",
        )
        .bind(policy)
        .bind(by.map(|u| u.to_string()))
        .bind(now)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Records what a plugin did.
    pub async fn audit(&self, line: &PluginAuditLine) -> Result<()> {
        sqlx::query(
            "INSERT INTO plugin_audit (id, at, plugin_id, actor, kind, what, project_id, result) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(line.at)
        .bind(&line.plugin)
        .bind(line.actor.map(|u| u.to_string()).unwrap_or_default())
        .bind(line.kind.as_str())
        .bind(&line.what)
        .bind(line.project.map(|p| p.to_string()))
        .bind(&line.result)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Counts a read through a plugin on `day`.
    pub async fn audit_read(
        &self,
        day: &str,
        plugin: &str,
        actor: Option<UserId>,
        project: Option<ProjectId>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO plugin_audit_reads (day, plugin_id, actor, project_id, count) VALUES ($1, $2, $3, $4, 1) \
             ON CONFLICT (day, plugin_id, actor, project_id) DO UPDATE SET count = plugin_audit_reads.count + 1",
        )
        .bind(day)
        .bind(plugin)
        .bind(actor.map(|u| u.to_string()).unwrap_or_default())
        .bind(project.map(|p| p.to_string()).unwrap_or_default())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// What plugins did since `since`, newest first, at most `limit` lines.
    pub async fn audit_lines(&self, since: i64, limit: i64) -> Result<Vec<PluginAuditLine>> {
        let rows = sqlx::query(
            "SELECT at, plugin_id, actor, kind, what, project_id, result FROM plugin_audit WHERE at >= $1 ORDER BY at DESC, id DESC LIMIT $2",
        )
        .bind(since)
        .bind(limit)
        .fetch_all(self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let actor: String = r.try_get("actor")?;
                let project: Option<String> = r.try_get("project_id")?;
                let kind: String = r.try_get("kind")?;
                Ok(PluginAuditLine {
                    at: r.try_get("at")?,
                    plugin: r.try_get("plugin_id")?,
                    actor: (!actor.is_empty())
                        .then(|| parse_uuid(&actor).map(UserId))
                        .transpose()?,
                    kind: AuditKind::parse(&kind)
                        .ok_or_else(|| crate::StoreError::Corrupt(format!("audit kind {kind:?}")))?,
                    what: r.try_get("what")?,
                    project: project.map(|p| parse_uuid(&p).map(ProjectId)).transpose()?,
                    result: r.try_get("result")?,
                })
            })
            .collect()
    }

    /// Reads counted on the days from `since_day` (YYYY-MM-DD) on.
    pub async fn audit_reads(&self, since_day: &str) -> Result<Vec<PluginAuditReads>> {
        let rows = sqlx::query(
            "SELECT day, plugin_id, actor, project_id, count FROM plugin_audit_reads WHERE day >= $1 ORDER BY day DESC, plugin_id, actor, project_id",
        )
        .bind(since_day)
        .fetch_all(self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let actor: String = r.try_get("actor")?;
                let project: String = r.try_get("project_id")?;
                Ok(PluginAuditReads {
                    day: r.try_get("day")?,
                    plugin: r.try_get("plugin_id")?,
                    actor: (!actor.is_empty())
                        .then(|| parse_uuid(&actor).map(UserId))
                        .transpose()?,
                    project: (!project.is_empty())
                        .then(|| parse_uuid(&project).map(ProjectId))
                        .transpose()?,
                    count: r.try_get("count")?,
                })
            })
            .collect()
    }

    /// Forgets what is older than `before` (and reads before `before_day`).
    pub async fn audit_prune(&self, before: i64, before_day: &str) -> Result<()> {
        sqlx::query("DELETE FROM plugin_audit WHERE at < $1")
            .bind(before)
            .execute(self.pool)
            .await?;
        sqlx::query("DELETE FROM plugin_audit_reads WHERE day < $1")
            .bind(before_day)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Who may install plugins for everyone besides the admins: `user:<id>`, `group:<id>`.
    pub async fn managers(&self) -> Result<Vec<String>> {
        let rows = sqlx::query("SELECT member FROM plugin_managers ORDER BY member")
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(|r| Ok(r.try_get("member")?)).collect()
    }

    /// Adds and removes managers, leaving the others as they are (so two
    /// changes at once both hold).
    pub async fn change_managers(&self, add: &[String], remove: &[String], now: i64) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        for member in remove {
            sqlx::query("DELETE FROM plugin_managers WHERE member = $1")
                .bind(member)
                .execute(&mut *tx)
                .await?;
        }
        for member in add {
            sqlx::query(
                "INSERT INTO plugin_managers (member, added_at) VALUES ($1, $2) ON CONFLICT (member) DO NOTHING",
            )
            .bind(member)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_managers(&self, members: &[String], now: i64) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query("DELETE FROM plugin_managers").execute(&mut *tx).await?;
        for member in members {
            sqlx::query(
                "INSERT INTO plugin_managers (member, added_at) VALUES ($1, $2) ON CONFLICT (member) DO NOTHING",
            )
            .bind(member)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// What an admin allows it (already cut to what it asks); it runs then.
    pub async fn grant(&self, id: &str, granted: &Permissions, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE plugins SET granted = $2, state = CASE WHEN state = 'needs_grant' THEN 'running' ELSE state END, updated_at = $3 WHERE id = $1",
        )
        .bind(id)
        .bind(serde_json::to_string(granted).map_err(json_err)?)
        .bind(now)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Its state, unless it was removed: a load that began before the removal (and failed)
    /// doesn't bring it back. Only installing it again does (`put`).
    pub async fn set_state(&self, id: &str, state: PluginState, problem: Option<&str>, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE plugins SET state = $2, problem = $3, updated_at = $4 WHERE id = $1 AND state <> 'removed'",
        )
        .bind(id)
        .bind(state_str(state))
        .bind(problem)
        .bind(now)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// The projects it is used in; none: all.
    pub async fn set_projects(&self, id: &str, projects: Option<&[ProjectId]>) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query("DELETE FROM plugin_projects WHERE plugin_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        for project in projects.unwrap_or_default() {
            sqlx::query("INSERT INTO plugin_projects (plugin_id, project_id) VALUES ($1, $2)")
                .bind(id)
                .bind(project.to_string())
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE plugins SET some_projects = $2 WHERE id = $1")
            .bind(id)
            .bind(i64::from(projects.is_some()))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The version kept to go back to (none: nothing kept).
    pub async fn set_previous(&self, id: &str, version: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE plugins SET previous = $2 WHERE id = $1")
            .bind(id)
            .bind(version)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// A version people said "not now" to (none: offer every newer one).
    pub async fn set_skipped(&self, id: &str, version: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE plugins SET skipped = $2 WHERE id = $1")
            .bind(id)
            .bind(version)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// The plugins of a default set this server installed once (removed
    /// later, they aren't installed again).
    pub async fn defaults_offered(&self) -> Result<Vec<String>> {
        let rows = sqlx::query("SELECT id FROM plugin_shipped ORDER BY id")
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(|r| Ok(r.try_get("id")?)).collect()
    }

    /// Notes that a plugin of a default set was installed once.
    pub async fn offer_default(&self, id: &str, now: i64) -> Result<()> {
        sqlx::query("INSERT INTO plugin_shipped (id, offered_at) VALUES ($1, $2) ON CONFLICT (id) DO NOTHING")
            .bind(id)
            .bind(now)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM plugins WHERE id = $1")
            .bind(id)
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// What the plugin keeps under `key`; `user` is the person a person's
    /// own plugin keeps it for, '' for everyone's.
    pub async fn storage_get(&self, id: &str, user: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let row = sqlx::query("SELECT value FROM plugin_storage WHERE plugin_id = $1 AND user_id = $3 AND key = $2")
            .bind(id)
            .bind(key)
            .bind(user)
            .fetch_optional(self.pool)
            .await?;
        row.map(|r| {
            B64.decode(r.try_get::<String, _>("value")?)
                .map_err(|e| crate::StoreError::Corrupt(e.to_string()))
        })
        .transpose()
    }

    /// Bytes the plugin keeps, keys and values, without `except`'s.
    pub async fn storage_used(&self, id: &str, user: &str, except: &str) -> Result<u64> {
        let rows =
            sqlx::query("SELECT key, value FROM plugin_storage WHERE plugin_id = $1 AND user_id = $3 AND key <> $2")
                .bind(id)
                .bind(except)
                .bind(user)
                .fetch_all(self.pool)
                .await?;
        let mut used = 0u64;
        for r in &rows {
            let key: String = r.try_get("key")?;
            let value: String = r.try_get("value")?;
            // Base64: 4 characters for each 3 bytes, padded with `=`.
            let padding = value.bytes().rev().take_while(|b| *b == b'=').count() as u64;
            used += key.len() as u64 + (value.len() as u64 * 3 / 4).saturating_sub(padding);
        }
        Ok(used)
    }

    pub async fn storage_set(&self, id: &str, user: &str, key: &str, value: &[u8]) -> Result<()> {
        sqlx::query(
            "INSERT INTO plugin_storage (plugin_id, user_id, key, value) VALUES ($1, $4, $2, $3) \
             ON CONFLICT (plugin_id, user_id, key) DO UPDATE SET value = excluded.value",
        )
        .bind(id)
        .bind(key)
        .bind(B64.encode(value))
        .bind(user)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn storage_delete(&self, id: &str, user: &str, key: &str) -> Result<()> {
        sqlx::query("DELETE FROM plugin_storage WHERE plugin_id = $1 AND user_id = $3 AND key = $2")
            .bind(id)
            .bind(key)
            .bind(user)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Adds a line and keeps the newest [`LOG_KEPT`].
    pub async fn log(&self, id: &str, level: &str, message: &str, now: i64) -> Result<()> {
        sqlx::query("INSERT INTO plugin_log (id, plugin_id, at, level, message) VALUES ($1, $2, $3, $4, $5)")
            .bind(uuid::Uuid::now_v7().to_string())
            .bind(id)
            .bind(now)
            .bind(level)
            .bind(message)
            .execute(self.pool)
            .await?;
        sqlx::query(
            "DELETE FROM plugin_log WHERE plugin_id = $1 AND id NOT IN \
             (SELECT id FROM plugin_log WHERE plugin_id = $1 ORDER BY id DESC LIMIT $2)",
        )
        .bind(id)
        .bind(LOG_KEPT)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Its newest lines first.
    pub async fn log_lines(&self, id: &str, limit: i64) -> Result<Vec<PluginLogLine>> {
        let rows =
            sqlx::query("SELECT at, level, message FROM plugin_log WHERE plugin_id = $1 ORDER BY id DESC LIMIT $2")
                .bind(id)
                .bind(limit)
                .fetch_all(self.pool)
                .await?;
        rows.iter()
            .map(|r| {
                Ok(PluginLogLine {
                    at: r.try_get("at")?,
                    level: r.try_get("level")?,
                    message: r.try_get("message")?,
                })
            })
            .collect()
    }

    /// Its failed calls since `since`.
    pub async fn failures_since(&self, id: &str, since: i64) -> Result<i64> {
        let row =
            sqlx::query("SELECT COUNT(*) AS n FROM plugin_log WHERE plugin_id = $1 AND level = 'failure' AND at >= $2")
                .bind(id)
                .bind(since)
                .fetch_one(self.pool)
                .await?;
        Ok(row.try_get("n")?)
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::plugin::Manifest;

    use super::*;

    fn manifest(http: &[&str]) -> Manifest {
        Manifest::parse(&format!(
            "id = \"extras\"\nname = \"Extras\"\nversion = \"1\"\n[permissions]\nstorage_kib = 4\nhttp = [{}]\n",
            http.iter().map(|h| format!("\"{h}\"")).collect::<Vec<_>>().join(", ")
        ))
        .unwrap()
    }

    #[tokio::test]
    async fn a_plugin_waits_for_its_grant_and_an_update_keeps_what_still_applies() {
        for store in crate::testing::stores().await {
            let plugins = store.plugins();
            plugins
                .put(
                    &manifest(&["a.example", "b.example"]),
                    "sha",
                    Source::Uploaded("u"),
                    None,
                    false,
                    1,
                )
                .await
                .unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!(p.state, PluginState::NeedsGrant);

            let granted = manifest(&["a.example", "b.example"]).permissions;
            plugins.grant("extras", &granted, 2).await.unwrap();
            assert_eq!(
                plugins.get("extras").await.unwrap().unwrap().state,
                PluginState::Running
            );

            // The new version asks for less: the grant shrinks with it.
            plugins
                .put(&manifest(&["a.example"]), "sha2", Source::Uploaded("u"), None, false, 3)
                .await
                .unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!(
                (p.granted.http.as_slice(), p.sha256.as_str()),
                (&["a.example".to_owned()][..], "sha2")
            );

            assert_eq!(p.state, PluginState::Running);

            // One asking for more than before waits for an admin again.
            plugins
                .put(
                    &manifest(&["a.example", "c.example"]),
                    "sha3",
                    Source::Uploaded("u"),
                    None,
                    false,
                    4,
                )
                .await
                .unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!((p.state, p.granted.http.len()), (PluginState::NeedsGrant, 1));

            plugins.storage_set("extras", "", "k", b"value").await.unwrap();
            assert_eq!(
                plugins.storage_get("extras", "", "k").await.unwrap().as_deref(),
                Some(&b"value"[..])
            );
            assert_eq!(plugins.storage_used("extras", "", "other").await.unwrap(), 1 + 5);

            for i in 0..3 {
                plugins
                    .log("extras", "failure", &format!("crash {i}"), 10 + i)
                    .await
                    .unwrap();
            }
            assert_eq!(plugins.failures_since("extras", 11).await.unwrap(), 2);
            assert_eq!(plugins.log_lines("extras", 1).await.unwrap()[0].message, "crash 2");

            assert!(plugins.delete("extras").await.unwrap());
            assert_eq!(plugins.storage_get("extras", "", "k").await.unwrap(), None);
        }
    }

    #[tokio::test]
    async fn a_default_plugin_is_allowed_at_once_and_remembered_after_removal() {
        for store in crate::testing::stores().await {
            let plugins = store.plugins();
            plugins
                .put(
                    &manifest(&["a.example"]),
                    "sha",
                    Source::Catalog("stithy"),
                    None,
                    true,
                    1,
                )
                .await
                .unwrap();
            plugins.offer_default("extras", 1).await.unwrap();
            plugins.offer_default("extras", 2).await.unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!((p.state, p.catalog.as_deref()), (PluginState::Running, Some("stithy")));
            assert_eq!(p.granted.http, ["a.example"]);

            // An update that asks for more waits, unless it is allowed with it.
            plugins
                .put(
                    &manifest(&["a.example", "b.example"]),
                    "sha2",
                    Source::Catalog("stithy"),
                    None,
                    false,
                    2,
                )
                .await
                .unwrap();
            assert_eq!(
                plugins.get("extras").await.unwrap().unwrap().state,
                PluginState::NeedsGrant
            );
            plugins
                .put(
                    &manifest(&["a.example", "b.example"]),
                    "sha2",
                    Source::Catalog("stithy"),
                    None,
                    true,
                    3,
                )
                .await
                .unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!((p.state, p.granted.http.len()), (PluginState::Running, 2));
            plugins.set_previous("extras", Some("1")).await.unwrap();
            plugins.set_skipped("extras", Some("3")).await.unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!((p.previous.as_deref(), p.skipped.as_deref()), (Some("1"), Some("3")));

            // Uploaded over it, it is the admin's own.
            plugins
                .put(&manifest(&["a.example"]), "sha3", Source::Uploaded("u"), None, false, 4)
                .await
                .unwrap();
            assert_eq!(plugins.get("extras").await.unwrap().unwrap().catalog, None);

            plugins.delete("extras").await.unwrap();
            assert_eq!(plugins.defaults_offered().await.unwrap(), ["extras"]);
        }
    }

    #[tokio::test]
    async fn a_persons_own_plugin_keeps_each_users_grant_and_data_apart() {
        for store in crate::testing::stores().await {
            let mara = store
                .users()
                .create(&stithy_core::Username::parse("mara").unwrap(), "h", false)
                .await
                .unwrap();
            let jun = store
                .users()
                .create(&stithy_core::Username::parse("jun").unwrap(), "h", false)
                .await
                .unwrap();
            let plugins = store.plugins();
            let asked = manifest(&["a.example", "b.example"]);
            plugins
                .put(&asked, "sha", Source::Uploaded("user:mara"), Some(mara.id), false, 1)
                .await
                .unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!((p.state, p.owner), (PluginState::Running, Some(mara.id)));

            for (user, at) in [(mara.id, 2), (jun.id, 3)] {
                let used = PluginUse {
                    user,
                    granted: asked.permissions.clone(),
                    asked: asked.permissions.clone(),
                    projects: None,
                    turned_on_at: at,
                };
                plugins.turn_on("extras", &used).await.unwrap();
            }
            plugins
                .storage_set("extras", &mara.id.to_string(), "k", b"mara's")
                .await
                .unwrap();
            assert_eq!(
                plugins.storage_get("extras", &jun.id.to_string(), "k").await.unwrap(),
                None
            );

            // An update asking for less cuts each grant; one asking more leaves them.
            plugins
                .put(
                    &manifest(&["a.example"]),
                    "sha2",
                    Source::Uploaded("user:mara"),
                    Some(mara.id),
                    false,
                    4,
                )
                .await
                .unwrap();
            let uses = plugins.uses("extras").await.unwrap();
            assert_eq!(
                uses.iter().map(|u| (u.user, u.granted.http.len())).collect::<Vec<_>>(),
                [(mara.id, 1), (jun.id, 1)]
            );
            plugins
                .put(&asked, "sha3", Source::Uploaded("user:mara"), Some(mara.id), false, 5)
                .await
                .unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!((p.state, p.sha256.as_str()), (PluginState::Running, "sha3"));
            let jun_use = plugins.uses("extras").await.unwrap().remove(1);
            assert_eq!(jun_use.granted.http.len(), 1);
            // It asks Jun again for the part it dropped and asks for again.
            assert!(jun_use.asks_more(&asked.permissions));

            // Turned off, what it kept for them goes.
            assert!(plugins.turn_off("extras", mara.id).await.unwrap());
            assert_eq!(
                plugins.storage_get("extras", &mara.id.to_string(), "k").await.unwrap(),
                None
            );
            assert_eq!(plugins.all_uses().await.unwrap().len(), 1);

            // Made everyone's, it waits for a grant and nobody's own use stays.
            plugins.make_everyones("extras", 6).await.unwrap();
            let p = plugins.get("extras").await.unwrap().unwrap();
            assert_eq!((p.state, p.owner), (PluginState::NeedsGrant, None));
            assert!(plugins.uses("extras").await.unwrap().is_empty());

            plugins
                .set_managers(&["user:a".into(), "group:b".into()], 7)
                .await
                .unwrap();
            assert_eq!(plugins.managers().await.unwrap(), ["group:b", "user:a"]);
        }
    }
}
