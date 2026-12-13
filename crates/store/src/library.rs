use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{AgentSpec, LibraryItem, LibraryItemId, ProjectId, UserId};

use crate::{Result, StoreError, map_unique, parse_uuid};

/// Library agents: global (no project) or a project's.
pub struct Library<'a> {
    pool: &'a AnyPool,
}

macro_rules! item_columns {
    () => {
        "id, project_id, kind, name, spec, created_by, created_at, updated_at"
    };
}

fn item_from_row(row: &AnyRow) -> Result<LibraryItem> {
    let raw: String = row.try_get("spec")?;
    let spec: AgentSpec =
        serde_json::from_str(&raw).map_err(|e| StoreError::Corrupt(format!("bad library agent: {e}")))?;
    Ok(LibraryItem {
        id: LibraryItemId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: row
            .try_get::<Option<String>, _>("project_id")?
            .map(|p| parse_uuid(&p).map(ProjectId))
            .transpose()?,
        name: row.try_get("name")?,
        spec,
        created_by: UserId(parse_uuid(&row.try_get::<String, _>("created_by")?)?),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// The only kind there is; the column is from when the library held more.
const KIND: &str = "agent";

fn spec_json(spec: &AgentSpec) -> String {
    serde_json::to_string(spec).unwrap_or_else(|_| "{}".into())
}

impl<'a> Library<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Fails with [`StoreError::Conflict`] when the scope has an agent of that name.
    pub async fn create(&self, item: &LibraryItem) -> Result<()> {
        sqlx::query(
            "INSERT INTO library_items (id, project_id, kind, name, spec, created_by, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(item.id.to_string())
        .bind(item.project_id.map(|p| p.to_string()))
        .bind(KIND)
        .bind(&item.name)
        .bind(spec_json(&item.spec))
        .bind(item.created_by.to_string())
        .bind(item.created_at)
        .bind(item.updated_at)
        .execute(self.pool)
        .await
        .map_err(map_unique)?;
        Ok(())
    }

    /// A name taken in the scope fails with [`StoreError::Conflict`].
    pub async fn update(&self, id: LibraryItemId, name: &str, spec: &AgentSpec, now: i64) -> Result<bool> {
        let done = sqlx::query("UPDATE library_items SET name = $1, spec = $2, updated_at = $3 WHERE id = $4")
            .bind(name)
            .bind(spec_json(spec))
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await
            .map_err(map_unique)?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn get(&self, id: LibraryItemId) -> Result<Option<LibraryItem>> {
        let row = sqlx::query(concat!("SELECT ", item_columns!(), " FROM library_items WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(item_from_row).transpose()
    }

    /// The global items, and the project's when given.
    pub async fn list(&self, project: Option<ProjectId>) -> Result<Vec<LibraryItem>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            item_columns!(),
            " FROM library_items WHERE project_id IS NULL OR project_id = $1 ORDER BY name"
        ))
        .bind(project.map(|p| p.to_string()).unwrap_or_default())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(item_from_row).collect()
    }

    pub async fn delete(&self, id: LibraryItemId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM library_items WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use stithy_core::{Project, Username};

    use super::*;

    fn agent(project: Option<ProjectId>, user: UserId, name: &str) -> LibraryItem {
        LibraryItem {
            id: LibraryItemId::new(),
            project_id: project,
            name: name.into(),
            spec: AgentSpec {
                instructions: format!("{name} body"),
                ..stithy_core::library::example_code_reviewer()
            },
            created_by: user,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[tokio::test]
    async fn scopes_and_unique_names() {
        for store in crate::testing::stores().await {
            let user = store
                .users()
                .create(&Username::parse("ada").unwrap(), "hash", false)
                .await
                .unwrap();
            let project_at = |name: &str| Project {
                id: ProjectId::new(),
                owner_id: user.id,
                name: name.into(),
                path: PathBuf::from(format!("/{name}")),
                git_dir: PathBuf::from(format!("/{name}/.git")),
                bare: false,
                default_branch: "main".into(),
                created_at: 0,
            };
            let (project, other) = (project_at("demo"), project_at("other"));
            store.projects().create(&project).await.unwrap();
            store.projects().create(&other).await.unwrap();

            let global = agent(None, user.id, "style");
            store.library().create(&global).await.unwrap();
            // The same name again is taken globally, but free in a project.
            assert!(matches!(
                store.library().create(&agent(None, user.id, "style")).await,
                Err(StoreError::Conflict)
            ));
            let mine = agent(Some(project.id), user.id, "style");
            store.library().create(&mine).await.unwrap();
            store
                .library()
                .create(&agent(Some(other.id), user.id, "theirs"))
                .await
                .unwrap();

            assert_eq!(store.library().get(global.id).await.unwrap().as_ref(), Some(&global));
            assert_eq!(store.library().list(None).await.unwrap(), vec![global.clone()]);
            assert_eq!(store.library().list(Some(project.id)).await.unwrap().len(), 2);

            let spec = AgentSpec {
                description: "d".into(),
                ..mine.spec.clone()
            };
            assert!(store.library().update(mine.id, "renamed", &spec, 5).await.unwrap());
            let got = store.library().get(mine.id).await.unwrap().unwrap();
            assert_eq!((got.name.as_str(), got.updated_at, &got.spec), ("renamed", 5, &spec));
            assert!(store.library().delete(mine.id).await.unwrap());
            assert!(store.library().get(mine.id).await.unwrap().is_none());
        }
    }
}
