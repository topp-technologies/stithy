//! A project's pages sites (Confluence's): an account and token per site,
//! read by the tracker plugin that offers such sites (`[tracker.pages]`), so
//! the pages its knowledge cites can be checked by their version.

use serde::{Deserialize, Serialize};
use stithy_core::{Credentials, Importer as _, PageSiteId, PagesInfo, ProjectId, SitePage, now_unix};
use stithy_store::PageSite;
use ts_rs::TS;

use super::ImportService;
use crate::services::{ServiceError, ServiceResult};

/// A site as the web UI sees it: never the token.
#[derive(Debug, Clone, Serialize, TS)]
pub struct PageSiteView {
    pub id: PageSiteId,
    /// The tracker whose plugin reads it (`jira`).
    pub tracker: String,
    pub url: String,
    pub username: String,
    pub created_at: i64,
}

impl From<&PageSite> for PageSiteView {
    fn from(s: &PageSite) -> Self {
        Self {
            id: s.id,
            tracker: s.tracker.clone(),
            url: s.url.clone(),
            username: s.username.clone(),
            created_at: s.created_at,
        }
    }
}

/// A tracker whose plugin runs and reads pages, with how its sites are added.
#[derive(Debug, Clone, Serialize, TS)]
pub struct PagesProvider {
    pub tracker: String,
    pub pages: PagesInfo,
}

/// A project's pages sites, and the trackers that can read them.
#[derive(Debug, Clone, Serialize, TS)]
pub struct PageSites {
    pub sites: Vec<PageSiteView>,
    pub providers: Vec<PagesProvider>,
}

/// A site to add: the tracker that reads it, its address, the account (none
/// for a personal access token) and the token.
#[derive(Debug, Deserialize, TS)]
pub struct PageSiteInput {
    pub tracker: String,
    pub url: String,
    #[serde(default)]
    pub username: String,
    pub token: String,
}

/// Whether the page's address is on the site.
fn serves(site: &str, url: &str) -> bool {
    let host = |u: &str| {
        u.split("://")
            .nth(1)
            .and_then(|r| r.split('/').next())
            .map(str::to_ascii_lowercase)
    };
    host(url).is_some() && host(url) == host(site)
}

/// What a site's token is sealed for.
fn seal_context(project: ProjectId, url: &str) -> String {
    format!("page-site:{project}:{url}")
}

impl ImportService {
    /// The running tracker `tracker`, when it reads pages.
    fn pages_tracker(&self, tracker: &str) -> ServiceResult<std::sync::Arc<crate::services::trackers::WasmTracker>> {
        let found = self.trackers.get(tracker).filter(|t| t.info().pages.is_some());
        found.ok_or_else(|| {
            ServiceError::Invalid(format!(
                "No plugin that reads pages is installed and on for {} (Marketplace → Installed)",
                self.trackers.label(tracker)
            ))
        })
    }

    pub async fn page_sites(&self, project: ProjectId) -> ServiceResult<PageSites> {
        let sites = self.store.page_sites().list_for_project(project).await?;
        let providers = self
            .trackers
            .running()
            .into_iter()
            .filter_map(|t| {
                Some(PagesProvider {
                    tracker: t.info().id.clone(),
                    pages: t.info().pages.clone()?,
                })
            })
            .collect();
        Ok(PageSites {
            sites: sites.iter().map(PageSiteView::from).collect(),
            providers,
        })
    }

    /// Signs in to the site first: a site is saved only once it answers as the account.
    pub async fn save_page_site(&self, project: ProjectId, input: PageSiteInput) -> ServiceResult<String> {
        let url = input.url.trim().trim_end_matches('/').to_owned();
        let token = input.token.trim();
        if url.is_empty() || token.is_empty() {
            return Err(ServiceError::Invalid("give the site's address and a token".into()));
        }
        let creds = Credentials {
            username: input.username.trim().to_owned(),
            token: Some(token.to_owned()),
        };
        let said = self
            .pages_tracker(&input.tracker)?
            .page_check(&url, &creds)
            .await
            .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        let sealed = self
            .secrets
            .seal(token, &seal_context(project, &url))
            .map_err(ServiceError::Internal)?;
        self.store
            .page_sites()
            .save(&PageSite {
                id: PageSiteId::new(),
                project_id: project,
                tracker: input.tracker,
                url,
                username: creds.username,
                token: sealed,
                created_at: now_unix(),
            })
            .await?;
        Ok(said)
    }

    pub async fn delete_page_site(&self, project: ProjectId, id: PageSiteId) -> ServiceResult<()> {
        if !self.store.page_sites().delete(project, id).await? {
            return Err(ServiceError::NotFound);
        }
        Ok(())
    }

    /// The page at `url` from the project's site it is on: None when no site
    /// serves it or it couldn't be read, Some(None) when it is gone.
    pub async fn site_page(&self, project: ProjectId, url: &str) -> ServiceResult<Option<Option<SitePage>>> {
        for site in self.store.page_sites().list_for_project(project).await? {
            if !serves(&site.url, url) {
                continue;
            }
            let Ok(tracker) = self.pages_tracker(&site.tracker) else {
                continue;
            };
            let token = self
                .secrets
                .open_sealed(&site.token, &seal_context(project, &site.url))
                .map_err(|e| ServiceError::Invalid(e.to_string()))?;
            let creds = Credentials {
                username: site.username.clone(),
                token: Some(token),
            };
            match tracker.page(&site.url, &creds, url).await {
                Ok(page) => return Ok(Some(page)),
                Err(e) => tracing::debug!(error = %e, url, "reading a page of a site failed"),
            }
        }
        Ok(None)
    }
}
