use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;

use anyhow::Context;
use clap::{Parser, Subcommand};
use stithy_core::{User, Username, clean_display_name};
use stithy_store::{Store, StoreError};
use tracing_subscriber::EnvFilter;

use crate::auth;
use crate::config::Config;
use crate::http;

#[derive(Parser)]
#[command(
    name = "stithyd",
    version,
    about = "Stithy daemon: web control plane for terminal coding agents"
)]
pub struct Cli {
    /// Config file. Default: /etc/stithy/config.toml if present; otherwise, not
    /// as root, ~/.config/stithy/config.toml (macOS: ~/Library/Application
    /// Support/Stithy/config.toml), with the data beside it. `STITHY_*` env
    /// vars override it.
    #[arg(long, short, global = true, env = "STITHY_CONFIG")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server.
    Serve {
        /// Development mode: plain-http cookies, human-readable logs.
        #[arg(long)]
        dev: bool,
    },
    /// Manage login users.
    #[command(subcommand)]
    User(UserCommand),
    /// Print the effective configuration as TOML.
    Config,
    /// The key the database's secrets are sealed with (`secret.key`).
    #[command(subcommand)]
    SecretKey(SecretKeyCommand),
    /// Sign plugin packages, for a server that takes only signed ones.
    #[command(subcommand)]
    Plugin(PluginCommand),
    /// Run Stithy as a service of your own account (launchd on macOS,
    /// systemd --user on Linux): on a laptop or desktop, not a server.
    #[command(subcommand)]
    Service(crate::service::ServiceCommand),
    /// Attach this terminal to an agent session running on this machine's
    /// runner, as you (for SSH users).
    ///
    /// Without an argument, lists running sessions. Sessions can be named by id
    /// (or a prefix of it), by `<project>#<number>`, or by terminal name.
    Attach { session: Option<String> },
    /// Forward a hook event (JSON on stdin) to the daemon. Run by agent harnesses.
    #[command(hide = true)]
    Hook {
        /// As Claude Code's status line: forward its input, print the user's
        /// own status line.
        #[arg(long)]
        statusline: bool,
    },
    /// The Stithy MCP server for agents (stdio). Run by agent harnesses.
    #[command(hide = true)]
    Mcp,
    /// Calls a tool of a project's MCP server again for a knowledge check
    /// (a request as JSON on stdin). Run by Stithy, in the project's sandbox.
    #[command(hide = true)]
    McpCall,
    /// Your runner: your agents run on this machine, as you.
    #[command(subcommand)]
    Runner(RunnerCommand),
    /// Stithy's scripted demo agent for the tutorial. Run by Stithy, with
    /// Claude Code's command line.
    #[command(hide = true)]
    DemoAgent {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Keeps an ACP agent running across restarts of the server and lets it
    /// talk to the agent over a socket. Run by Stithy:
    /// `--socket PATH -- AGENT ARGS…`.
    #[command(hide = true)]
    AcpHold {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Puts a harness's chat translator in front of an agent that speaks a
    /// protocol of its own. Run by Stithy: `--component PATH
    /// --config JSON -- AGENT ARGS…`.
    #[command(hide = true)]
    AcpBridge {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Stithy's scripted agent that speaks the Agent Client Protocol on
    /// stdio, for the tests and for trying sessions without a terminal.
    #[command(hide = true)]
    AcpDemoAgent,
}

#[derive(Subcommand)]
enum RunnerCommand {
    /// On the server: a one-time code that pairs a runner with a Stithy
    /// user, for a runner set up as a service (or without the web).
    Code {
        /// The Stithy user whose agents the runner runs.
        #[arg(long)]
        user: String,
    },
    /// Connect this machine to a Stithy server and run your agents here.
    /// Pair it once with a code from Settings → Account → Runners; after
    /// that, `stithyd runner connect` alone connects again.
    Connect {
        /// The server's address, e.g. https://stithy.example.com (needed to
        /// pair; then the paired server's by default).
        url: Option<String>,
        /// The one-time code that pairs this runner with you.
        #[arg(long, conflicts_with = "code_file")]
        code: Option<String>,
        /// Reads the code from this file, for a service: used only while the
        /// runner isn't paired yet.
        #[arg(long)]
        code_file: Option<PathBuf>,
        /// What the server calls this machine (by default its host name).
        #[arg(long)]
        name: Option<String>,
        /// The runner's settings; by default ~/.config/stithy/runner.toml.
        #[arg(long)]
        settings: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SecretKeyCommand {
    /// Make a new key and seal every secret in the database with it (the
    /// trackers' tokens, the plugins' secret
    /// settings, in Stithy's tables and in plugins'), all at once. Stop
    /// the server first. The old key is kept beside it as
    /// `secret.key.replaced-<time>`, for older backups; delete it when they
    /// are gone. The connections' webhook secrets change with the key.
    Rotate,
}

#[derive(Subcommand)]
enum PluginCommand {
    /// Make a signing key: its secret goes into FILE (keep it), its public
    /// half is printed (give it to the servers that trust it).
    Key { file: PathBuf },
    /// Sign a package with a key made by `stithyd plugin key`.
    Sign {
        /// The secret key's file.
        #[arg(long)]
        key: PathBuf,
        /// The `.stithy` package; signed in place unless --out is given.
        package: PathBuf,
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum UserCommand {
    /// Create a user. The password is read from stdin (or prompted on a terminal).
    Add {
        username: String,
        #[arg(long)]
        admin: bool,
        /// Name shown in the UI instead of the username.
        #[arg(long)]
        display_name: Option<String>,
    },
    /// Set a user's password (read from stdin) and log out their sessions.
    Passwd { username: String },
    /// Stop a user from logging in and log out their sessions.
    Disable { username: String },
    /// Let a disabled user log in again.
    Enable { username: String },
    /// Grant (or with --revoke, take away) admin rights.
    Admin {
        username: String,
        #[arg(long)]
        revoke: bool,
    },
    /// List users.
    List,
}

/// Parses the command line and runs it.
pub async fn main() -> anyhow::Result<()> {
    run(Cli::parse()).await
}

pub async fn run(cli: Cli) -> anyhow::Result<()> {
    if let Command::Plugin(cmd) = cli.command {
        return plugin_command(cmd);
    }
    if let Command::Hook { statusline } = cli.command {
        // Must stay silent and never fail: harnesses may treat hook output or
        // errors as meaningful.
        if statusline {
            crate::hook::status_line();
        } else {
            crate::hook::forward_stdin();
        }
        return Ok(());
    }
    if let Command::Mcp = cli.command {
        crate::mcp::serve_stdio();
        return Ok(());
    }
    if let Command::McpCall = cli.command {
        crate::mcp_client::run_stdin().await;
        return Ok(());
    }
    if let Command::Runner(RunnerCommand::Connect {
        url,
        code,
        code_file,
        name,
        settings,
    }) = &cli.command
    {
        init_tracing(false);
        return crate::runner::serve::connect(
            url.as_deref(),
            code.as_deref(),
            code_file.as_deref(),
            name.as_deref(),
            settings.as_deref(),
        )
        .await;
    }
    if let Command::Attach { session } = &cli.command {
        return attach(session.as_deref()).await;
    }
    if let Command::DemoAgent { args } = cli.command {
        std::process::exit(crate::demo_agent::run(args));
    }
    if let Command::AcpHold { args } = cli.command {
        std::process::exit(crate::acp_hold::run(args).await);
    }
    if let Command::AcpBridge { args } = cli.command {
        std::process::exit(crate::acp_bridge::run(args).await);
    }
    if let Command::AcpDemoAgent = cli.command {
        std::process::exit(crate::acp_demo_agent::run().await);
    }
    if let Command::Service(_) = &cli.command {
        anyhow::ensure!(
            cli.config.is_none(),
            "`stithyd service` takes no --config: it uses the settings in your home folder"
        );
    }
    let figment = Config::figment(cli.config.as_deref())?;
    let mut config = Config::from_figment(&figment)?;
    if let Command::Service(cmd) = &cli.command {
        init_tracing(false);
        return crate::service::run(cmd, &config, async || open_store(&config).await).await;
    }
    match cli.command {
        Command::Serve { dev } => {
            init_tracing(dev);
            if dev {
                config.secure_cookies = false;
                config.dev = true;
            }
            let store = open_store(&config).await?;
            bootstrap_admin(&config, &store).await?;
            http::serve(config, &figment, store).await
        }
        Command::User(cmd) => {
            init_tracing(false);
            let store = open_store(&config).await?;
            let result = user_command(&store, cmd).await;
            store.close().await;
            result
        }
        Command::Config => {
            print!("{}", toml_string(&config)?);
            Ok(())
        }
        Command::SecretKey(SecretKeyCommand::Rotate) => {
            init_tracing(false);
            rotate_secret_key(&config).await
        }
        Command::Runner(RunnerCommand::Code { user }) => {
            init_tracing(false);
            let store = open_store(&config).await?;
            let result = pairing_code(&store, &config, &user).await;
            store.close().await;
            result
        }
        Command::Hook { .. }
        | Command::Mcp
        | Command::McpCall
        | Command::Attach { .. }
        | Command::Runner(RunnerCommand::Connect { .. })
        | Command::DemoAgent { .. }
        | Command::AcpHold { .. }
        | Command::AcpBridge { .. }
        | Command::AcpDemoAgent
        | Command::Service(_)
        | Command::Plugin(_) => Ok(()),
    }
}

/// `stithyd runner code --user <name>`: prints a one-time code that pairs a
/// runner with that user, and the command that uses it.
async fn pairing_code(store: &Store, config: &Config, username: &str) -> anyhow::Result<()> {
    let user = find_user(store, username).await?;
    let code = crate::http::routes::runners::make_code(store, user.id).await?;
    let url = config
        .public_url
        .clone()
        .unwrap_or_else(|| format!("http://{}", config.listen));
    println!("{}", code.code);
    eprintln!(
        "Good for 15 minutes. On the machine, as the account {username}'s agents run as:\n  stithyd runner connect {url} --code {}",
        code.code
    );
    Ok(())
}

/// `stithyd secret-key rotate`: every sealed value in the database sealed
/// anew under a new key, in one transaction, then the new key in place.
async fn rotate_secret_key(config: &Config) -> anyhow::Result<()> {
    use crate::services::SecretBox;
    let path = config.data_dir.join("secret.key");
    anyhow::ensure!(
        path.exists(),
        "{} isn't there: there is nothing to rotate",
        path.display()
    );
    let mut addr = config.listen;
    if addr.ip().is_unspecified() {
        addr.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    if tokio::net::TcpStream::connect(addr).await.is_ok() {
        anyhow::bail!("a server answers on {addr}: stop Stithy first (it would go on sealing with the old key)");
    }
    let old = SecretBox::open(&path)?;
    let next = config.data_dir.join("secret.key.new");
    // One left by a rotation that stopped before the database changed.
    let _ = std::fs::remove_file(&next);
    let new = SecretBox::open(&next)?;
    let store = open_store(config).await?;
    let (mut moved, mut unopened) = (0, 0);
    let result = store
        .rewrite_texts("v2.", |text| {
            let done = old.reseal_text(text, &new);
            moved += done.moved;
            unopened += done.unopened;
            done.text
        })
        .await;
    store.close().await;
    if let Err(e) = result {
        let _ = std::fs::remove_file(&next);
        return Err(anyhow::Error::new(e).context("sealing the secrets anew (nothing was changed)"));
    }
    let stamp = time::OffsetDateTime::now_utc().unix_timestamp();
    let kept = config.data_dir.join(format!("secret.key.replaced-{stamp}"));
    std::fs::rename(&path, &kept).with_context(|| {
        format!(
            "the database is sealed with the new key, {}: move it to {} by hand",
            next.display(),
            path.display()
        )
    })?;
    std::fs::rename(&next, &path).with_context(|| {
        format!(
            "the database is sealed with the new key, {}: move it to {} by hand",
            next.display(),
            path.display()
        )
    })?;
    println!("Sealed {moved} secrets with the new key, {}.", path.display());
    if unopened > 0 {
        println!(
            "{unopened} values that look sealed didn't open with the old key (copied from another server?): they stay as they were."
        );
    }
    println!(
        "The old key is {}: older backups need it; delete it when they are gone.\n\
         Each connection's webhook secret changed: give the trackers the new one (Project settings → Connections → edit a connection → Changes at once).",
        kept.display()
    );
    Ok(())
}

fn plugin_command(cmd: PluginCommand) -> anyhow::Result<()> {
    use crate::services::plugins::package;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    match cmd {
        PluginCommand::Key { file } => {
            anyhow::ensure!(!file.exists(), "{} exists already: choose another file", file.display());
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
            let secret = ed25519_dalek::SigningKey::from_bytes(&seed);
            write_private(&file, B64.encode(seed).as_bytes())?;
            let public = package::public_key(&secret);
            println!("{public}");
            eprintln!(
                "The secret key is in {}; the public key above ({}) is what a server trusts.",
                file.display(),
                package::fingerprint(&public).unwrap_or_default()
            );
            Ok(())
        }
        PluginCommand::Sign {
            key,
            package: path,
            out,
        } => {
            let text = std::fs::read_to_string(&key).with_context(|| format!("reading {}", key.display()))?;
            let seed: [u8; 32] = B64
                .decode(text.trim())
                .ok()
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| anyhow::anyhow!("{} isn't a key made by `stithyd plugin key`", key.display()))?;
            let secret = ed25519_dalek::SigningKey::from_bytes(&seed);
            let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            let signed = package::sign(&bytes, &secret).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
            package::unpack(&signed).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
            let out = out.unwrap_or(path);
            std::fs::write(&out, signed).with_context(|| format!("writing {}", out.display()))?;
            eprintln!(
                "Signed {} with the key {}.",
                out.display(),
                package::fingerprint(&package::public_key(&secret)).unwrap_or_default()
            );
            Ok(())
        }
    }
}

/// Writes a file only its owner may read.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    file.write_all(bytes)?;
    Ok(())
}

fn init_tracing(dev: bool) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("stithyd=info,tower_http=info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    if dev {
        builder.init();
    } else {
        builder.with_ansi(false).init();
    }
}

async fn open_store(config: &Config) -> anyhow::Result<Store> {
    if config.database_url.is_none() {
        std::fs::create_dir_all(&config.data_dir)
            .with_context(|| format!("creating data dir {}", config.data_dir.display()))?;
    }
    let store = Store::connect(&config.database_url())
        .await
        .context("connecting to database")?;
    store.migrate().await.context("running migrations")?;
    Ok(store)
}

async fn bootstrap_admin(config: &Config, store: &Store) -> anyhow::Result<()> {
    if store.users().count().await? > 0 {
        return Ok(());
    }
    let Some(admin) = &config.bootstrap_admin else {
        tracing::warn!("no users exist yet; create one with `stithyd user add <name> --admin`");
        return Ok(());
    };
    let password = std::fs::read_to_string(&admin.password_file)
        .with_context(|| format!("reading {}", admin.password_file.display()))?;
    let password = password.trim_end_matches(['\r', '\n']);
    auth::check_password_policy(password)?;
    let username = Username::parse(&admin.username)?;
    let hash = auth::hash_password_blocking(password.to_owned()).await?;
    store.users().create(&username, &hash, true).await?;
    tracing::info!(%username, "created bootstrap admin");
    Ok(())
}

async fn user_command(store: &Store, cmd: UserCommand) -> anyhow::Result<()> {
    match cmd {
        UserCommand::Add {
            username,
            admin,
            display_name,
        } => {
            let username = Username::parse(&username)?;
            let password = read_password()?;
            let hash = auth::hash_password_blocking(password).await?;
            // The first user is the owner, an admin.
            let admin = admin || store.users().count().await? == 0;
            match store.users().create(&username, &hash, admin).await {
                Ok(user) => {
                    if let Some(name) = clean_display_name(display_name.as_deref()) {
                        store.users().set_display_name(user.id, Some(&name)).await?;
                    }
                    println!("created user {} ({})", user.username, user.id);
                }
                Err(StoreError::Conflict) => anyhow::bail!("user {username} already exists"),
                Err(e) => return Err(e.into()),
            }
        }
        UserCommand::Passwd { username } => {
            let user = find_user(store, &username).await?;
            let hash = auth::hash_password_blocking(read_password()?).await?;
            store.users().set_password(user.id, &hash).await?;
            let ended = store.auth_sessions().delete_for_user(user.id).await?;
            println!("password updated; {ended} session(s) logged out");
        }
        UserCommand::Disable { username } => {
            let user = find_user(store, &username).await?;
            anyhow::ensure!(
                store.users().set_disabled(user.id, true).await?,
                "{username} is the last enabled admin"
            );
            let ended = store.auth_sessions().delete_for_user(user.id).await?;
            println!("disabled {username}; {ended} session(s) logged out");
        }
        UserCommand::Enable { username } => {
            let user = find_user(store, &username).await?;
            store.users().set_disabled(user.id, false).await?;
            println!("enabled {username}");
        }
        UserCommand::Admin { username, revoke } => {
            let user = find_user(store, &username).await?;
            anyhow::ensure!(
                store.users().set_admin(user.id, !revoke).await?,
                "{username} is the last enabled admin"
            );
            println!("{username} is {}an admin", if revoke { "no longer " } else { "now " });
        }
        UserCommand::List => {
            for user in store.users().list().await? {
                let mut flags = vec![if user.is_admin { "admin" } else { "member" }];
                if user.disabled {
                    flags.push("disabled");
                }
                println!(
                    "{}\t{}\t{}",
                    user.username,
                    flags.join(","),
                    user.display_name.as_deref().unwrap_or("")
                );
            }
        }
    }
    Ok(())
}

async fn find_user(store: &Store, username: &str) -> anyhow::Result<User> {
    let username = Username::parse(username)?;
    Ok(store
        .users()
        .find_by_username(&username)
        .await?
        .with_context(|| format!("no user {username}"))?
        .user)
}

/// Lists and attaches to the agent terminals of this account's runner,
/// using the multiplexer alone: SSH users need neither the daemon nor the
/// runner's connection.
async fn attach(query: Option<&str>) -> anyhow::Result<()> {
    let identity = crate::runner::local::current_identity().map_err(|e| anyhow::anyhow!("{e}"))?;
    let settings = crate::runner::config::RunnerConfig::load(
        &crate::runner::config::RunnerConfig::default_path(&identity.home),
        &identity.home,
    )?;
    let host = crate::terminal::host(&settings.data_dir(&identity.home).join("state"));
    let sessions: Vec<_> = host
        .labels()
        .await?
        .into_iter()
        .filter(|(name, _)| name.starts_with("stithy-"))
        .collect();
    let Some(query) = query else {
        if sessions.is_empty() {
            println!("no running sessions in {}", host.kind());
        }
        for (name, label) in &sessions {
            println!("{}", if label.is_empty() { name } else { label });
        }
        return Ok(());
    };
    let matches: Vec<_> = sessions
        .iter()
        .filter(|(name, label)| {
            let id = name.trim_start_matches("stithy-");
            name == query
                || (query.len() >= 4 && id.starts_with(&query.replace('-', "")))
                || label.split(['\t', ' ']).next() == Some(query)
        })
        .collect();
    let (name, _) = match matches.as_slice() {
        [one] => *one,
        [] => anyhow::bail!("no running session matches {query:?}; run `stithyd attach` to list them"),
        _ => anyhow::bail!("{query:?} matches several sessions; be more specific"),
    };
    let argv = host.attach_argv(name).await?;
    let err = exec(&argv);
    Err(anyhow::anyhow!("running {}: {err}", argv[0]))
}

fn exec(argv: &[String]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let Some((program, args)) = argv.split_first() else {
        return std::io::Error::other("empty command");
    };
    std::process::Command::new(program)
        .args(args)
        // Attach from inside tmux too.
        .env_remove("TMUX")
        .exec()
}

/// Reads one line from stdin. On a terminal it asks, and what is typed doesn't show.
fn read_password() -> anyhow::Result<String> {
    let stdin = std::io::stdin();
    let terminal = stdin.is_terminal();
    // `stty` works on the terminal it is given as stdin, on Linux and macOS alike.
    let echo = |on: bool| {
        let _ = std::process::Command::new("stty")
            .arg(if on { "echo" } else { "-echo" })
            .stdin(std::process::Stdio::inherit())
            .status();
    };
    if terminal {
        eprint!("password: ");
        echo(false);
    }
    let mut line = String::new();
    let read = stdin.lock().read_line(&mut line);
    if terminal {
        echo(true);
        eprintln!();
    }
    read?;
    let password = line.trim_end_matches(['\r', '\n']).to_owned();
    auth::check_password_policy(&password)?;
    Ok(password)
}

fn toml_string(config: &Config) -> anyhow::Result<String> {
    // figment has no serializer; JSON → TOML via serde keeps this dependency-free.
    let value = serde_json::to_value(config)?;
    Ok(json_to_toml(&value, ""))
}

fn json_to_toml(value: &serde_json::Value, prefix: &str) -> String {
    use serde_json::Value;
    let Value::Object(map) = value else {
        return String::new();
    };
    let mut out = String::new();
    let mut tables = Vec::new();
    for (key, v) in map {
        match v {
            Value::Null => {}
            Value::Object(_) => tables.push((key, v)),
            other => out.push_str(&format!("{key} = {other}\n")),
        }
    }
    for (key, v) in tables {
        let name = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        out.push_str(&format!("\n[{name}]\n{}", json_to_toml(v, &name)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::SecretBox;

    #[tokio::test]
    async fn rotating_the_secret_key_seals_every_secret_anew_and_keeps_the_old_key() {
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = Config {
            data_dir: dir.path().to_owned(),
            listen: listener.local_addr().unwrap(),
            ..Config::default()
        };
        let old = SecretBox::open(&dir.path().join("secret.key")).unwrap();
        let store = open_store(&config).await.unwrap();
        let ada = store
            .users()
            .create(&Username::parse("ada").unwrap(), "x", false)
            .await
            .unwrap();
        store
            .prefs()
            .set(ada.id, "key", &old.seal(r#"{"KEY":"k"}"#, "test:key").unwrap(), 0)
            .await
            .unwrap();
        store.close().await;

        // Not while a server answers.
        let refused = rotate_secret_key(&config).await.unwrap_err();
        assert!(refused.to_string().contains("stop Stithy first"), "{refused}");
        drop(listener);

        rotate_secret_key(&config).await.unwrap();
        let new = SecretBox::open(&dir.path().join("secret.key")).unwrap();
        let store = open_store(&config).await.unwrap();
        let sealed = store.prefs().get(ada.id, "key").await.unwrap().unwrap();
        assert_eq!(new.open_sealed(&sealed, "test:key").unwrap(), r#"{"KEY":"k"}"#);
        assert!(old.open_sealed(&sealed, "test:key").is_err());
        let kept: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.starts_with("secret.key"))
            .collect();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert!(kept.iter().any(|n| n.starts_with("secret.key.replaced-")), "{kept:?}");
    }
}
