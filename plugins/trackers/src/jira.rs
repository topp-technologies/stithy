//! Jira through REST API v2, whose descriptions and comments are wiki
//! markup, turned into Markdown. The core reaches Jira Cloud; what differs
//! on a company's own Jira is a [`Flavor`] a build adds.

use std::sync::Arc;

use crate::http::{Client, Method, RequestBuilder, StatusCode};
use anyhow::bail;
use serde::Deserialize;
use serde_json::{Value, json};
use stithy_core::{Credentials, ExternalComment, ExternalItem, ExternalPerson, ImportSource, Importer};

use crate::jira_markup::to_markdown;
use crate::{MAX_ITEMS, check, decode, get_json, send};

/// The fields a search asks for.
pub const FIELDS: &str = "summary,description,status,labels,issuetype,assignee,updated,comment";
/// Issues asked for at a time.
pub const PAGE: usize = 100;

/// A Jira searched with JQL: Jira Cloud (email + API token) unless made
/// [`Jira::with`] another flavor.
pub struct Jira {
    http: Client,
    flavor: Arc<dyn Flavor>,
}

/// What differs between Jira's kinds: how a request signs in, and the search.
#[async_trait::async_trait]
pub trait Flavor: Send + Sync {
    fn sign(&self, req: RequestBuilder, creds: &Credentials) -> anyhow::Result<RequestBuilder>;

    /// The issues matching `jql`, up to [`MAX_ITEMS`] or a page beyond.
    async fn search(
        &self,
        jira: &Jira,
        source: &ImportSource,
        creds: &Credentials,
        jql: &str,
    ) -> anyhow::Result<Vec<Issue>>;
}

/// Jira Cloud: the account's email with an API token, and the search paged
/// by token.
pub struct Cloud;

/// The Jira answered like Server or Data Center, which has no Cloud search.
#[derive(Debug)]
pub struct NotCloud;

impl std::fmt::Display for NotCloud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("this is not Jira Cloud: for Jira Server and Data Center, connect it as Jira Data Center")
    }
}

impl std::error::Error for NotCloud {}

#[async_trait::async_trait]
impl Flavor for Cloud {
    fn sign(&self, req: RequestBuilder, creds: &Credentials) -> anyhow::Result<RequestBuilder> {
        match (&creds.token, creds.username.trim()) {
            (Some(_), "") => bail!(
                "Jira Cloud needs the email of the token's account; a token alone is for Jira Server and Data \
                 Center (connect it as Jira Data Center)"
            ),
            (None, "") => Ok(req),
            (token, user) => Ok(req.basic_auth(user, token.as_deref())),
        }
    }

    async fn search(
        &self,
        jira: &Jira,
        source: &ImportSource,
        creds: &Credentials,
        jql: &str,
    ) -> anyhow::Result<Vec<Issue>> {
        let max = PAGE.to_string();
        let mut issues = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![("jql", jql), ("fields", FIELDS), ("maxResults", max.as_str())];
            if let Some(t) = &token {
                query.push(("nextPageToken", t));
            }
            let req = jira.get(source, creds, "/rest/api/2/search/jql")?.query(&query);
            let res = send("Jira", req).await?;
            // Server/DC doesn't have this search and answers 404.
            if res.status() == StatusCode::NOT_FOUND && token.is_none() {
                return Err(NotCloud.into());
            }
            let page: CloudPage = decode("Jira", check("Jira", res).await?).await?;
            issues.extend(page.issues);
            match page.next_page_token {
                Some(t) if issues.len() < MAX_ITEMS => token = Some(t),
                _ => break,
            }
        }
        Ok(issues)
    }
}

/// An issue as a search returns it.
#[derive(Deserialize)]
pub struct Issue {
    id: String,
    key: String,
    #[serde(default)]
    fields: Fields,
}

#[derive(Deserialize, Default)]
struct Fields {
    #[serde(default)]
    summary: String,
    /// A string in API v2; anything else (rich text) is dropped.
    #[serde(default)]
    description: Value,
    status: Option<Status>,
    #[serde(default)]
    labels: Vec<String>,
    issuetype: Option<IssueType>,
    assignee: Option<Person>,
    updated: Option<String>,
    comment: Option<CommentPage>,
}

/// Cloud has account ids (and hides emails by privacy setting); Server/DC
/// has user names.
#[derive(Deserialize)]
struct Person {
    #[serde(rename = "accountId")]
    account_id: Option<String>,
    name: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    #[serde(rename = "emailAddress")]
    email: Option<String>,
}

