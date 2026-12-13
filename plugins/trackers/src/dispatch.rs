//! The plugin's `call` export: an operation by name with its request as
//! JSON, answered as JSON. The names are the [`Importer`] methods'
//! (`pages.check` and `pages.page` for `page_check` and `page`). `query`,
//! `address` and `repository` read what they are given, without a
//! connection; `webhook` reads a delivery, nothing fetched.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use stithy_core::{Credentials, ExternalItem, ImportSource, Importer, NewPullRequest, OwnedReplyTo, WebhookDelivery};

/// What each call of a tracker gets: the source and its credentials.
#[derive(serde::Deserialize)]
struct Source {
    source: ImportSource,
    creds: Credentials,
}

/// A pages site's address and the account on it.
#[derive(serde::Deserialize)]
struct Site {
    site: String,
    creds: Credentials,
}

fn field<T: DeserializeOwned>(request: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(request.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("the request's {name}: {e}"))
}

fn answer<T: Serialize>(value: anyhow::Result<T>) -> Result<String, String> {
    let value = value.map_err(|e| e.to_string())?;
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

/// Answers `op` with `tracker`.
pub async fn dispatch(tracker: &dyn Importer, op: &str, request: &str) -> Result<String, String> {
    let request: Value = serde_json::from_str(request).map_err(|e| format!("the request isn't JSON: {e}"))?;
    if let Some(op) = op.strip_prefix("pages.") {
        let Site { site, creds } = serde_json::from_value(request.clone()).map_err(|e| e.to_string())?;
        return match op {
            "check" => answer(tracker.page_check(&site, &creds).await),
            "page" => answer(tracker.page(&site, &creds, &field::<String>(&request, "url")?).await),
            _ => Err(format!("no operation pages.{op}")),
        };
    }
    match op {
        "query" => return answer(tracker.query(&field::<String>(&request, "query")?).await),
        "address" => return answer(tracker.address(&field::<String>(&request, "remote")?).await),
        "repository" => return answer(tracker.repository(&field::<String>(&request, "url")?).await),
        "link" => return answer(tracker.link(&field::<String>(&request, "url")?).await),
        "webhook" => {
            let source: ImportSource = field(&request, "source")?;
            let secret: String = field(&request, "secret")?;
            let delivery: WebhookDelivery = field(&request, "delivery")?;
            return answer(tracker.webhook(&source, &secret, &delivery).await);
        }
        _ => {}
    }
    let Source { source, creds } = serde_json::from_value(request.clone()).map_err(|e| e.to_string())?;
    let (s, c) = (&source, &creds);
    match op {
        "check" => answer(tracker.check(s, c).await),
        "fetch" => answer(tracker.fetch(s, c).await),
        "items" => answer(tracker.items(s, c, &field::<Vec<String>>(&request, "ids")?).await),
        "comments" => answer(tracker.comments(s, c, &field::<ExternalItem>(&request, "item")?).await),
        "set_status" => {
            let (id, status) = (
                field::<String>(&request, "external_id")?,
                field::<String>(&request, "status")?,
            );
            answer(tracker.set_status(s, c, &id, &status).await)
        }
        "issue" => {
            let reference: String = field(&request, "reference")?;
            let url: Option<String> = field(&request, "url")?;
            let alone: bool = field(&request, "alone")?;
            // `{ "found": … }` when it is the tracker's: JSON has one null for both Nones.
            let found = tracker.issue(s, c, &reference, url.as_deref(), alone).await;
            answer(found.map(|f| f.map(|found| serde_json::json!({ "found": found }))))
        }
        "pull_requests" => answer(tracker.pull_requests(s, c, &field::<String>(&request, "branch")?).await),
        "pull_request" => answer(tracker.pull_request(s, c, field(&request, "number")?).await),
        "open_pull_request" => answer(
            tracker
                .open_pull_request(s, c, &field::<NewPullRequest>(&request, "pr")?)
                .await,
        ),
        "pull_request_activity" => answer(tracker.pull_request_activity(s, c, field(&request, "number")?).await),
        "commit_checks" => answer(tracker.commit_checks(s, c, &field::<String>(&request, "sha")?).await),
        "reply" => {
            let to: OwnedReplyTo = field(&request, "to")?;
            let body: String = field(&request, "body")?;
            answer(
                tracker
                    .reply(s, c, field(&request, "number")?, to.borrow(), &body)
                    .await,
            )
        }
        _ => Err(format!("no operation {op}")),
    }
}
