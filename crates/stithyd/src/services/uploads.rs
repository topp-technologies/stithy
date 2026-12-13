//! Files uploaded in the web UI to send along with a prompt. The daemon keeps
//! them in its data directory until they are sent (then they move to the
//! agent's account) or expire.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use stithy_core::{
    MAX_ATTACHMENT_BYTES, Project, ProjectId, Task, TaskEvent, TaskEventId, TaskEventKind, TaskId, UploadId, User,
    now_unix,
};
use stithy_store::{Store, TaskAttachment, Upload};
use ts_rs::TS;

use super::{Attachment, ServiceError, ServiceResult};

/// Files per prompt.
pub const MAX_ATTACHMENTS: usize = 10;

/// Files per task.
const MAX_TASK_FILES: usize = 50;

/// Uploads not sent within this time are removed.
const UPLOAD_TTL_SECS: i64 = 24 * 3600;

/// An upload as the web UI sees it.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(rename = "Upload")]
pub struct UploadView {
    pub id: UploadId,
    pub name: String,
    pub media_type: String,
    pub size: i64,
}

impl From<&Upload> for UploadView {
    fn from(u: &Upload) -> Self {
        Self {
            id: u.id,
            name: u.name.clone(),
            media_type: u.media_type.clone(),
            size: u.size,
        }
    }
}

/// A task's file as the web UI sees it.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(rename = "TaskFile")]
pub struct TaskFileView {
    pub id: UploadId,
    pub name: String,
    pub media_type: String,
    pub size: i64,
    pub added_by: String,
    pub created_at: i64,
    /// Which models may read it.
    pub label: stithy_core::Label,
}

impl From<&TaskAttachment> for TaskFileView {
    fn from(a: &TaskAttachment) -> Self {
        Self {
            id: a.id,
            name: a.name.clone(),
            media_type: a.media_type.clone(),
            size: a.size,
            added_by: a.added_by.clone(),
            created_at: a.created_at,
            label: a.label,
        }
    }
}

/// Uploads for prompts, and the files attached to tasks.
#[derive(Clone)]
pub struct UploadService {
    store: Store,
    dir: PathBuf,
    task_dir: PathBuf,
}

/// The name an attachment gets in the agent's directory: unique, still
/// ending in the file's own name.
fn agent_name(id: UploadId, name: &str) -> String {
    let tag = id.0.simple().to_string();
    format!("{}-{name}", &tag[tag.len() - 8..])
}

/// A file name without paths or odd characters, keeping the extension:
/// `My Screenshot (2).PNG` becomes `My-Screenshot-2-.PNG`.
pub fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut out = String::new();
    for c in base.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    // Keep the end, where the extension is.
    let chars: Vec<char> = out.chars().collect();
    let out: String = chars[chars.len().saturating_sub(76)..].iter().collect();
    let out = out.trim_start_matches('-');
    // Not hidden, and not only an extension.
    if out.is_empty() || out.starts_with('.') {
        format!("file{out}")
    } else {
        out.to_owned()
    }
}

/// `type/subtype` as the browser sent it, or a generic type.
fn clean_media_type(media_type: &str) -> String {
    let essence = media_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ok = essence.len() <= 100
        && essence.split_once('/').is_some_and(|(t, s)| {
            !t.is_empty()
                && !s.is_empty()
                && essence
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/.+-_".contains(c))
        });
    if ok { essence } else { "application/octet-stream".into() }
}

