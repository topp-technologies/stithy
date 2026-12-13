use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::Context;
use figment::Figment;
use figment::providers::{Env, Format, Serialized, Toml};
use serde::{Deserialize, Serialize};
use stithy_core::usage::ModelPrice;

pub const DEFAULT_CONFIG_PATH: &str = "/etc/stithy/config.toml";

/// Daemon configuration: defaults, then the TOML file, then `STITHY_*` env vars.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Address the HTTP server binds to. Keep it on loopback behind a reverse proxy.
    pub listen: SocketAddr,
    /// State directory (database, runtime files).
    pub data_dir: PathBuf,
    /// `sqlite://…` or `postgres://…`; defaults to `<data_dir>/stithy.db`.
    pub database_url: Option<String>,
    /// Where plugins' compiled WebAssembly is kept between starts; defaults to
    /// `<data_dir>/cache/wasmtime`.
    pub plugin_cache: Option<PathBuf>,
    /// The catalogs plugins are installed from: folders or `https://`
    /// addresses. Left out: the local copy that comes with Stithy (beside the
    /// binary), found by itself.
    pub catalogs: Option<Vec<String>>,
    /// Public keys (base64, as `stithyd plugin key` prints them) a catalog
    /// at an address may be signed by, besides Stithy's own.
    pub catalog_keys: Vec<String>,
    /// Externally visible origin, e.g. `https://stithy.example.com`. Used for the
    /// Origin check; without it the request's Host header is trusted.
    pub public_url: Option<String>,
    /// Take the client address from `X-Forwarded-For` (only behind a trusted proxy).
    pub trust_forwarded_for: bool,
    /// Mark the session cookie `Secure`. Disable only for plain-http local development.
    pub secure_cookies: bool,
    /// Idle lifetime of a login session with "Remember me"; without it a login
    /// ends with the browser, or after 12 idle hours.
    pub session_ttl_hours: u64,
    /// After this many seconds without a sign of progress, a working agent is
    /// marked as quiet (it may be stuck) and its user notified. 0 turns it off.
    pub quiet_after_secs: u64,
    /// How often the pull requests of tasks in states that watch them are
    /// looked at, in seconds.
    pub pr_poll_secs: u64,
    /// The time zone schedules run in, an IANA name such as `Europe/Berlin`;
    /// by default the system's.
    pub time_zone: Option<String>,
    /// How often time triggers ("On a schedule", "Waiting longer than") are
    /// looked at, in seconds.
    pub timer_secs: u64,
    /// The harness agents run in when a workflow or agent Stithy made names
    /// none (the assistant, templates, the code reviewer), by id (`pi`); by
    /// default the first whose plugin runs, never the tutorial's demo agent.
    pub default_harness: Option<String>,
    /// Agents run in a bubblewrap sandbox: only their worktree is writable,
    /// the home directory and Stithy's data are hidden.
    pub sandbox: SandboxConfig,
    /// Directories under which projects may be added.
    pub allowed_project_roots: Vec<PathBuf>,
    /// Prices per model (`[[prices]]`), in US dollars per million tokens, for
    /// model ids starting with `model`: they replace the built-in API prices
    /// (on Bedrock, Vertex, ...) or price a model Stithy doesn't know.
    pub prices: Vec<ModelPrice>,
    /// Where models run (`[[model_locations]]`: `model`, the start of a model
    /// id, and `location`: local, on_prem or cloud), which decides the
    /// labels they may read. A model no rule names runs in the cloud.
    pub model_locations: Vec<crate::services::labels::ModelPlace>,
    /// `[label_policy]`: the organisation's rules for labels, which
    /// projects can't loosen.
    pub label_policy: crate::services::labels::LabelPolicy,
    /// Where the tutorial puts example projects; by default `$XDG_DATA_HOME/stithy/tutorial`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tutorial_dir: Option<PathBuf>,
    /// Where Stithy keeps plugin collections (their repositories and deploy
    /// keys); by default `$XDG_DATA_HOME/stithy/plugin-collections`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_collections_dir: Option<PathBuf>,
    /// Creates this admin on startup when no users exist yet.
    pub bootstrap_admin: Option<BootstrapAdmin>,
    /// Sends notification emails; without it, Stithy sends none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<EmailConfig>,
    /// Set by `serve --dev`: also accept push endpoints on loopback (tests).
    #[serde(skip)]
    pub dev: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SandboxConfig {
    pub enabled: bool,
    /// Refuse to start an agent that can't be sandboxed (bubblewrap missing or not working).
    pub required: bool,
    /// Paths in the home directory every sandboxed agent may read.
    pub home_read: Vec<String>,
    /// Paths in the home directory every sandboxed agent may change.
    pub home_write: Vec<String>,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            // bubblewrap is Linux's: on macOS agents run as in your own terminal.
            required: cfg!(target_os = "linux"),
            home_read: vec![".gitconfig".into(), ".config/git".into()],
            home_write: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapAdmin {
    pub username: String,
    pub password_file: PathBuf,
}

/// How notification emails leave the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailConfig {
    /// The sender, e.g. `Stithy <stithy@example.com>`.
    pub from: String,
    #[serde(default)]
    pub transport: EmailTransport,
    /// The SMTP relay (`transport = "smtp"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_host: Option<String>,
    /// 465 with `tls = "tls"`, 587 with `starttls`, 25 without, unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_port: Option<u16>,
    #[serde(default)]
    pub tls: SmtpTls,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_user: Option<String>,
    /// A file holding the SMTP password (first line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_password_file: Option<PathBuf>,
    /// The sendmail binary (`transport = "sendmail"`), `/usr/sbin/sendmail` unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sendmail_command: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmailTransport {
    #[default]
    Smtp,
    Sendmail,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SmtpTls {
    /// TLS from the first byte (port 465).
    Tls,
    /// Plain, then upgraded; refused without it.
    #[default]
    Starttls,
    /// Plain text: only to a relay on this machine.
    None,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 7420)),
            data_dir: PathBuf::from("/var/lib/stithy"),
            database_url: None,
            plugin_cache: None,
            catalogs: None,
            catalog_keys: Vec::new(),
            public_url: None,
            trust_forwarded_for: false,
            secure_cookies: true,
            session_ttl_hours: 24 * 14,
            quiet_after_secs: 600,
            sandbox: SandboxConfig::default(),
            pr_poll_secs: 60,
            time_zone: None,
            timer_secs: 30,
            default_harness: None,
            allowed_project_roots: Vec::new(),
            prices: Vec::new(),
            model_locations: Vec::new(),
            label_policy: Default::default(),
            tutorial_dir: None,
            plugin_collections_dir: None,
            bootstrap_admin: None,
            email: None,
            dev: false,
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> anyhow::Result<Self> {
        Self::from_figment(&Self::figment(path)?)
    }

    /// The [`Config`] in what was read.
    pub fn from_figment(figment: &Figment) -> anyhow::Result<Self> {
        let mut config: Self = figment.extract().context("invalid configuration")?;
        config.prices = checked_prices(std::mem::take(&mut config.prices))?;
        Ok(config)
    }

    /// The configuration as read, before it becomes a [`Config`].
    pub fn figment(path: Option<&Path>) -> anyhow::Result<Figment> {
        let mut figment = Figment::from(Serialized::defaults(Config::default()));
        match path {
            Some(path) => {
                anyhow::ensure!(path.is_file(), "config file {} not found", path.display());
                figment = figment.merge(Toml::file_exact(path));
            }
            None if Path::new(DEFAULT_CONFIG_PATH).is_file() => {
                figment = figment.merge(Toml::file_exact(DEFAULT_CONFIG_PATH));
            }
            None => {
                if let Some(user) = UserPaths::detect() {
                    figment = figment
                        .merge(Serialized::default("data_dir", &user.data_dir))
                        // Opened at http://127.0.0.1 on the same machine: Safari
                        // drops `Secure` cookies there.
                        .merge(Serialized::default("secure_cookies", false));
                    if user.config.is_file() {
                        figment = figment.merge(Toml::file_exact(&user.config));
                    }
                }
            }
        }
        // `STITHY_EMAIL__FROM` sets `email.from`.
        Ok(figment.merge(Env::prefixed("STITHY_").split("__")))
    }

    pub fn database_url(&self) -> String {
        self.database_url
            .clone()
            .unwrap_or_else(|| format!("sqlite://{}?mode=rwc", self.data_dir.join("stithy.db").display()))
    }

    /// The login cookie's name, with the port Stithy listens on: browsers keep
    /// cookies per host, not per port, so instances on one host would otherwise
    /// replace each other's login.
    pub fn session_cookie(&self) -> String {
        format!("stithy_session_{}", self.listen.port())
    }

    pub fn session_ttl_secs(&self) -> i64 {
        i64::try_from(self.session_ttl_hours.saturating_mul(3600)).unwrap_or(i64::MAX)
    }
}

