use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{PageSiteId, ProjectId};

use crate::{Result, parse_uuid};

/// A site a project signed in to whose pages a tracker plugin reads (a
/// Confluence site), with its sealed token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSite {
    pub id: PageSiteId,
    pub project_id: ProjectId,
    /// The tracker whose plugin reads it (`jira`).
    pub tracker: String,
    /// The site's address, as people open it.
    pub url: String,
    /// The account (an e-mail on Cloud); empty for a personal access token.
    pub username: String,
    /// The token, sealed with the daemon's key.
    pub token: String,
    pub created_at: i64,
}

fn from_row(row: &AnyRow) -> Result<PageSite> {
    Ok(PageSite {
        id: PageSiteId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        project_id: ProjectId(parse_uuid(&row.try_get::<String, _>("project_id")?)?),
        tracker: row.try_get("tracker")?,
        url: row.try_get("url")?,
        username: row.try_get("username")?,
        token: row.try_get("token")?,
        created_at: row.try_get("created_at")?,
    })
}

pub struct PageSites<'a> {
    pool: &'a AnyPool,
}

impl<'a> PageSites<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Adds the site, or replaces the tracker, account and token of one with the same address.
    pub async fn save(&self, site: &PageSite) -> Result<()> {
        sqlx::query(
            "INSERT INTO page_sites (id, project_id, tracker, url, username, token, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (project_id, url) DO UPDATE SET tracker = excluded.tracker, \
             username = excluded.username, token = excluded.token",
        )
        .bind(site.id.to_string())
        .bind(site.project_id.to_string())
        .bind(&site.tracker)
        .bind(&site.url)
        .bind(&site.username)
        .bind(&site.token)
        .bind(site.created_at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_for_project(&self, project: ProjectId) -> Result<Vec<PageSite>> {
        let rows = sqlx::query("SELECT * FROM page_sites WHERE project_id = $1 ORDER BY url")
            .bind(project.to_string())
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(from_row).collect()
    }

    pub async fn delete(&self, project: ProjectId, id: PageSiteId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM page_sites WHERE id = $1 AND project_id = $2")
            .bind(id.to_string())
            .bind(project.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
