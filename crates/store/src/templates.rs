use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, TemplateId, UserGroupId, UserId};

use crate::{Result, map_unique, parse_uuid};

/// An entry of the library: a workflow template or a block (the team library
/// keeps automations too). One person's own, or shared. The store keeps its
/// JSON as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub id: TemplateId,
    /// `workflow`, `block` or `automation` (the team library's).
    pub kind: String,
    pub name: String,
    pub description: String,
    pub version: i64,
    pub spec: String,
    pub created_by: UserId,
    pub created_at: i64,
    pub updated_at: i64,
    /// For one group's members only.
    pub group_id: Option<UserGroupId>,
    /// For one project's members only.
    pub project_id: Option<ProjectId>,
    /// Whose own it is; `None` once shared.
    pub owner_id: Option<UserId>,
}

/// The library, with every published version of each entry.
pub struct Templates<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, kind, name, description, version, spec, created_by, created_at, updated_at, group_id, project_id, owner_id"
    };
}

fn from_row(row: &AnyRow) -> Result<Template> {
    Ok(Template {
        id: TemplateId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        kind: row.try_get("kind")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        version: row.try_get("version")?,
        spec: row.try_get("spec")?,
        created_by: UserId(parse_uuid(&row.try_get::<String, _>("created_by")?)?),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        group_id: row
            .try_get::<Option<String>, _>("group_id")?
            .map(|g| parse_uuid(&g).map(UserGroupId))
            .transpose()?,
        project_id: row
            .try_get::<Option<String>, _>("project_id")?
            .map(|p| parse_uuid(&p).map(ProjectId))
            .transpose()?,
        owner_id: row
            .try_get::<Option<String>, _>("owner_id")?
            .map(|u| parse_uuid(&u).map(UserId))
            .transpose()?,
    })
}

