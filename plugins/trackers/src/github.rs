use crate::http::{Client, Method, RequestBuilder, StatusCode};
use anyhow::bail;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use stithy_core::{
    CheckState, Checks, Credentials, ExternalComment, ExternalItem, ExternalLink, ExternalPerson, ForgeComment,
    ImportSource, Importer, LinkKind, NewPullRequest, PullRequestActivity, ReplyTo, ReviewVerdict,
};

use crate::jira::matches;
use crate::{MAX_ITEMS, get_json, quote_reply, require_repo, unix_time};

/// Pages of comments read per kind, at most.
const MAX_PAGES: usize = 5;

const PAGE: usize = 100;

/// GitHub (and GitHub Enterprise at `https://host/api/v3`) issues, and the
/// pull requests of task branches.
pub struct GitHub {
    http: Client,
}

#[derive(Deserialize)]
struct Issue {
    number: u64,
    title: String,
    #[serde(default)]
    body: Option<String>,
    state: String,
    html_url: String,
    #[serde(default)]
    labels: Vec<Label>,
    /// Set when the "issue" is a pull request; those aren't imported.
    pull_request: Option<serde_json::Value>,
    #[serde(default)]
    assignee: Option<Author>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    comments: Option<u32>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
struct Pull {
    number: u64,
    title: String,
    state: String,
    #[serde(default)]
    draft: bool,
    merged_at: Option<String>,
    html_url: String,
    head: Head,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
}

#[derive(Deserialize)]
struct Author {
    login: String,
}

/// A comment on a line of the diff.
#[derive(Deserialize)]
struct ReviewComment {
    id: u64,
    in_reply_to_id: Option<u64>,
    user: Author,
    body: String,
    path: Option<String>,
    line: Option<i64>,
    original_line: Option<i64>,
    html_url: String,
    created_at: String,
}

/// The answer to the query of a pull request's line threads (GraphQL).
#[derive(Deserialize)]
struct ThreadsAnswer {
    data: Option<ThreadsData>,
}

#[derive(Deserialize)]
struct ThreadsData {
    repository: Option<ThreadsRepo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadsRepo {
    pull_request: Option<ThreadsPull>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadsPull {
    review_threads: Connection<ReviewThread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    nodes: Vec<T>,
    #[serde(default)]
    page_info: Option<PageInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewThread {
    is_resolved: bool,
    comments: Connection<ThreadComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadComment {
    database_id: Option<u64>,
}

const THREADS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviewThreads(first: 100, after: $after) {
        nodes { isResolved comments(first: 1) { nodes { databaseId } } }
        pageInfo { hasNextPage endCursor }
      }
    }
  }
}";

/// A comment on the conversation.
#[derive(Deserialize)]
struct IssueComment {
    id: u64,
    user: Author,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    created_at: String,
    #[serde(default)]
    updated_at: Option<String>,
}

#[derive(Deserialize)]
struct Review {
    id: u64,
    user: Option<Author>,
    #[serde(default)]
    body: Option<String>,
    state: String,
    html_url: String,
    submitted_at: Option<String>,
}

#[derive(Deserialize)]
struct Created {
    id: u64,
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    #[serde(default)]
    name: String,
    status: String,
    conclusion: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct CombinedStatus {
    #[serde(default)]
    statuses: Vec<CommitStatus>,
}

#[derive(Deserialize)]
struct CommitStatus {
    #[serde(default)]
    context: String,
    state: String,
    #[serde(default)]
    target_url: Option<String>,
}

impl GitHub {
    pub fn new(http: Client) -> Self {
        Self { http }
    }

    fn get(&self, source: &ImportSource, creds: &Credentials, path: &str) -> anyhow::Result<RequestBuilder> {
        self.request(Method::GET, source, creds, path)
    }

    fn request(
        &self,
        method: Method,
        source: &ImportSource,
        creds: &Credentials,
        path: &str,
    ) -> anyhow::Result<RequestBuilder> {
        let base = source.api_base();
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            bail!("the API address should start with https://");
        }
        let req = self
            .http
            .request(method, format!("{base}{path}"))
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        Ok(match &creds.token {
            Some(token) => req.bearer_auth(token),
            None => req,
        })
    }

    async fn link(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        repo: &str,
        pr: Pull,
    ) -> anyhow::Result<ExternalLink> {
        Ok(self.link_checks(source, creds, repo, pr).await?.0)
    }

