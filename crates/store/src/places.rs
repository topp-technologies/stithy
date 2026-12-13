use sqlx::{AnyPool, Row};
use stithy_core::{ProjectId, TaskId, UserId, WorkflowId};

use crate::{Result, parse_uuid, task_workflow_sql, workflow_filter};

/// When a task entered a place (a state, or `state:stage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceEntry {
    pub task_id: TaskId,
    pub place: String,
    pub entered_at: i64,
}

/// Where tasks have been, and since when.
pub struct Places<'a> {
    pool: &'a AnyPool,
}

impl<'a> Places<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn add(&self, project: ProjectId, entry: &PlaceEntry) -> Result<()> {
        // The workflow it is in, as the task is now.
        let sql = format!(
            "INSERT INTO task_places (task_id, project_id, place, entered_at, workflow_id, seq) VALUES ($1, $2, $3, $4, {}, \
             (SELECT COALESCE(MAX(seq), 0) + 1 FROM task_places WHERE task_id = $1))",
            task_workflow_sql("$1", "$2")
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(entry.task_id.to_string())
            .bind(project.to_string())
            .bind(&entry.place)
            .bind(entry.entered_at)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Whether the task has any entry yet.
    pub async fn known(&self, task: TaskId) -> Result<bool> {
        Ok(sqlx::query("SELECT 1 FROM task_places WHERE task_id = $1 LIMIT 1")
            .bind(task.to_string())
            .fetch_optional(self.pool)
            .await?
            .is_some())
    }

    /// The task's entries in time order.
    pub async fn for_task(&self, task: TaskId) -> Result<Vec<PlaceEntry>> {
        sqlx::query("SELECT task_id, place, entered_at FROM task_places WHERE task_id = $1 ORDER BY entered_at, seq")
            .bind(task.to_string())
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(|row| {
                Ok(PlaceEntry {
                    task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
                    place: row.try_get("place")?,
                    entered_at: row.try_get("entered_at")?,
                })
            })
            .collect()
    }

    /// When `user` last looked at the task.
    pub async fn last_seen(&self, user: UserId, task: TaskId) -> Result<Option<i64>> {
        Ok(
            sqlx::query("SELECT seen_at FROM task_views WHERE user_id = $1 AND task_id = $2")
                .bind(user.to_string())
                .bind(task.to_string())
                .fetch_optional(self.pool)
                .await?
                .map(|row| row.try_get("seen_at"))
                .transpose()?,
        )
    }

    /// Notes that `user` looked at the task at `at`.
    pub async fn set_seen(&self, user: UserId, task: TaskId, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO task_views (user_id, task_id, seen_at) VALUES ($1, $2, $3) \
             ON CONFLICT (user_id, task_id) DO UPDATE SET seen_at = excluded.seen_at",
        )
        .bind(user.to_string())
        .bind(task.to_string())
        .bind(at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// The project's entries since `since`, per task in time order.
    pub async fn for_project(
        &self,
        project: ProjectId,
        workflow: Option<WorkflowId>,
        since: i64,
    ) -> Result<Vec<PlaceEntry>> {
        let sql = format!(
            "SELECT task_id, place, entered_at FROM task_places WHERE project_id = $1 AND entered_at >= $2{} \
             ORDER BY task_id, entered_at, seq",
            workflow_filter(workflow, "$3")
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(project.to_string())
            .bind(since);
        if let Some(w) = workflow {
            query = query.bind(w.to_string());
        }
        query
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(|row| {
                Ok(PlaceEntry {
                    task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
                    place: row.try_get("place")?,
                    entered_at: row.try_get("entered_at")?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{stores, task};

    #[tokio::test]
    async fn entries_are_kept_per_task_in_order() {
        for store in stores().await {
            let (project, task) = task(&store).await;
            assert!(!store.places().known(task).await.unwrap());
            for (place, at) in [("review", 20), ("backlog", 10)] {
                let entry = PlaceEntry {
                    task_id: task,
                    place: place.into(),
                    entered_at: at,
                };
                store.places().add(project, &entry).await.unwrap();
            }
            assert!(store.places().known(task).await.unwrap());
            let entries = store.places().for_project(project, None, 0).await.unwrap();
            assert_eq!(
                entries.iter().map(|e| e.place.as_str()).collect::<Vec<_>>(),
                ["backlog", "review"]
            );
            assert_eq!(store.places().for_project(project, None, 15).await.unwrap().len(), 1);
            assert_eq!(store.places().for_task(task).await.unwrap().len(), 2);

            // Moves within one second come back in the order they were made.
            for place in ["in_progress", "review", "in_progress", "review"] {
                let entry = PlaceEntry {
                    task_id: task,
                    place: place.into(),
                    entered_at: 30,
                };
                store.places().add(project, &entry).await.unwrap();
            }
            let order: Vec<String> = store
                .places()
                .for_task(task)
                .await
                .unwrap()
                .into_iter()
                .map(|e| e.place)
                .collect();
            assert_eq!(order[2..], ["in_progress", "review", "in_progress", "review"]);
        }
    }

    #[tokio::test]
    async fn last_seen_is_per_user_and_replaced() {
        for store in stores().await {
            let (project, task) = task(&store).await;
            let user = store.projects().get(project).await.unwrap().unwrap().owner_id;
            assert_eq!(store.places().last_seen(user, task).await.unwrap(), None);
            store.places().set_seen(user, task, 10).await.unwrap();
            store.places().set_seen(user, task, 30).await.unwrap();
            assert_eq!(store.places().last_seen(user, task).await.unwrap(), Some(30));
        }
    }
}
