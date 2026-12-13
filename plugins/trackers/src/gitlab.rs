use crate::http::{Client, Method, RequestBuilder};
use anyhow::bail;
use serde::Deserialize;
use serde_json::json;
use stithy_core::{
    CheckState, Checks, Credentials, ExternalComment, ExternalItem, ExternalLink, ExternalPerson, ForgeComment,
    ImportSource, Importer, LinkKind, NewPullRequest, PullRequestActivity, ReplyTo, ReviewVerdict,
};

use crate::jira::matches;
use crate::{MAX_ITEMS, encode_segment, get_json, quote_reply, require_repo, unix_time};

/// Pages of discussions read, at most.
const MAX_PAGES: usize = 5;

const PAGE: usize = 100;

/// GitLab (gitlab.com or self-managed) issues, and the merge requests of task branches.
pub struct GitLab {
    http: Client,
}

#[derive(Deserialize)]
struct Issue {
    iid: u64,
    title: String,
    #[serde(default)]
    description: Option<String>,
    state: String,
    web_url: String,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    assignee: Option<Author>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    user_notes_count: Option<u32>,
}

#[derive(Deserialize)]
struct MergeRequest {
    iid: u64,
    title: String,
    state: String,
    #[serde(default)]
    draft: bool,
    web_url: String,
    /// Only in the single merge request answer.
    head_pipeline: Option<Pipeline>,
    #[serde(default)]
    sha: Option<String>,
}

#[derive(Deserialize)]
struct Discussion {
    id: String,
    #[serde(default)]
    notes: Vec<Note>,
}

#[derive(Deserialize)]
struct Note {
    id: u64,
    body: String,
    author: Author,
    created_at: String,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    system: bool,
    #[serde(default)]
    resolved: bool,
    position: Option<Position>,
}

#[derive(Deserialize)]
struct Position {
    new_path: Option<String>,
    new_line: Option<i64>,
    old_line: Option<i64>,
}

#[derive(Deserialize)]
struct Author {
    username: String,
    #[serde(default)]
    name: Option<String>,
}

fn person(a: Author) -> ExternalPerson {
    ExternalPerson {
        id: a.username.clone(),
        name: a
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| a.username.clone()),
        login: Some(a.username),
        email: None,
    }
}

#[derive(Deserialize)]
struct Approvals {
    #[serde(default)]
    approved_by: Vec<Approver>,
}

#[derive(Deserialize)]
struct Approver {
    user: Author,
}

#[derive(Deserialize)]
struct Created {
    id: u64,
}

#[derive(Deserialize)]
struct Pipeline {
    status: String,
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    web_url: Option<String>,
}

impl Pipeline {
    /// The pipeline as one check; none when it didn't run (skipped, manual, canceled).
    fn checks(&self) -> Option<Checks> {
        let state = match self.status.as_str() {
            "success" => CheckState::Passed,
            "failed" => CheckState::Failed,
            "canceled" | "skipped" | "manual" => return None,
            _ => CheckState::Pending,
        };
        let name = self
            .id
            .map_or_else(|| "pipeline".to_owned(), |id| format!("pipeline #{id}"));
        Checks::combine([(name, self.web_url.clone(), state)])
    }
}

impl GitLab {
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
            bail!("the GitLab address should start with https://");
        }
        let req = self.http.request(method, format!("{base}/api/v4{path}"));
        Ok(match &creds.token {
            Some(token) => req.header("private-token", token),
            None => req,
        })
    }

    fn project(source: &ImportSource) -> anyhow::Result<(String, String)> {
        let path = require_repo(&source.query)?;
        let id = encode_segment(&path);
        Ok((path, id))
    }

    fn link(path: &str, mr: MergeRequest) -> ExternalLink {
        let state = match mr.state.as_str() {
            "merged" => "merged",
            "closed" | "locked" => "closed",
            _ if mr.draft => "draft",
            _ => "open",
        };
        let ci = mr.head_pipeline.as_ref().and_then(Pipeline::checks).map(|c| c.badge());
        ExternalLink {
            kind: LinkKind::PullRequest,
            provider: "gitlab".into(),
            external_id: format!("{path}!{}", mr.iid),
            url: mr.web_url,
            title: mr.title,
            state: state.into(),
            phase: None,
            ci,
        }
    }

    async fn merge_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        iid: u64,
    ) -> anyhow::Result<MergeRequest> {
        let (_, id) = Self::project(source)?;
        get_json(
            "GitLab",
            self.get(source, creds, &format!("/projects/{id}/merge_requests/{iid}"))?,
        )
        .await
    }
}

