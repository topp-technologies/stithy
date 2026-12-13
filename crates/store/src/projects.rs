use std::path::PathBuf;

use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{
    AssistantSettings, MarketplaceProposal, Project, ProjectId, ProjectRole, ProjectSandbox, User, UserId,
    WorkflowProposal, Worktree, WorktreeId,
};

use crate::users::user_from_row;
use crate::{Result, StoreError, map_unique, parse_uuid};

pub struct Projects<'a> {
    pool: &'a AnyPool,
}

/// The JSON columns of `project_settings`.
#[derive(Clone, Copy)]
enum Setting {
    Assistant,
    WorkflowProposal,
    MarketplaceProposal,
    Escalation,
}

impl Setting {
    fn select(self) -> &'static str {
        match self {
            Self::Assistant => "SELECT assistant FROM project_settings WHERE project_id = $1",
            Self::WorkflowProposal => "SELECT workflow_proposal FROM project_settings WHERE project_id = $1",
            Self::MarketplaceProposal => "SELECT marketplace_proposal FROM project_settings WHERE project_id = $1",
            Self::Escalation => "SELECT escalation FROM project_settings WHERE project_id = $1",
        }
    }

    fn upsert(self) -> &'static str {
        match self {
            Self::Assistant => {
                "INSERT INTO project_settings (project_id, assistant) VALUES ($1, $2) \
                 ON CONFLICT (project_id) DO UPDATE SET assistant = excluded.assistant"
            }
            Self::WorkflowProposal => {
                "INSERT INTO project_settings (project_id, workflow_proposal) VALUES ($1, $2) \
                 ON CONFLICT (project_id) DO UPDATE SET workflow_proposal = excluded.workflow_proposal"
            }
            Self::MarketplaceProposal => {
                "INSERT INTO project_settings (project_id, marketplace_proposal) VALUES ($1, $2) \
                 ON CONFLICT (project_id) DO UPDATE SET marketplace_proposal = excluded.marketplace_proposal"
            }
            Self::Escalation => {
                "INSERT INTO project_settings (project_id, escalation) VALUES ($1, $2) \
                 ON CONFLICT (project_id) DO UPDATE SET escalation = excluded.escalation"
            }
        }
    }
}

macro_rules! project_columns {
    () => {
        "id, owner_id, name, path, git_dir, bare, default_branch, created_at"
    };
}

