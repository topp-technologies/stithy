//! What trackers make of references and addresses people and agents give:
//! a Jira key, `acme/app#12`, an issue's or a git remote's address.

use stithy_core::{ImportSource, LinkKind};

/// The path segments of an address, without its query and fragment.
pub fn segments(url: &str) -> Option<(String, Vec<String>)> {
    let rest = url.split_once("://")?.1;
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/')?;
    let segments = path.split('/').filter(|s| !s.is_empty()).map(str::to_owned).collect();
    Some((host.to_ascii_lowercase(), segments))
}

fn number(s: &str) -> Option<String> {
    s.parse::<u64>().ok().map(|n| n.to_string())
}

/// Jira: `…/browse/ENG-12`.
pub fn jira_link(url: &str) -> Option<(LinkKind, String)> {
    let (_, segments) = segments(url)?;
    let at = segments.iter().position(|s| s == "browse")?;
    let key = segments.get(at + 1)?;
    let (prefix, n) = key.rsplit_once('-')?;
    (!prefix.is_empty() && n.parse::<u64>().is_ok()).then(|| (LinkKind::Ticket, key.to_uppercase()))
}

/// GitLab: `<group/project>/-/merge_requests/<n>` or `/-/issues/<n>`.
pub fn gitlab_link(url: &str) -> Option<(LinkKind, String)> {
    let (_, segments) = segments(url)?;
    let dash = segments.iter().position(|s| s == "-")?;
    let project = segments[..dash].join("/");
    let (kind, sep) = match segments.get(dash + 1).map(String::as_str) {
        Some("merge_requests") => (LinkKind::PullRequest, '!'),
        Some("issues") => (LinkKind::Ticket, '#'),
        _ => return None,
    };
    let n = number(segments.get(dash + 2)?)?;
    (!project.is_empty()).then(|| (kind, format!("{project}{sep}{n}")))
}

/// GitHub (and GitHub Enterprise): `<owner>/<repo>/pull/<n>` or, on a
/// host with github in its name, `/issues/<n>`.
pub fn github_link(url: &str) -> Option<(LinkKind, String)> {
    let (host, segments) = segments(url)?;
    let [owner, repo, what, n, ..] = segments.as_slice() else {
        return None;
    };
    let kind = match what.as_str() {
        "pull" => LinkKind::PullRequest,
        "issues" if host.contains("github") => LinkKind::Ticket,
        _ => return None,
    };
    Some((kind, format!("{owner}/{repo}#{}", number(n)?)))
}

/// The host of an address (`https://jira.acme.com/browse/X` → `jira.acme.com`),
/// or of a git remote (`git@github.com:acme/app.git` → `github.com`), lower case.
pub fn host(url: &str) -> Option<String> {
    let rest = match url.split_once("://") {
        Some((_, rest)) => rest,
        None => url.split_once('@')?.1,
    };
    let host = rest.split(['/', ':']).next()?.rsplit('@').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The address is on the connection's host.
fn same_host(source: &ImportSource, url: &str) -> bool {
    host(url).is_some_and(|h| Some(h) == host(&source.base_url))
}

/// A Jira issue key (`ENG-12`) the reference is, when its address (if any)
/// is the connection's site.
pub fn jira_key(source: &ImportSource, reference: &str, url: Option<&str>) -> Option<String> {
    let key = reference.trim();
    let (project, number) = key.split_once('-')?;
    let is_key = project.starts_with(|c: char| c.is_ascii_uppercase())
        && project
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit());
    (is_key && url.is_none_or(|u| same_host(source, u))).then(|| key.to_owned())
}