    /// The link, and the checks of its head commit while it is open.
    async fn link_checks(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        repo: &str,
        pr: Pull,
    ) -> anyhow::Result<(ExternalLink, Option<Checks>)> {
        let state = if pr.merged_at.is_some() {
            "merged"
        } else if pr.state == "closed" {
            "closed"
        } else if pr.draft {
            "draft"
        } else {
            "open"
        };
        // Checks only matter while the pull request is still open.
        let checks = if matches!(state, "open" | "draft") {
            self.ci(source, creds, repo, &pr.head.sha).await.unwrap_or(None)
        } else {
            None
        };
        let link = ExternalLink {
            kind: LinkKind::PullRequest,
            provider: "github".into(),
            external_id: format!("{repo}#{}", pr.number),
            url: pr.html_url,
            title: pr.title,
            state: state.into(),
            phase: None,
            ci: checks.as_ref().map(Checks::badge),
        };
        Ok((link, checks))
    }

    /// The first comments of the pull request's resolved line threads. Only
    /// GraphQL says which are resolved; GitHub Enterprise serves it at
    /// `/api/graphql` next to `/api/v3`.
    async fn resolved_threads(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        repo: &str,
        number: u64,
    ) -> anyhow::Result<std::collections::HashSet<u64>> {
        let base = source.api_base();
        let url = match base.strip_suffix("/api/v3") {
            Some(host) => format!("{host}/api/graphql"),
            None => format!("{base}/graphql"),
        };
        let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
        let mut resolved = std::collections::HashSet::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut req = self.http.post(&url).json(&json!({
                "query": THREADS_QUERY,
                "variables": { "owner": owner, "name": name, "number": number, "after": after },
            }));
            if let Some(token) = &creds.token {
                req = req.bearer_auth(token);
            }
            let answer: ThreadsAnswer = get_json("GitHub", req).await?;
            let Some(threads) = answer
                .data
                .and_then(|d| d.repository)
                .and_then(|r| r.pull_request)
                .map(|p| p.review_threads)
            else {
                break;
            };
            resolved.extend(
                threads
                    .nodes
                    .iter()
                    .filter(|t| t.is_resolved)
                    .filter_map(|t| t.comments.nodes.first().and_then(|c| c.database_id)),
            );
            match threads.page_info {
                Some(PageInfo {
                    has_next_page: true,
                    end_cursor: Some(cursor),
                }) => after = Some(cursor),
                _ => break,
            }
        }
        Ok(resolved)
    }

    /// Every page of a list, up to [`MAX_PAGES`].
    async fn all<T: DeserializeOwned>(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        path: &str,
    ) -> anyhow::Result<Vec<T>> {
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let items: Vec<T> = get_json(
                "GitHub",
                self.get(source, creds, path)?
                    .query(&[("per_page", PAGE.to_string()), ("page", page.to_string())]),
            )
            .await?;
            let full = items.len() == PAGE;
            out.extend(items);
            if !full {
                break;
            }
        }
        Ok(out)
    }

    /// Check runs (GitHub Actions) of the head commit, else its commit statuses.
    async fn ci(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        repo: &str,
        sha: &str,
    ) -> anyhow::Result<Option<Checks>> {
        let runs: CheckRuns = get_json(
            "GitHub",
            self.get(source, creds, &format!("/repos/{repo}/commits/{sha}/check-runs"))?
                .query(&[("per_page", "100")]),
        )
        .await?;
        if !runs.check_runs.is_empty() {
            return Ok(Checks::combine(runs.check_runs.into_iter().map(|r| {
                let state = match (r.status.as_str(), r.conclusion.as_deref()) {
                    (_, Some("failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure")) => {
                        CheckState::Failed
                    }
                    ("completed", _) => CheckState::Passed,
                    _ => CheckState::Pending,
                };
                (r.name, r.html_url, state)
            })));
        }
        let status: CombinedStatus = get_json(
            "GitHub",
            self.get(source, creds, &format!("/repos/{repo}/commits/{sha}/status"))?,
        )
        .await?;
        Ok(Checks::combine(status.statuses.into_iter().map(|s| {
            let state = match s.state.as_str() {
                "success" => CheckState::Passed,
                "pending" => CheckState::Pending,
                _ => CheckState::Failed,
            };
            (s.context, s.target_url, state)
        })))
    }
}

