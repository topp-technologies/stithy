use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{OutputId, OutputKind, SessionId, TaskId, TaskOutput};

use crate::{Result, StoreError, insert_numbered, parse_uuid};

/// Agents' outputs on tasks: logs, pictures, files.
pub struct Outputs<'a> {
    pool: &'a AnyPool,
}

macro_rules! columns {
    () => {
        "id, task_id, name, version, kind, media_type, file_name, size, author, session_id, created_at"
    };
}

fn from_row(row: &AnyRow) -> Result<TaskOutput> {
    let kind: String = row.try_get("kind")?;
    Ok(TaskOutput {
        id: OutputId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        name: row.try_get("name")?,
        version: row.try_get("version")?,
        kind: OutputKind::parse(&kind).ok_or_else(|| StoreError::Corrupt(format!("unknown output kind {kind}")))?,
        media_type: row.try_get("media_type")?,
        file_name: row.try_get("file_name")?,
        size: row.try_get("size")?,
        author: row.try_get("author")?,
        session_id: row
            .try_get::<Option<String>, _>("session_id")?
            .map(|s| parse_uuid(&s).map(SessionId))
            .transpose()?,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> Outputs<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Adds `output` as the next version of its name; `data` is its text, or
    /// base64 for binary kinds. Returns it with its version.
    pub async fn add(&self, output: &TaskOutput, data: &str) -> Result<TaskOutput> {
        insert_numbered(|| {
            sqlx::query(
                "INSERT INTO task_outputs (id, task_id, name, version, kind, media_type, file_name, size, data, \
                 author, session_id, created_at) VALUES ($1, $2, $3, (SELECT COALESCE(MAX(version), 0) + 1 FROM \
                 task_outputs WHERE task_id = $2 AND name = $3), $4, $5, $6, $7, $8, $9, $10, $11) \
                 ON CONFLICT (task_id, name, version) DO NOTHING",
            )
            .bind(output.id.to_string())
            .bind(output.task_id.to_string())
            .bind(&output.name)
            .bind(output.kind.as_str())
            .bind(&output.media_type)
            .bind(&output.file_name)
            .bind(output.size)
            .bind(data)
            .bind(&output.author)
            .bind(output.session_id.map(|id| id.to_string()))
            .bind(output.created_at)
            .execute(self.pool)
        })
        .await?;
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM task_outputs WHERE id = $1"))
            .bind(output.id.to_string())
            .fetch_one(self.pool)
            .await?;
        from_row(&row)
    }

    /// Every version of the task's outputs, oldest first (ids are time-ordered,
    /// within a second too), without their data.
    pub async fn list(&self, task: TaskId) -> Result<Vec<TaskOutput>> {
        sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM task_outputs WHERE task_id = $1 ORDER BY created_at, id"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(from_row)
        .collect()
    }

    /// One output of the task with its data.
    pub async fn get(&self, task: TaskId, id: OutputId) -> Result<Option<(TaskOutput, String)>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            ", data FROM task_outputs WHERE task_id = $1 AND id = $2"
        ))
        .bind(task.to_string())
        .bind(id.to_string())
        .fetch_optional(self.pool)
        .await?;
        row.map(|row| Ok((from_row(&row)?, row.try_get("data")?))).transpose()
    }
}

impl Outputs<'_> {
    /// Deletes one version; whether there was one.
    pub async fn delete(&self, task: TaskId, id: OutputId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM task_outputs WHERE task_id = $1 AND id = $2")
            .bind(task.to_string())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{stores, task};

    #[tokio::test]
    async fn outputs_are_versioned_by_name() {
        for store in stores().await {
            let (_, task) = task(&store).await;
            let output = |name: &str, at: i64| TaskOutput {
                id: OutputId::new(),
                task_id: task,
                name: name.into(),
                version: 0,
                kind: OutputKind::Log,
                media_type: "text/plain".into(),
                file_name: format!("{name}.txt"),
                size: 2,
                author: "agent:#1".into(),
                session_id: None,
                created_at: at,
            };
            let first = store.outputs().add(&output("tests", 10), "ok").await.unwrap();
            let second = store.outputs().add(&output("tests", 20), "no").await.unwrap();
            store.outputs().add(&output("shot", 15), "x").await.unwrap();
            assert_eq!((first.version, second.version), (1, 2));
            let names: Vec<_> = store
                .outputs()
                .list(task)
                .await
                .unwrap()
                .into_iter()
                .map(|o| format!("{} v{}", o.name, o.version))
                .collect();
            assert_eq!(names, ["tests v1", "shot v1", "tests v2"]);
            let (got, data) = store.outputs().get(task, second.id).await.unwrap().unwrap();
            assert_eq!((got, data.as_str()), (second.clone(), "no"));
            assert!(store.outputs().delete(task, second.id).await.unwrap());
            assert!(!store.outputs().delete(task, second.id).await.unwrap());
            assert_eq!(store.outputs().list(task).await.unwrap().len(), 2);
        }
    }
}
