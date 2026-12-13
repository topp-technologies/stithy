use anyhow::bail;
use serde::Deserialize;
use serde_json::json;
use stithy_core::{
    CheckState, Checks, Credentials, ExternalItem, ExternalLink, ForgeComment, ImportSource, Importer, LinkKind,
    NewPullRequest, PullRequestActivity, ReplyTo, ReviewVerdict,
};
use stithy_trackers::http::{Client, Method, RequestBuilder};

use stithy_trackers::{bitbucket_repo, encode_segment, get_json, quote_reply};

/// Activities of one pull request read at most.
const MAX_ACTIVITIES: usize = 1000;

/// Bitbucket Data Center (and Server): the pull requests of task branches,
/// opened, watched and answered. It has no issues to import.
pub struct Bitbucket {
    http: Client,
}

#[derive(Deserialize)]
struct Page<T> {
    values: Vec<T>,
    #[serde(default, rename = "isLastPage")]
    is_last_page: bool,
    #[serde(default, rename = "nextPageStart")]
    next_page_start: Option<u64>,
}

#[derive(Deserialize)]
struct Pull {
    id: u64,
    title: String,
    state: String,
    #[serde(default)]
    draft: bool,
    links: Links,
    #[serde(rename = "fromRef")]
    from_ref: Ref,
}

#[derive(Deserialize)]
struct Ref {
    #[serde(default, rename = "latestCommit")]
    latest_commit: Option<String>,
}

#[derive(Deserialize, Default)]
struct Links {
    #[serde(default, rename = "self")]
    own: Vec<Href>,
}

#[derive(Deserialize)]
struct Href {
    href: String,
}

#[derive(Deserialize)]
struct User {
    name: String,
}

#[derive(Deserialize)]
struct Activity {
    id: u64,
    action: String,
    #[serde(rename = "createdDate")]
    created_date: i64,
    user: User,
    comment: Option<Comment>,
    #[serde(rename = "commentAnchor")]
    comment_anchor: Option<Anchor>,
}

#[derive(Deserialize)]
struct Comment {
    id: u64,
    text: String,
    author: User,
    #[serde(rename = "createdDate")]
    created_date: i64,
    #[serde(default)]
    comments: Vec<Comment>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default, rename = "threadResolved")]
    thread_resolved: bool,
}

#[derive(Deserialize)]
struct Anchor {
    path: Option<String>,
    line: Option<i64>,
}

#[derive(Deserialize)]
struct BuildStatus {
    state: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

impl Bitbucket {
    pub fn new(http: Client) -> Self {
        Self { http }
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
            bail!("the Bitbucket address should start with https://");
        }
        let req = self
            .http
            .request(method, format!("{base}{path}"))
            .header("accept", "application/json");
        Ok(match (&creds.token, creds.username.trim()) {
            // A personal access token alone is a bearer token; with a user name, basic auth.
            (Some(token), "") => req.bearer_auth(token),
            (Some(token), user) => req.basic_auth(user, Some(token)),
            (None, _) => req,
        })
    }

    fn get(&self, source: &ImportSource, creds: &Credentials, path: &str) -> anyhow::Result<RequestBuilder> {
        self.request(Method::GET, source, creds, path)
    }

    /// `/rest/api/1.0/projects/<p>/repos/<r>` of the source.
    fn repo_api(source: &ImportSource) -> anyhow::Result<(String, String)> {
        let Some(repo) = bitbucket_repo(&source.query) else {
            bail!("the repository should look like PROJECT/repo");
        };
        let (project, slug) = repo.split_once('/').unwrap_or_default();
        Ok((
            format!(
                "/rest/api/1.0/projects/{}/repos/{}",
                encode_segment(project),
                encode_segment(slug)
            ),
            repo,
        ))
    }

    async fn link(&self, source: &ImportSource, creds: &Credentials, repo: &str, pr: &Pull) -> ExternalLink {
        self.link_checks(source, creds, repo, pr).await.0
    }