fn item(repo: &str, i: Issue) -> ExternalItem {
    ExternalItem {
        external_id: i.number.to_string(),
        key: format!("{repo}#{}", i.number),
        title: i.title,
        description: i.body.unwrap_or_default(),
        labels: i.labels.into_iter().map(|l| l.name).collect(),
        phase: if i.state == "closed" { "done" } else { "todo" }.into(),
        issue_type: String::new(),
        status: i.state,
        url: i.html_url,
        assignee: i.assignee.map(person),
        updated_at: i.updated_at.as_deref().map_or(0, unix_time),
        comment_count: i.comments,
        comments: None,
    }
}

fn person(a: Author) -> ExternalPerson {
    ExternalPerson {
        id: a.login.clone(),
        name: a.login.clone(),
        login: Some(a.login),
        email: None,
    }
}

#[async_trait::async_trait]
impl Importer for GitHub {
    async fn link(&self, url: &str) -> anyhow::Result<Option<(stithy_core::LinkKind, String)>> {
        Ok(crate::reference::github_link(url))
    }

    async fn query(&self, query: &str) -> anyhow::Result<String> {
        stithy_core::repo_path(query).ok_or_else(|| anyhow::anyhow!("the repository should look like owner/name"))
    }

    async fn address(&self, remote: &str) -> anyhow::Result<Option<String>> {
        Ok((crate::reference::host(remote).as_deref() == Some("github.com"))
            .then(|| "https://api.github.com".to_owned()))
    }

    async fn repository(&self, url: &str) -> anyhow::Result<Option<String>> {
        Ok(stithy_core::repo_path(url))
    }

    async fn issue(
        &self,
        source: &stithy_core::ImportSource,
        creds: &stithy_core::Credentials,
        reference: &str,
        url: Option<&str>,
        alone: bool,
    ) -> anyhow::Result<Option<Option<stithy_core::ExternalItem>>> {
        let Some(number) = crate::reference::forge_issue(source, reference, url, alone) else {
            return Ok(None);
        };
        Ok(Some(
            self.items(source, creds, &[number.to_string()])
                .await?
                .into_iter()
                .next(),
        ))
    }

    async fn webhook(
        &self,
        _source: &stithy_core::ImportSource,
        secret: &str,
        delivery: &stithy_core::WebhookDelivery,
    ) -> anyhow::Result<stithy_core::WebhookOutcome> {
        Ok(crate::webhook::read(crate::webhook::Kind::Github, secret, delivery))
    }

