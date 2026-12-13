use std::collections::HashMap;

use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{
    ExternalComment, ExternalLink, ImportOptions, ImportPerson, ImportSource, ImportSourceId, LinkKind, MatchedBy,
    ProjectId, SyncedField, TaskComment, TaskId, TaskLink, TaskLinkId, UserId,
};

use crate::{Result, StoreError, parse_uuid};

/// Import sources and what they imported.
pub struct Imports<'a> {
    pool: &'a AnyPool,
}

/// Links of tasks to tickets and pull requests.
pub struct Links<'a> {
    pool: &'a AnyPool,
}

/// The task an imported item became, with the values the last sync wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedItem {
    pub source_id: ImportSourceId,
    pub external_id: String,
    /// None once the task was deleted: the item is not imported again.
    pub task_id: Option<TaskId>,
    pub external_key: String,
    pub synced_title: String,
    pub synced_description: String,
    pub synced_labels: Vec<String>,
    pub synced_at: i64,
    /// The tracker's id of the assignee the last sync saw.
    pub synced_assignee: Option<String>,
    /// The user that assignee mapped to, which the task follows while it
    /// still has them.
    pub synced_assignee_user: Option<UserId>,
    /// When the item last changed upstream, as the last sync saw it.
    pub synced_updated_at: i64,
    /// Fields whose upstream change a local edit holds back.
    pub held: Vec<SyncedField>,
}

macro_rules! source_columns {
    () => {
        "id, project_id, provider, name, base_url, username, secret IS NOT NULL AS has_token, query, options, \
         target_state, workflow_rules, label_map, import_labels, extra_labels, poll_minutes, enabled, last_sync_at, last_result, \
         last_error, last_change, last_change_at, \
         created_at, updated_at"
    };
}

fn json_list(raw: &str, what: &str) -> Result<Vec<String>> {
    serde_json::from_str(raw).map_err(|e| StoreError::Corrupt(format!("{what}: {e}")))
}

fn to_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("plain data serializes")
}

/// A connection whose syncs fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failing {
    pub source: ImportSourceId,
    /// The syncs that failed in a row.
    pub failures: i64,
    /// When the first of them was.
    pub since: i64,
}

fn failing_row(row: &AnyRow) -> Result<Failing> {
    Ok(Failing {
        source: ImportSourceId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        failures: row.try_get("failures")?,
        since: row.try_get("failing_since")?,
    })
}