impl Person {
    fn into_external(self) -> ExternalPerson {
        let id = self
            .account_id
            .clone()
            .or_else(|| self.name.clone())
            .unwrap_or_default();
        ExternalPerson {
            name: self
                .display_name
                .clone()
                .or_else(|| self.name.clone())
                .unwrap_or_else(|| id.clone()),
            login: self.name,
            email: self.email.filter(|e| !e.trim().is_empty()),
            id,
        }
    }
}

#[derive(Deserialize)]
struct CommentPage {
    #[serde(default)]
    comments: Vec<Comment>,
    #[serde(default)]
    total: Option<u32>,
}

#[derive(Deserialize)]
struct Comment {
    id: String,
    author: Option<Person>,
    #[serde(default)]
    body: Value,
    created: Option<String>,
    updated: Option<String>,
}

#[derive(Deserialize)]
struct IssueType {
    name: String,
}

#[derive(Deserialize)]
struct Status {
    name: String,
    #[serde(rename = "statusCategory")]
    category: Option<Category>,
}

#[derive(Deserialize)]
struct Category {
    key: String,
}

/// Cloud's enhanced search (`/search/jql`), paged by token.
#[derive(Deserialize)]
struct CloudPage {
    issues: Vec<Issue>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
}

impl Jira {
    /// Jira Cloud.
    pub fn new(http: Client) -> Self {
        Self::with(http, Arc::new(Cloud))
    }

    pub fn with(http: Client, flavor: Arc<dyn Flavor>) -> Self {
        Self { http, flavor }
    }

    /// A signed GET of `path` below the source's address.
    pub fn get(&self, source: &ImportSource, creds: &Credentials, path: &str) -> anyhow::Result<RequestBuilder> {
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
            bail!("the Jira address should start with https://");
        }
        let req = self
            .http
            .request(method, format!("{base}{path}"))
            .header("accept", "application/json");
        self.flavor.sign(req, creds)
    }

    fn item(&self, source: &ImportSource, issue: Issue) -> ExternalItem {
        let status = issue.fields.status;
        let phase = match status
            .as_ref()
            .and_then(|s| s.category.as_ref())
            .map(|c| c.key.as_str())
        {
            Some("done") => "done",
            Some("indeterminate") => "active",
            _ => "todo",
        };
        let url = format!("{}/browse/{}", source.api_base(), issue.key);
        let comment_url = |id: &str| format!("{url}?focusedCommentId={id}");
        ExternalItem {
            external_id: issue.id,
            key: issue.key,
            title: issue.fields.summary,
            description: to_markdown(issue.fields.description.as_str().unwrap_or_default()),
            labels: issue.fields.labels,
            issue_type: issue.fields.issuetype.map(|t| t.name).unwrap_or_default(),
            status: status.map(|s| s.name).unwrap_or_default(),
            phase: phase.into(),
            assignee: issue.fields.assignee.map(Person::into_external),
            updated_at: issue.fields.updated.as_deref().map_or(0, jira_time),
            comment_count: issue.fields.comment.as_ref().and_then(|c| c.total),
            comments: issue.fields.comment.map(|page| {
                page.comments
                    .into_iter()
                    .map(|c| {
                        let created_at = c.created.as_deref().map_or(0, jira_time);
                        ExternalComment {
                            url: Some(comment_url(&c.id)),
                            external_id: c.id,
                            author: c.author.map(Person::into_external).unwrap_or_default(),
                            body: to_markdown(c.body.as_str().unwrap_or_default()),
                            created_at,
                            updated_at: c.updated.as_deref().map_or(created_at, jira_time),
                        }
                    })
                    .collect()
            }),
            url,
        }
    }

    /// The projects the account sees, said in a sentence (a few by key), or
    /// nothing when Jira doesn't say.
    async fn projects(&self, source: &ImportSource, creds: &Credentials) -> Option<String> {
        #[derive(Deserialize)]
        struct Project {
            key: String,
        }
        const SHOWN: usize = 8;
        let req = self.get(source, creds, "/rest/api/2/project").ok()?;
        let projects: Vec<Project> = get_json("Jira", req).await.ok()?;
        let keys: Vec<&str> = projects.iter().map(|p| p.key.as_str()).take(SHOWN).collect();
        Some(match projects.len() {
            0 => "The account sees no projects.".into(),
            1 => format!("The account sees the project {}.", keys[0]),
            n if n > SHOWN => format!("The account sees {n} projects, among them {}.", keys.join(", ")),
            _ => format!("The account sees the projects {}.", keys.join(", ")),
        })
    }

    async fn search(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<Vec<Issue>> {
        let jql = source.query.trim();
        if jql.is_empty() {
            bail!("the JQL query is empty");
        }
        let mut issues = self.flavor.search(self, source, creds, jql).await?;
        issues.truncate(MAX_ITEMS);
        Ok(issues)
    }
}

