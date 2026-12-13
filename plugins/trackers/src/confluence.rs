//! Confluence pages by their address: the version and text a knowledge
//! source is checked by (Cloud with an account's API token, Data Center with
//! a personal access token).

use crate::http::{RequestBuilder, StatusCode};
use anyhow::bail;
use serde::Deserialize;
use stithy_core::Credentials;

use crate::{check, decode, get_json, send};

/// A page as it is now.
pub use stithy_core::SitePage as Page;

/// A Confluence site: its address as people open it.
pub struct Confluence<'a> {
    http: &'a crate::http::Client,
    site: &'a str,
    creds: &'a Credentials,
}

impl<'a> Confluence<'a> {
    pub fn new(http: &'a crate::http::Client, site: &'a str, creds: &'a Credentials) -> Self {
        Self { http, site, creds }
    }

    /// Where its REST API is: Cloud's under `/wiki`, Data Center's at the site.
    fn api(&self) -> anyhow::Result<String> {
        let site = self.site.trim().trim_end_matches('/');
        if !(site.starts_with("https://") || site.starts_with("http://")) {
            bail!("the Confluence address should start with https://");
        }
        let origin_end = site.find("://").map_or(0, |i| i + 3);
        let host = site[origin_end..].split('/').next().unwrap_or_default();
        Ok(if host.ends_with(".atlassian.net") {
            format!("{}{host}/wiki/rest/api", &site[..origin_end])
        } else {
            format!("{site}/rest/api")
        })
    }

    fn get(&self, path: &str) -> anyhow::Result<RequestBuilder> {
        let req = self
            .http
            .get(format!("{}{path}", self.api()?))
            .header("accept", "application/json");
        Ok(match (self.creds.username.trim(), &self.creds.token) {
            ("", Some(token)) => req.bearer_auth(token),
            (user, token) => req.basic_auth(user, token.as_deref()),
        })
    }

    /// Whether the page's address is on this site.
    pub fn serves(&self, url: &str) -> bool {
        let host = |u: &str| {
            u.split("://")
                .nth(1)
                .and_then(|r| r.split('/').next())
                .map(str::to_ascii_lowercase)
        };
        host(url).is_some() && host(url) == host(self.site)
    }

    /// Tries the connection: who it signs in as.
    pub async fn check(&self) -> anyhow::Result<String> {
        #[derive(Deserialize)]
        struct Me {
            #[serde(rename = "displayName")]
            display_name: Option<String>,
            username: Option<String>,
        }
        let me: Me = get_json("Confluence", self.get("/user/current")?).await?;
        if me.display_name.is_none() && me.username.is_none() {
            // Anonymous: Confluence answers, but not as the account.
            bail!("Confluence didn't sign in with that account and token");
        }
        Ok(format!(
            "Signed in as {}.",
            me.display_name.or(me.username).unwrap_or_default()
        ))
    }

    /// The page at `url` as it is now; None when it isn't there (any more).
    pub async fn page(&self, url: &str) -> anyhow::Result<Option<Page>> {
        #[derive(Deserialize)]
        struct Content {
            title: String,
            version: Version,
            body: Body,
        }
        #[derive(Deserialize)]
        struct Version {
            number: u64,
        }
        #[derive(Deserialize)]
        struct Body {
            storage: Storage,
        }
        #[derive(Deserialize)]
        struct Storage {
            value: String,
        }
        let Some(id) = page_id(url) else {
            bail!("{url} isn't the address of a Confluence page");
        };
        let res = send(
            "Confluence",
            self.get(&format!("/content/{id}?expand=version,body.storage"))?,
        )
        .await?;
        if matches!(res.status(), StatusCode::NOT_FOUND | StatusCode::GONE) {
            return Ok(None);
        }
        let c: Content = decode("Confluence", check("Confluence", res).await?).await?;
        Ok(Some(Page {
            title: c.title,
            version: c.version.number,
            body: c.body.storage.value,
        }))
    }
}

/// The page's id in its address: `…/pages/123/Title`, `…?pageId=123`.
pub fn page_id(url: &str) -> Option<&str> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some((_, rest)) = url.split_once("pageId=") {
        let id = rest.split(['&', '#']).next()?;
        return digits(id).then_some(id);
    }
    let path = url.split(['?', '#']).next()?;
    let mut parts = path.split('/');
    while let Some(p) = parts.next() {
        if p == "pages"
            && let Some(id) = parts.next()
            && digits(id)
        {
            return Some(id);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_found_by_its_id_in_the_address() {
        assert_eq!(
            page_id("https://acme.atlassian.net/wiki/spaces/ENG/pages/123456/Login+limits"),
            Some("123456")
        );
        assert_eq!(
            page_id("https://wiki.acme.com/pages/viewpage.action?pageId=98765&focus=1"),
            Some("98765")
        );
        assert_eq!(page_id("https://wiki.acme.com/display/ENG/Login+limits"), None);
    }

    #[test]
    fn cloud_sites_have_their_api_under_wiki() {
        let creds = Credentials {
            username: "me@acme.test".into(),
            token: Some("t".into()),
        };
        let http = crate::testutil::client();
        let api = |site: &str| Confluence::new(&http, site, &creds).api().unwrap();
        assert_eq!(
            api("https://acme.atlassian.net/wiki/"),
            "https://acme.atlassian.net/wiki/rest/api"
        );
        assert_eq!(
            api("https://acme.atlassian.net"),
            "https://acme.atlassian.net/wiki/rest/api"
        );
        assert_eq!(
            api("https://wiki.acme.com/confluence"),
            "https://wiki.acme.com/confluence/rest/api"
        );
        let site = Confluence::new(&http, "https://acme.atlassian.net", &creds);
        assert!(site.serves("https://ACME.atlassian.net/wiki/spaces/X/pages/1"));
        assert!(!site.serves("https://other.atlassian.net/wiki/spaces/X/pages/1"));
    }
}