    /// The link, and the build statuses of its head commit while it is open.
    async fn link_checks(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        repo: &str,
        pr: &Pull,
    ) -> (ExternalLink, Option<Checks>) {
        let state = match pr.state.as_str() {
            "MERGED" => "merged",
            "DECLINED" => "closed",
            _ if pr.draft => "draft",
            _ => "open",
        };
        let checks = match (&pr.from_ref.latest_commit, state) {
            (Some(sha), "open" | "draft") => self.ci(source, creds, sha).await.unwrap_or(None),
            _ => None,
        };
        let link = ExternalLink {
            kind: LinkKind::PullRequest,
            provider: "bitbucket".into(),
            external_id: format!("{repo}#{}", pr.id),
            url: pr.links.own.first().map(|h| h.href.clone()).unwrap_or_default(),
            title: pr.title.clone(),
            state: state.into(),
            phase: None,
            ci: checks.as_ref().map(Checks::badge),
        };
        (link, checks)
    }

    async fn ci(&self, source: &ImportSource, creds: &Credentials, sha: &str) -> anyhow::Result<Option<Checks>> {
        let page: Page<BuildStatus> = get_json(
            "Bitbucket",
            self.get(
                source,
                creds,
                &format!("/rest/build-status/1.0/commits/{}", encode_segment(sha)),
            )?,
        )
        .await?;
        Ok(Checks::combine(page.values.into_iter().map(|b| {
            let state = match b.state.as_str() {
                "FAILED" => CheckState::Failed,
                "INPROGRESS" => CheckState::Pending,
                _ => CheckState::Passed,
            };
            (b.name.or(b.key).unwrap_or_else(|| "build".into()), b.url, state)
        })))
    }

    async fn pull(&self, source: &ImportSource, creds: &Credentials, number: u64) -> anyhow::Result<Pull> {
        let (api, _) = Self::repo_api(source)?;
        get_json(
            "Bitbucket",
            self.get(source, creds, &format!("{api}/pull-requests/{number}"))?,
        )
        .await
    }
}

/// A comment and its replies, flattened: each with its thread (the first comment) and parent.
fn flatten(
    comment: &Comment,
    thread: u64,
    parent: Option<u64>,
    anchor: Option<&Anchor>,
    url: &str,
    out: &mut Vec<ForgeComment>,
) {
    let resolved = comment.thread_resolved || comment.state.as_deref() == Some("RESOLVED");
    if !out.iter().any(|c| c.external_id == format!("comment:{}", comment.id)) {
        out.push(ForgeComment {
            external_id: format!("comment:{}", comment.id),
            thread: Some(format!("comment:{thread}")),
            in_reply_to: parent.map(|p| format!("comment:{p}")),
            author: comment.author.name.clone(),
            body: comment.text.clone(),
            path: anchor.and_then(|a| a.path.clone()),
            line: anchor.and_then(|a| a.line),
            url: (!url.is_empty()).then(|| format!("{url}?commentId={}", comment.id)),
            verdict: None,
            resolved,
            created_at: comment.created_date / 1000,
        });
    }
    for reply in &comment.comments {
        flatten(reply, thread, Some(comment.id), anchor, url, out);
    }
}

#[async_trait::async_trait]
impl Importer for Bitbucket {
    /// `projects/<P>/repos/<r>/pull-requests/<n>` (`users/<u>/…` for personal ones).
    async fn link(&self, url: &str) -> anyhow::Result<Option<(stithy_core::LinkKind, String)>> {
        let Some((_, segments)) = stithy_trackers::reference::segments(url) else {
            return Ok(None);
        };
        let Some(at) = segments.iter().position(|s| s == "pull-requests").filter(|at| *at >= 4) else {
            return Ok(None);
        };
        if segments[at - 2] != "repos" {
            return Ok(None);
        }
        let owner = match segments[at - 4].as_str() {
            "projects" => segments[at - 3].clone(),
            "users" => format!("~{}", segments[at - 3]),
            _ => return Ok(None),
        };
        let number = segments.get(at + 1).and_then(|n| n.parse::<u64>().ok());
        Ok(number.map(|n| {
            (
                stithy_core::LinkKind::PullRequest,
                format!("{owner}/{}#{n}", segments[at - 1]),
            )
        }))
    }

    async fn query(&self, query: &str) -> anyhow::Result<String> {
        bitbucket_repo(query).ok_or_else(|| anyhow::anyhow!("the repository should look like PROJECT/repo"))
    }

