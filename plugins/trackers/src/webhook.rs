//! Webhook deliveries: whether one carries the connection's secret, and what
//! happened. GitHub and Jira Cloud sign the body (HMAC-SHA256 of it with the
//! secret); GitLab sends the secret itself.

use hmac::{Hmac, KeyInit, Mac};
use serde_json::Value;
use sha2::Sha256;
use stithy_core::{WebhookDelivery, WebhookOutcome};

/// Which tracker sent it: each signs its deliveries its own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jira,
    Github,
    Gitlab,
}

/// Reads `delivery` for a connection of a `kind` of tracker whose secret is `secret`.
pub fn read(kind: Kind, secret: &str, delivery: &WebhookDelivery) -> WebhookOutcome {
    let header = |name: &str| {
        delivery
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    let verified = !secret.is_empty()
        && match kind {
            Kind::Github => header("x-hub-signature-256").is_some_and(|s| signed(secret, &delivery.body, s)),
            Kind::Jira => header("x-hub-signature").is_some_and(|s| signed(secret, &delivery.body, s)),
            Kind::Gitlab => header("x-gitlab-token").is_some_and(|t| same(t.as_bytes(), secret.as_bytes())),
        };
    if !verified {
        return WebhookOutcome::default();
    }
    let body: Value = serde_json::from_str(&delivery.body).unwrap_or(Value::Null);
    let (sync, summary) = match kind {
        Kind::Github => github(header("x-github-event").unwrap_or(""), &body),
        Kind::Gitlab => gitlab(header("x-gitlab-event").unwrap_or(""), &body),
        Kind::Jira => jira(&body),
    };
    WebhookOutcome {
        verified,
        sync,
        summary,
    }
}

/// `sha256=<hex>` of the body with the secret.
fn signed(secret: &str, body: &str, signature: &str) -> bool {
    let Some(given) = signature.strip_prefix("sha256=").and_then(unhex) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(body.as_bytes());
    mac.verify_slice(&given).is_ok()
}

/// Equal, in a time that doesn't tell how much of it matched.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn text<'a>(body: &'a Value, path: &[&str]) -> Option<&'a str> {
    path.iter().try_fold(body, |v, key| v.get(key))?.as_str()
}

fn number(body: &Value, path: &[&str]) -> Option<u64> {
    path.iter().try_fold(body, |v, key| v.get(key))?.as_u64()
}

fn github(event: &str, body: &Value) -> (bool, String) {
    if event == "ping" {
        return (false, "ping".into());
    }
    let action = text(body, &["action"]);
    let state = text(body, &["review", "state"]).or(action);
    let number = number(body, &["pull_request", "number"]).or_else(|| number(body, &["issue", "number"]));
    let mut summary = event.to_owned();
    if let Some(state) = state {
        summary.push_str(&format!(" ({state})"));
    }
    if let Some(n) = number {
        summary.push_str(&format!(" on #{n}"));
    }
    (true, summary)
}

fn gitlab(event: &str, body: &Value) -> (bool, String) {
    let action = text(body, &["object_attributes", "action"]).or_else(|| text(body, &["object_attributes", "status"]));
    let number = number(body, &["object_attributes", "iid"])
        .or_else(|| number(body, &["merge_request", "iid"]))
        .or_else(|| number(body, &["issue", "iid"]));
    let mut summary = if event.is_empty() {
        "event".to_owned()
    } else {
        event.to_owned()
    };
    if let Some(action) = action {
        summary.push_str(&format!(" ({action})"));
    }
    if let Some(n) = number {
        summary.push_str(&format!(" on !{n}"));
    }
    (true, summary)
}

fn jira(body: &Value) -> (bool, String) {
    let event = text(body, &["webhookEvent"]).unwrap_or("event");
    let mut summary = event.to_owned();
    if let Some(key) = text(body, &["issue", "key"]) {
        summary.push_str(&format!(" on {key}"));
    }
    (true, summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delivery(headers: &[(&str, &str)], body: &str) -> WebhookDelivery {
        WebhookDelivery {
            headers: headers
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.to_owned(),
        }
    }

    fn sign(secret: &str, body: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body.as_bytes());
        let bytes = mac.finalize().into_bytes();
        format!(
            "sha256={}",
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    }

    #[test]
    fn a_github_delivery_counts_only_when_signed_with_the_secret() {
        let body = r#"{"action":"submitted","review":{"state":"approved"},"pull_request":{"number":212}}"#;
        let good = delivery(
            &[
                ("X-Hub-Signature-256", &sign("s3cret", body)),
                ("x-github-event", "pull_request_review"),
            ],
            body,
        );
        assert_eq!(
            read(Kind::Github, "s3cret", &good),
            WebhookOutcome {
                verified: true,
                sync: true,
                summary: "pull_request_review (approved) on #212".into()
            }
        );
        // Another secret, a changed body, no signature: refused.
        assert!(!read(Kind::Github, "other", &good).verified);
        let changed = delivery(&[("x-hub-signature-256", &sign("s3cret", body))], "{}");
        assert!(!read(Kind::Github, "s3cret", &changed).verified);
        assert!(!read(Kind::Github, "s3cret", &delivery(&[], body)).verified);
        // A ping is fine and changes nothing.
        let ping = delivery(
            &[
                ("x-hub-signature-256", &sign("s3cret", "{}")),
                ("x-github-event", "ping"),
            ],
            "{}",
        );
        let ping = read(Kind::Github, "s3cret", &ping);
        assert!(ping.verified && !ping.sync);
    }

    #[test]
    fn gitlab_sends_the_secret_and_jira_signs() {
        let body = r#"{"object_kind":"merge_request","object_attributes":{"iid":7,"action":"approved"}}"#;
        let gitlab = delivery(
            &[("X-Gitlab-Token", "s3cret"), ("X-Gitlab-Event", "Merge Request Hook")],
            body,
        );
        assert_eq!(
            read(Kind::Gitlab, "s3cret", &gitlab).summary,
            "Merge Request Hook (approved) on !7"
        );
        assert!(!read(Kind::Gitlab, "s3cre", &gitlab).verified);

        let body = r#"{"webhookEvent":"jira:issue_updated","issue":{"key":"ENG-4"}}"#;
        let jira = delivery(&[("x-hub-signature", &sign("s3cret", body))], body);
        assert_eq!(read(Kind::Jira, "s3cret", &jira).summary, "jira:issue_updated on ENG-4");
        // No secret on the connection: nothing is taken.
        assert!(!read(Kind::Jira, "", &jira).verified);
    }
}