#[async_trait::async_trait]
impl Importer for Jira {
    /// Its pages are Confluence's (Cloud, or Data Center beside Jira Data Center).
    async fn page_check(&self, site: &str, creds: &Credentials) -> anyhow::Result<String> {
        crate::confluence::Confluence::new(&self.http, site, creds)
            .check()
            .await
    }

    async fn page(&self, site: &str, creds: &Credentials, url: &str) -> anyhow::Result<Option<stithy_core::SitePage>> {
        crate::confluence::Confluence::new(&self.http, site, creds)
            .page(url)
            .await
    }

    async fn link(&self, url: &str) -> anyhow::Result<Option<(stithy_core::LinkKind, String)>> {
        Ok(crate::reference::jira_link(url))
    }

    async fn issue(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        reference: &str,
        url: Option<&str>,
        _alone: bool,
    ) -> anyhow::Result<Option<Option<ExternalItem>>> {
        let Some(key) = crate::reference::jira_key(source, reference, url) else {
            return Ok(None);
        };
        let mut by_key = source.clone();
        by_key.query = format!("key = \"{key}\"");
        Ok(Some(self.fetch(&by_key, creds).await?.into_iter().next()))
    }

    async fn webhook(
        &self,
        _source: &stithy_core::ImportSource,
        secret: &str,
        delivery: &stithy_core::WebhookDelivery,
    ) -> anyhow::Result<stithy_core::WebhookOutcome> {
        Ok(crate::webhook::read(crate::webhook::Kind::Jira, secret, delivery))
    }