fn project_from_row(row: &AnyRow) -> Result<Project> {
    let path = PathBuf::from(row.try_get::<String, _>("path")?);
    Ok(Project {
        id: ProjectId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        owner_id: UserId(parse_uuid(&row.try_get::<String, _>("owner_id")?)?),
        name: row.try_get("name")?,
        // No git directory of its own: a normal repository.
        git_dir: row
            .try_get::<Option<String>, _>("git_dir")?
            .map_or_else(|| path.join(".git"), PathBuf::from),
        bare: row.try_get::<i64, _>("bare")? != 0,
        path,
        default_branch: row.try_get("default_branch")?,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> Projects<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Inserts the project with its owner as the first member.
    pub async fn create(&self, project: &Project) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query(
            "INSERT INTO projects (id, owner_id, name, path, git_dir, bare, default_branch, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(project.id.to_string())
        .bind(project.owner_id.to_string())
        .bind(&project.name)
        .bind(project.path.to_string_lossy().into_owned())
        .bind(project.git_dir.to_string_lossy().into_owned())
        .bind(i64::from(project.bare))
        .bind(&project.default_branch)
        .bind(project.created_at)
        .execute(&mut *tx)
        .await
        .map_err(map_unique)?;
        sqlx::query("INSERT INTO project_members (project_id, user_id, role, created_at) VALUES ($1, $2, $3, $4)")
            .bind(project.id.to_string())
            .bind(project.owner_id.to_string())
            .bind(ProjectRole::Owner.as_str())
            .bind(project.created_at)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn get(&self, id: ProjectId) -> Result<Option<Project>> {
        let row = sqlx::query(concat!("SELECT ", project_columns!(), " FROM projects WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(project_from_row).transpose()
    }

    /// Projects the user is a member of.
    pub async fn list_for_member(&self, user: UserId) -> Result<Vec<Project>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            project_columns!(),
            " FROM projects WHERE id IN (SELECT project_id FROM project_members WHERE user_id = $1) ORDER BY name"
        ))
        .bind(user.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(project_from_row).collect()
    }

    pub async fn list_all(&self) -> Result<Vec<Project>> {
        let rows = sqlx::query(concat!("SELECT ", project_columns!(), " FROM projects ORDER BY name"))
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(project_from_row).collect()
    }

    /// The project's sandbox settings, if it has its own.
    pub async fn sandbox(&self, id: ProjectId) -> Result<Option<ProjectSandbox>> {
        let row = sqlx::query("SELECT sandbox FROM project_settings WHERE project_id = $1")
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        let Some(raw) = row
            .map(|r| r.try_get::<Option<String>, _>("sandbox"))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        serde_json::from_str(&raw)
            .map(Some)
            .map_err(|e| StoreError::Corrupt(format!("project sandbox: {e}")))
    }

    pub async fn set_sandbox(&self, id: ProjectId, sandbox: &ProjectSandbox) -> Result<()> {
        sqlx::query(
            "INSERT INTO project_settings (project_id, sandbox) VALUES ($1, $2) \
             ON CONFLICT (project_id) DO UPDATE SET sandbox = excluded.sandbox",
        )
        .bind(id.to_string())
        .bind(serde_json::to_string(sandbox).unwrap_or_default())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// How the project's board assistant starts, if set.
    pub async fn assistant(&self, id: ProjectId) -> Result<Option<AssistantSettings>> {
        self.json_setting(id, Setting::Assistant).await
    }

    pub async fn set_assistant(&self, id: ProjectId, settings: &AssistantSettings) -> Result<()> {
        self.set_json_setting(id, Setting::Assistant, Some(settings)).await
    }

    /// The workflow change the board assistant proposed, if one waits.
    pub async fn workflow_proposal(&self, id: ProjectId) -> Result<Option<WorkflowProposal>> {
        self.json_setting(id, Setting::WorkflowProposal).await
    }

    pub async fn set_workflow_proposal(&self, id: ProjectId, proposal: Option<&WorkflowProposal>) -> Result<()> {
        self.set_json_setting(id, Setting::WorkflowProposal, proposal).await
    }

    pub async fn marketplace_proposal(&self, id: ProjectId) -> Result<Option<MarketplaceProposal>> {
        self.json_setting(id, Setting::MarketplaceProposal).await
    }

    pub async fn set_marketplace_proposal(&self, id: ProjectId, proposal: Option<&MarketplaceProposal>) -> Result<()> {
        self.set_json_setting(id, Setting::MarketplaceProposal, proposal).await
    }

    /// When nobody acts, who is told after how long, as escalation stores it.
    pub async fn escalation<T: serde::de::DeserializeOwned>(&self, id: ProjectId) -> Result<Option<T>> {
        self.json_setting(id, Setting::Escalation).await
    }

    pub async fn set_escalation<T: serde::Serialize>(&self, id: ProjectId, value: Option<&T>) -> Result<()> {
        self.set_json_setting(id, Setting::Escalation, value).await
    }

    /// A JSON column of `project_settings`.
    async fn json_setting<T: serde::de::DeserializeOwned>(&self, id: ProjectId, setting: Setting) -> Result<Option<T>> {
        let row = sqlx::query(setting.select())
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        let Some(raw) = row.map(|r| r.try_get::<Option<String>, _>(0)).transpose()?.flatten() else {
            return Ok(None);
        };
        serde_json::from_str(&raw)
            .map(Some)
            .map_err(|e| StoreError::Corrupt(format!("project {}: {e}", setting.select())))
    }

    async fn set_json_setting<T: serde::Serialize>(
        &self,
        id: ProjectId,
        setting: Setting,
        value: Option<&T>,
    ) -> Result<()> {
        let raw = value.map(|v| serde_json::to_string(v).unwrap_or_default());
        sqlx::query(setting.upsert())
            .bind(id.to_string())
            .bind(raw)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn rename(&self, id: ProjectId, name: &str) -> Result<()> {
        sqlx::query("UPDATE projects SET name = $2 WHERE id = $1")
            .bind(id.to_string())
            .bind(name)
            .execute(self.pool)
            .await?;
        Ok(())
    }

    /// Marks the project as a tutorial's example project.
    pub async fn set_tutorial(&self, id: ProjectId) -> Result<()> {
        sqlx::query(
            "INSERT INTO project_settings (project_id, tutorial) VALUES ($1, 1) \
             ON CONFLICT (project_id) DO UPDATE SET tutorial = 1",
        )
        .bind(id.to_string())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// The tutorial's example projects.
    pub async fn tutorial_ids(&self) -> Result<Vec<ProjectId>> {
        let rows = sqlx::query("SELECT project_id FROM project_settings WHERE tutorial = 1")
            .fetch_all(self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok(ProjectId(parse_uuid(&r.try_get::<String, _>("project_id")?)?)))
            .collect()
    }

    pub async fn delete(&self, id: ProjectId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM projects WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

/// A project member with their account.
#[derive(Debug, Clone)]
pub struct Member {
    pub user: User,
    pub role: ProjectRole,
    pub created_at: i64,
}

pub struct Members<'a> {
    pool: &'a AnyPool,
}

impl<'a> Members<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn role(&self, project: ProjectId, user: UserId) -> Result<Option<ProjectRole>> {
        let row = sqlx::query("SELECT role FROM project_members WHERE project_id = $1 AND user_id = $2")
            .bind(project.to_string())
            .bind(user.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.map(|r| parse_role(&r.try_get::<String, _>("role")?)).transpose()
    }

    /// The user's role in every project they belong to.
    pub async fn roles_for_user(&self, user: UserId) -> Result<Vec<(ProjectId, ProjectRole)>> {
        let rows = sqlx::query("SELECT project_id, role FROM project_members WHERE user_id = $1")
            .bind(user.to_string())
            .fetch_all(self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    ProjectId(parse_uuid(&r.try_get::<String, _>("project_id")?)?),
                    parse_role(&r.try_get::<String, _>("role")?)?,
                ))
            })
            .collect()
    }

    pub async fn list(&self, project: ProjectId) -> Result<Vec<Member>> {
        let rows = sqlx::query(
            "SELECT u.id, u.username, u.display_name, u.is_admin, u.disabled, u.service, u.created_at, \
                    m.role, m.created_at AS m_created_at \
             FROM project_members m JOIN users u ON u.id = m.user_id \
             WHERE m.project_id = $1 ORDER BY m.role DESC, u.username",
        )
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(Member {
                    user: user_from_row(r)?,
                    role: parse_role(&r.try_get::<String, _>("role")?)?,
                    created_at: r.try_get("m_created_at")?,
                })
            })
            .collect()
    }

    /// Adds a member or changes their role.
    pub async fn set(&self, project: ProjectId, user: UserId, role: ProjectRole) -> Result<()> {
        sqlx::query(
            "INSERT INTO project_members (project_id, user_id, role, created_at) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (project_id, user_id) DO UPDATE SET role = excluded.role",
        )
        .bind(project.to_string())
        .bind(user.to_string())
        .bind(role.as_str())
        .bind(stithy_core::now_unix())
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn remove(&self, project: ProjectId, user: UserId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM project_members WHERE project_id = $1 AND user_id = $2")
            .bind(project.to_string())
            .bind(user.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

fn parse_role(raw: &str) -> Result<ProjectRole> {
    ProjectRole::parse(raw).ok_or_else(|| StoreError::Corrupt(format!("project role {raw:?}")))
}

pub struct Worktrees<'a> {
    pool: &'a AnyPool,
}

macro_rules! worktree_columns {
    () => {
        "id, project_id, name, path, branch, base_ref, is_main, created_at"
    };
}

fn worktree_from_row(row: &AnyRow) -> Result<Worktree> {
    Ok(Worktree {
        id: WorktreeId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        name: row.try_get("name")?,
        path: PathBuf::from(row.try_get::<String, _>("path")?),
        branch: row.try_get("branch")?,
        base_ref: row.try_get("base_ref")?,
        is_main: row.try_get::<i64, _>("is_main")? != 0,
        created_at: row.try_get("created_at")?,
    })
}

impl<'a> Worktrees<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, wt: &Worktree) -> Result<()> {
        sqlx::query(
            "INSERT INTO worktrees (id, project_id, name, path, branch, base_ref, is_main, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(wt.id.to_string())
        .bind(wt.project_id.to_string())
        .bind(&wt.name)
        .bind(wt.path.to_string_lossy().into_owned())
        .bind(wt.branch.clone())
        .bind(wt.base_ref.clone())
        .bind(i64::from(wt.is_main))
        .bind(wt.created_at)
        .execute(self.pool)
        .await
        .map_err(map_unique)?;
        Ok(())
    }

    pub async fn get(&self, id: WorktreeId) -> Result<Option<Worktree>> {
        let row = sqlx::query(concat!("SELECT ", worktree_columns!(), " FROM worktrees WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(worktree_from_row).transpose()
    }

    pub async fn list_for_project(&self, project: ProjectId) -> Result<Vec<Worktree>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            worktree_columns!(),
            " FROM worktrees WHERE project_id = $1 ORDER BY is_main DESC, created_at"
        ))
        .bind(project.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(worktree_from_row).collect()
    }

    pub async fn update_branch(&self, id: WorktreeId, branch: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE worktrees SET branch = $1 WHERE id = $2")
            .bind(branch.map(str::to_owned))
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: WorktreeId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM worktrees WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