fn item(path: &str, i: Issue) -> ExternalItem {
    ExternalItem {
        external_id: i.iid.to_string(),
        key: format!("{path}#{}", i.iid),
        title: i.title,
        description: i.description.unwrap_or_default(),
        labels: i.labels,
        phase: if i.state == "closed" { "done" } else { "todo" }.into(),
        issue_type: String::new(),
        status: if i.state == "opened" { "open".into() } else { i.state },
        url: i.web_url,
        assignee: i.assignee.map(person),
        updated_at: i.updated_at.as_deref().map_or(0, unix_time),
        comment_count: i.user_notes_count,
        comments: None,
    }
}

#[async_trait::async_trait]
impl Importer for GitLab {
    async fn link(&self, url: &str) -> anyhow::Result<Option<(stithy_core::LinkKind, String)>> {
        Ok(crate::reference::gitlab_link(url))
    }

    async fn query(&self, query: &str) -> anyhow::Result<String> {
        stithy_core::repo_path(query).ok_or_else(|| anyhow::anyhow!("the repository should look like group/project"))
    }

    /// A host with gitlab in its name: gitlab.com, or a company's own.
    async fn address(&self, remote: &str) -> anyhow::Result<Option<String>> {
        Ok(crate::reference::host(remote)
            .filter(|h| h.contains("gitlab"))
            .map(|h| format!("https://{h}")))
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
        Ok(crate::webhook::read(crate::webhook::Kind::Gitlab, secret, delivery))
    }