impl<'a> Templates<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Adds it as its version; a name its kind has fails with [`crate::StoreError::Conflict`].
    pub async fn create(&self, t: &Template) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query(concat!(
            "INSERT INTO templates (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)"
        ))
        .bind(t.id.to_string())
        .bind(&t.kind)
        .bind(&t.name)
        .bind(&t.description)
        .bind(t.version)
        .bind(&t.spec)
        .bind(t.created_by.to_string())
        .bind(t.created_at)
        .bind(t.updated_at)
        .bind(t.group_id.map(|g| g.to_string()))
        .bind(t.project_id.map(|p| p.to_string()))
        .bind(t.owner_id.map(|u| u.to_string()))
        .execute(&mut *tx)
        .await
        .map_err(map_unique)?;
        sqlx::query("INSERT INTO template_versions (template_id, version, spec, created_at) VALUES ($1, $2, $3, $4)")
            .bind(t.id.to_string())
            .bind(t.version)
            .bind(&t.spec)
            .bind(t.created_at)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn get(&self, id: TemplateId) -> Result<Option<Template>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM templates WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    pub async fn list(&self) -> Result<Vec<Template>> {
        let rows = sqlx::query(concat!("SELECT ", columns!(), " FROM templates ORDER BY kind, name"))
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(from_row).collect()
    }

    /// The JSON of one published version.
    pub async fn version(&self, id: TemplateId, version: i64) -> Result<Option<String>> {
        let row = sqlx::query("SELECT spec FROM template_versions WHERE template_id = $1 AND version = $2")
            .bind(id.to_string())
            .bind(version)
            .fetch_optional(self.pool)
            .await?;
        Ok(row.map(|r| r.try_get("spec")).transpose()?)
    }

    /// A new name or description; a taken name fails with [`crate::StoreError::Conflict`].
    pub async fn rename(&self, id: TemplateId, name: &str, description: &str, now: i64) -> Result<bool> {
        let done = sqlx::query("UPDATE templates SET name = $1, description = $2, updated_at = $3 WHERE id = $4")
            .bind(name)
            .bind(description)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await
            .map_err(map_unique)?;
        Ok(done.rows_affected() > 0)
    }

    /// Shared from now on, no longer its owner's alone: with a group's or a
    /// project's members, or everyone (neither); a name taken there fails with [`crate::StoreError::Conflict`].
    pub async fn set_scope(
        &self,
        id: TemplateId,
        group: Option<UserGroupId>,
        project: Option<ProjectId>,
        now: i64,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE templates SET owner_id = NULL, group_id = $1, project_id = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(group.map(|g| g.to_string()))
        .bind(project.map(|p| p.to_string()))
        .bind(now)
        .bind(id.to_string())
        .execute(self.pool)
        .await
        .map_err(map_unique)?;
        Ok(done.rows_affected() > 0)
    }

    /// Publishes `spec` as the next version; returns it, or `None` without the entry.
    pub async fn publish(&self, id: TemplateId, spec: &str, now: i64) -> Result<Option<i64>> {
        let mut tx = crate::writing(self.pool).await?;
        // Write first: SQLite can't turn a transaction that read into one that writes while another
        // connection writes ("database is locked" at once, past the busy timeout).
        let updated =
            sqlx::query("UPDATE templates SET version = version + 1, spec = $1, updated_at = $2 WHERE id = $3")
                .bind(spec)
                .bind(now)
                .bind(id.to_string())
                .execute(&mut *tx)
                .await?;
        if updated.rows_affected() == 0 {
            return Ok(None);
        }
        let version: i64 = sqlx::query("SELECT version FROM templates WHERE id = $1")
            .bind(id.to_string())
            .fetch_one(&mut *tx)
            .await?
            .try_get("version")?;
        sqlx::query("INSERT INTO template_versions (template_id, version, spec, created_at) VALUES ($1, $2, $3, $4)")
            .bind(id.to_string())
            .bind(version)
            .bind(spec)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_unique)?;
        tx.commit().await?;
        Ok(Some(version))
    }

    pub async fn delete(&self, id: TemplateId) -> Result<bool> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query("DELETE FROM template_versions WHERE template_id = $1")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        let done = sqlx::query("DELETE FROM templates WHERE id = $1")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::Username;

    use super::*;
    use crate::StoreError;

    #[tokio::test]
    async fn versions_names_and_removal() {
        for store in crate::testing::stores().await {
            let user = store
                .users()
                .create(&Username::parse("ada").unwrap(), "hash", false)
                .await
                .unwrap();
            let t = Template {
                id: TemplateId::new(),
                kind: "block".into(),
                name: "Release".into(),
                description: "Ship it".into(),
                version: 1,
                spec: "{\"v\":1}".into(),
                created_by: user.id,
                created_at: 1,
                updated_at: 1,
                group_id: None,
                project_id: None,
                owner_id: None,
            };
            let lib = store.templates();
            lib.create(&t).await.unwrap();
            // One name per kind; a workflow may share it.
            let same = Template {
                id: TemplateId::new(),
                ..t.clone()
            };
            assert!(matches!(lib.create(&same).await, Err(StoreError::Conflict)));
            // A group may have one of the same name.
            let group = stithy_core::UserGroupId::new();
            store.user_groups().create(group, "Backend", 1).await.unwrap();
            lib.create(&Template {
                id: TemplateId::new(),
                group_id: Some(group),
                ..t.clone()
            })
            .await
            .unwrap();
            assert!(matches!(
                lib.create(&Template {
                    id: TemplateId::new(),
                    group_id: Some(group),
                    ..t.clone()
                })
                .await,
                Err(StoreError::Conflict)
            ));
            // Removing the group takes what was shared with it.
            store.user_groups().delete(group).await.unwrap();
            lib.create(&Template {
                kind: "workflow".into(),
                ..same
            })
            .await
            .unwrap();

            // Someone's own may have the name too, once; shared with everyone it clashes.
            let own = Template {
                id: TemplateId::new(),
                owner_id: Some(user.id),
                ..t.clone()
            };
            lib.create(&own).await.unwrap();
            assert!(matches!(
                lib.create(&Template {
                    id: TemplateId::new(),
                    ..own.clone()
                })
                .await,
                Err(StoreError::Conflict)
            ));
            assert!(matches!(
                lib.set_scope(own.id, None, None, 2).await,
                Err(StoreError::Conflict)
            ));
            store.user_groups().create(group, "Backend", 1).await.unwrap();
            assert!(lib.set_scope(own.id, Some(group), None, 2).await.unwrap());
            assert_eq!(lib.get(own.id).await.unwrap().unwrap().owner_id, None);
            assert!(lib.delete(own.id).await.unwrap());

            assert_eq!(lib.publish(t.id, "{\"v\":2}", 5).await.unwrap(), Some(2));
            let now = lib.get(t.id).await.unwrap().unwrap();
            assert_eq!((now.version, now.spec.as_str(), now.updated_at), (2, "{\"v\":2}", 5));
            assert_eq!(lib.version(t.id, 1).await.unwrap().as_deref(), Some("{\"v\":1}"));
            assert_eq!(lib.version(t.id, 2).await.unwrap().as_deref(), Some("{\"v\":2}"));
            assert!(lib.rename(t.id, "Release train", "", 6).await.unwrap());
            assert_eq!(lib.list().await.unwrap().len(), 2);
            assert!(lib.delete(t.id).await.unwrap());
            assert!(lib.version(t.id, 1).await.unwrap().is_none());
            assert_eq!(lib.list().await.unwrap().len(), 1);
            assert_eq!(lib.publish(t.id, "{}", 7).await.unwrap(), None);
        }
    }
}