impl UploadService {
    /// Keeps uploads in `<data_dir>/uploads` and task files in `<data_dir>/task-files`.
    pub fn new(store: Store, data_dir: &Path) -> anyhow::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let (dir, task_dir) = (data_dir.join("uploads"), data_dir.join("task-files"));
        for d in [&dir, &task_dir] {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(d)?;
        }
        Ok(Self { store, dir, task_dir })
    }

    fn path(&self, id: UploadId) -> PathBuf {
        self.dir.join(id.0.simple().to_string())
    }

    fn task_path(&self, id: UploadId) -> PathBuf {
        self.task_dir.join(id.0.simple().to_string())
    }

    pub async fn save(
        &self,
        project: &Project,
        user: &User,
        name: &str,
        media_type: &str,
        data: &[u8],
    ) -> ServiceResult<UploadView> {
        if data.is_empty() {
            return Err(ServiceError::Invalid("the file is empty".into()));
        }
        if data.len() as u64 > MAX_ATTACHMENT_BYTES {
            return Err(ServiceError::Invalid(format!(
                "files can be at most {} MB",
                MAX_ATTACHMENT_BYTES / (1024 * 1024)
            )));
        }
        let upload = Upload {
            id: UploadId::new(),
            project_id: project.id,
            user_id: user.id,
            name: clean_name(name),
            media_type: clean_media_type(media_type),
            size: data.len() as i64,
            created_at: now_unix(),
        };
        let path = self.path(upload.id);
        let bytes = data.to_vec();
        tokio::task::spawn_blocking(move || write_private(&path, &bytes))
            .await
            .map_err(|e| ServiceError::Internal(e.into()))??;
        self.store.uploads().create(&upload).await?;
        Ok(UploadView::from(&upload))
    }

    /// One of the user's uploads.
    async fn owned(&self, user: &User, id: UploadId) -> ServiceResult<Upload> {
        match self.store.uploads().get(id).await? {
            Some(upload) if upload.user_id == user.id => Ok(upload),
            _ => Err(ServiceError::NotFound),
        }
    }

    /// The user's uploads for a prompt in the project, read as attachments.
    pub async fn attachments(
        &self,
        user: &User,
        project: ProjectId,
        ids: &[UploadId],
    ) -> ServiceResult<Vec<Attachment>> {
        if ids.len() > MAX_ATTACHMENTS {
            return Err(ServiceError::Invalid(format!(
                "at most {MAX_ATTACHMENTS} files per prompt"
            )));
        }
        let mut out = Vec::with_capacity(ids.len());
        for &id in ids {
            let upload = self.owned(user, id).await?;
            if upload.project_id != project {
                return Err(ServiceError::NotFound);
            }
            let data = tokio::fs::read(self.path(id))
                .await
                .map_err(|_| ServiceError::Invalid(format!("{} is gone; attach it again", upload.name)))?;
            out.push(Attachment {
                name: agent_name(upload.id, &upload.name),
                data,
                label: stithy_core::Label::Internal,
            });
        }
        Ok(out)
    }

    /// Removes one of the user's uploads.
    pub async fn remove(&self, user: &User, id: UploadId) -> ServiceResult<()> {
        let upload = self.owned(user, id).await?;
        self.delete(&upload).await
    }

    /// Removes uploads that were sent.
    pub async fn sent(&self, user: &User, ids: &[UploadId]) {
        for &id in ids {
            if let Err(e) = self.remove(user, id).await {
                tracing::warn!(upload = %id, error = %e, "removing a sent upload failed");
            }
        }
    }

    async fn delete(&self, upload: &Upload) -> ServiceResult<()> {
        self.store.uploads().delete(upload.id).await?;
        match tokio::fs::remove_file(self.path(upload.id)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ServiceError::Internal(e.into())),
            _ => Ok(()),
        }
    }

    /// Moves the user's uploads onto the task.
    pub async fn attach_to_task(
        &self,
        user: &User,
        task: &Task,
        ids: &[UploadId],
        label: stithy_core::Label,
        actor: &str,
    ) -> ServiceResult<Vec<TaskFileView>> {
        let existing = self.store.task_attachments().list_for_task(task.id).await?.len();
        if existing + ids.len() > MAX_TASK_FILES {
            return Err(ServiceError::Invalid(format!(
                "a task can have at most {MAX_TASK_FILES} files"
            )));
        }
        let mut added = Vec::with_capacity(ids.len());
        for &id in ids {
            let upload = self.owned(user, id).await?;
            if upload.project_id != task.project_id {
                return Err(ServiceError::NotFound);
            }
            let file = TaskAttachment {
                id: UploadId::new(),
                task_id: task.id,
                name: upload.name.clone(),
                media_type: upload.media_type.clone(),
                size: upload.size,
                added_by: actor.to_owned(),
                created_at: now_unix(),
                label,
            };
            tokio::fs::rename(self.path(id), self.task_path(file.id))
                .await
                .map_err(|_| ServiceError::Invalid(format!("{} is gone; attach it again", upload.name)))?;
            self.store.task_attachments().create(&file).await?;
            self.store.uploads().delete(id).await?;
            added.push(TaskFileView::from(&file));
        }
        // In the task's timeline, like a note or a label change.
        if !added.is_empty() {
            let names: Vec<&str> = added.iter().map(|f| f.name.as_str()).collect();
            self.store
                .tasks()
                .add_event(&TaskEvent {
                    id: TaskEventId::new(),
                    task_id: task.id,
                    kind: TaskEventKind::Edited,
                    message: format!("Attached {}", names.join(", ")),
                    actor: actor.to_owned(),
                    session_id: None,
                    created_at: now_unix(),
                })
                .await?;
        }
        Ok(added)
    }

    pub async fn task_files(&self, task: TaskId) -> ServiceResult<Vec<TaskFileView>> {
        let files = self.store.task_attachments().list_for_task(task).await?;
        Ok(files.iter().map(TaskFileView::from).collect())
    }

    async fn task_file_record(&self, task: TaskId, id: UploadId) -> ServiceResult<TaskAttachment> {
        match self.store.task_attachments().get(id).await? {
            Some(file) if file.task_id == task => Ok(file),
            _ => Err(ServiceError::NotFound),
        }
    }

    /// One of the task's files and its bytes.
    pub async fn task_file(&self, task: TaskId, id: UploadId) -> ServiceResult<(TaskFileView, Vec<u8>)> {
        let file = self.task_file_record(task, id).await?;
        let data = tokio::fs::read(self.task_path(id))
            .await
            .map_err(|_| ServiceError::NotFound)?;
        Ok((TaskFileView::from(&file), data))
    }

    /// Which models may read one of the task's files.
    pub async fn label_task_file(&self, task: TaskId, id: UploadId, label: stithy_core::Label) -> ServiceResult<()> {
        let file = self.task_file_record(task, id).await?;
        self.store.task_attachments().set_label(file.id, label).await?;
        Ok(())
    }

    pub async fn remove_task_file(&self, task: TaskId, id: UploadId) -> ServiceResult<()> {
        let file = self.task_file_record(task, id).await?;
        self.store.task_attachments().delete(file.id).await?;
        match tokio::fs::remove_file(self.task_path(id)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ServiceError::Internal(e.into())),
            _ => Ok(()),
        }
    }

    /// The task's files, to send along with a prompt.
    pub async fn task_attachments(&self, task: TaskId) -> ServiceResult<Vec<Attachment>> {
        let mut out = Vec::new();
        for file in self.store.task_attachments().list_for_task(task).await? {
            match tokio::fs::read(self.task_path(file.id)).await {
                Ok(data) => out.push(Attachment {
                    name: agent_name(file.id, &file.name),
                    data,
                    label: file.label,
                }),
                Err(e) => tracing::warn!(file = %file.id, error = %e, "a task file is missing"),
            }
        }
        Ok(out)
    }

    /// Removes uploads that were never sent, and files without a record
    /// (e.g. of deleted tasks).
    pub async fn sweep(&self) -> ServiceResult<()> {
        let cutoff = now_unix() - UPLOAD_TTL_SECS;
        for upload in self.store.uploads().older_than(cutoff).await? {
            self.delete(&upload).await?;
        }
        for (dir, tasks) in [(&self.dir, false), (&self.task_dir, true)] {
            let mut entries = tokio::fs::read_dir(dir)
                .await
                .map_err(|e| ServiceError::Internal(e.into()))?;
            while let Ok(Some(entry)) = entries.next_entry().await {
                let Some(id) = entry.file_name().to_str().and_then(|n| n.parse::<UploadId>().ok()) else {
                    continue;
                };
                let known = if tasks {
                    self.store.task_attachments().get(id).await?.is_some()
                } else {
                    self.store.uploads().get(id).await?.is_some()
                };
                if !known && older_than(&entry.path(), 3600) {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
        Ok(())
    }

    pub fn spawn_sweeper(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3600));
            loop {
                tick.tick().await;
                if let Err(e) = this.sweep().await {
                    tracing::warn!(error = %e, "removing old uploads failed");
                }
            }
        });
    }
}

fn older_than(path: &Path, secs: u64) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() > secs)
}

fn write_private(path: &Path, data: &[u8]) -> ServiceResult<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| ServiceError::Internal(e.into()))?;
    file.write_all(data).map_err(|e| ServiceError::Internal(e.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(clean_name("My Screenshot (2).PNG"), "My-Screenshot-2-.PNG");
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("C:\\Users\\a\\doc.pdf"), "doc.pdf");
        assert_eq!(clean_name(".hidden"), "file.hidden");
        assert_eq!(clean_name("日本.png"), "file.png");
        assert_eq!(clean_name(""), "file");
        let long = format!("{}.png", "a".repeat(200));
        assert_eq!(clean_name(&long).len(), 76);
        assert!(clean_name(&long).ends_with(".png"));
    }

    #[test]
    fn media_types() {
        assert_eq!(clean_media_type("image/png"), "image/png");
        assert_eq!(clean_media_type("Text/Plain; charset=utf-8"), "text/plain");
        assert_eq!(clean_media_type("text/html\r\nx: y"), "application/octet-stream");
        assert_eq!(clean_media_type(""), "application/octet-stream");
    }
}