/// The number of an issue of the connection's repository the reference
/// names: its address (`…/acme/app/issues/12`, GitLab's `…/-/issues/12`),
/// `acme/app#12`, or `#12` when `alone`.
pub fn forge_issue(source: &ImportSource, reference: &str, url: Option<&str>, alone: bool) -> Option<u64> {
    let repo = source.query.trim().trim_matches('/');
    if repo.is_empty() {
        return None;
    }
    let number = |n: &str| n.parse::<u64>().ok();
    if let Some(u) = url
        && same_host(source, u)
    {
        let path = u.split("://").nth(1)?.split_once('/')?.1;
        let (before, after) = path.split_once("/issues/")?;
        if before.trim_end_matches("/-").eq_ignore_ascii_case(repo) {
            return number(after.split(['/', '?', '#']).next()?);
        }
        return None;
    }
    let (named, n) = reference.trim().rsplit_once('#')?;
    let mine = if named.is_empty() {
        alone
    } else {
        named.eq_ignore_ascii_case(repo)
    };
    if mine { number(n) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(base_url: &str, query: &str) -> ImportSource {
        serde_json::from_value(serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "project_id": "00000000-0000-0000-0000-000000000002",
            "tracker": "github",
            "name": "",
            "base_url": base_url,
            "username": "",
            "has_token": false,
            "query": query,
            "options": {},
            "target_state": null,
            "workflow_rules": [],
            "label_map": [],
            "import_labels": true,
            "extra_labels": [],
            "poll_minutes": 0,
            "enabled": true,
            "last_sync_at": null,
            "last_result": null,
            "last_error": null,
            "last_change": null,
            "last_change_at": null,
            "created_at": 0,
            "updated_at": 0,
        }))
        .unwrap()
    }

    #[test]
    fn links() {
        assert_eq!(
            jira_link("https://acme.atlassian.net/browse/eng-12?focus=1"),
            Some((LinkKind::Ticket, "ENG-12".into()))
        );
        assert_eq!(
            gitlab_link("https://gitlab.com/grp/sub/app/-/merge_requests/3"),
            Some((LinkKind::PullRequest, "grp/sub/app!3".into()))
        );
        assert_eq!(
            github_link("https://github.com/acme/app/pull/12/files"),
            Some((LinkKind::PullRequest, "acme/app#12".into()))
        );
        assert_eq!(github_link("https://example.com/acme/app/issues/12"), None);
        assert_eq!(github_link("https://gitlab.com/grp/app/-/issues/3"), None);
    }

    #[test]
    fn hosts() {
        assert_eq!(host("git@github.com:acme/app.git").as_deref(), Some("github.com"));
        assert_eq!(
            host("https://GitLab.acme.com/grp/app").as_deref(),
            Some("gitlab.acme.com")
        );
        assert_eq!(
            host("ssh://git@bitbucket.acme.com:7999/prj/app.git").as_deref(),
            Some("bitbucket.acme.com")
        );
        assert_eq!(host("acme/app"), None);
    }

    #[test]
    fn jira_keys() {
        let jira = source("https://acme.atlassian.net", "project = ENG");
        assert_eq!(jira_key(&jira, "ENG-12", None).as_deref(), Some("ENG-12"));
        assert_eq!(
            jira_key(&jira, "ENG-12", Some("https://acme.atlassian.net/browse/ENG-12")).as_deref(),
            Some("ENG-12")
        );
        assert_eq!(
            jira_key(&jira, "ENG-12", Some("https://other.atlassian.net/browse/ENG-12")),
            None
        );
        assert_eq!(jira_key(&jira, "eng-12", None), None);
        assert_eq!(jira_key(&jira, "#12", None), None);
    }

    #[test]
    fn forge_issues() {
        let github = source("https://api.github.com", "acme/app");
        assert_eq!(forge_issue(&github, "acme/app#12", None, false), Some(12));
        assert_eq!(forge_issue(&github, "#12", None, true), Some(12));
        assert_eq!(forge_issue(&github, "#12", None, false), None);
        assert_eq!(forge_issue(&github, "other/app#12", None, true), None);
        let gitlab = source("https://gitlab.acme.com", "grp/app");
        assert_eq!(
            forge_issue(&gitlab, "", Some("https://gitlab.acme.com/grp/app/-/issues/7"), false),
            Some(7)
        );
        assert_eq!(
            forge_issue(&gitlab, "", Some("https://gitlab.acme.com/grp/other/-/issues/7"), false),
            None
        );
    }
}