    async fn check(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<String> {
        #[derive(Deserialize)]
        struct User {
            login: String,
        }
        #[derive(Deserialize)]
        struct Repo {
            full_name: String,
        }
        let repo = require_repo(&source.query)?;
        let who = match creds.token {
            Some(_) => {
                let me: User = get_json("GitHub", self.get(source, creds, "/user")?).await?;
                format!("Signed in as {}", me.login)
            }
            None => "No token: public repositories only, 60 requests per hour".into(),
        };
        let found: Repo = get_json("GitHub", self.get(source, creds, &format!("/repos/{repo}"))?).await?;
        let issues = if source.options.issues {
            format!(" {}", matches(self.fetch(source, creds).await?.len()))
        } else {
            String::new()
        };
        Ok(format!("{who}. Found {}.{issues}", found.full_name))
    }

    async fn fetch(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<Vec<ExternalItem>> {
        if !source.options.issues {
            return Ok(Vec::new());
        }
        let repo = require_repo(&source.query)?;
        let o = &source.options;
        // Its filters, as its manifest declares them (`[[tracker.filters]]`).
        let state = match o.filter("state") {
            Some("closed") => "closed",
            Some("all") => "all",
            _ => "open",
        };
        let per_page = PAGE.to_string();
        let mut items = Vec::new();
        for page in 1.. {
            let page = page.to_string();
            let mut query = vec![("state", state), ("per_page", &per_page), ("page", &page)];
            if let Some(a) = o.filter("assignee") {
                query.push(("assignee", a.trim()));
            }
            if let Some(l) = o.filter("labels") {
                query.push(("labels", l.trim()));
            }
            let issues: Vec<Issue> = get_json(
                "GitHub",
                self.get(source, creds, &format!("/repos/{repo}/issues"))?.query(&query),
            )
            .await?;
            let full = issues.len() == PAGE;
            items.extend(
                issues
                    .into_iter()
                    .filter(|i| i.pull_request.is_none())
                    .map(|i| item(&repo, i)),
            );
            if !full || items.len() >= MAX_ITEMS {
                break;
            }
        }
        items.truncate(MAX_ITEMS);
        Ok(items)
    }

    async fn items(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        ids: &[String],
    ) -> anyhow::Result<Vec<ExternalItem>> {
        if !source.options.issues {
            return Ok(Vec::new());
        }
        let repo = require_repo(&source.query)?;
        let mut out = Vec::new();
        for id in ids {
            let Ok(number) = id.parse::<u64>() else { continue };
            let res = crate::send(
                "GitHub",
                self.get(source, creds, &format!("/repos/{repo}/issues/{number}"))?,
            )
            .await?;
            // Deleted or transferred: nothing to update.
            if matches!(res.status(), StatusCode::NOT_FOUND | StatusCode::GONE) {
                continue;
            }
            let issue: Issue = crate::decode("GitHub", crate::check("GitHub", res).await?).await?;
            if issue.pull_request.is_none() {
                out.push(item(&repo, issue));
            }
        }
        Ok(out)
    }

    async fn comments(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        item: &ExternalItem,
    ) -> anyhow::Result<Vec<ExternalComment>> {
        let repo = require_repo(&source.query)?;
        let talk: Vec<IssueComment> = self
            .all(
                source,
                creds,
                &format!("/repos/{repo}/issues/{}/comments", item.external_id),
            )
            .await?;
        Ok(talk
            .into_iter()
            .map(|c| {
                let created_at = unix_time(&c.created_at);
                ExternalComment {
                    external_id: format!("issue-comment:{}", c.id),
                    author: person(c.user),
                    body: c.body.unwrap_or_default(),
                    url: Some(c.html_url),
                    created_at,
                    updated_at: c.updated_at.as_deref().map_or(created_at, unix_time),
                }
            })
            .collect())
    }

    async fn pull_requests(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        branch: &str,
    ) -> anyhow::Result<Vec<ExternalLink>> {
        let repo = require_repo(&source.query)?;
        let owner = repo.split('/').next().unwrap_or_default();
        let head = format!("{owner}:{branch}");
        let pulls: Vec<Pull> = get_json(
            "GitHub",
            self.get(source, creds, &format!("/repos/{repo}/pulls"))?.query(&[
                ("state", "all"),
                ("head", head.as_str()),
                ("per_page", "10"),
            ]),
        )
        .await?;
        let mut out = Vec::new();
        for pr in pulls {
            out.push(self.link(source, creds, &repo, pr).await?);
        }
        Ok(out)
    }

    async fn pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<ExternalLink>> {
        let repo = require_repo(&source.query)?;
        let pr: Pull = get_json(
            "GitHub",
            self.get(source, creds, &format!("/repos/{repo}/pulls/{number}"))?,
        )
        .await?;
        Ok(Some(self.link(source, creds, &repo, pr).await?))
    }

    async fn open_pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        new: &NewPullRequest,
    ) -> anyhow::Result<ExternalLink> {
        let repo = require_repo(&source.query)?;
        let pr: Pull = get_json(
            "GitHub",
            self.request(Method::POST, source, creds, &format!("/repos/{repo}/pulls"))?
                .json(&json!({
                    "title": new.title,
                    "head": new.branch,
                    "base": new.base,
                    "body": new.body,
                    "draft": new.draft,
                })),
        )
        .await?;
        self.link(source, creds, &repo, pr).await
    }

    async fn pull_request_activity(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<PullRequestActivity>> {
        let repo = require_repo(&source.query)?;
        let pr: Pull = get_json(
            "GitHub",
            self.get(source, creds, &format!("/repos/{repo}/pulls/{number}"))?,
        )
        .await?;
        let head = Some(pr.head.sha.clone());
        let (link, checks) = self.link_checks(source, creds, &repo, pr).await?;
        let mut comments = Vec::new();
        let lines: Vec<ReviewComment> = self
            .all(source, creds, &format!("/repos/{repo}/pulls/{number}/comments"))
            .await?;
        // Without it (no token, a GitHub that refuses GraphQL) every thread counts as open.
        let resolved = if lines.is_empty() {
            Default::default()
        } else {
            self.resolved_threads(source, creds, &repo, number)
                .await
                .unwrap_or_default()
        };
        for c in lines {
            let root = c.in_reply_to_id.unwrap_or(c.id);
            comments.push(ForgeComment {
                external_id: format!("review-comment:{}", c.id),
                thread: Some(format!("review-comment:{root}")),
                in_reply_to: c.in_reply_to_id.map(|p| format!("review-comment:{p}")),
                author: c.user.login,
                body: c.body,
                path: c.path,
                line: c.line.or(c.original_line),
                url: Some(c.html_url),
                verdict: None,
                resolved: resolved.contains(&root),
                created_at: unix_time(&c.created_at),
            });
        }
        let talk: Vec<IssueComment> = self
            .all(source, creds, &format!("/repos/{repo}/issues/{number}/comments"))
            .await?;
        for c in talk {
            comments.push(ForgeComment {
                external_id: format!("issue-comment:{}", c.id),
                thread: None,
                in_reply_to: None,
                author: c.user.login,
                body: c.body.unwrap_or_default(),
                path: None,
                line: None,
                url: Some(c.html_url),
                verdict: None,
                resolved: false,
                created_at: unix_time(&c.created_at),
            });
        }
        let reviews: Vec<Review> = self
            .all(source, creds, &format!("/repos/{repo}/pulls/{number}/reviews"))
            .await?;
        for r in reviews {
            let verdict = match r.state.as_str() {
                "APPROVED" => Some(ReviewVerdict::Approved),
                "CHANGES_REQUESTED" => Some(ReviewVerdict::ChangesRequested),
                _ => None,
            };
            let body = r.body.unwrap_or_default();
            // A plain "comment" review only groups line comments, which come on their own.
            if verdict.is_none() && (r.state != "COMMENTED" || body.trim().is_empty()) {
                continue;
            }
            comments.push(ForgeComment {
                external_id: format!("review:{}", r.id),
                thread: None,
                in_reply_to: None,
                author: r.user.map(|u| u.login).unwrap_or_default(),
                body,
                path: None,
                line: None,
                url: Some(r.html_url),
                verdict,
                resolved: false,
                created_at: r.submitted_at.as_deref().map_or(0, unix_time),
            });
        }
        comments.sort_by_key(|c| c.created_at);
        Ok(Some(PullRequestActivity {
            link,
            head,
            comments,
            checks,
        }))
    }

    async fn set_status(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        external_id: &str,
        status: &str,
    ) -> anyhow::Result<()> {
        let close = crate::forge_close(status)?;
        let repo = require_repo(&source.query)?;
        let number: u64 = external_id
            .parse()
            .map_err(|_| anyhow::anyhow!("“{external_id}” isn't an issue number"))?;
        let req = self
            .request(Method::PATCH, source, creds, &format!("/repos/{repo}/issues/{number}"))?
            .json(&json!({ "state": if close { "closed" } else { "open" } }));
        crate::check("GitHub", crate::send("GitHub", req).await?).await?;
        Ok(())
    }

    async fn commit_checks(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        sha: &str,
    ) -> anyhow::Result<Option<Checks>> {
        let repo = require_repo(&source.query)?;
        self.ci(source, creds, &repo, sha).await
    }

    async fn reply(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
        to: ReplyTo<'_>,
        body: &str,
    ) -> anyhow::Result<String> {
        let repo = require_repo(&source.query)?;
        // A line comment's thread takes replies; everything else gets a comment that quotes it.
        let root = to
            .thread
            .unwrap_or(to.external_id)
            .strip_prefix("review-comment:")
            .and_then(|id| id.parse::<u64>().ok());
        if let Some(root) = root {
            let created: Created = get_json(
                "GitHub",
                self.request(
                    Method::POST,
                    source,
                    creds,
                    &format!("/repos/{repo}/pulls/{number}/comments/{root}/replies"),
                )?
                .json(&json!({ "body": body })),
            )
            .await?;
            return Ok(format!("review-comment:{}", created.id));
        }
        let created: Created = get_json(
            "GitHub",
            self.request(
                Method::POST,
                source,
                creds,
                &format!("/repos/{repo}/issues/{number}/comments"),
            )?
            .json(&json!({ "body": quote_reply(to, body) })),
        )
        .await?;
        Ok(format!("issue-comment:{}", created.id))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::Router;
    use axum::extract::{Path, Query};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::get;
    use serde_json::{Value, json};
    use stithy_core::{ImportOptions, ImportSourceId, ProjectId};

    use super::*;
    use crate::testutil::serve;

    fn source(base: &str) -> ImportSource {
        ImportSource {
            id: ImportSourceId::new(),
            project_id: ProjectId::new(),
            tracker: "github".into(),
            name: "GitHub".into(),
            base_url: base.into(),
            username: String::new(),
            has_token: true,
            query: "acme/app".into(),
            options: ImportOptions {
                filters: [("assignee", "ann"), ("labels", "bug")]
                    .into_iter()
                    .map(|(k, v)| (k.into(), v.into()))
                    .collect(),
                ..ImportOptions::default()
            },
            target_state: None,
            workflow_rules: Vec::new(),
            label_map: Vec::new(),
            import_labels: true,
            extra_labels: vec![],
            poll_minutes: 0,
            enabled: true,
            last_sync_at: None,
            last_result: None,
            last_error: None,
            last_change: None,
            last_change_at: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn authorized(headers: &HeaderMap) -> bool {
        headers.get("authorization").and_then(|h| h.to_str().ok()) == Some("Bearer tok")
    }

    async fn mock() -> String {
        let app = Router::new()
            .route(
                "/user",
                get(|headers: HeaderMap| async move {
                    if authorized(&headers) {
                        (StatusCode::OK, axum::Json(json!({ "login": "ann" })))
                    } else {
                        (
                            StatusCode::UNAUTHORIZED,
                            axum::Json(json!({ "message": "Bad credentials" })),
                        )
                    }
                }),
            )
            .route(
                "/repos/acme/app",
                get(|| async { axum::Json(json!({ "full_name": "acme/app" })) }),
            )
            .route(
                "/repos/acme/app/issues/1/comments",
                get(|| async {
                    axum::Json(json!([{
                        "id": 31, "user": { "login": "bob" }, "body": "Seen it too.",
                        "html_url": "https://github.com/acme/app/issues/1#issuecomment-31",
                        "created_at": "2024-05-01T09:00:00Z", "updated_at": "2024-05-01T09:30:00Z"
                    }]))
                }),
            )
            .route(
                "/repos/acme/app/issues",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    // Two pages: 100 issues (one a pull request), then one.
                    assert_eq!(
                        (q["assignee"].as_str(), q["labels"].as_str(), q["state"].as_str()),
                        ("ann", "bug", "open")
                    );
                    let page: u64 = q["page"].parse().unwrap();
                    let issues: Vec<Value> = if page == 1 {
                        (1..=100)
                            .map(|n| {
                                let mut i = json!({
                                    "number": n, "title": format!("Issue {n}"), "body": "Body", "state": "open",
                                    "html_url": format!("https://github.com/acme/app/issues/{n}"),
                                    "labels": [{ "name": "bug" }],
                                    "assignee": { "login": "ann" },
                                    "updated_at": "2024-05-01T10:00:00Z", "comments": 1
                                });
                                if n == 7 {
                                    i["pull_request"] = json!({});
                                }
                                i
                            })
                            .collect()
                    } else {
                        vec![json!({
                            "number": 101, "title": "Last", "body": null, "state": "closed",
                            "html_url": "https://github.com/acme/app/issues/101", "labels": []
                        })]
                    };
                    axum::Json(issues)
                }),
            )
            .route(
                "/repos/acme/app/pulls",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    assert_eq!(q["head"], "acme:feature/x");
                    axum::Json(json!([
                        { "number": 5, "title": "Feature X", "state": "open", "draft": false, "merged_at": null,
                          "html_url": "https://github.com/acme/app/pull/5", "head": { "sha": "abc" } },
                        { "number": 3, "title": "Older try", "state": "closed", "draft": false,
                          "merged_at": "2026-01-01T00:00:00Z",
                          "html_url": "https://github.com/acme/app/pull/3", "head": { "sha": "def" } }
                    ]))
                }),
            )
            .route(
                "/repos/acme/app/pulls/{n}",
                get(|Path(n): Path<u64>| async move {
                    axum::Json(
                        json!({ "number": n, "title": "Draft", "state": "open", "draft": true, "merged_at": null,
                        "html_url": format!("https://github.com/acme/app/pull/{n}"), "head": { "sha": "abc" } }),
                    )
                }),
            )
            .route(
                "/repos/acme/app/commits/abc/check-runs",
                get(|| async {
                    axum::Json(json!({ "check_runs": [
                        { "status": "completed", "conclusion": "success" },
                        { "status": "in_progress", "conclusion": null }
                    ] }))
                }),
            );
        serve(app).await
    }

    fn creds() -> Credentials {
        Credentials {
            username: String::new(),
            token: Some("tok".into()),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn issues_pull_requests_and_check() {
        let base = mock().await;
        let gh = GitHub::new(crate::testutil::client());
        let src = source(&base);

        let items = gh.fetch(&src, &creds()).await.unwrap();
        assert_eq!(items.len(), 100, "the pull request is skipped");
        assert_eq!(items[0].key, "acme/app#1");
        assert_eq!(items[0].labels, ["bug"]);
        assert_eq!(
            (
                items[0].assignee.as_ref().map(|a| a.id.as_str()),
                items[0].updated_at,
                items[0].comment_count
            ),
            (Some("ann"), 1_714_557_600, Some(1))
        );
        let comments = gh.comments(&src, &creds(), &items[0]).await.unwrap();
        assert_eq!(
            (
                comments[0].external_id.as_str(),
                comments[0].author.name.as_str(),
                comments[0].body.as_str(),
                comments[0].updated_at - comments[0].created_at
            ),
            ("issue-comment:31", "bob", "Seen it too.", 1800)
        );
        let last = items.last().unwrap();
        assert_eq!(
            (
                last.external_id.as_str(),
                last.phase.as_str(),
                last.description.as_str()
            ),
            ("101", "done", "")
        );

        let prs = gh.pull_requests(&src, &creds(), "feature/x").await.unwrap();
        assert_eq!(prs.len(), 2);
        assert_eq!(
            (prs[0].external_id.as_str(), prs[0].state.as_str(), prs[0].ci.as_deref()),
            ("acme/app#5", "open", Some("pending"))
        );
        assert_eq!((prs[1].state.as_str(), prs[1].ci.as_deref()), ("merged", None));
        let one = gh.pull_request(&src, &creds(), 9).await.unwrap().unwrap();
        assert_eq!(
            (one.state.as_str(), one.url.as_str()),
            ("draft", "https://github.com/acme/app/pull/9")
        );

        let msg = gh.check(&src, &creds()).await.unwrap();
        assert!(msg.starts_with("Signed in as ann. Found acme/app."), "{msg}");
        let bad = Credentials {
            token: Some("nope".into()),
            ..creds()
        };
        let err = gh.check(&src, &bad).await.unwrap_err().to_string();
        assert!(err.contains("401") && err.contains("Bad credentials"), "{err}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn opens_watches_and_replies() {
        use std::sync::{Arc, Mutex};

        use axum::extract::State;
        use axum::routing::post;

        type Posted = Arc<Mutex<Vec<(String, Value)>>>;
        let posted: Posted = Arc::default();
        let pull = || {
            json!({ "number": 5, "title": "Feature X", "state": "open", "draft": false, "merged_at": null,
                    "html_url": "https://github.com/acme/app/pull/5", "head": { "sha": "abc" } })
        };
        let app = Router::new()
            .route(
                "/repos/acme/app/pulls",
                post(move |State(p): State<Posted>, axum::Json(body): axum::Json<Value>| async move {
                    p.lock().unwrap().push(("open".into(), body));
                    axum::Json(pull())
                }),
            )
            .route("/repos/acme/app/pulls/5", get(move || async move { axum::Json(pull()) }))
            .route(
                "/repos/acme/app/pulls/5/comments",
                get(|| async {
                    axum::Json(json!([
                        { "id": 1, "in_reply_to_id": null, "user": { "login": "ann" }, "body": "Rename this",
                          "path": "src/x.rs", "line": 4, "original_line": 4,
                          "html_url": "https://github.com/acme/app/pull/5#discussion_r1", "created_at": "2026-11-01T10:00:00Z" },
                        { "id": 2, "in_reply_to_id": 1, "user": { "login": "bob" }, "body": "+1",
                          "path": "src/x.rs", "line": null, "original_line": 4,
                          "html_url": "https://github.com/acme/app/pull/5#discussion_r2", "created_at": "2026-11-01T11:00:00Z" }
                    ]))
                }),
            )
            .route(
                "/repos/acme/app/issues/5/comments",
                get(|| async {
                    axum::Json(json!([
                        { "id": 7, "user": { "login": "cy" }, "body": "Needs a changelog entry",
                          "html_url": "https://github.com/acme/app/pull/5#issuecomment-7", "created_at": "2026-11-01T12:00:00Z" }
                    ]))
                })
                .post(|State(p): State<Posted>, axum::Json(body): axum::Json<Value>| async move {
                    p.lock().unwrap().push(("issue".into(), body));
                    axum::Json(json!({ "id": 8 }))
                }),
            )
            .route(
                "/repos/acme/app/pulls/5/reviews",
                get(|| async {
                    axum::Json(json!([
                        { "id": 20, "user": { "login": "ann" }, "body": "", "state": "COMMENTED",
                          "html_url": "https://github.com/acme/app/pull/5#r20", "submitted_at": "2026-11-01T10:00:00Z" },
                        { "id": 21, "user": { "login": "dee" }, "body": "", "state": "APPROVED",
                          "html_url": "https://github.com/acme/app/pull/5#r21", "submitted_at": "2026-11-02T10:00:00Z" }
                    ]))
                }),
            )
            .route(
                "/repos/acme/app/pulls/5/comments/{root}/replies",
                post(|State(p): State<Posted>, Path(root): Path<u64>, axum::Json(body): axum::Json<Value>| async move {
                    p.lock().unwrap().push((format!("reply:{root}"), body));
                    axum::Json(json!({ "id": 3 }))
                }),
            )
            .route(
                "/repos/acme/app/commits/abc/check-runs",
                get(|| async { axum::Json(json!({ "check_runs": [] })) }),
            )
            .route(
                "/repos/acme/app/commits/abc/status",
                get(|| async { axum::Json(json!({ "state": "pending", "total_count": 0 })) }),
            )
            // The line threads, two pages: ann's is resolved, another one (not listed over REST) isn't.
            .route(
                "/graphql",
                post(|axum::Json(body): axum::Json<Value>| async move {
                    let vars = &body["variables"];
                    assert_eq!((&vars["owner"], &vars["name"], &vars["number"]), (&json!("acme"), &json!("app"), &json!(5)));
                    let thread = |resolved: bool, id: u64| json!({ "isResolved": resolved, "comments": { "nodes": [{ "databaseId": id }] } });
                    let page = if vars["after"].is_null() {
                        json!({ "nodes": [thread(false, 9)], "pageInfo": { "hasNextPage": true, "endCursor": "c1" } })
                    } else {
                        json!({ "nodes": [thread(true, 1)], "pageInfo": { "hasNextPage": false, "endCursor": null } })
                    };
                    axum::Json(json!({ "data": { "repository": { "pullRequest": { "reviewThreads": page } } } }))
                }),
            )
            .with_state(posted.clone());
        let base = serve(app).await;
        let gh = GitHub::new(crate::testutil::client());
        let src = source(&base);

        let new = NewPullRequest {
            branch: "task-1".into(),
            base: "main".into(),
            title: "Feature X".into(),
            body: "Adds X".into(),
            draft: true,
        };
        let link = gh.open_pull_request(&src, &creds(), &new).await.unwrap();
        assert_eq!(link.external_id, "acme/app#5");
        assert_eq!(posted.lock().unwrap()[0].1["head"], "task-1");
        assert_eq!(posted.lock().unwrap()[0].1["draft"], true);

        let activity = gh.pull_request_activity(&src, &creds(), 5).await.unwrap().unwrap();
        assert_eq!(activity.head.as_deref(), Some("abc"));
        let ids: Vec<_> = activity.comments.iter().map(|c| c.external_id.as_str()).collect();
        // The plain "comment" review only groups its line comments.
        assert_eq!(
            ids,
            ["review-comment:1", "review-comment:2", "issue-comment:7", "review:21"]
        );
        let reply = &activity.comments[1];
        assert_eq!(
            (reply.thread.as_deref(), reply.in_reply_to.as_deref(), reply.line),
            (Some("review-comment:1"), Some("review-comment:1"), Some(4))
        );
        assert_eq!(activity.comments[3].verdict, Some(ReviewVerdict::Approved));
        // The thread and its answer are resolved; the conversation has no threads to resolve.
        let resolved: Vec<_> = activity.comments.iter().map(|c| c.resolved).collect();
        assert_eq!(resolved, [true, true, false, false]);
        assert!(activity.comments[0].created_at > 0);

        let to = |c: &ForgeComment| -> (String, Option<String>, String, String) {
            (
                c.external_id.clone(),
                c.thread.clone(),
                c.author.clone(),
                c.body.clone(),
            )
        };
        let (id, thread, author, body) = to(&activity.comments[1]);
        let reply_to = ReplyTo {
            external_id: &id,
            thread: thread.as_deref(),
            author: &author,
            body: &body,
        };
        assert_eq!(
            gh.reply(&src, &creds(), 5, reply_to, "Renamed.").await.unwrap(),
            "review-comment:3"
        );
        let (id, thread, author, body) = to(&activity.comments[2]);
        let reply_to = ReplyTo {
            external_id: &id,
            thread: thread.as_deref(),
            author: &author,
            body: &body,
        };
        assert_eq!(
            gh.reply(&src, &creds(), 5, reply_to, "Added.").await.unwrap(),
            "issue-comment:8"
        );
        let posted = posted.lock().unwrap();
        assert_eq!(posted[1], ("reply:1".into(), json!({ "body": "Renamed." })));
        assert_eq!(
            posted[2],
            (
                "issue".into(),
                json!({ "body": "> Needs a changelog entry\n\n@cy Added." })
            )
        );
    }
}