    /// A host with bitbucket in its name, not Bitbucket Cloud's.
    async fn address(&self, remote: &str) -> anyhow::Result<Option<String>> {
        Ok(stithy_trackers::reference::host(remote)
            .filter(|h| h.contains("bitbucket") && h != "bitbucket.org")
            .map(|h| format!("https://{h}")))
    }

    async fn repository(&self, url: &str) -> anyhow::Result<Option<String>> {
        Ok(bitbucket_repo(url))
    }

    async fn check(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<String> {
        #[derive(Deserialize)]
        struct Repo {
            slug: String,
            project: Project,
        }
        #[derive(Deserialize)]
        struct Project {
            key: String,
        }
        let (api, _) = Self::repo_api(source)?;
        let found: Repo = get_json("Bitbucket", self.get(source, creds, &api)?).await?;
        let who = match creds.token {
            Some(_) => {
                let res = stithy_trackers::send(
                    "Bitbucket",
                    self.get(source, creds, "/plugins/servlet/applinks/whoami")?,
                )
                .await?;
                let name = res.text().await.unwrap_or_default();
                match name.trim() {
                    "" => "Signed in".to_owned(),
                    name => format!("Signed in as {name}"),
                }
            }
            None => "No token: public repositories only".into(),
        };
        Ok(format!(
            "{who}. Found {}/{}. Bitbucket has no issues to import; its pull requests are linked.",
            found.project.key, found.slug
        ))
    }

    async fn fetch(&self, _source: &ImportSource, _creds: &Credentials) -> anyhow::Result<Vec<ExternalItem>> {
        Ok(Vec::new())
    }

    async fn pull_requests(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        branch: &str,
    ) -> anyhow::Result<Vec<ExternalLink>> {
        let (api, repo) = Self::repo_api(source)?;
        let at = format!("refs/heads/{branch}");
        let page: Page<Pull> = get_json(
            "Bitbucket",
            self.get(source, creds, &format!("{api}/pull-requests"))?.query(&[
                ("state", "ALL"),
                ("direction", "OUTGOING"),
                ("at", at.as_str()),
                ("limit", "10"),
            ]),
        )
        .await?;
        let mut out = Vec::new();
        for pr in &page.values {
            out.push(self.link(source, creds, &repo, pr).await);
        }
        Ok(out)
    }

    async fn pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<ExternalLink>> {
        let (_, repo) = Self::repo_api(source)?;
        let pr = self.pull(source, creds, number).await?;
        Ok(Some(self.link(source, creds, &repo, &pr).await))
    }

    async fn open_pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        new: &NewPullRequest,
    ) -> anyhow::Result<ExternalLink> {
        let (api, repo) = Self::repo_api(source)?;
        let pr: Pull = get_json(
            "Bitbucket",
            self.request(Method::POST, source, creds, &format!("{api}/pull-requests"))?
                .json(&json!({
                    "title": new.title,
                    "description": new.body,
                    "draft": new.draft,
                    "fromRef": {"id": format!("refs/heads/{}", new.branch)},
                    "toRef": {"id": format!("refs/heads/{}", new.base)},
                })),
        )
        .await?;
        Ok(self.link(source, creds, &repo, &pr).await)
    }

