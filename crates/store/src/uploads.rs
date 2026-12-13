use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{Label, ProjectId, TaskId, UploadId, UserId};

use crate::{Result, StoreError, parse_uuid};

/// A file uploaded to send along with a prompt; its bytes are kept by the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    pub id: UploadId,
    pub project_id: ProjectId,
    pub user_id: UserId,
    pub name: String,
    pub media_type: String,
    pub size: i64,
    pub created_at: i64,
}

macro_rules! columns {
    () => {
        "id, project_id, user_id, name, media_type, size, created_at"
    };
}

fn from_row(row: &AnyRow) -> Result<Upload> {
    Ok(Upload {
        id: UploadId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        user_id: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
        name: row.try_get("name")?,
        media_type: row.try_get("media_type")?,
        size: row.try_get("size")?,
        created_at: row.try_get("created_at")?,
    })
}

pub struct Uploads<'a> {
    pool: &'a AnyPool,
}

impl<'a> Uploads<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, upload: &Upload) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO uploads (",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7)"
        ))
        .bind(upload.id.to_string())
        .bind(upload.project_id.to_string())
        .bind(upload.user_id.to_string())
        .bind(&upload.name)
        .bind(&upload.media_type)
        .bind(upload.size)
        .bind(upload.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: UploadId) -> Result<Option<Upload>> {
        let row = sqlx::query(concat!("SELECT ", columns!(), " FROM uploads WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    pub async fn delete(&self, id: UploadId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM uploads WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Uploads made before `before`, oldest first.
    pub async fn older_than(&self, before: i64) -> Result<Vec<Upload>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM uploads WHERE created_at < $1 ORDER BY created_at"
        ))
        .bind(before)
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

/// A file attached to a task; its bytes are kept by the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskAttachment {
    pub id: UploadId,
    pub task_id: TaskId,
    pub name: String,
    pub media_type: String,
    pub size: i64,
    pub added_by: String,
    pub created_at: i64,
    /// Which models may read it.
    pub label: Label,
}

fn attachment_from_row(row: &AnyRow) -> Result<TaskAttachment> {
    Ok(TaskAttachment {
        id: UploadId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        name: row.try_get("name")?,
        media_type: row.try_get("media_type")?,
        size: row.try_get("size")?,
        added_by: row.try_get("added_by")?,
        created_at: row.try_get("created_at")?,
        label: {
            let label: String = row.try_get("label")?;
            Label::parse(&label).ok_or_else(|| StoreError::Corrupt(format!("file label {label}")))?
        },
    })
}

macro_rules! attachment_columns {
    () => {
        "id, task_id, name, media_type, size, added_by, created_at, label"
    };
}

pub struct TaskAttachments<'a> {
    pool: &'a AnyPool,
}

impl<'a> TaskAttachments<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, a: &TaskAttachment) -> Result<()> {
        sqlx::query(concat!(
            "INSERT INTO task_attachments (",
            attachment_columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"
        ))
        .bind(a.id.to_string())
        .bind(a.task_id.to_string())
        .bind(&a.name)
        .bind(&a.media_type)
        .bind(a.size)
        .bind(&a.added_by)
        .bind(a.created_at)
        .bind(a.label.as_str())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_label(&self, id: UploadId, label: Label) -> Result<bool> {
        let done = sqlx::query("UPDATE task_attachments SET label = $1 WHERE id = $2")
            .bind(label.as_str())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn get(&self, id: UploadId) -> Result<Option<TaskAttachment>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            attachment_columns!(),
            " FROM task_attachments WHERE id = $1"
        ))
        .bind(id.to_string())
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(attachment_from_row).transpose()
    }

    /// The task's attachments, oldest first.
    pub async fn list_for_task(&self, task: TaskId) -> Result<Vec<TaskAttachment>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            attachment_columns!(),
            " FROM task_attachments WHERE task_id = $1 ORDER BY created_at, id"
        ))
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(attachment_from_row).collect()
    }

    pub async fn delete(&self, id: UploadId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM task_attachments WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::{Project, Username, now_unix};

    use super::*;
    use crate::testing;

    #[tokio::test]
    async fn create_get_expire_delete() {
        let store = testing::store().await;
        let owner = store
            .users()
            .create(&Username::parse("ann").unwrap(), "h", false)
            .await
            .unwrap();
        let project = Project {
            id: ProjectId::new(),
            owner_id: owner.id,
            name: "p".into(),
            path: "/p".into(),
            git_dir: "/p/.git".into(),
            bare: false,
            default_branch: "main".into(),
            created_at: 1,
        };
        store.projects().create(&project).await.unwrap();
        let upload = Upload {
            id: UploadId::new(),
            project_id: project.id,
            user_id: owner.id,
            name: "shot.png".into(),
            media_type: "image/png".into(),
            size: 12,
            created_at: now_unix() - 100,
        };
        let uploads = store.uploads();
        uploads.create(&upload).await.unwrap();
        assert_eq!(uploads.get(upload.id).await.unwrap(), Some(upload.clone()));
        assert!(uploads.older_than(now_unix() - 200).await.unwrap().is_empty());
        assert_eq!(uploads.older_than(now_unix()).await.unwrap(), vec![upload.clone()]);
        assert!(uploads.delete(upload.id).await.unwrap());
        assert_eq!(uploads.get(upload.id).await.unwrap(), None);
    }
}