    async fn check(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<String> {
        #[derive(Deserialize)]
        struct User {
            username: String,
        }
        #[derive(Deserialize)]
        struct Project {
            path_with_namespace: String,
        }
        let (_, id) = Self::project(source)?;
        let who = match creds.token {
            Some(_) => {
                let me: User = get_json("GitLab", self.get(source, creds, "/user")?).await?;
                format!("Signed in as {}", me.username)
            }
            None => "No token: public projects only".into(),
        };
        let found: Project = get_json("GitLab", self.get(source, creds, &format!("/projects/{id}"))?).await?;
        let issues = if source.options.issues {
            format!(" {}", matches(self.fetch(source, creds).await?.len()))
        } else {
            String::new()
        };
        Ok(format!("{who}. Found {}.{issues}", found.path_with_namespace))
    }

    async fn fetch(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<Vec<ExternalItem>> {
        if !source.options.issues {
            return Ok(Vec::new());
        }
        let (path, id) = Self::project(source)?;
        let o = &source.options;
        // Its filters, as its manifest declares them (`[[tracker.filters]]`).
        let state = match o.filter("state") {
            Some("closed") => "closed",
            Some("all") => "all",
            _ => "opened",
        };
        let per_page = PAGE.to_string();
        let mut items = Vec::new();
        for page in 1.. {
            let page = page.to_string();
            let mut query = vec![("state", state), ("per_page", &per_page), ("page", &page)];
            if let Some(a) = o.filter("assignee") {
                query.push(("assignee_username", a.trim()));
            }
            if let Some(l) = o.filter("labels") {
                query.push(("labels", l.trim()));
            }
            let issues: Vec<Issue> = get_json(
                "GitLab",
                self.get(source, creds, &format!("/projects/{id}/issues"))?
                    .query(&query),
            )
            .await?;
            let full = issues.len() == PAGE;
            items.extend(issues.into_iter().map(|i| item(&path, i)));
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
        let (path, id) = Self::project(source)?;
        let iids: Vec<&String> = ids.iter().filter(|i| i.parse::<u64>().is_ok()).collect();
        let mut out = Vec::new();
        for chunk in iids.chunks(PAGE) {
            let mut query = vec![("state", "all".to_owned()), ("per_page", PAGE.to_string())];
            query.extend(chunk.iter().map(|i| ("iids[]", (*i).clone())));
            let issues: Vec<Issue> = get_json(
                "GitLab",
                self.get(source, creds, &format!("/projects/{id}/issues"))?
                    .query(&query),
            )
            .await?;
            out.extend(issues.into_iter().map(|i| item(&path, i)));
        }
        Ok(out)
    }

    async fn comments(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        item: &ExternalItem,
    ) -> anyhow::Result<Vec<ExternalComment>> {
        let (_, id) = Self::project(source)?;
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let notes: Vec<Note> = get_json(
                "GitLab",
                self.get(
                    source,
                    creds,
                    &format!("/projects/{id}/issues/{}/notes", item.external_id),
                )?
                .query(&[
                    ("sort", "asc".to_owned()),
                    ("order_by", "created_at".to_owned()),
                    ("per_page", PAGE.to_string()),
                    ("page", page.to_string()),
                ]),
            )
            .await?;
            let full = notes.len() == PAGE;
            for n in notes {
                // "changed the description", "added label": GitLab's own notes.
                if n.system {
                    continue;
                }
                let created_at = unix_time(&n.created_at);
                out.push(ExternalComment {
                    external_id: format!("note:{}", n.id),
                    url: Some(format!("{}#note_{}", item.url, n.id)),
                    author: person(n.author),
                    body: n.body,
                    created_at,
                    updated_at: n.updated_at.as_deref().map_or(created_at, unix_time),
                });
            }
            if !full {
                break;
            }
        }
        Ok(out)
    }

    async fn pull_requests(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        branch: &str,
    ) -> anyhow::Result<Vec<ExternalLink>> {
        let (path, id) = Self::project(source)?;
        let mrs: Vec<MergeRequest> = get_json(
            "GitLab",
            self.get(source, creds, &format!("/projects/{id}/merge_requests"))?
                .query(&[("source_branch", branch), ("state", "all"), ("per_page", "10")]),
        )
        .await?;
        let mut out = Vec::new();
        for mr in mrs {
            // The list has no pipeline; open ones are fetched singly for it.
            let mr = if mr.state == "opened" {
                self.merge_request(source, creds, mr.iid).await?
            } else {
                mr
            };
            out.push(Self::link(&path, mr));
        }
        Ok(out)
    }

    async fn pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<ExternalLink>> {
        let (path, _) = Self::project(source)?;
        Ok(Some(Self::link(
            &path,
            self.merge_request(source, creds, number).await?,
        )))
    }

    async fn open_pull_request(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        new: &NewPullRequest,
    ) -> anyhow::Result<ExternalLink> {
        let (path, id) = Self::project(source)?;
        // "Draft:" in the title works on every GitLab version.
        let title = if new.draft {
            format!("Draft: {}", new.title)
        } else {
            new.title.clone()
        };
        let mr: MergeRequest = get_json(
            "GitLab",
            self.request(Method::POST, source, creds, &format!("/projects/{id}/merge_requests"))?
                .json(&json!({
                    "source_branch": new.branch,
                    "target_branch": new.base,
                    "title": title,
                    "description": new.body,
                })),
        )
        .await?;
        Ok(Self::link(&path, mr))
    }

    async fn pull_request_activity(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
    ) -> anyhow::Result<Option<PullRequestActivity>> {
        let (path, id) = Self::project(source)?;
        let mr = self.merge_request(source, creds, number).await?;
        let head = mr.sha.clone();
        let checks = mr.head_pipeline.as_ref().and_then(Pipeline::checks);
        let link = Self::link(&path, mr);
        let mut comments = Vec::new();
        for page in 1..=MAX_PAGES {
            let discussions: Vec<Discussion> = get_json(
                "GitLab",
                self.get(
                    source,
                    creds,
                    &format!("/projects/{id}/merge_requests/{number}/discussions"),
                )?
                .query(&[("per_page", "100".to_owned()), ("page", page.to_string())]),
            )
            .await?;
            let full = discussions.len() == 100;
            for d in discussions {
                let mut previous: Option<u64> = None;
                for n in d.notes {
                    // "added 2 commits", "approved this merge request": GitLab's own notes.
                    if n.system {
                        continue;
                    }
                    let position = n.position.as_ref();
                    comments.push(ForgeComment {
                        external_id: format!("note:{}", n.id),
                        thread: Some(d.id.clone()),
                        in_reply_to: previous.map(|p| format!("note:{p}")),
                        author: n.author.username,
                        body: n.body,
                        path: position.and_then(|p| p.new_path.clone()),
                        line: position.and_then(|p| p.new_line.or(p.old_line)),
                        url: Some(format!("{}#note_{}", link.url, n.id)),
                        verdict: None,
                        resolved: n.resolved,
                        created_at: unix_time(&n.created_at),
                    });
                    previous = Some(n.id);
                }
            }
            if !full {
                break;
            }
        }
        // Approvals have no time; they count from when Stithy sees them.
        let approvals: Approvals = get_json(
            "GitLab",
            self.get(
                source,
                creds,
                &format!("/projects/{id}/merge_requests/{number}/approvals"),
            )?,
        )
        .await
        .unwrap_or(Approvals {
            approved_by: Vec::new(),
        });
        for a in approvals.approved_by {
            comments.push(ForgeComment {
                external_id: format!("approval:{}", a.user.username),
                thread: None,
                in_reply_to: None,
                author: a.user.username,
                body: String::new(),
                path: None,
                line: None,
                url: Some(link.url.clone()),
                verdict: Some(ReviewVerdict::Approved),
                resolved: false,
                created_at: 0,
            });
        }
        comments.sort_by_key(|c| c.created_at == 0);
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
        let (_, id) = Self::project(source)?;
        let iid: u64 = external_id
            .parse()
            .map_err(|_| anyhow::anyhow!("“{external_id}” isn't an issue number"))?;
        let req = self
            .request(Method::PUT, source, creds, &format!("/projects/{id}/issues/{iid}"))?
            .json(&json!({ "state_event": if close { "close" } else { "reopen" } }));
        crate::check("GitLab", crate::send("GitLab", req).await?).await?;
        Ok(())
    }

    async fn commit_checks(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        sha: &str,
    ) -> anyhow::Result<Option<Checks>> {
        #[derive(Deserialize)]
        struct Commit {
            last_pipeline: Option<Pipeline>,
        }
        let (_, id) = Self::project(source)?;
        let commit: Commit = get_json(
            "GitLab",
            self.get(
                source,
                creds,
                &format!("/projects/{id}/repository/commits/{}", encode_segment(sha)),
            )?,
        )
        .await?;
        Ok(commit.last_pipeline.as_ref().and_then(Pipeline::checks))
    }

    async fn reply(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        number: u64,
        to: ReplyTo<'_>,
        body: &str,
    ) -> anyhow::Result<String> {
        let (_, id) = Self::project(source)?;
        let (path, text) = match to.thread {
            Some(thread) => (
                format!(
                    "/projects/{id}/merge_requests/{number}/discussions/{}/notes",
                    crate::encode_segment(thread)
                ),
                body.to_owned(),
            ),
            None => (
                format!("/projects/{id}/merge_requests/{number}/notes"),
                quote_reply(to, body),
            ),
        };
        let created: Created = get_json(
            "GitLab",
            self.request(Method::POST, source, creds, &path)?
                .json(&json!({ "body": text })),
        )
        .await?;
        Ok(format!("note:{}", created.id))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::Router;
    use axum::extract::{Path, Query};
    use axum::routing::get;
    use serde_json::json;
    use stithy_core::{ImportOptions, ImportSourceId, ProjectId};

    use super::*;
    use crate::testutil::serve;

    #[tokio::test(flavor = "multi_thread")]
    async fn issues_and_merge_requests() {
        let app = Router::new()
            .route(
                "/api/v4/projects/{id}/issues",
                get(
                    |Path(id): Path<String>, Query(q): Query<HashMap<String, String>>| async move {
                        assert_eq!(id, "grp/app");
                        assert_eq!(q["state"], "opened");
                        axum::Json(
                            json!([{ "iid": 4, "title": "Fix it", "description": "Steps", "state": "opened",
                        "web_url": "https://gitlab.test/grp/app/-/issues/4", "labels": ["bug", "area::api"],
                        "assignee": { "username": "dana", "name": "Dana Smith" },
                        "updated_at": "2024-05-01T10:00:00Z", "user_notes_count": 2 }]),
                        )
                    },
                ),
            )
            .route(
                "/api/v4/projects/{id}/issues/{iid}/notes",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    assert_eq!(q["sort"], "asc");
                    axum::Json(json!([
                        { "id": 1, "body": "added ~bug label", "system": true,
                          "author": { "username": "dana" }, "created_at": "2024-05-01T09:00:00Z" },
                        { "id": 2, "body": "On it.", "system": false,
                          "author": { "username": "dana", "name": "Dana Smith" }, "created_at": "2024-05-01T09:05:00Z" }
                    ]))
                }),
            )
            .route(
                "/api/v4/projects/{id}/merge_requests",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    assert_eq!(q["source_branch"], "feat");
                    axum::Json(json!([{ "iid": 8, "title": "Feat", "state": "opened", "draft": true,
                        "web_url": "https://gitlab.test/grp/app/-/merge_requests/8" }]))
                }),
            )
            .route(
                "/api/v4/projects/{id}/merge_requests/{iid}",
                get(|| async {
                    axum::Json(json!({ "iid": 8, "title": "Feat", "state": "opened", "draft": true,
                        "web_url": "https://gitlab.test/grp/app/-/merge_requests/8",
                        "head_pipeline": { "status": "failed" } }))
                }),
            );
        let base = serve(app).await;
        let src = ImportSource {
            id: ImportSourceId::new(),
            project_id: ProjectId::new(),
            tracker: "gitlab".into(),
            name: "GitLab".into(),
            base_url: base,
            username: String::new(),
            has_token: false,
            query: "grp/app".into(),
            options: ImportOptions::default(),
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
        };
        let gl = GitLab::new(crate::testutil::client());
        let creds = Credentials::default();
        let items = gl.fetch(&src, &creds).await.unwrap();
        assert_eq!(
            (items[0].key.as_str(), items[0].status.as_str(), items[0].labels.len()),
            ("grp/app#4", "open", 2)
        );
        let who = items[0].assignee.clone().unwrap();
        assert_eq!(
            (who.id.as_str(), who.name.as_str(), items[0].comment_count),
            ("dana", "Dana Smith", Some(2))
        );
        let notes = gl.comments(&src, &creds, &items[0]).await.unwrap();
        assert_eq!(notes.len(), 1, "system notes are left out");
        assert_eq!(
            (
                notes[0].external_id.as_str(),
                notes[0].body.as_str(),
                notes[0].url.as_deref()
            ),
            (
                "note:2",
                "On it.",
                Some("https://gitlab.test/grp/app/-/issues/4#note_2")
            )
        );
        let mrs = gl.pull_requests(&src, &creds, "feat").await.unwrap();
        assert_eq!(
            (mrs[0].external_id.as_str(), mrs[0].state.as_str(), mrs[0].ci.as_deref()),
            ("grp/app!8", "draft", Some("failure"))
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn opens_watches_and_replies() {
        use std::sync::{Arc, Mutex};

        use axum::extract::State;
        use axum::routing::post;
        use serde_json::Value;

        type Posted = Arc<Mutex<Vec<(String, Value)>>>;
        let posted: Posted = Arc::default();
        let mr = || {
            json!({ "iid": 8, "title": "Feat", "state": "opened", "draft": false, "sha": "abc",
                    "web_url": "https://gitlab.test/grp/app/-/merge_requests/8" })
        };
        let app = Router::new()
            .route(
                "/api/v4/projects/{id}/merge_requests",
                post(move |State(p): State<Posted>, axum::Json(body): axum::Json<Value>| async move {
                    p.lock().unwrap().push(("open".into(), body));
                    axum::Json(mr())
                }),
            )
            .route("/api/v4/projects/{id}/merge_requests/{iid}", get(move || async move { axum::Json(mr()) }))
            .route(
                "/api/v4/projects/{id}/merge_requests/{iid}/discussions",
                get(|| async {
                    axum::Json(json!([
                        { "id": "d1", "notes": [
                            { "id": 1, "body": "Rename this", "author": { "username": "ann" }, "created_at": "2026-11-01T10:00:00Z",
                              "system": false, "resolved": false, "position": { "new_path": "src/x.rs", "new_line": 4, "old_line": null } },
                            { "id": 2, "body": "+1", "author": { "username": "bob" }, "created_at": "2026-11-01T11:00:00Z",
                              "system": false, "resolved": false, "position": null }
                        ]},
                        { "id": "d2", "notes": [
                            { "id": 3, "body": "added 1 commit", "author": { "username": "tom" }, "created_at": "2026-11-01T12:00:00Z",
                              "system": true }
                        ]}
                    ]))
                }),
            )
            .route(
                "/api/v4/projects/{id}/repository/commits/{sha}",
                get(|Path((_, sha)): Path<(String, String)>| async move {
                    axum::Json(match sha.as_str() {
                        "bad" => json!({ "id": sha, "last_pipeline": { "id": 31, "status": "failed", "web_url": "https://gitlab.test/p/31" } }),
                        _ => json!({ "id": sha, "last_pipeline": null }),
                    })
                }),
            )
            .route(
                "/api/v4/projects/{id}/merge_requests/{iid}/approvals",
                get(|| async { axum::Json(json!({ "approved_by": [{ "user": { "username": "dee" } }] })) }),
            )
            .route(
                "/api/v4/projects/{id}/merge_requests/{iid}/discussions/{d}/notes",
                post(|State(p): State<Posted>, Path((_, _, d)): Path<(String, u64, String)>, axum::Json(body): axum::Json<Value>| async move {
                    p.lock().unwrap().push((d, body));
                    axum::Json(json!({ "id": 9 }))
                }),
            )
            .with_state(posted.clone());
        let base = serve(app).await;
        let src = ImportSource {
            id: ImportSourceId::new(),
            project_id: ProjectId::new(),
            tracker: "gitlab".into(),
            name: "GitLab".into(),
            base_url: base,
            username: String::new(),
            has_token: true,
            query: "grp/app".into(),
            options: ImportOptions::default(),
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
        };
        let gl = GitLab::new(crate::testutil::client());
        let creds = Credentials {
            username: String::new(),
            token: Some("tok".into()),
        };
        // A branch's commit, without a merge request: its pipeline.
        let bad = gl.commit_checks(&src, &creds, "bad").await.unwrap().unwrap();
        assert_eq!(bad.outcome(), "failed");
        assert_eq!(gl.commit_checks(&src, &creds, "none").await.unwrap(), None);
        let new = NewPullRequest {
            branch: "task-1".into(),
            base: "main".into(),
            title: "Feat".into(),
            body: "Adds it".into(),
            draft: true,
        };
        let link = gl.open_pull_request(&src, &creds, &new).await.unwrap();
        assert_eq!(link.external_id, "grp/app!8");
        assert_eq!(posted.lock().unwrap()[0].1["title"], "Draft: Feat");

        let activity = gl.pull_request_activity(&src, &creds, 8).await.unwrap().unwrap();
        assert_eq!(activity.head.as_deref(), Some("abc"));
        let ids: Vec<_> = activity.comments.iter().map(|c| c.external_id.as_str()).collect();
        assert_eq!(ids, ["note:1", "note:2", "approval:dee"]);
        assert_eq!(activity.comments[1].in_reply_to.as_deref(), Some("note:1"));
        assert_eq!(activity.comments[0].path.as_deref(), Some("src/x.rs"));
        assert_eq!(activity.comments[2].verdict, Some(ReviewVerdict::Approved));

        let to = ReplyTo {
            external_id: "note:1",
            thread: Some("d1"),
            author: "ann",
            body: "Rename this",
        };
        assert_eq!(gl.reply(&src, &creds, 8, to, "Renamed.").await.unwrap(), "note:9");
        assert_eq!(posted.lock().unwrap()[1], ("d1".into(), json!({ "body": "Renamed." })));
    }
}