fn source_from_row(row: &AnyRow) -> Result<ImportSource> {
    let provider: String = row.try_get("provider")?;
    // SQLite reports the IS NOT NULL test as an integer, Postgres as a bool.
    let has_token = match row.try_get::<bool, _>("has_token") {
        Ok(b) => b,
        Err(_) => row.try_get::<i64, _>("has_token")? != 0,
    };
    Ok(ImportSource {
        id: ImportSourceId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        tracker: provider,
        name: row.try_get("name")?,
        base_url: row.try_get("base_url")?,
        username: row.try_get("username")?,
        has_token,
        query: row.try_get("query")?,
        options: serde_json::from_str::<ImportOptions>(&row.try_get::<String, _>("options")?)
            .map_err(|e| StoreError::Corrupt(format!("import options: {e}")))?,
        target_state: row.try_get("target_state")?,
        workflow_rules: serde_json::from_str(&row.try_get::<String, _>("workflow_rules")?)
            .map_err(|e| StoreError::Corrupt(format!("import workflow rules: {e}")))?,
        label_map: serde_json::from_str(&row.try_get::<String, _>("label_map")?)
            .map_err(|e| StoreError::Corrupt(format!("import label map: {e}")))?,
        import_labels: row.try_get::<i64, _>("import_labels")? != 0,
        extra_labels: json_list(&row.try_get::<String, _>("extra_labels")?, "extra labels")?,
        poll_minutes: row.try_get("poll_minutes")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        last_sync_at: row.try_get("last_sync_at")?,
        last_result: row.try_get("last_result")?,
        last_error: row.try_get("last_error")?,
        last_change: row.try_get("last_change")?,
        last_change_at: row.try_get("last_change_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn item_from_row(row: &AnyRow) -> Result<ImportedItem> {
    Ok(ImportedItem {
        source_id: ImportSourceId(parse_uuid(&row.try_get::<String, _>("source_id")?)?),
        external_id: row.try_get("external_id")?,
        task_id: row
            .try_get::<Option<String>, _>("task_id")?
            .map(|t| parse_uuid(&t).map(TaskId))
            .transpose()?,
        external_key: row.try_get("external_key")?,
        synced_title: row.try_get("synced_title")?,
        synced_description: row.try_get("synced_description")?,
        synced_labels: json_list(&row.try_get::<String, _>("synced_labels")?, "synced labels")?,
        synced_at: row.try_get("synced_at")?,
        synced_assignee: row.try_get("synced_assignee")?,
        synced_assignee_user: user_id(row, "synced_assignee_user")?,
        synced_updated_at: row.try_get("synced_updated_at")?,
        held: serde_json::from_str(&row.try_get::<String, _>("held")?)
            .map_err(|e| StoreError::Corrupt(format!("held fields: {e}")))?,
    })
}

fn user_id(row: &AnyRow, column: &str) -> Result<Option<UserId>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|u| parse_uuid(&u).map(UserId))
        .transpose()
}

fn person_from_row(row: &AnyRow) -> Result<ImportPerson> {
    Ok(ImportPerson {
        source_id: ImportSourceId(parse_uuid(&row.try_get::<String, _>("source_id")?)?),
        external_id: row.try_get("external_id")?,
        name: row.try_get("name")?,
        login: row.try_get("login")?,
        email: row.try_get("email")?,
        user_id: user_id(row, "user_id")?,
        matched_by: row
            .try_get::<Option<String>, _>("matched_by")?
            .as_deref()
            .and_then(MatchedBy::parse),
        seen_at: row.try_get("seen_at")?,
    })
}

fn comment_from_row(row: &AnyRow) -> Result<TaskComment> {
    Ok(TaskComment {
        source_id: ImportSourceId(parse_uuid(&row.try_get::<String, _>("source_id")?)?),
        external_id: row.try_get("external_id")?,
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        author_id: row.try_get("author_id")?,
        author_name: row.try_get("author_name")?,
        user_id: user_id(row, "user_id")?,
        body: row.try_get("body")?,
        url: row.try_get("url")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn link_from_row(row: &AnyRow) -> Result<TaskLink> {
    let kind: String = row.try_get("kind")?;
    Ok(TaskLink {
        id: TaskLinkId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        task_id: TaskId(parse_uuid(&row.try_get::<String, _>("task_id")?)?),
        kind: LinkKind::parse(&kind).ok_or_else(|| StoreError::Corrupt(format!("link kind {kind:?}")))?,
        provider: row.try_get("provider")?,
        external_id: row.try_get("external_id")?,
        url: row.try_get("url")?,
        title: row.try_get("title")?,
        state: row.try_get("state")?,
        phase: row.try_get("phase")?,
        ci: row.try_get("ci")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

impl<'a> Imports<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Inserts the source; `secret` is the already encrypted token.
    pub async fn create(&self, s: &ImportSource, secret: Option<&str>) -> Result<()> {
        sqlx::query(
            "INSERT INTO import_sources (id, project_id, provider, name, base_url, username, secret, query, options, \
             target_state, import_labels, extra_labels, poll_minutes, enabled, created_at, updated_at, workflow_rules, \
             label_map) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
        )
        .bind(s.id.to_string())
        .bind(s.project_id.to_string())
        .bind(&s.tracker)
        .bind(&s.name)
        .bind(&s.base_url)
        .bind(&s.username)
        .bind(secret)
        .bind(&s.query)
        .bind(to_json(&s.options))
        .bind(s.target_state.clone())
        .bind(i64::from(s.import_labels))
        .bind(to_json(&s.extra_labels))
        .bind(s.poll_minutes)
        .bind(i64::from(s.enabled))
        .bind(s.created_at)
        .bind(s.updated_at)
        .bind(to_json(&s.workflow_rules))
        .bind(to_json(&s.label_map))
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Saves the settings (not the token, not the sync status).
    pub async fn update(&self, s: &ImportSource) -> Result<()> {
        sqlx::query(
            "UPDATE import_sources SET name = $1, base_url = $2, username = $3, query = $4, options = $5, \
             target_state = $6, import_labels = $7, extra_labels = $8, poll_minutes = $9, enabled = $10, \
             updated_at = $11, workflow_rules = $13, label_map = $14 WHERE id = $12",
        )
        .bind(&s.name)
        .bind(&s.base_url)
        .bind(&s.username)
        .bind(&s.query)
        .bind(to_json(&s.options))
        .bind(s.target_state.clone())
        .bind(i64::from(s.import_labels))
        .bind(to_json(&s.extra_labels))
        .bind(s.poll_minutes)
        .bind(i64::from(s.enabled))
        .bind(s.updated_at)
        .bind(s.id.to_string())
        .bind(to_json(&s.workflow_rules))
        .bind(to_json(&s.label_map))
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Replaces (or with None removes) the encrypted token.
    pub async fn set_secret(&self, id: ImportSourceId, secret: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE import_sources SET secret = $1 WHERE id = $2")
            .bind(secret)
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// The encrypted token, for the daemon's own requests only.
    pub async fn secret(&self, id: ImportSourceId) -> Result<Option<String>> {
        let row = sqlx::query("SELECT secret FROM import_sources WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        Ok(row
            .map(|r| r.try_get::<Option<String>, _>("secret"))
            .transpose()?
            .flatten())
    }

    pub async fn get(&self, id: ImportSourceId) -> Result<Option<ImportSource>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            source_columns!(),
            " FROM import_sources WHERE id = $1"
        ))
        .bind(id.to_string())
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(source_from_row).transpose()
    }

    pub async fn list_for_project(&self, project: ProjectId) -> Result<Vec<ImportSource>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            source_columns!(),
            " FROM import_sources WHERE project_id = $1 ORDER BY created_at, id"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(source_from_row).collect()
    }

    /// Enabled sources that poll, for the background syncer.
    pub async fn list_polled(&self) -> Result<Vec<ImportSource>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            source_columns!(),
            " FROM import_sources WHERE enabled = 1 AND poll_minutes > 0 ORDER BY created_at, id"
        ))
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(source_from_row).collect()
    }

    pub async fn delete(&self, id: ImportSourceId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM import_sources WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Records a sync's outcome: a summary on success, the error otherwise.
    /// `changed`: the sync found something, so its summary is also the last
    /// change.
    pub async fn record_sync(
        &self,
        id: ImportSourceId,
        at: i64,
        result: Option<&str>,
        error: Option<&str>,
        changed: bool,
    ) -> Result<()> {
        // A failed sync keeps the last good summary next to the error, and
        // counts; one that works clears the count.
        sqlx::query(
            "UPDATE import_sources SET last_sync_at = $1, last_result = COALESCE($2, last_result), last_error = $3, \
             failures = CASE WHEN $3 IS NULL THEN 0 ELSE failures + 1 END, \
             failing_since = CASE WHEN $3 IS NULL THEN NULL ELSE COALESCE(failing_since, $1) END \
             WHERE id = $4",
        )
        .bind(at)
        .bind(result)
        .bind(error)
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        if changed {
            sqlx::query("UPDATE import_sources SET last_change = $1, last_change_at = $2 WHERE id = $3")
                .bind(result)
                .bind(at)
                .bind(id.to_string())
                .execute(self.pool)
                .await?;
        }
        Ok(())
    }

    /// The connections of `project` whose syncs fail: how many in a row, since when.
    pub async fn failing(&self, project: ProjectId) -> Result<Vec<Failing>> {
        let rows = sqlx::query(
            "SELECT id, failures, failing_since FROM import_sources \
             WHERE project_id = $1 AND failures > 0 AND failing_since IS NOT NULL",
        )
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(failing_row).collect()
    }

    /// Every connection whose syncs fail, with its tracker.
    pub async fn all_failing(&self) -> Result<Vec<(String, Failing)>> {
        let rows = sqlx::query(
            "SELECT id, provider, failures, failing_since FROM import_sources \
             WHERE failures > 0 AND failing_since IS NOT NULL",
        )
        .fetch_all(self.pool)
        .await?;
        rows.iter()
            .map(|row| Ok((row.try_get("provider")?, failing_row(row)?)))
            .collect()
    }

    pub async fn item(&self, source: ImportSourceId, external_id: &str) -> Result<Option<ImportedItem>> {
        let row = sqlx::query("SELECT * FROM task_imports WHERE source_id = $1 AND external_id = $2")
            .bind(source.to_string())
            .bind(external_id)
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(item_from_row).transpose()
    }

    /// The items a source imported that still have their task.
    pub async fn items_with_tasks(&self, source: ImportSourceId) -> Result<Vec<ImportedItem>> {
        sqlx::query("SELECT * FROM task_imports WHERE source_id = $1 AND task_id IS NOT NULL ORDER BY synced_at DESC")
            .bind(source.to_string())
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(item_from_row)
            .collect()
    }

    /// The import record of a task, if it was imported.
    pub async fn item_for_task(&self, task: TaskId) -> Result<Option<ImportedItem>> {
        let row = sqlx::query("SELECT * FROM task_imports WHERE task_id = $1 LIMIT 1")
            .bind(task.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(item_from_row).transpose()
    }

    /// The project's imported issue with this key (`PROJ-12`, `#12`) or
    /// whose task links to `url`, as the last sync saw it.
    pub async fn item_for_issue(
        &self,
        project: ProjectId,
        key: &str,
        url: Option<&str>,
    ) -> Result<Option<ImportedItem>> {
        let row = sqlx::query(
            "SELECT i.* FROM task_imports i JOIN import_sources src ON src.id = i.source_id \
             WHERE src.project_id = $1 AND (UPPER(i.external_key) = UPPER($2) OR EXISTS (SELECT 1 FROM task_links l \
             WHERE l.task_id = i.task_id AND l.kind = 'ticket' AND l.url = $3)) \
             ORDER BY i.synced_at DESC LIMIT 1",
        )
        .bind(project.to_string())
        .bind(key.trim())
        .bind(url.unwrap_or(""))
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(item_from_row).transpose()
    }

    pub async fn put_item(&self, item: &ImportedItem) -> Result<()> {
        sqlx::query(
            "INSERT INTO task_imports (source_id, external_id, task_id, external_key, synced_title, \
             synced_description, synced_labels, synced_at, synced_assignee, synced_assignee_user, \
             synced_updated_at, held) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
             ON CONFLICT (source_id, external_id) DO UPDATE SET task_id = $3, external_key = $4, \
             synced_title = $5, synced_description = $6, synced_labels = $7, synced_at = $8, \
             synced_assignee = $9, synced_assignee_user = $10, synced_updated_at = $11, held = $12",
        )
        .bind(item.source_id.to_string())
        .bind(&item.external_id)
        .bind(item.task_id.map(|t| t.to_string()))
        .bind(&item.external_key)
        .bind(&item.synced_title)
        .bind(&item.synced_description)
        .bind(to_json(&item.synced_labels))
        .bind(item.synced_at)
        .bind(item.synced_assignee.as_deref())
        .bind(item.synced_assignee_user.map(|u| u.to_string()))
        .bind(item.synced_updated_at)
        .bind(to_json(&item.held))
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// The people a source's tracker named, by name.
    pub async fn people(&self, source: ImportSourceId) -> Result<Vec<ImportPerson>> {
        sqlx::query("SELECT * FROM import_people WHERE source_id = $1 ORDER BY name, external_id")
            .bind(source.to_string())
            .fetch_all(self.pool)
            .await?
            .iter()
            .map(person_from_row)
            .collect()
    }

    pub async fn person(&self, source: ImportSourceId, external_id: &str) -> Result<Option<ImportPerson>> {
        let row = sqlx::query("SELECT * FROM import_people WHERE source_id = $1 AND external_id = $2")
            .bind(source.to_string())
            .bind(external_id)
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(person_from_row).transpose()
    }

    /// Records a person as the tracker names them now; their user and how
    /// it was matched are left as they are.
    pub async fn put_person(&self, p: &ImportPerson) -> Result<()> {
        sqlx::query(
            "INSERT INTO import_people (source_id, external_id, name, login, email, user_id, matched_by, seen_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (source_id, external_id) DO UPDATE SET \
             name = $3, login = $4, email = $5, seen_at = $8",
        )
        .bind(p.source_id.to_string())
        .bind(&p.external_id)
        .bind(&p.name)
        .bind(p.login.as_deref())
        .bind(p.email.as_deref())
        .bind(p.user_id.map(|u| u.to_string()))
        .bind(p.matched_by.map(MatchedBy::as_str))
        .bind(p.seen_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Sets who a person is here; false if the source never saw them.
    pub async fn set_person_user(
        &self,
        source: ImportSourceId,
        external_id: &str,
        user: Option<UserId>,
        matched_by: Option<MatchedBy>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE import_people SET user_id = $1, matched_by = $2 WHERE source_id = $3 AND external_id = $4",
        )
        .bind(user.map(|u| u.to_string()))
        .bind(matched_by.map(MatchedBy::as_str))
        .bind(source.to_string())
        .bind(external_id)
        .execute(self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// A task's comments from its tracker, oldest first.
    pub async fn comments(&self, task: TaskId) -> Result<Vec<TaskComment>> {
        // With the user each author maps to.
        sqlx::query(
            "SELECT c.*, p.user_id FROM task_comments c LEFT JOIN import_people p \
             ON p.source_id = c.source_id AND p.external_id = c.author_id \
             WHERE c.task_id = $1 ORDER BY c.created_at, c.external_id",
        )
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(comment_from_row)
        .collect()
    }

    /// Makes the task's comments from `source` these: new ones are added,
    /// changed ones updated, missing ones removed. Returns the new ones.
    pub async fn sync_comments(
        &self,
        source: ImportSourceId,
        task: TaskId,
        comments: &[ExternalComment],
    ) -> Result<SyncedComments> {
        // No transaction: one that reads first deadlocks against another
        // sync's on SQLite; each write stands on its own.
        let known: HashMap<String, (String, i64)> = sqlx::query(
            "SELECT external_id, body, updated_at FROM task_comments WHERE source_id = $1 AND task_id = $2",
        )
        .bind(source.to_string())
        .bind(task.to_string())
        .fetch_all(self.pool)
        .await?
        .iter()
        .map(|r| {
            Ok((
                r.try_get("external_id")?,
                (r.try_get("body")?, r.try_get("updated_at")?),
            ))
        })
        .collect::<Result<_>>()?;
        let mut out = SyncedComments::default();
        for c in comments {
            match known.get(&c.external_id) {
                Some((body, updated)) if *body == c.body && *updated == c.updated_at => continue,
                Some(_) => out.edited += 1,
                None => out.added.push(c.external_id.clone()),
            }
            sqlx::query(
                "INSERT INTO task_comments (source_id, external_id, task_id, author_id, author_name, body, url, \
                 created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
                 ON CONFLICT (source_id, external_id) DO UPDATE SET task_id = $3, author_id = $4, \
                 author_name = $5, body = $6, url = $7, created_at = $8, updated_at = $9",
            )
            .bind(source.to_string())
            .bind(&c.external_id)
            .bind(task.to_string())
            .bind(&c.author.id)
            .bind(&c.author.name)
            .bind(&c.body)
            .bind(c.url.as_deref())
            .bind(c.created_at)
            .bind(c.updated_at)
            .execute(self.pool)
            .await?;
        }
        let keep: std::collections::HashSet<&str> = comments.iter().map(|c| c.external_id.as_str()).collect();
        for id in known.keys().filter(|id| !keep.contains(id.as_str())) {
            sqlx::query("DELETE FROM task_comments WHERE source_id = $1 AND external_id = $2")
                .bind(source.to_string())
                .bind(id)
                .execute(self.pool)
                .await?;
            out.removed += 1;
        }
        Ok(out)
    }
}

/// What [`Imports::sync_comments`] changed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncedComments {
    /// The external ids of comments new to Stithy.
    pub added: Vec<String>,
    pub edited: usize,
    pub removed: usize,
}

impl SyncedComments {
    pub fn changed(&self) -> bool {
        !self.added.is_empty() || self.edited > 0 || self.removed > 0
    }
}

impl<'a> Links<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, id: TaskLinkId) -> Result<Option<TaskLink>> {
        let row = sqlx::query("SELECT * FROM task_links WHERE id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(link_from_row).transpose()
    }

    pub async fn list_for_task(&self, task: TaskId) -> Result<Vec<TaskLink>> {
        let rows = sqlx::query("SELECT * FROM task_links WHERE task_id = $1 ORDER BY kind, created_at, id")
            .bind(task.to_string())
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(link_from_row).collect()
    }

    /// All links of a project's tasks, by task.
    pub async fn list_for_project(&self, project: ProjectId) -> Result<HashMap<TaskId, Vec<TaskLink>>> {
        let rows = sqlx::query(
            "SELECT l.* FROM task_links l JOIN tasks t ON t.id = l.task_id WHERE t.project_id = $1 \
             ORDER BY l.kind, l.created_at, l.id",
        )
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        let mut out: HashMap<TaskId, Vec<TaskLink>> = HashMap::new();
        for row in &rows {
            let link = link_from_row(row)?;
            out.entry(link.task_id).or_default().push(link);
        }
        Ok(out)
    }

    /// Adds the link or refreshes the stored one; returns whether anything changed.
    pub async fn upsert(&self, task: TaskId, link: &ExternalLink, now: i64) -> Result<bool> {
        let existing = sqlx::query(
            "SELECT * FROM task_links WHERE task_id = $1 AND kind = $2 AND provider = $3 AND external_id = $4",
        )
        .bind(task.to_string())
        .bind(link.kind.as_str())
        .bind(&link.provider)
        .bind(&link.external_id)
        .fetch_optional(self.pool)
        .await?;
        if let Some(row) = existing {
            let old = link_from_row(&row)?;
            if (&old.url, &old.title, &old.state, &old.phase, &old.ci)
                == (&link.url, &link.title, &link.state, &link.phase, &link.ci)
            {
                return Ok(false);
            }
            sqlx::query(
                "UPDATE task_links SET url = $1, title = $2, state = $3, phase = $4, ci = $5, updated_at = $6 \
                 WHERE id = $7",
            )
            .bind(&link.url)
            .bind(&link.title)
            .bind(&link.state)
            .bind(link.phase.clone())
            .bind(link.ci.clone())
            .bind(now)
            .bind(old.id.to_string())
            .execute(self.pool)
            .await?;
            return Ok(true);
        }
        sqlx::query(
            "INSERT INTO task_links (id, task_id, kind, provider, external_id, url, title, state, phase, ci, \
             created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)",
        )
        .bind(TaskLinkId::new().to_string())
        .bind(task.to_string())
        .bind(link.kind.as_str())
        .bind(&link.provider)
        .bind(&link.external_id)
        .bind(&link.url)
        .bind(&link.title)
        .bind(&link.state)
        .bind(link.phase.clone())
        .bind(link.ci.clone())
        .bind(now)
        .execute(self.pool)
        .await?;
        Ok(true)
    }

    pub async fn delete(&self, id: TaskLinkId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM task_links WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Removes a link by what it points at (e.g. a ticket whose key changed).
    pub async fn delete_external(&self, task: TaskId, kind: LinkKind, provider: &str, external_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM task_links WHERE task_id = $1 AND kind = $2 AND provider = $3 AND external_id = $4")
            .bind(task.to_string())
            .bind(kind.as_str())
            .bind(provider)
            .bind(external_id)
            .execute(self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use stithy_core::{Project, Task, Username};

    use super::*;

    #[tokio::test]
    async fn sources_items_and_links() {
        for store in crate::testing::stores().await {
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
            let mut source = ImportSource {
                id: ImportSourceId::new(),
                project_id: project.id,
                tracker: "jira".into(),
                name: "Jira".into(),
                base_url: "https://acme.atlassian.net".into(),
                username: "me@acme.test".into(),
                has_token: false,
                query: "assignee = currentUser()".into(),
                options: ImportOptions::default(),
                target_state: None,
                workflow_rules: Vec::new(),
                label_map: Vec::new(),
                import_labels: true,
                extra_labels: vec!["jira".into()],
                poll_minutes: 10,
                enabled: true,
                last_sync_at: None,
                last_result: None,
                last_error: None,
                last_change: None,
                last_change_at: None,
                created_at: 1,
                updated_at: 1,
            };
            let imports = store.imports();
            imports.create(&source, Some("sealed")).await.unwrap();
            let got = imports.get(source.id).await.unwrap().unwrap();
            assert!(got.has_token);
            assert_eq!(got.extra_labels, ["jira"]);
            assert_eq!(imports.secret(source.id).await.unwrap().as_deref(), Some("sealed"));
            assert_eq!(imports.list_polled().await.unwrap().len(), 1);

            source.enabled = false;
            imports.update(&source).await.unwrap();
            assert!(imports.list_polled().await.unwrap().is_empty());
            imports.set_secret(source.id, None).await.unwrap();
            assert!(!imports.get(source.id).await.unwrap().unwrap().has_token);

            imports
                .record_sync(source.id, 5, Some("1 new"), None, true)
                .await
                .unwrap();
            imports
                .record_sync(source.id, 6, None, Some("boom"), false)
                .await
                .unwrap();
            let got = imports.get(source.id).await.unwrap().unwrap();
            assert_eq!(
                (got.last_sync_at, got.last_result.as_deref(), got.last_error.as_deref()),
                (Some(6), Some("1 new"), Some("boom"))
            );
            imports
                .record_sync(source.id, 8, None, Some("boom"), false)
                .await
                .unwrap();
            let failing = Failing {
                source: source.id,
                failures: 2,
                since: 6,
            };
            assert_eq!(
                imports.failing(source.project_id).await.unwrap(),
                std::slice::from_ref(&failing)
            );
            assert_eq!(imports.all_failing().await.unwrap(), [("jira".to_owned(), failing)]);
            // Nothing new: the last change stays in sight.
            imports
                .record_sync(source.id, 7, Some("Up to date"), None, false)
                .await
                .unwrap();
            let got = imports.get(source.id).await.unwrap().unwrap();
            assert_eq!(
                (
                    got.last_result.as_deref(),
                    got.last_change.as_deref(),
                    got.last_change_at
                ),
                (Some("Up to date"), Some("1 new"), Some(5))
            );
            // One that works clears the count.
            assert!(imports.failing(source.project_id).await.unwrap().is_empty());

            let task = store
                .tasks()
                .create(&Task {
                    id: TaskId::new(),
                    project_id: project.id,
                    workflow_id: None,
                    assignee_id: None,
                    number: 0,
                    title: "t".into(),
                    description: String::new(),
                    labels: vec![],
                    state: "backlog".into(),
                    state_entered_at: 0,
                    stage: None,
                    position: 0.0,
                    worktree_id: None,
                    branch: None,
                    source: "jira".into(),
                    external_ref: Some("ENG-1".into()),
                    links: vec![],
                    question: None,
                    parent_id: None,
                    created_at: 0,
                    updated_at: 0,
                })
                .await
                .unwrap();
            let mut item = ImportedItem {
                source_id: source.id,
                external_id: "10001".into(),
                task_id: Some(task.id),
                external_key: "ENG-1".into(),
                synced_title: "t".into(),
                synced_description: String::new(),
                synced_labels: vec!["a".into()],
                synced_at: 1,
                synced_assignee: None,
                synced_assignee_user: None,
                synced_updated_at: 0,
                held: vec![],
            };
            imports.put_item(&item).await.unwrap();
            item.synced_title = "t2".into();
            item.synced_assignee = Some("acc-ann".into());
            item.synced_assignee_user = Some(user.id);
            item.synced_updated_at = 9;
            item.held = vec![SyncedField::Title];
            imports.put_item(&item).await.unwrap();
            assert_eq!(imports.item(source.id, "10001").await.unwrap(), Some(item.clone()));
            assert_eq!(imports.item_for_task(task.id).await.unwrap(), Some(item));

            // People: a sync keeps who a person was set to.
            let mut ann = ImportPerson {
                source_id: source.id,
                external_id: "acc-ann".into(),
                name: "Ann".into(),
                login: None,
                email: Some("ann@acme.test".into()),
                user_id: None,
                matched_by: None,
                seen_at: 1,
            };
            imports.put_person(&ann).await.unwrap();
            assert!(
                imports
                    .set_person_user(source.id, "acc-ann", Some(user.id), Some(MatchedBy::Hand))
                    .await
                    .unwrap()
            );
            ann.name = "Ann Smith".into();
            imports.put_person(&ann).await.unwrap();
            let got = imports.person(source.id, "acc-ann").await.unwrap().unwrap();
            assert_eq!(
                (got.name.as_str(), got.user_id, got.matched_by),
                ("Ann Smith", Some(user.id), Some(MatchedBy::Hand))
            );
            assert_eq!(imports.people(source.id).await.unwrap().len(), 1);

            // Comments: added, edited, removed; authors carry their user.
            let comment = |id: &str, body: &str, at: i64| ExternalComment {
                external_id: id.into(),
                author: stithy_core::ExternalPerson {
                    id: "acc-ann".into(),
                    name: "Ann".into(),
                    login: None,
                    email: None,
                },
                body: body.into(),
                url: None,
                created_at: at,
                updated_at: at,
            };
            let first = imports
                .sync_comments(source.id, task.id, &[comment("1", "a", 1), comment("2", "b", 2)])
                .await
                .unwrap();
            assert_eq!(first.added, ["1", "2"]);
            let again = imports
                .sync_comments(source.id, task.id, &[comment("1", "a", 1), comment("2", "b", 2)])
                .await
                .unwrap();
            assert!(!again.changed());
            let next = imports
                .sync_comments(source.id, task.id, &[comment("2", "b!", 3)])
                .await
                .unwrap();
            assert_eq!((next.added.len(), next.edited, next.removed), (0, 1, 1));
            let stored = imports.comments(task.id).await.unwrap();
            assert_eq!(
                (stored.len(), stored[0].body.as_str(), stored[0].user_id),
                (1, "b!", Some(user.id))
            );

            let links = store.links();
            let mut link = ExternalLink {
                kind: LinkKind::Ticket,
                provider: "jira".into(),
                external_id: "ENG-1".into(),
                url: "https://acme.atlassian.net/browse/ENG-1".into(),
                title: "t".into(),
                state: "To Do".into(),
                phase: Some("todo".into()),
                ci: None,
            };
            assert!(links.upsert(task.id, &link, 1).await.unwrap());
            assert!(!links.upsert(task.id, &link, 2).await.unwrap());
            link.state = "Done".into();
            assert!(links.upsert(task.id, &link, 3).await.unwrap());
            let listed = links.list_for_task(task.id).await.unwrap();
            assert_eq!(
                (listed.len(), listed[0].state.as_str(), listed[0].updated_at),
                (1, "Done", 3)
            );
            assert_eq!(links.list_for_project(project.id).await.unwrap()[&task.id].len(), 1);
            // Tasks carry their links.
            assert_eq!(store.tasks().get(task.id).await.unwrap().unwrap().links.len(), 1);

            // Deleting the task keeps the import record, without the task.
            store.tasks().delete(task.id).await.unwrap();
            assert_eq!(imports.item(source.id, "10001").await.unwrap().unwrap().task_id, None);
            assert!(imports.delete(source.id).await.unwrap());
            assert!(imports.item(source.id, "10001").await.unwrap().is_none());
        }
    }
}