/// Where Stithy keeps its settings and data when it runs for one person on
/// their own machine: not root, and no system config (`/etc/stithy`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPaths {
    pub config: PathBuf,
    pub data_dir: PathBuf,
}

impl UserPaths {
    /// The paths for the account this runs as, or `None` when Stithy runs as
    /// a system service (as root, or with `/etc/stithy/config.toml`).
    pub fn detect() -> Option<Self> {
        if nix::unistd::geteuid().is_root() || Path::new(DEFAULT_CONFIG_PATH).is_file() {
            return None;
        }
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        Self::for_home(&var("HOME")?, var("XDG_CONFIG_HOME"), var("XDG_DATA_HOME"))
    }

    /// macOS: `~/Library/Application Support/Stithy` for both; elsewhere the
    /// XDG folders, `~/.config/stithy` and `~/.local/share/stithy`.
    fn for_home(home: &Path, xdg_config: Option<PathBuf>, xdg_data: Option<PathBuf>) -> Option<Self> {
        if cfg!(target_os = "macos") {
            let base = home.join("Library/Application Support/Stithy");
            return Some(Self {
                config: base.join("config.toml"),
                data_dir: base,
            });
        }
        let config = xdg_config.unwrap_or_else(|| home.join(".config"));
        let data = xdg_data.unwrap_or_else(|| home.join(".local/share"));
        Some(Self {
            config: config.join("stithy/config.toml"),
            data_dir: data.join("stithy"),
        })
    }
}

