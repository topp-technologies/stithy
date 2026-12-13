//! Jira Server and Data Center: a personal access token sent as a bearer
//! token (or a user name and password), and the search paged by offset.

use std::sync::Arc;

use serde::Deserialize;
use stithy_core::{Credentials, ImportSource};
use stithy_trackers::http::{Client, RequestBuilder};
use stithy_trackers::jira::{Cloud, FIELDS, Flavor, Issue, Jira, NotCloud, PAGE};
use stithy_trackers::{MAX_ITEMS, get_json};

/// A Jira of either kind: Server/DC where it answers as one, else Cloud.
pub fn jira(http: Client) -> Jira {
    Jira::with(http, Arc::new(Server))
}

struct Server;

/// Server/DC search, paged by offset.
#[derive(Deserialize)]
struct Page {
    issues: Vec<Issue>,
    #[serde(default)]
    total: usize,
}

#[async_trait::async_trait]
impl Flavor for Server {
    fn sign(&self, req: RequestBuilder, creds: &Credentials) -> anyhow::Result<RequestBuilder> {
        match (&creds.token, creds.username.trim()) {
            (Some(token), "") => Ok(req.bearer_auth(token)),
            _ => Cloud.sign(req, creds),
        }
    }

    async fn search(
        &self,
        jira: &Jira,
        source: &ImportSource,
        creds: &Credentials,
        jql: &str,
    ) -> anyhow::Result<Vec<Issue>> {
        match Cloud.search(jira, source, creds, jql).await {
            Err(e) if e.is::<NotCloud>() => {}
            other => return other,
        }
        let max = PAGE.to_string();
        let mut issues: Vec<Issue> = Vec::new();
        loop {
            let start = issues.len().to_string();
            let page: Page = get_json(
                "Jira",
                jira.get(source, creds, "/rest/api/2/search")?.query(&[
                    ("jql", jql),
                    ("fields", FIELDS),
                    ("maxResults", &max),
                    ("startAt", &start),
                ]),
            )
            .await?;
            let got = page.issues.len();
            issues.extend(page.issues);
            if got == 0 || issues.len() >= page.total || issues.len() >= MAX_ITEMS {
                break;
            }
        }
        Ok(issues)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::Router;
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::get;
    use serde_json::json;
    use stithy_core::{ImportOptions, ImportSourceId, Importer, ProjectId};

    use super::*;
    use stithy_trackers::testutil::{client, serve};

    fn source(base: &str) -> ImportSource {
        ImportSource {
            id: ImportSourceId::new(),
            project_id: ProjectId::new(),
            tracker: "jira-server".into(),
            name: "Jira".into(),
            base_url: format!("{base}/"),
            username: String::new(),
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
                "assignee": { "name": "ann", "displayName": "Ann Smith", "emailAddress": "ann@acme.test" },
                "updated": "2024-05-01T12:00:00.000+0200"
            }
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn server_search_pages_by_offset_with_bearer_token() {
        let app = Router::new().route(
            "/rest/api/2/search",
            get(
                |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                    assert_eq!(headers.get("authorization").unwrap(), "Bearer pat");
                    let start: u64 = q["startAt"].parse().unwrap();
                    if q["jql"] == "bad" {
                        return (
                            StatusCode::BAD_REQUEST,
                            axum::Json(json!({ "errorMessages": ["Error in the JQL Query"], "errors": {} })),
                        );
                    }
                    // 150 issues in pages of 100.
                    let issues: Vec<_> = (start..(start + 100).min(150))
                        .map(|n| issue(n, "Open", "new"))
                        .collect();
                    (
                        StatusCode::OK,
                        axum::Json(json!({ "issues": issues, "total": 150, "startAt": start })),
                    )
                },
            ),
        );
        let base = serve(app).await;
        let mut src = source(&base);
        let jira = jira(client());
        let creds = Credentials {
            username: String::new(),
            token: Some("pat".into()),
        };
        let items = jira.fetch(&src, &creds).await.unwrap();
        assert_eq!(items.len(), 150);
        assert_eq!(items[149].key, "ENG-149");

        src.query = "bad".into();
        let err = jira.fetch(&src, &creds).await.unwrap_err().to_string();
        assert!(err.contains("Error in the JQL Query"), "{err}");
    }
}
