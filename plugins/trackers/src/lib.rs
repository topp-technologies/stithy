//! What the tracker plugins that come with Stithy do: Jira Cloud, GitHub and
//! GitLab issues, the pull/merge requests of task branches on the forges
//! (opened, watched for comments and answered), and Confluence pages for
//! knowledge. Each is an [`Importer`] over an [`http::Client`]; [`dispatch`]
//! answers the plugin's `call` export with it.

pub mod confluence;
mod dispatch;
mod github;
mod gitlab;
pub mod http;
pub mod jira;
pub mod jira_markup;
pub mod reference;
pub mod webhook;

use anyhow::{Context, bail};
use http::{RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use stithy_core::ReplyTo;

pub use dispatch::dispatch;
pub use github::GitHub;
pub use gitlab::GitLab;
pub use http::Client;
pub use jira::Jira;
pub use stithy_core::{bitbucket_repo, repo_path};

/// Upper bound of issues one sync takes from a source.
pub const MAX_ITEMS: usize = 500;

/// Sends the request and decodes a JSON answer; errors carry the service's own message.
pub async fn get_json<T: DeserializeOwned>(service: &str, req: RequestBuilder) -> anyhow::Result<T> {
    decode(service, check(service, send(service, req).await?).await?).await
}

pub async fn send(service: &str, req: RequestBuilder) -> anyhow::Result<Response> {
    req.send()
        .await
        .map_err(|e| anyhow::anyhow!("could not reach {service}: {}", root_cause(&e)))
}

/// Turns an error status into an error with the service's message.
pub async fn check(service: &str, res: Response) -> anyhow::Result<Response> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let body = res.text().await.unwrap_or_default();
    bail!("{}", http_error(service, status, &body))
}

pub async fn decode<T: DeserializeOwned>(service: &str, res: Response) -> anyhow::Result<T> {
    res.json::<T>()
        .await
        .with_context(|| format!("{service} sent an answer Stithy doesn't understand"))
}

fn http_error(service: &str, status: StatusCode, body: &str) -> String {
    let detail = error_message(body);
    let hint = match status {
        StatusCode::UNAUTHORIZED => " (check the token)",
        StatusCode::FORBIDDEN => " (the token lacks access)",
        StatusCode::NOT_FOUND => " (check the address, and the project or repository named)",
        _ => "",
    };
    // "Not Found" again after "404 Not Found" says nothing new.
    let detail = detail.filter(|d| !status.canonical_reason().is_some_and(|r| d.eq_ignore_ascii_case(r)));
    match detail {
        Some(d) => format!("{service} answered {status}{hint}: {d}"),
        None => format!("{service} answered {status}{hint}"),
    }
}

/// The human-readable part of an error body (Jira, GitHub and GitLab formats).
fn error_message(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let mut parts: Vec<String> = Vec::new();
    for key in ["message", "error", "error_description"] {
        if let Some(s) = v.get(key).and_then(|m| m.as_str()) {
            parts.push(s.to_owned());
        }
    }
    if let Some(list) = v.get("errorMessages").and_then(|m| m.as_array()) {
        parts.extend(list.iter().filter_map(|m| m.as_str().map(str::to_owned)));
    }
    if let Some(map) = v.get("errors").and_then(|m| m.as_object()) {
        parts.extend(map.values().filter_map(|m| m.as_str().map(str::to_owned)));
    }
    let joined = parts.join("; ");
    if joined.is_empty() {
        return None;
    }
    Some(if joined.chars().count() > 300 {
        format!("{}…", joined.chars().take(300).collect::<String>())
    } else {
        joined
    })
}

fn root_cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cur = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    // "Connection refused (os error 111)": the number means nothing to a person.
    let text = cur.to_string();
    match text.rfind(" (os error ") {
        Some(i) if text.ends_with(')') => text[..i].to_owned(),
        _ => text,
    }
}

#[cfg(test)]
mod error_tests {
    use super::*;