    async fn check(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<String> {
        #[derive(Deserialize)]
        struct Myself {
            #[serde(rename = "displayName")]
            display_name: Option<String>,
            name: Option<String>,
        }
        let me: Myself = get_json("Jira", self.get(source, creds, "/rest/api/2/myself")?).await?;
        let who = me.display_name.or(me.name).unwrap_or_else(|| "an unnamed user".into());
        let n = self.search(source, creds).await?.len();
        let mut said = format!("Signed in as {who}. {}", matches(n));
        // Nothing found looks like an empty project: say which ones there are.
        if n == 0
            && let Some(seen) = self.projects(source, creds).await
        {
            said.push(' ');
            said.push_str(&seen);
        }
        Ok(said)
    }

    async fn fetch(&self, source: &ImportSource, creds: &Credentials) -> anyhow::Result<Vec<ExternalItem>> {
        let issues = self.search(source, creds).await?;
        Ok(issues.into_iter().map(|i| self.item(source, i)).collect())
    }

    async fn items(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        ids: &[String],
    ) -> anyhow::Result<Vec<ExternalItem>> {
        // Issue ids are numbers; anything else can't be in the JQL.
        let ids: Vec<&str> = ids
            .iter()
            .map(String::as_str)
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            .collect();
        let mut out = Vec::new();
        for chunk in ids.chunks(PAGE) {
            let mut by_id = source.clone();
            by_id.query = format!("id in ({})", chunk.join(", "));
            out.extend(self.fetch(&by_id, creds).await?);
        }
        Ok(out)
    }

    async fn set_status(
        &self,
        source: &ImportSource,
        creds: &Credentials,
        external_id: &str,
        status: &str,
    ) -> anyhow::Result<()> {
        #[derive(Deserialize)]
        struct Transitions {
            #[serde(default)]
            transitions: Vec<Transition>,
        }
        #[derive(Deserialize)]
        struct Transition {
            id: String,
            name: String,
            to: Option<Target>,
        }
        #[derive(Deserialize)]
        struct Target {
            name: String,
        }
        if external_id.is_empty() || !external_id.bytes().all(|b| b.is_ascii_digit()) {
            bail!("“{external_id}” isn't a Jira issue id");
        }
        let path = format!("/rest/api/2/issue/{external_id}/transitions");
        let offered: Transitions = get_json("Jira", self.get(source, creds, &path)?).await?;
        let wanted = status.trim();
        let to = |t: &Transition| t.to.as_ref().map_or(t.name.as_str(), |to| to.name.as_str()).to_owned();
        // The status it leads to first; a transition's own name ("Start work") too.
        let Some(pick) = offered
            .transitions
            .iter()
            .find(|t| to(t).eq_ignore_ascii_case(wanted))
            .or_else(|| offered.transitions.iter().find(|t| t.name.eq_ignore_ascii_case(wanted)))
        else {
            let mut names: Vec<String> = offered.transitions.iter().map(to).collect();
            names.dedup();
            if names.is_empty() {
                bail!("Jira offers no way on from the issue's status (or the token may not move it)");
            }
            bail!(
                "Jira can't move the issue to “{wanted}” from its status; it can go to {}",
                names.join(", ")
            );
        };
        let req = self
            .request(Method::POST, source, creds, &path)?
            .json(&json!({ "transition": { "id": pick.id } }));
        check("Jira", send("Jira", req).await?).await?;
        Ok(())
    }
}

/// Jira's times, `2024-05-01T10:00:00.000+0200` (no colon in the offset).
fn jira_time(s: &str) -> i64 {
    let fixed = match s.len().checked_sub(5).map(|i| s.split_at(i)) {
        Some((head, tail)) if (tail.starts_with('+') || tail.starts_with('-')) && !tail.contains(':') => {
            format!("{head}{}:{}", &tail[..3], &tail[3..])
        }
        _ => s.to_owned(),
    };
    crate::unix_time(&fixed)
}

pub(crate) fn matches(n: usize) -> String {
    match n {
        0 => "No issues match.".into(),
        1 => "1 issue matches.".into(),
        n if n >= MAX_ITEMS => format!("{MAX_ITEMS} or more issues match (the first {MAX_ITEMS} are imported)."),
        n => format!("{n} issues match."),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::Router;
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use serde_json::json;
    use stithy_core::{ImportOptions, ImportSourceId, ProjectId};

    use super::*;
    use crate::testutil::serve;

    fn source(base: &str) -> ImportSource {
        ImportSource {
            id: ImportSourceId::new(),
            project_id: ProjectId::new(),
            tracker: "jira".into(),
            name: "Jira".into(),
            base_url: format!("{base}/"),
            username: "me@acme.test".into(),
            has_token: true,
            query: "assignee = currentUser() AND statusCategory != Done".into(),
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
        }
    }

    fn issue(n: u64, status: &str, category: &str) -> serde_json::Value {
        json!({
            "id": (10000 + n).to_string(),
            "key": format!("ENG-{n}"),
            "fields": {
                "summary": format!("Ticket {n}"),
                "description": "h2. Steps",
                "status": { "name": status, "statusCategory": { "key": category } },
                "labels": ["backend"],
                "issuetype": { "name": "Story" },
                "assignee": { "accountId": "acc-ann", "displayName": "Ann Smith", "emailAddress": "ann@acme.test" },
                "updated": "2024-05-01T12:00:00.000+0200",
                "comment": { "total": 1, "comments": [{
                    "id": "77",
                    "author": { "accountId": "acc-bob", "displayName": "Bob" },
                    "body": "Still happens.",
                    "created": "2024-05-01T10:00:00.000+0000",
                    "updated": "2024-05-01T10:00:00.000+0000"
                }] }
            }
        })
    }

    // Basic auth of me@acme.test:tok.
    const BASIC: &str = "Basic bWVAYWNtZS50ZXN0OnRvaw==";

    fn ok(headers: &HeaderMap) -> bool {
        headers.get("authorization").and_then(|h| h.to_str().ok()) == Some(BASIC)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cloud_search_pages_by_token() {
        let app = Router::new()
            .route(
                "/rest/api/2/myself",
                get(|headers: HeaderMap| async move {
                    if ok(&headers) {
                        axum::Json(json!({ "displayName": "Ann Smith" })).into_response()
                    } else {
                        StatusCode::UNAUTHORIZED.into_response()
                    }
                }),
            )
            .route(
                "/rest/api/2/search/jql",
                get(
                    |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                        assert!(ok(&headers));
                        assert!(q["jql"].starts_with("assignee = currentUser()"));
                        assert_eq!(q["fields"], FIELDS);
                        match q.get("nextPageToken").map(String::as_str) {
                            None => axum::Json(
                                json!({ "issues": [issue(1, "In Progress", "indeterminate")], "nextPageToken": "p2" }),
                            ),
                            Some("p2") => axum::Json(json!({ "issues": [issue(2, "To Do", "new")], "isLast": true })),
                            Some(other) => panic!("unexpected token {other}"),
                        }
                    },
                ),
            );
        let base = serve(app).await;
        let src = source(&base);
        let jira = Jira::new(crate::testutil::client());
        let creds = Credentials {
            username: "me@acme.test".into(),
            token: Some("tok".into()),
        };
        let items = jira.fetch(&src, &creds).await.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0],
            ExternalItem {
                external_id: "10001".into(),
                key: "ENG-1".into(),
                title: "Ticket 1".into(),
                description: "## Steps".into(),
                labels: vec!["backend".into()],
                issue_type: "Story".into(),
                status: "In Progress".into(),
                phase: "active".into(),
                url: format!("{base}/browse/ENG-1"),
                assignee: Some(ExternalPerson {
                    id: "acc-ann".into(),
                    name: "Ann Smith".into(),
                    login: None,
                    email: Some("ann@acme.test".into()),
                }),
                updated_at: 1_714_557_600,
                comment_count: Some(1),
                comments: Some(vec![ExternalComment {
                    external_id: "77".into(),
                    author: ExternalPerson {
                        id: "acc-bob".into(),
                        name: "Bob".into(),
                        login: None,
                        email: None,
                    },
                    body: "Still happens.".into(),
                    url: Some(format!("{base}/browse/ENG-1?focusedCommentId=77")),
                    created_at: 1_714_557_600,
                    updated_at: 1_714_557_600,
                }]),
            }
        );
        assert_eq!(items[1].phase, "todo");
        assert_eq!(
            jira.check(&src, &creds).await.unwrap(),
            "Signed in as Ann Smith. 2 issues match."
        );
        let wrong = Credentials {
            token: Some("bad".into()),
            ..creds
        };
        let err = jira.check(&src, &wrong).await.unwrap_err().to_string();
        assert!(err.contains("401"), "{err}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_query_finding_nothing_names_the_projects_one_sees() {
        let app = Router::new()
            .route(
                "/rest/api/2/myself",
                get(|| async { axum::Json(json!({ "displayName": "Ann" })) }),
            )
            .route(
                "/rest/api/2/search/jql",
                get(|| async { axum::Json(json!({ "issues": [], "isLast": true })) }),
            )
            .route(
                "/rest/api/2/project",
                get(|| async {
                    axum::Json(json!([{ "key": "FIN", "name": "Finance" }, { "key": "OPS", "name": "Ops" }]))
                }),
            );
        let base = serve(app).await;
        let jira = Jira::new(crate::testutil::client());
        let creds = Credentials {
            username: "me@acme.test".into(),
            token: Some("tok".into()),
        };
        assert_eq!(
            jira.check(&source(&base), &creds).await.unwrap(),
            "Signed in as Ann. No issues match. The account sees the projects FIN, OPS."
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_company_jira_is_refused_with_the_reason() {
        // Server/DC: no Cloud search.
        let base = serve(Router::new()).await;
        let src = source(&base);
        let jira = Jira::new(crate::testutil::client());
        let creds = Credentials {
            username: "me@acme.test".into(),
            token: Some("tok".into()),
        };
        let err = jira.fetch(&src, &creds).await.unwrap_err();
        assert!(err.is::<NotCloud>(), "{err}");
        // A personal access token, without an email.
        let pat = Credentials {
            username: String::new(),
            token: Some("pat".into()),
        };
        let err = jira.fetch(&src, &pat).await.unwrap_err().to_string();
        assert!(err.contains("connect it as Jira Data Center"), "{err}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sets_a_status_through_its_transition() {
        use std::sync::{Arc, Mutex};

        use axum::extract::{Path, State};
        type Moved = Arc<Mutex<Vec<String>>>;
        let moved: Moved = Arc::default();
        let app = Router::new()
            .route(
                "/rest/api/2/issue/{id}/transitions",
                get(|Path(id): Path<String>| async move {
                    assert_eq!(id, "10001");
                    axum::Json(json!({ "transitions": [
                        { "id": "11", "name": "Start work", "to": { "name": "In Progress" } },
                        { "id": "21", "name": "Open it", "to": { "name": "Open" } }
                    ] }))
                })
                .post(
                    |State(moved): State<Moved>, axum::Json(body): axum::Json<serde_json::Value>| async move {
                        moved
                            .lock()
                            .unwrap()
                            .push(body["transition"]["id"].as_str().unwrap().to_owned());
                        StatusCode::NO_CONTENT
                    },
                ),
            )
            .with_state(moved.clone());
        let base = serve(app).await;
        let src = source(&base);
        let jira = Jira::new(crate::testutil::client());
        let creds = Credentials {
            username: "me@acme.test".into(),
            token: Some("tok".into()),
        };
        jira.set_status(&src, &creds, "10001", "open").await.unwrap();
        jira.set_status(&src, &creds, "10001", "Start work").await.unwrap();
        assert_eq!(*moved.lock().unwrap(), ["21", "11"]);
        let err = jira
            .set_status(&src, &creds, "10001", "Done")
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "Jira can't move the issue to “Done” from its status; it can go to In Progress, Open"
        );
        assert!(jira.set_status(&src, &creds, "ENG-1", "Open").await.is_err());
    }
}