/// The `[[prices]]` of the config, each model once and with prices that can be.
fn checked_prices(prices: Vec<ModelPrice>) -> anyhow::Result<Vec<ModelPrice>> {
    let mut seen = std::collections::HashSet::new();
    prices
        .into_iter()
        .map(|mut p| {
            p.model = p.model.trim().to_owned();
            anyhow::ensure!(
                !p.model.is_empty(),
                "prices: each price needs `model`, the start of a model id"
            );
            anyhow::ensure!(seen.insert(p.model.clone()), "prices: {} has two prices", p.model);
            let ok = |v: f64| v.is_finite() && (0.0..=10_000.0).contains(&v);
            anyhow::ensure!(
                ok(p.input) && ok(p.output) && p.cache_read.is_none_or(ok),
                "prices: the prices of {} must be between $0 and $10,000 per million tokens",
                p.model
            );
            Ok(p)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_on_one_host_keep_their_own_login() {
        let mut a = Config::default();
        let mut b = Config::default();
        a.listen = SocketAddr::from(([0, 0, 0, 0], 7420));
        b.listen = SocketAddr::from(([0, 0, 0, 0], 7421));
        assert_eq!(a.session_cookie(), "stithy_session_7420");
        assert_ne!(a.session_cookie(), b.session_cookie());
    }

    fn load(toml: &str) -> anyhow::Result<Config> {
        Config::from_figment(&Figment::from(Serialized::defaults(Config::default())).merge(Toml::string(toml)))
    }

    fn parse(toml: &str) -> Option<Config> {
        load(toml).ok()
    }

    #[test]
    fn user_paths() {
        let home = Path::new("/home/ada");
        let paths = UserPaths::for_home(home, None, None).unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(paths.data_dir, home.join("Library/Application Support/Stithy"));
        } else {
            assert_eq!(paths.config, home.join(".config/stithy/config.toml"));
            assert_eq!(paths.data_dir, home.join(".local/share/stithy"));
            let xdg = UserPaths::for_home(home, Some("/x/c".into()), Some("/x/d".into())).unwrap();
            assert_eq!(
                (xdg.config, xdg.data_dir),
                ("/x/c/stithy/config.toml".into(), "/x/d/stithy".into())
            );
        }
    }

    #[test]
    fn prices_per_model() {
        assert!(parse("").unwrap().prices.is_empty());
        let config = parse(
            "[[prices]]\nmodel = \" us.anthropic. \"\ninput = 3.3\noutput = 16.5\n\
             [[prices]]\nmodel = \"glm-\"\ninput = 0.6\noutput = 2.2\ncache_read = 0.11",
        )
        .unwrap();
        assert_eq!(config.prices[0].model, "us.anthropic.");
        assert_eq!(config.prices[0].cache_read, None);
        assert_eq!(config.prices[1].cache_read, Some(0.11));

        for (toml, part) in [
            ("[[prices]]\nmodel = \" \"\ninput = 1\noutput = 2", "needs `model`"),
            (
                "[[prices]]\nmodel = \"a\"\ninput = 1\noutput = 2\n[[prices]]\nmodel = \"a\"\ninput = 1\noutput = 2",
                "two prices",
            ),
            ("[[prices]]\nmodel = \"a\"\ninput = -1\noutput = 2", "between $0"),
        ] {
            let error = load(toml).unwrap_err().to_string();
            assert!(error.contains(part), "{error}");
        }
    }

    #[test]
    fn email_settings() {
        assert_eq!(parse("").unwrap().email, None);
        let email = parse("[email]\nfrom = \"Stithy <s@example.com>\"\nsmtp_host = \"mail.example.com\"")
            .unwrap()
            .email
            .unwrap();
        assert_eq!((email.transport, email.tls), (EmailTransport::Smtp, SmtpTls::Starttls));
        let email = parse("[email]\nfrom = \"s@example.com\"\ntransport = \"sendmail\"")
            .unwrap()
            .email
            .unwrap();
        assert_eq!(email.transport, EmailTransport::Sendmail);
        assert!(parse("[email]\nsmtp_host = \"x\"").is_none(), "the sender is needed");
    }
}
