//! What Stithy does for a plugin during a call: its log, its storage within
//! the granted size, and HTTP requests to the granted hosts only.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use stithy_core::plugin::{AuditKind, Permissions, PluginAuditLine};
use stithy_plugin_host::block::{HttpRequest, HttpResponse, Level, Services};
use stithy_store::Store;

/// The most a response's body may be.
const MAX_BODY: usize = 10 << 20;
/// Redirects followed, each checked like the first request.
const MAX_REDIRECTS: usize = 5;
const REQUEST_TIME: Duration = Duration::from_secs(30);

pub struct Calls {
    pub store: Store,
    pub plugin: String,
    /// The person a person's own plugin keeps its data for; '' for everyone's.
    pub user: String,
    pub granted: Permissions,
    /// Records its requests to other hosts (the plugin audit), as whom and where.
    pub audit: Option<Audit>,
}

pub struct Audit {
    pub actor: Option<stithy_core::UserId>,
    pub project: Option<stithy_core::ProjectId>,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

#[async_trait::async_trait]
impl Services for Calls {
    async fn log(&self, level: Level, message: String) {
        let level = match level {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        };
        let message: String = message.chars().take(4000).collect();
        if let Err(e) = self.store.plugins().log(&self.plugin, level, &message, now()).await {
            tracing::warn!(plugin = %self.plugin, "keeping a plugin's log line: {e}");
        }
    }

    async fn storage_get(&self, key: String) -> Option<Vec<u8>> {
        if self.granted.storage_kib == 0 {
            return None;
        }
        self.store
            .plugins()
            .storage_get(&self.plugin, &self.user, &key)
            .await
            .ok()
            .flatten()
    }

    async fn storage_set(&self, key: String, value: Vec<u8>) -> Result<(), String> {
        if self.granted.storage_kib == 0 {
            return Err("the plugin wasn't allowed to keep anything".into());
        }
        let plugins = self.store.plugins();
        let others = plugins
            .storage_used(&self.plugin, &self.user, &key)
            .await
            .map_err(|e| e.to_string())?;
        let limit = u64::from(self.granted.storage_kib) * 1024;
        if others + key.len() as u64 + value.len() as u64 > limit {
            return Err(format!("the plugin may keep {} KiB", self.granted.storage_kib));
        }
        plugins
            .storage_set(&self.plugin, &self.user, &key, &value)
            .await
            .map_err(|e| e.to_string())
    }

    async fn storage_delete(&self, key: String) {
        let _ = self
            .store
            .plugins()
            .storage_delete(&self.plugin, &self.user, &key)
            .await;
    }

    async fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let what = format!("{} {}", request.method.to_ascii_uppercase(), request.url);
        let answer = fetch(&self.granted, None, request).await;
        if let Some(audit) = &self.audit {
            let (kind, result) = match &answer {
                Ok(res) => (AuditKind::Request, res.status.to_string()),
                Err(e) if e.contains("isn't allowed") || e.contains("not allowed") => (AuditKind::Refused, e.clone()),
                Err(e) => (AuditKind::Request, format!("failed: {e}")),
            };
            let line = PluginAuditLine {
                at: now(),
                plugin: Some(self.plugin.clone()),
                actor: audit.actor,
                kind,
                what: what.chars().take(500).collect(),
                project: audit.project,
                result: result.chars().take(500).collect(),
            };
            if let Err(e) = self.store.plugins().audit(&line).await {
                tracing::warn!(plugin = %self.plugin, "recording a plugin's request: {e}");
            }
        }
        answer
    }
}

/// An address the plugin may not reach unless granted private networks:
/// this machine, a private or link-local network.
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                // 100.64.0.0/10, carrier-grade NAT and Tailscale.
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped().or_else(|| nat64(v6)) {
            Some(v4) => private(IpAddr::V4(v4)),
            None => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    // fc00::/7 unique local, fe80::/10 link-local.
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        },
    }
}

/// The IPv4 address in a NAT64 one (64:ff9b::/96), which a NAT64 gateway
/// connects to: 64:ff9b::7f00:1 is this machine.
fn nat64(v6: std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    let s = v6.segments();
    (s[..6] == [0x64, 0xff9b, 0, 0, 0, 0])
        .then(|| std::net::Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8))
}

