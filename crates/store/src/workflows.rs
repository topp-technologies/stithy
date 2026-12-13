use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, TaskId, WorkflowId};

use crate::{Result, parse_uuid};

/// A project's workflows, each its own board. One of them is the default:
/// tasks without a workflow of their own follow it.
pub struct Workflows<'a> {
    pool: &'a AnyPool,
}

/// A workflow as stored: its definition is JSON (see `stithy_core::Workflow`).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredWorkflow {
    pub id: WorkflowId,
    pub project_id: ProjectId,
    pub definition: String,
    pub position: i64,
    pub is_default: bool,
    pub updated_at: i64,
}

fn from_row(row: &AnyRow) -> Result<StoredWorkflow> {
    Ok(StoredWorkflow {
        id: WorkflowId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        definition: row.try_get("definition")?,
        position: row.try_get("position")?,
        is_default: row.try_get::<i64, _>("is_default")? != 0,
        updated_at: row.try_get("updated_at")?,
    })
}

macro_rules! columns {
    () => {
        "id, project_id, definition, position, is_default, updated_at"
    };
}

macro_rules! insert {
    () => {
        "INSERT INTO project_workflows (id, project_id, definition, position, is_default, updated_at) \
         VALUES ($1, $2, $3, \
           (SELECT COALESCE(MAX(position), -1) + 1 FROM project_workflows WHERE project_id = $2), \
           (SELECT CASE WHEN COUNT(*) = 0 THEN 1 ELSE 0 END FROM project_workflows WHERE project_id = $2), $4)"
    };
}

impl<'a> Workflows<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// The project's workflows in their order.
    pub async fn list(&self, project: ProjectId) -> Result<Vec<StoredWorkflow>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM project_workflows WHERE project_id = $1 ORDER BY position, id"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn get(&self, id: WorkflowId) -> Result<Option<StoredWorkflow>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM project_workflows WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// Adds a workflow after the project's others; the first one is the default.
    pub async fn add(&self, id: WorkflowId, project: ProjectId, definition: &str, now: i64) -> Result<StoredWorkflow> {
        self.insert(insert!(), id, project, definition, now).await
    }

    /// The workflow with this id, added when it isn't there: two requests that both
    /// find a new project without a workflow end up with the same one.
    pub async fn add_once(
        &self,
        id: WorkflowId,
        project: ProjectId,
        definition: &str,
        now: i64,
    ) -> Result<StoredWorkflow> {
        self.insert(
            concat!(insert!(), " ON CONFLICT (id) DO NOTHING"),
            id,
            project,
            definition,
            now,
        )
        .await
    }

    async fn insert(
        &self,
        sql: &'static str,
        id: WorkflowId,
        project: ProjectId,
        definition: &str,
        now: i64,
    ) -> Result<StoredWorkflow> {
        sqlx::query(sql)
            .bind(id.to_string())
            .bind(project.to_string())
            .bind(definition)
            .bind(now)
            .execute(self.pool)
            .await?;
        Ok(self.get(id).await?.expect("just added"))
    }

    pub async fn set_definition(&self, id: WorkflowId, definition: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE project_workflows SET definition = $1, updated_at = $2 WHERE id = $3")
            .bind(definition)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Makes `id` the project's default, and no other.
    pub async fn set_default(&self, project: ProjectId, id: WorkflowId) -> Result<()> {
        sqlx::query(
            "UPDATE project_workflows SET is_default = CASE WHEN id = $1 THEN 1 ELSE 0 END WHERE project_id = $2",
        )
        .bind(id.to_string())
        .bind(project.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Puts the project's workflows in this order (ids left out keep theirs, after).
    pub async fn reorder(&self, project: ProjectId, ids: &[WorkflowId]) -> Result<()> {
        for (i, id) in ids.iter().enumerate() {
            sqlx::query("UPDATE project_workflows SET position = $1 WHERE id = $2 AND project_id = $3")
                .bind(i as i64)
                .bind(id.to_string())
                .bind(project.to_string())
                .execute(self.pool)
                .await?;
        }
        Ok(())
    }

    pub async fn delete(&self, id: WorkflowId) -> Result<()> {
        sqlx::query("DELETE FROM project_workflows WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Gives the project's tasks without a workflow of their own this one
    /// (before the default changes, so they stay where they are).
    pub async fn pin_unassigned(&self, project: ProjectId, workflow: WorkflowId) -> Result<()> {
        sqlx::query("UPDATE tasks SET workflow_id = $1 WHERE project_id = $2 AND workflow_id IS NULL")
            .bind(workflow.to_string())
            .bind(project.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Gives the task a workflow of its own (none: the project's default).
    pub async fn assign(&self, task: TaskId, workflow: Option<WorkflowId>, now: i64) -> Result<()> {
        sqlx::query("UPDATE tasks SET workflow_id = $1, updated_at = $2 WHERE id = $3")
            .bind(workflow.map(|w| w.to_string()))
            .bind(now)
            .bind(task.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_first_is_the_default_and_the_default_can_change() {
        for store in crate::testing::stores().await {
            check(&store).await;
        }
    }

    async fn check(store: &crate::Store) {
        let (project, task) = crate::testing::task(store).await;
        let a = store
            .workflows()
            .add(WorkflowId::new(), project, "{}", 1)
            .await
            .unwrap();
        let b = store
            .workflows()
            .add(WorkflowId::new(), project, "{}", 2)
            .await
            .unwrap();
        assert!(a.is_default && !b.is_default);
        // Asked for again, it is the one that is there.
        let again = store.workflows().add_once(a.id, project, "{\"x\":1}", 9).await.unwrap();
        assert_eq!((again.definition.as_str(), again.position), ("{}", 0));
        assert_eq!((a.position, b.position), (0, 1));
        store.workflows().set_default(project, b.id).await.unwrap();
        let all = store.workflows().list(project).await.unwrap();
        assert_eq!(
            all.iter().map(|w| (w.id, w.is_default)).collect::<Vec<_>>(),
            [(a.id, false), (b.id, true)]
        );
        store.workflows().reorder(project, &[b.id, a.id]).await.unwrap();
        let all = store.workflows().list(project).await.unwrap();
        assert_eq!(all[0].id, b.id);
        // A task of a deleted workflow falls back to the default.
        store.workflows().assign(task, Some(a.id), 3).await.unwrap();
        assert_eq!(store.tasks().get(task).await.unwrap().unwrap().workflow_id, Some(a.id));
        store.workflows().delete(a.id).await.unwrap();
        assert_eq!(store.workflows().list(project).await.unwrap().len(), 1);
        assert_eq!(store.tasks().get(task).await.unwrap().unwrap().workflow_id, None);
    }
}
