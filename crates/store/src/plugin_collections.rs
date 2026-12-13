use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{PluginCollection, PluginCollectionId, ProjectId, UserGroupId, UserId};

use crate::{Result, parse_uuid};

/// Plugin collections.
pub struct PluginCollections<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, name, project_id, remote, owner_id, group_id, scope_project_id, created_by, deploy_key, writable, created_at"
    };
}

fn opt_uuid(row: &AnyRow, column: &str) -> Result<Option<uuid::Uuid>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|s| parse_uuid(&s))
        .transpose()
}

fn from_row(row: &AnyRow) -> Result<PluginCollection> {
    Ok(PluginCollection {
        id: PluginCollectionId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        name: row.try_get("name")?,
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        remote: row.try_get("remote")?,
        owner_id: opt_uuid(row, "owner_id")?.map(UserId),
        group_id: opt_uuid(row, "group_id")?.map(UserGroupId),
        scope_project_id: opt_uuid(row, "scope_project_id")?.map(ProjectId),
        created_by: opt_uuid(row, "created_by")?.map(UserId),
        deploy_key: row.try_get("deploy_key")?,
        writable: row.try_get::<i64, _>("writable")? != 0,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> PluginCollections<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, c: &PluginCollection) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO plugin_collections (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)"
        ))
        .bind(c.id.to_string())
        .bind(&c.name)
        .bind(c.project_id.to_string())
        .bind(c.remote.as_deref())
        .bind(c.owner_id.map(|u| u.to_string()))
        .bind(c.group_id.map(|g| g.to_string()))
        .bind(c.scope_project_id.map(|p| p.to_string()))
        .bind(c.created_by.map(|u| u.to_string()))
        .bind(&c.deploy_key)
        .bind(i64::from(c.writable))
        .bind(c.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: PluginCollectionId) -> Result<Option<PluginCollection>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM plugin_collections WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// The collection whose repository is `project`'s folder.
    pub async fn of_project(&self, project: ProjectId) -> Result<Option<PluginCollection>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM plugin_collections WHERE project_id = $1"
        ))
        .bind(project.to_string())
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// All of them, by name.
    pub async fn list(&self) -> Result<Vec<PluginCollection>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM plugin_collections ORDER BY name, id"
        ))
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// The projects that are collections' repositories, which no list of projects shows.
    pub async fn project_ids(&self) -> Result<Vec<ProjectId>> {
        let rows = sqlx::query("SELECT project_id FROM plugin_collections")
            .fetch_all(self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok(ProjectId(parse_uuid(&r.try_get::<String, _>("project_id")?)?)))
            .collect()
    }

    /// Its remote (none: on this server alone), its name (from the remote's
    /// collection when joining one) and whether the remote takes pushes.
    pub async fn set_remote(
        &self,
        id: PluginCollectionId,
        name: &str,
        remote: Option<&str>,
        writable: bool,
    ) -> Result<()> {
        sqlx::query("UPDATE plugin_collections SET name = $2, remote = $3, writable = $4 WHERE id = $1")
            .bind(id.to_string())
            .bind(name)
            .bind(remote)
            .bind(i64::from(writable))
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Who it is for: `owner` alone, else everyone, `group` or `project`'s members.
    pub async fn set_scope(
        &self,
        id: PluginCollectionId,
        owner: Option<UserId>,
        group: Option<UserGroupId>,
        project: Option<ProjectId>,
    ) -> Result<()> {
        sqlx::query("UPDATE plugin_collections SET owner_id = $2, group_id = $3, scope_project_id = $4 WHERE id = $1")
            .bind(id.to_string())
            .bind(owner.map(|u| u.to_string()))
            .bind(group.map(|g| g.to_string()))
            .bind(project.map(|p| p.to_string()))
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: PluginCollectionId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM plugin_collections WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