/// An address no plugin may reach, even granted private networks:
/// link-local (a cloud's metadata service) and unspecified.
pub fn never(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped().or_else(|| nat64(v6)) {
            Some(v4) => never(IpAddr::V4(v4)),
            None => v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80,
        },
    }
}

/// Makes the request for the plugin: each hop's host must be granted (a
/// tracker's `{connection}` is `connection`, the host the call is for), and
/// its address public unless private networks were granted. The address
/// checked is the one connected to.
pub async fn fetch(
    granted: &Permissions,
    connection: Option<&str>,
    request: HttpRequest,
) -> Result<HttpResponse, String> {
    let mut url = reqwest::Url::parse(&request.url).map_err(|e| format!("{}: {e}", request.url))?;
    let mut method = reqwest::Method::from_bytes(request.method.to_ascii_uppercase().as_bytes())
        .map_err(|_| "not an HTTP method".to_owned())?;
    let mut body = request.body;
    for _ in 0..=MAX_REDIRECTS {
        if !matches!(url.scheme(), "https" | "http") {
            return Err(format!("{url}: only http and https"));
        }
        let host = url.host_str().ok_or_else(|| format!("{url} has no host"))?.to_owned();
        if !granted.allows_host_for(&host, connection) {
            return Err(format!("the plugin isn't allowed to reach {host}"));
        }
        let port = url.port_or_known_default().unwrap_or(443);
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|e| format!("{host}: {e}"))?
            .collect();
        if addrs.is_empty() {
            return Err(format!("{host} has no address"));
        }
        // A cloud's metadata service and the like: never, private networks or not.
        if addrs.iter().any(|a| never(a.ip())) {
            return Err(format!("{host} is an address no plugin reaches"));
        }
        if addrs.iter().any(|a| private(a.ip())) && !granted.private_network {
            return Err(format!(
                "{host} is in a private network, which the plugin wasn't allowed"
            ));
        }
        // It connects to the addresses checked, and to nothing else (no proxy).
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .resolve_to_addrs(&host, &addrs)
            .timeout(REQUEST_TIME)
            .user_agent(concat!("Stithy/", env!("CARGO_PKG_VERSION"), " (plugin)"))
            .build()
            .map_err(|e| e.to_string())?;
        let mut req = client.request(method.clone(), url.clone());
        for (name, value) in &request.headers {
            req = req.header(name, value);
        }
        if let Some(body) = &body {
            req = req.body(body.clone());
        }
        let mut res = req.send().await.map_err(|e| format!("{host}: {e}"))?;
        if res.status().is_redirection()
            && let Some(location) = res.headers().get(reqwest::header::LOCATION)
        {
            let location = location
                .to_str()
                .map_err(|_| "a redirect to a bad address".to_owned())?;
            url = url
                .join(location)
                .map_err(|e| format!("a redirect to {location}: {e}"))?;
            if res.status() == reqwest::StatusCode::SEE_OTHER {
                (method, body) = (reqwest::Method::GET, None);
            }
            continue;
        }
        let status = res.status().as_u16();
        let headers = res
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_owned())))
            .collect();
        let mut bytes = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|e| format!("{host}: {e}"))? {
            if bytes.len() + chunk.len() > MAX_BODY {
                return Err(format!("{host}'s answer is over {} MiB", MAX_BODY >> 20));
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(HttpResponse {
            status,
            headers,
            body: bytes,
        });
    }
    Err(format!("more than {MAX_REDIRECTS} redirects"))
}

#[cfg(test)]
mod address_tests {
    use super::{never, private};

    #[test]
    fn private_and_never_reached_addresses() {
        let ip = |s: &str| s.parse().unwrap();
        for p in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "100.100.1.1",
            "::1",
            "fd00::1",
            "::ffff:10.0.0.1",
            "64:ff9b::7f00:1",
        ] {
            assert!(private(ip(p)), "{p} is private");
        }
        for p in ["1.1.1.1", "2606:4700::1111", "64:ff9b::101:101"] {
            assert!(!private(ip(p)), "{p} is public");
        }
        for p in ["169.254.169.254", "fe80::1", "0.0.0.0", "64:ff9b::a9fe:a9fe"] {
            assert!(never(ip(p)), "{p} is never reached");
        }
    }
}
