use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{
    DocumentId, ProjectId, Question, SessionId, Task, TaskDocument, TaskEvent, TaskEventId, TaskEventKind, TaskId,
    TaskQuestion, UserId, WorkflowId, WorktreeId,
};

use crate::{Links, Result, StoreError, insert_numbered, parse_uuid};

pub struct Tasks<'a> {
    pool: &'a AnyPool,
}

macro_rules! task_columns {
    () => {
        "id, project_id, number, title, description, state, state_entered_at, position, worktree_id, source, \
         external_ref, created_at, updated_at, branch, labels, question, stage, workflow_id, assignee_id, parent_id"
    };
}

fn task_from_row(row: &AnyRow) -> Result<Task> {
    Ok(Task {
        id: TaskId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        number: row.try_get("number")?,
        title: row.try_get("title")?,
        description: row.try_get("description")?,
        labels: serde_json::from_str(&row.try_get::<String, _>("labels")?)
            .map_err(|e| StoreError::Corrupt(format!("task labels: {e}")))?,
        workflow_id: row
            .try_get::<Option<String>, _>("workflow_id")?
            .map(|w| parse_uuid(&w).map(WorkflowId))
            .transpose()?,
        assignee_id: row
            .try_get::<Option<String>, _>("assignee_id")?
            .map(|u| parse_uuid(&u).map(UserId))
            .transpose()?,
        parent_id: row
            .try_get::<Option<String>, _>("parent_id")?
            .map(|t| parse_uuid(&t).map(TaskId))
            .transpose()?,
        state: row.try_get("state")?,
        state_entered_at: row.try_get("state_entered_at")?,
        stage: row.try_get("stage")?,
        position: row.try_get("position")?,
        worktree_id: row
            .try_get::<Option<String>, _>("worktree_id")?
            .map(|w| parse_uuid(&w).map(WorktreeId))
            .transpose()?,
        branch: row.try_get("branch")?,
        source: row.try_get("source")?,
        external_ref: row.try_get("external_ref")?,
        question: row
            .try_get::<Option<String>, _>("question")?
            .map(|q| question_from_json(&q)),
        // Filled in by the queries that return tasks.
        links: Vec::new(),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// The stored questions; a single question (as stored before sets) or plain
/// text is a set of one.
fn question_from_json(stored: &str) -> TaskQuestion {
    #[derive(serde::Deserialize)]
    struct One {
        #[serde(flatten)]
        question: Question,
        #[serde(default)]
        session_id: Option<SessionId>,
    }
    if let Ok(set) = serde_json::from_str::<TaskQuestion>(stored) {
        return set;
    }
    if let Ok(one) = serde_json::from_str::<One>(stored) {
        return TaskQuestion {
            questions: vec![one.question],
            session_id: one.session_id,
        };
    }
    TaskQuestion::new(vec![Question {
        question: stored.to_owned(),
        header: None,
        description: None,
        options: Vec::new(),
        recommended: None,
        multi_select: false,
    }])
}

fn labels_json(labels: &[String]) -> String {
    serde_json::to_string(labels).expect("strings serialize")
}

fn document_from_row(row: &AnyRow) -> Result<TaskDocument> {
    Ok(TaskDocument {
        id: DocumentId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        name: row.try_get("name")?,
        version: row.try_get("version")?,
        content: row.try_get("content")?,
        author: row.try_get("author")?,
        created_at: row.try_get("created_at")?,
    })
}

/// A task event with where it happened, for activity across projects.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
pub struct ProjectEvent {
    #[serde(flatten)]
    pub event: TaskEvent,
    pub project_id: ProjectId,
    pub task_number: i64,
    pub task_title: String,
}

fn event_from_row(row: &AnyRow) -> Result<TaskEvent> {
    let kind: String = row.try_get("kind")?;
    Ok(TaskEvent {
        id: TaskEventId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        kind: TaskEventKind::parse(&kind).ok_or_else(|| StoreError::Corrupt(format!("event kind {kind:?}")))?,
        message: row.try_get("message")?,
        actor: row.try_get("actor")?,
        session_id: row
            .try_get::<Option<String>, _>("session_id")?
            .map(|s| parse_uuid(&s).map(SessionId))
            .transpose()?,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> Tasks<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Inserts the task with the next per-project number, last in the project's order (the
    /// backlog's order runs across workflows, whose first columns differ).
    pub async fn create(&self, t: &Task) -> Result<Task> {
        insert_numbered(|| {
            sqlx::query(
                "INSERT INTO tasks (id, project_id, number, title, description, state, state_entered_at, position, \
                 worktree_id, source, external_ref, created_at, updated_at, branch, labels, stage, workflow_id) \
                 VALUES ($1, $2, (SELECT COALESCE(MAX(number), 0) + 1 FROM tasks WHERE project_id = $2), $3, $4, $5, \
                 $6, (SELECT COALESCE(MAX(position), 0.0) + 1.0 FROM tasks WHERE project_id = $2), \
                 $7, $8, $9, $10, $11, $12, $13, $14, $15) ON CONFLICT (project_id, number) DO NOTHING",
            )
            .bind(t.id.to_string())
            .bind(t.project_id.to_string())
            .bind(&t.title)
            .bind(&t.description)
            .bind(&t.state)
            .bind(t.state_entered_at)
            .bind(t.worktree_id.map(|w| w.to_string()))
            .bind(&t.source)
            .bind(t.external_ref.clone())
            .bind(t.created_at)
            .bind(t.updated_at)
            .bind(t.branch.clone())
            .bind(labels_json(&t.labels))
            .bind(t.stage.clone())
            .bind(t.workflow_id.map(|w| w.to_string()))
            .execute(self.pool)
        })
        .await?;
        self.get(t.id)
            .await?
            .ok_or_else(|| StoreError::Corrupt("inserted task vanished".into()))
    }

    pub async fn get(&self, id: TaskId) -> Result<Option<Task>> {
        let row = sqlx::query(concat!("SELECT ", task_columns!(), " FROM tasks WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        let Some(mut task) = row.as_ref().map(task_from_row).transpose()? else {
            return Ok(None);
        };
        task.links = Links::new(self.pool).list_for_task(id).await?;
        Ok(Some(task))
    }

    pub async fn list_for_project(&self, project: ProjectId) -> Result<Vec<Task>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks WHERE project_id = $1 ORDER BY position, number"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        let mut links = Links::new(self.pool).list_for_project(project).await?;
        rows.iter()
            .map(|row| {
                let mut task = task_from_row(row)?;
                task.links = links.remove(&task.id).unwrap_or_default();
                Ok(task)
            })
            .collect()
    }

    /// The tasks split off `parent`, by number.
    pub async fn sub_tasks(&self, parent: TaskId) -> Result<Vec<Task>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            task_columns!(),
            " FROM tasks WHERE parent_id = $1 ORDER BY number"
        ))
        .bind(parent.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(task_from_row).collect()
    }

    /// Makes the task a sub-task of `parent`.
    pub async fn set_parent(&self, id: TaskId, parent: TaskId) -> Result<()> {
        sqlx::query("UPDATE tasks SET parent_id = $1 WHERE id = $2")
            .bind(parent.to_string())
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Sets the external reference of an imported task.
    pub async fn set_import(&self, id: TaskId, source: &str, external_ref: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE tasks SET source = $1, external_ref = $2, updated_at = $3 WHERE id = $4")
            .bind(source)
            .bind(external_ref)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Sets (or with `None` clears) what one of the task's agents asks the user.
    pub async fn set_question(&self, id: TaskId, question: Option<&TaskQuestion>, now: i64) -> Result<()> {
        let json = question.map(|q| serde_json::to_string(q).expect("questions serialize"));
        sqlx::query("UPDATE tasks SET question = $1, updated_at = $2 WHERE id = $3")
            .bind(json)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn update_text(&self, id: TaskId, title: &str, description: &str, now: i64) -> Result<()> {
        sqlx::query("UPDATE tasks SET title = $1, description = $2, updated_at = $3 WHERE id = $4")
            .bind(title)
            .bind(description)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Assigns the task to `user`, or to nobody.
    pub async fn set_assignee(&self, id: TaskId, user: Option<UserId>, now: i64) -> Result<()> {
        sqlx::query("UPDATE tasks SET assignee_id = $1, updated_at = $2 WHERE id = $3")
            .bind(user.map(|u| u.to_string()))
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Takes the project's tasks away from `user` (who left it); the tasks
    /// that were theirs.
    pub async fn clear_assignee(&self, project: ProjectId, user: UserId, now: i64) -> Result<Vec<TaskId>> {
        let rows = sqlx::query("SELECT id FROM tasks WHERE project_id = $1 AND assignee_id = $2")
            .bind(project.to_string())
            .bind(user.to_string())
            .fetch_all(self.pool)
            .await?;
        let ids = rows
            .iter()
            .map(|r| Ok(TaskId(parse_uuid(&r.try_get::<String, _>("id")?)?)))
            .collect::<Result<Vec<_>>>()?;
        for id in &ids {
            self.set_assignee(*id, None, now).await?;
        }
        Ok(ids)
    }

    pub async fn set_labels(&self, id: TaskId, labels: &[String], now: i64) -> Result<()> {
        sqlx::query("UPDATE tasks SET labels = $1, updated_at = $2 WHERE id = $3")
            .bind(labels_json(labels))
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Moves the task to `state`; `position` None puts it last in the project's order.
    /// Entering another state puts it in `stage` (its first, if it has stages);
    /// within its state the stage stays.
    pub async fn set_state(
        &self,
        id: TaskId,
        state: &str,
        stage: Option<&str>,
        position: Option<f64>,
        now: i64,
    ) -> Result<()> {
        let position = match position {
            Some(p) => p,
            None => {
                let row = sqlx::query(
                    "SELECT COALESCE(MAX(t.position), 0.0) + 1.0 AS p FROM tasks t \
                     WHERE t.project_id = (SELECT project_id FROM tasks WHERE id = $1)",
                )
                .bind(id.to_string())
                .fetch_one(self.pool)
                .await?;
                row.try_get("p")?
            }
        };
        sqlx::query(
            "UPDATE tasks SET state_entered_at = CASE WHEN state = $1 THEN state_entered_at ELSE $3 END, \
             stage_entered_at = CASE WHEN state = $1 THEN stage_entered_at ELSE $3 END, \
             stage = CASE WHEN state = $1 THEN stage ELSE $5 END, \
             state = $1, position = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(state)
        .bind(position)
        .bind(now)
        .bind(id.to_string())
        .bind(stage)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Moves the task to another stage of its state.
    pub async fn set_stage(&self, id: TaskId, stage: Option<&str>, now: i64) -> Result<()> {
        sqlx::query(
            "UPDATE tasks SET stage_entered_at = CASE WHEN stage = $1 THEN stage_entered_at ELSE $2 END, \
             stage = $1, updated_at = $2 WHERE id = $3",
        )
        .bind(stage)
        .bind(now)
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_worktree(
        &self,
        id: TaskId,
        worktree: Option<WorktreeId>,
        branch: Option<&str>,
        now: i64,
    ) -> Result<()> {
        sqlx::query("UPDATE tasks SET worktree_id = $1, branch = $2, updated_at = $3 WHERE id = $4")
            .bind(worktree.map(|w| w.to_string()))
            .bind(branch)
            .bind(now)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: TaskId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM tasks WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    // --- documents ---

    /// Stores `content` as the next version of document `name`.
    pub async fn add_document(&self, doc: &TaskDocument) -> Result<TaskDocument> {
        insert_numbered(|| {
            sqlx::query(
                "INSERT INTO task_documents (id, task_id, name, version, content, author, created_at) \
                 VALUES ($1, $2, $3, (SELECT COALESCE(MAX(version), 0) + 1 FROM task_documents \
                 WHERE task_id = $2 AND name = $3), $4, $5, $6) ON CONFLICT (task_id, name, version) DO NOTHING",
            )
            .bind(doc.id.to_string())
            .bind(doc.task_id.to_string())
            .bind(&doc.name)
            .bind(&doc.content)
            .bind(&doc.author)
            .bind(doc.created_at)
            .execute(self.pool)
        })
        .await?;
        let row = sqlx::query("SELECT * FROM task_documents WHERE id = $1")
            .bind(doc.id.to_string())
            .fetch_one(self.pool)
            .await?;
        document_from_row(&row)
    }

    pub async fn latest_document(&self, task: TaskId, name: &str) -> Result<Option<TaskDocument>> {
        let row =
            sqlx::query("SELECT * FROM task_documents WHERE task_id = $1 AND name = $2 ORDER BY version DESC LIMIT 1")
                .bind(task.to_string())
                .bind(name)
                .fetch_optional(self.pool)
                .await?;
        row.as_ref().map(document_from_row).transpose()
    }

    pub async fn document_version(&self, task: TaskId, name: &str, version: i64) -> Result<Option<TaskDocument>> {
        let row = sqlx::query("SELECT * FROM task_documents WHERE task_id = $1 AND name = $2 AND version = $3")
            .bind(task.to_string())
            .bind(name)
            .bind(version)
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(document_from_row).transpose()
    }

    /// The newest version of every document of the task.
    pub async fn latest_documents(&self, task: TaskId) -> Result<Vec<TaskDocument>> {
        let rows = sqlx::query(
            "SELECT d.* FROM task_documents d WHERE d.task_id = $1 AND d.version = \
             (SELECT MAX(version) FROM task_documents x WHERE x.task_id = d.task_id AND x.name = d.name) \
             ORDER BY d.name",
        )
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(document_from_row).collect()
    }

    /// Every version of every document of the task, oldest first, without
    /// their content (it's empty).
    pub async fn document_versions(&self, task: TaskId) -> Result<Vec<TaskDocument>> {
        let rows = sqlx::query(
            "SELECT id, task_id, name, version, '' AS content, author, created_at FROM task_documents \
             WHERE task_id = $1 ORDER BY created_at, name, version",
        )
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(document_from_row).collect()
    }

    // --- activity log ---

    pub async fn add_event(&self, event: &TaskEvent) -> Result<()> {
        sqlx::query(
            "INSERT INTO task_events (id, task_id, kind, message, actor, session_id, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(event.id.to_string())
        .bind(event.task_id.to_string())
        .bind(event.kind.as_str())
        .bind(&event.message)
        .bind(&event.actor)
        .bind(event.session_id.map(|s| s.to_string()))
        .bind(event.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Newest first.
    pub async fn events(&self, task: TaskId, limit: i64) -> Result<Vec<TaskEvent>> {
        let rows =
            sqlx::query("SELECT * FROM task_events WHERE task_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2")
                .bind(task.to_string())
                .bind(limit)
                .fetch_all(self.pool)
                .await?;
        rows.iter().map(event_from_row).collect()
    }

    /// The newest events of tasks in `projects`, with each task's project,
    /// number and title. Newest first.
    pub async fn recent_events(&self, projects: &[ProjectId], limit: i64) -> Result<Vec<ProjectEvent>> {
        if projects.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders: Vec<String> = (2..projects.len() + 2).map(|i| format!("${i}")).collect();
        let sql = format!(
            "SELECT e.*, t.project_id AS task_project, t.number AS task_number, t.title AS task_title \
             FROM task_events e JOIN tasks t ON t.id = e.task_id \
             WHERE t.project_id IN ({}) ORDER BY e.created_at DESC, e.id DESC LIMIT $1",
            placeholders.join(", ")
        );
        // Only generated placeholders are spliced in; the ids are bound.
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(limit);
        for p in projects {
            query = query.bind(p.to_string());
        }
        let rows = query.fetch_all(self.pool).await?;
        rows.iter()
            .map(|row| {
                Ok(ProjectEvent {
                    event: event_from_row(row)?,
                    project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("task_project")?)?),
                    task_number: row.try_get("task_number")?,
                    task_title: row.try_get("task_title")?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use stithy_core::{Project, Username, now_unix};

    use super::*;
    use crate::testing::stores;

    #[tokio::test]
    async fn tasks_documents_events_workflows() {
        for store in stores().await {
            let user = store
                .users()
                .create(&Username::parse("u").unwrap(), "h", true)
                .await
                .unwrap();
            let project = Project {
                id: ProjectId::new(),
                owner_id: user.id,
                name: "p".into(),
                path: PathBuf::from("/p"),
                git_dir: PathBuf::from("/p/.git"),
                bare: false,
                default_branch: "main".into(),
                created_at: 0,
            };
            store.projects().create(&project).await.unwrap();
            let mk = |title: &str| Task {
                id: TaskId::new(),
                project_id: project.id,
                workflow_id: None,
                assignee_id: None,
                number: 0,
                title: title.into(),
                description: String::new(),
                labels: vec!["bug".into()],
                state: "backlog".into(),
                state_entered_at: 10,
                stage: None,
                position: 0.0,
                worktree_id: None,
                branch: None,
                source: "manual".into(),
                external_ref: None,
                links: vec![],
                question: None,
                parent_id: None,
                created_at: 10,
                updated_at: 10,
            };
            let tasks = store.tasks();
            let a = tasks.create(&mk("a")).await.unwrap();
            let b = tasks.create(&mk("b")).await.unwrap();
            assert_eq!((a.number, b.number), (1, 2));
            assert!(b.position > a.position);

            tasks.set_state(a.id, "doing", None, None, 20).await.unwrap();
            let moved = tasks.get(a.id).await.unwrap().unwrap();
            assert_eq!(
                (moved.state.as_str(), moved.state_entered_at, moved.position),
                // Last in the project's order, behind b.
                ("doing", 20, b.position + 1.0)
            );
            // Reordering within the same state keeps the entry time.
            tasks.set_state(a.id, "doing", None, Some(0.5), 30).await.unwrap();
            assert_eq!(tasks.get(a.id).await.unwrap().unwrap().state_entered_at, 20);

            let doc = |content: &str| TaskDocument {
                id: DocumentId::new(),
                task_id: a.id,
                name: "plan".into(),
                version: 0,
                content: content.into(),
                author: "user:u".into(),
                created_at: now_unix(),
            };
            assert_eq!(tasks.add_document(&doc("v1")).await.unwrap().version, 1);
            assert_eq!(tasks.add_document(&doc("v2")).await.unwrap().version, 2);
            assert_eq!(
                tasks.latest_document(a.id, "plan").await.unwrap().unwrap().content,
                "v2"
            );
            assert_eq!(
                tasks.document_version(a.id, "plan", 1).await.unwrap().unwrap().content,
                "v1"
            );
            assert_eq!(tasks.latest_documents(a.id).await.unwrap().len(), 1);

            for (i, msg) in ["one", "two"].iter().enumerate() {
                tasks
                    .add_event(&TaskEvent {
                        id: TaskEventId::new(),
                        task_id: a.id,
                        kind: TaskEventKind::Note,
                        message: (*msg).into(),
                        actor: "user:u".into(),
                        session_id: None,
                        created_at: 100 + i as i64,
                    })
                    .await
                    .unwrap();
            }
            let events = tasks.events(a.id, 10).await.unwrap();
            assert_eq!(
                events.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(),
                ["two", "one"]
            );
            let recent = tasks.recent_events(&[project.id], 1).await.unwrap();
            assert_eq!(
                (
                    recent.len(),
                    recent[0].event.message.as_str(),
                    recent[0].task_number,
                    recent[0].project_id
                ),
                (1, "two", a.number, project.id)
            );
            assert!(tasks.recent_events(&[ProjectId::new()], 5).await.unwrap().is_empty());
            assert!(tasks.recent_events(&[], 5).await.unwrap().is_empty());

            tasks.update_text(b.id, "B", "body", 40).await.unwrap();
            tasks.set_labels(b.id, &["area::ui".into()], 40).await.unwrap();
            tasks.set_worktree(b.id, None, Some("feat"), 40).await.unwrap();
            let got = tasks.get(b.id).await.unwrap().unwrap();
            assert_eq!(
                (got.title.as_str(), got.labels, got.branch.as_deref()),
                ("B", vec!["area::ui".to_owned()], Some("feat"))
            );
            assert_eq!(tasks.list_for_project(project.id).await.unwrap()[0].id, a.id);

            assert!(tasks.delete(b.id).await.unwrap());
        }
    }

    #[tokio::test]
    async fn concurrent_creates_get_distinct_numbers() {
        for store in stores().await {
            let user = store
                .users()
                .create(&Username::parse("u").unwrap(), "h", true)
                .await
                .unwrap();
            let project = Project {
                id: ProjectId::new(),
                owner_id: user.id,
                name: "p".into(),
                path: PathBuf::from("/p"),
                git_dir: PathBuf::from("/p/.git"),
                bare: false,
                default_branch: "main".into(),
                created_at: 0,
            };
            store.projects().create(&project).await.unwrap();
            let creates = (0..12).map(|i| {
                let store = store.clone();
                tokio::spawn(async move {
                    store
                        .tasks()
                        .create(&Task {
                            id: TaskId::new(),
                            project_id: project.id,
                            workflow_id: None,
                            assignee_id: None,
                            number: 0,
                            title: format!("t{i}"),
                            description: String::new(),
                            labels: Vec::new(),
                            state: "backlog".into(),
                            state_entered_at: 0,
                            stage: None,
                            position: 0.0,
                            worktree_id: None,
                            branch: None,
                            source: "manual".into(),
                            external_ref: None,
                            links: vec![],
                            question: None,
                            parent_id: None,
                            created_at: 0,
                            updated_at: 0,
                        })
                        .await
                        .map(|t| t.number)
                })
            });
            let mut numbers = Vec::new();
            for handle in creates.collect::<Vec<_>>() {
                numbers.push(handle.await.unwrap().unwrap());
            }
            numbers.sort();
            assert_eq!(numbers, (1..=12).collect::<Vec<i64>>());
        }
    }
}