    async fn pull_request_activity(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<PullRequestActivity>> {
        let (api, repo) = Self::repo_api(source)?;
        let pr = self.pull(source, creds, number).await?;
        let (link, checks) = self.link_checks(source, creds, &repo, &pr).await;
        let url = link.url.trim_end_matches("/overview").to_owned();
        let mut comments = Vec::new();
        let mut start = 0u64;
        let mut read = 0usize;
        loop {
            let page: Page<Activity> = get_json(
                "Bitbucket",
                self.get(source, creds, &format!("{api}/pull-requests/{number}/activities"))?
                    .query(&[("start", start.to_string()), ("limit", "100".to_owned())]),
            )
            .await?;
            read += page.values.len();
            for a in &page.values {
                match a.action.as_str() {
                    "COMMENTED" => {
                        if let Some(c) = &a.comment {
                            flatten(c, c.id, None, a.comment_anchor.as_ref(), &url, &mut comments);
                        }
                    }
                    "APPROVED" | "REVIEWED" => comments.push(ForgeComment {
                        external_id: format!("{}:{}", a.action.to_lowercase(), a.id),
                        thread: None,
                        in_reply_to: None,
                        author: a.user.name.clone(),
                        body: String::new(),
                        path: None,
                        line: None,
                        url: (!url.is_empty()).then(|| url.clone()),
                        // "Reviewed" is Bitbucket's "needs work".
                        verdict: Some(if a.action == "APPROVED" {
                            ReviewVerdict::Approved
                        } else {
                            ReviewVerdict::ChangesRequested
                        }),
                        resolved: false,
                        created_at: a.created_date / 1000,
                    }),
                    _ => {}
                }
            }
            match page.next_page_start {
                Some(next) if !page.is_last_page && read < MAX_ACTIVITIES => start = next,
                _ => break,
            }
        }
        comments.sort_by_key(|c| c.created_at);
        Ok(Some(PullRequestActivity {
            link,
            head: pr.from_ref.latest_commit,
            comments,
            checks,
        }))
    }

    async fn commit_checks(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        sha: &str,
    ) -> anyhow::Result<Option<Checks>> {
        self.ci(source, creds, sha).await
    }

    async fn reply(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
        to: ReplyTo<'_>,
        body: &str,
    ) -> anyhow::Result<String> {
        #[derive(Deserialize)]
        struct Created {
            id: u64,
        }
        let (api, _) = Self::repo_api(source)?;
        let payload = match to
            .external_id
            .strip_prefix("comment:")
            .and_then(|id| id.parse::<u64>().ok())
        {
            Some(parent) => json!({"text": body, "parent": {"id": parent}}),
            // An approval or a review has nothing to reply under: a comment of its own.
            None => json!({"text": quote_reply(to, body)}),
        };
        let created: Created = get_json(
            "Bitbucket",
            self.request(
                Method::POST,
                source,
                creds,
                &format!("{api}/pull-requests/{number}/comments"),
            )?
            .json(&payload),
        )
        .await?;
        Ok(format!("comment:{}", created.id))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::extract::{Path, Query, State};
    use axum::http::HeaderMap;
    use axum::routing::{get, post};
    use serde_json::{Value, json};
    use stithy_core::{ImportOptions, ImportSourceId, ProjectId};

    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn recognises_pull_request_addresses() {
        let bitbucket = Bitbucket::new(client());
        let link = |url: &'static str| {
            let bitbucket = &bitbucket;
            async move { Importer::link(bitbucket, url).await.unwrap() }
        };
        assert_eq!(
            link("https://bb.acme.com/projects/PRJ/repos/app/pull-requests/7/overview").await,
            Some((stithy_core::LinkKind::PullRequest, "PRJ/app#7".into()))
        );
        assert_eq!(
            link("https://bb.acme.com/users/tom/repos/dots/pull-requests/2").await,
            Some((stithy_core::LinkKind::PullRequest, "~tom/dots#2".into()))
        );
        assert_eq!(link("https://bb.acme.com/projects/PRJ/repos/app/browse").await, None);
    }
    use stithy_trackers::testutil::{client, serve};

    fn source(base: &str) -> ImportSource {
        ImportSource {
            id: ImportSourceId::new(),
            project_id: ProjectId::new(),
            tracker: "bitbucket".into(),
            name: "Bitbucket".into(),
            base_url: base.into(),
            username: String::new(),
            has_token: true,
            query: "PRJ/app".into(),
            options: ImportOptions::default(),
            target_state: None,
            workflow_rules: Vec::new(),
            label_map: Vec::new(),
            import_labels: false,
            extra_labels: Vec::new(),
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

    fn pr(state: &str) -> Value {
        json!({
            "id": 7, "title": "Monthly report", "state": state, "draft": false,
            "links": {"self": [{"href": "https://bb.acme.com/projects/PRJ/repos/app/pull-requests/7/overview"}]},
            "fromRef": {"latestCommit": "abc123"}
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn opens_watches_and_replies() {
        let posted: Arc<Mutex<Vec<Value>>> = Arc::default();
        let api = "/rest/api/1.0/projects/PRJ/repos/app";
        let app = Router::new()
            .route(
                &format!("{api}/pull-requests"),
                post(|State(p): State<Arc<Mutex<Vec<Value>>>>, headers: HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                    assert_eq!(headers["authorization"], "Bearer tok");
                    p.lock().unwrap().push(body);
                    axum::Json(pr("OPEN"))
                })
                .get(|Query(q): Query<std::collections::HashMap<String, String>>| async move {
                    assert_eq!(q["at"], "refs/heads/task-1");
                    axum::Json(json!({"values": [pr("OPEN")], "isLastPage": true}))
                }),
            )
            .route(&format!("{api}/pull-requests/{{n}}"), get(|| async { axum::Json(pr("OPEN")) }))
            .route(
                &format!("{api}/pull-requests/{{n}}/activities"),
                get(|| async {
                    axum::Json(json!({"isLastPage": true, "values": [
                        {"id": 1, "action": "COMMENTED", "createdDate": 1_000_000, "user": {"name": "ann"},
                         "comment": {"id": 10, "text": "Rename this", "author": {"name": "ann"}, "createdDate": 1_000_000,
                                     "comments": [{"id": 11, "text": "Agreed", "author": {"name": "bob"}, "createdDate": 2_000_000}]},
                         "commentAnchor": {"path": "src/report.rs", "line": 12}},
                        {"id": 2, "action": "APPROVED", "createdDate": 3_000_000, "user": {"name": "bob"}},
                        {"id": 3, "action": "OPENED", "createdDate": 500_000, "user": {"name": "tom"}}
                    ]}))
                }),
            )
            .route(
                &format!("{api}/pull-requests/{{n}}/comments"),
                post(|State(p): State<Arc<Mutex<Vec<Value>>>>, Path(n): Path<u64>, axum::Json(body): axum::Json<Value>| async move {
                    assert_eq!(n, 7);
                    p.lock().unwrap().push(body);
                    axum::Json(json!({"id": 12}))
                }),
            )
            .route("/rest/build-status/1.0/commits/{sha}", get(|| async {
                axum::Json(json!({"values": [{"state": "SUCCESSFUL"}, {"state": "INPROGRESS"}]}))
            }))
            .with_state(posted.clone());
        let base = serve(app).await;
        let bb = Bitbucket::new(client());
        let src = source(&base);
        let creds = Credentials {
            username: String::new(),
            token: Some("tok".into()),
        };

        let pending = bb.commit_checks(&src, &creds, "abc").await.unwrap().unwrap();
        assert_eq!(pending.outcome(), "pending");

        let link = bb
            .open_pull_request(
                &src,
                &creds,
                &NewPullRequest {
                    branch: "task-1".into(),
                    base: "main".into(),
                    title: "Monthly report".into(),
                    body: "Adds it".into(),
                    draft: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(link.external_id, "PRJ/app#7");
        assert_eq!(link.ci.as_deref(), Some("pending"));
        assert_eq!(posted.lock().unwrap()[0]["fromRef"]["id"], "refs/heads/task-1");
        assert_eq!(bb.pull_requests(&src, &creds, "task-1").await.unwrap().len(), 1);

        let activity = bb.pull_request_activity(&src, &creds, 7).await.unwrap().unwrap();
        assert_eq!(activity.head.as_deref(), Some("abc123"));
        let ids: Vec<_> = activity.comments.iter().map(|c| c.external_id.as_str()).collect();
        assert_eq!(ids, ["comment:10", "comment:11", "approved:2"]);
        let reply = &activity.comments[1];
        assert_eq!(reply.thread.as_deref(), Some("comment:10"));
        assert_eq!(reply.in_reply_to.as_deref(), Some("comment:10"));
        assert_eq!(reply.path.as_deref(), Some("src/report.rs"));
        assert_eq!(activity.comments[2].verdict, Some(ReviewVerdict::Approved));

        let first = &activity.comments[0];
        let to = ReplyTo {
            external_id: &first.external_id,
            thread: first.thread.as_deref(),
            author: &first.author,
            body: &first.body,
        };
        let id = bb.reply(&src, &creds, 7, to, "Done in abc123.").await.unwrap();
        assert_eq!(id, "comment:12");
        assert_eq!(
            posted.lock().unwrap()[1],
            json!({"text": "Done in abc123.", "parent": {"id": 10}})
        );
    }
}