    #[test]
    fn errors_say_what_helps() {
        assert_eq!(
            http_error("Confluence", StatusCode::NOT_FOUND, r#"{"message":"Not Found"}"#),
            "Confluence answered 404 Not Found (check the address, and the project or repository named)"
        );
        let refused = std::io::Error::other("Connection refused (os error 111)");
        assert_eq!(root_cause(&refused), "Connection refused");
    }
}

/// Percent-encodes one URL path segment (GitLab project paths contain `/`).
pub fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A reply posted as a comment of its own (where the forge has no thread to
/// put it in): the start of what it answers, quoted, and who said it.
pub fn quote_reply(to: ReplyTo<'_>, body: &str) -> String {
    let first = to.body.lines().map(str::trim).find(|l| !l.is_empty());
    match first {
        Some(line) => {
            let line: String = line.chars().take(200).collect();
            format!("> {line}\n\n@{} {body}", to.author)
        }
        None => format!("@{} {body}", to.author),
    }
}

/// Unix seconds of an RFC 3339 time (`2026-11-05T10:00:00Z`); 0 when it isn't one.
pub fn unix_time(s: &str) -> i64 {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).map_or(0, |t| t.unix_timestamp())
}

/// What a status name asks of a forge's issue: true to close it, false to
/// (re)open it.
fn forge_close(status: &str) -> anyhow::Result<bool> {
    match status.trim().to_ascii_lowercase().as_str() {
        "closed" | "close" | "done" => Ok(true),
        "open" | "opened" | "reopen" | "reopened" => Ok(false),
        other => bail!("an issue here is open or closed, not “{other}”"),
    }
}

fn require_repo(query: &str) -> anyhow::Result<String> {
    repo_path(query).ok_or_else(|| anyhow::anyhow!("the repository should look like owner/name"))
}

/// A client that makes its requests itself, and a local server: for
/// testing trackers natively (here, and in crates with feature `testing`).
#[cfg(any(test, feature = "testing"))]
pub mod testutil {
    use std::net::SocketAddr;
    use std::sync::Arc;

    use axum::Router;

    use crate::http::{Answer, Client, Request, Transport};

    /// Makes the requests itself, blocking (tests run on a multi-threaded runtime).
    struct Plain;

    impl Transport for Plain {
        fn fetch(&self, request: Request) -> Result<Answer, String> {
            let agent = ureq::AgentBuilder::new().redirects(5).build();
            let mut req = agent.request(&request.method, &request.url);
            for (name, value) in &request.headers {
                req = req.set(name, value);
            }
            let answer = match &request.body {
                Some(body) => req.send_bytes(body),
                None => req.call(),
            };
            let res = match answer {
                Ok(res) | Err(ureq::Error::Status(_, res)) => res,
                Err(e) => return Err(e.to_string()),
            };
            let status = res.status();
            let headers = res
                .headers_names()
                .into_iter()
                .filter_map(|n| Some((n.clone(), res.header(&n)?.to_owned())))
                .collect();
            let mut body = Vec::new();
            std::io::Read::read_to_end(&mut res.into_reader(), &mut body).map_err(|e| e.to_string())?;
            Ok(Answer { status, headers, body })
        }
    }

    pub fn client() -> Client {
        Client::new(Arc::new(Plain))
    }

    /// Serves `app` on a random local port; returns its base URL.
    pub async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages() {
        assert_eq!(
            error_message(r#"{"errorMessages":["The value 'X' does not exist for the field 'project'."],"errors":{}}"#)
                .as_deref(),
            Some("The value 'X' does not exist for the field 'project'.")
        );
        assert_eq!(
            error_message(r#"{"message":"Bad credentials"}"#).as_deref(),
            Some("Bad credentials")
        );
        assert_eq!(error_message("<html>"), None);
        assert_eq!(encode_segment("grp/app"), "grp%2Fapp");
    }
}
