//! `stithyd service`: Stithy as a service of the user's own account, on a
//! laptop or desktop: a launchd agent on macOS, a systemd user unit on Linux,
//! and beside it the runner its agents run on, as the same account, paired
//! once with a code this writes. A server installs them as system services
//! instead (the RPM, the Debian package, the NixOS module).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;
use stithy_store::Store;

use crate::config::{Config, UserPaths};

/// launchd's names for them (reverse DNS of the website, stithy.topp.cc).
const LAUNCHD_LABEL: &str = "cc.topp.stithy";
const LAUNCHD_RUNNER_LABEL: &str = "cc.topp.stithy-runner";

#[derive(clap::Subcommand)]
pub enum ServiceCommand {
    /// Start Stithy and its runner now and whenever you log in, as your own
    /// account; the runner is paired with you (or with --user).
    Install {
        /// Whose agents the runner runs: by default the only user, or the
        /// first admin.
        #[arg(long)]
        user: Option<String>,
    },
    /// Stop them and don't start them again. Settings and data stay.
    Uninstall,
}

/// The one service: Stithy's or its runner's.
#[derive(Clone, Copy)]
enum Unit {
    Server,
    Runner,
}

impl Unit {
    fn systemd(self) -> &'static str {
        match self {
            Self::Server => "stithy.service",
            Self::Runner => "stithy-runner.service",
        }
    }

    fn launchd(self) -> &'static str {
        match self {
            Self::Server => LAUNCHD_LABEL,
            Self::Runner => LAUNCHD_RUNNER_LABEL,
        }
    }
}

pub async fn run(
    cmd: &ServiceCommand,
    config: &Config,
    store: impl AsyncFnOnce() -> anyhow::Result<Store>,
) -> anyhow::Result<()> {
    let paths = UserPaths::detect().context(
        "`stithyd service` sets Stithy up for your own account; as root or with /etc/stithy/config.toml, \
         Stithy runs as a system service (see the install guide)",
    )?;
    let exe = std::env::current_exe().context("finding stithyd")?;
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?);
    // Agents and git are found where this shell finds them: a service
    // starts with a bare PATH.
    let path = std::env::var("PATH").unwrap_or_default();
    let code_file = paths.data_dir.join("runner.code");
    match cmd {
        ServiceCommand::Install { user } => {
            std::fs::create_dir_all(&paths.data_dir)
                .with_context(|| format!("creating {}", paths.data_dir.display()))?;
            let url = local_url(config);
            let runner = [
                "runner".to_owned(),
                "connect".to_owned(),
                url.clone(),
                "--code-file".to_owned(),
                code_file.to_string_lossy().into_owned(),
            ];
            // The code first: the runner pairs with it as soon as it starts.
            let store = store().await?;
            let paired_with = pair(&store, &home, &code_file, user.as_deref()).await;
            store.close().await;
            let paired_with = paired_with?;
            if cfg!(target_os = "macos") {
                install_launchd(
                    &home,
                    Unit::Server,
                    &exe,
                    &["serve".to_owned()],
                    &path,
                    &paths.data_dir.join("stithyd.log"),
                )?;
                install_launchd(
                    &home,
                    Unit::Runner,
                    &exe,
                    &runner,
                    &path,
                    &paths.data_dir.join("runner.log"),
                )?;
            } else {
                install_systemd(
                    &home,
                    Unit::Server,
                    &systemd_unit("Stithy", &exe, &["serve".to_owned()], &path),
                )?;
                install_systemd(
                    &home,
                    Unit::Runner,
                    &systemd_unit("Stithy's runner: where your agents run", &exe, &runner, &path),
                )?;
            }
            println!(
                "Stithy runs at {url} and starts when you log in, and its runner beside it.\n\
                 Settings: {}\n\
                 Data: {}",
                paths.config.display(),
                paths.data_dir.display()
            );
            match paired_with {
                Pairing::Paired => println!("The runner was paired before; it runs your agents again."),
                Pairing::With(name) => println!("The runner runs {name}'s agents, as this account."),
                Pairing::Nobody => println!(
                    "Create your account: stithyd user add <name> --admin\n\
                     Then pair the runner with you: stithyd runner code --user <name> > {}",
                    code_file.display()
                ),
            }
            Ok(())
        }
        ServiceCommand::Uninstall => {
            for unit in [Unit::Runner, Unit::Server] {
                if cfg!(target_os = "macos") {
                    let _ = launchctl(&["bootout", &format!("gui/{}/{}", uid(), unit.launchd())]);
                    remove(&launchd_plist_path(&home, unit))?;
                } else {
                    let _ = systemctl(&["disable", "--now", unit.systemd()]);
                    remove(&systemd_unit_path(&home, unit))?;
                }
            }
            if !cfg!(target_os = "macos") {
                let _ = systemctl(&["daemon-reload"]);
            }
            println!(
                "Stithy and its runner no longer start by themselves. Their settings and data stay in {}.",
                paths.data_dir.display()
            );
            Ok(())
        }
    }
}

/// Where the runner on this machine reaches the server.
fn local_url(config: &Config) -> String {
    let mut addr = config.listen;
    if addr.ip().is_unspecified() {
        addr.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    format!("http://{addr}")
}

enum Pairing {
    /// It is paired already; the code file isn't read.
    Paired,
    With(String),
    /// Nobody to pair it with yet.
    Nobody,
}

/// Writes a code that pairs the runner with `user` (by default the only
/// user, or the first admin), unless it is paired already.
async fn pair(store: &Store, home: &Path, code_file: &Path, user: Option<&str>) -> anyhow::Result<Pairing> {
    let settings =
        crate::runner::config::RunnerConfig::load(&crate::runner::config::RunnerConfig::default_path(home), home)?;
    if settings.data_dir(home).join("runner.json").exists() && user.is_none() {
        return Ok(Pairing::Paired);
    }
    let mut people = store.users().list().await?;
    people.retain(|u| !u.service && !u.disabled);
    people.sort_by_key(|u| u.created_at);
    let chosen = match user {
        Some(name) => Some(
            people
                .iter()
                .find(|u| u.username.as_str() == name)
                .with_context(|| format!("no user {name}"))?,
        ),
        None if people.len() == 1 => people.first(),
        None => people.iter().find(|u| u.is_admin),
    };
    let Some(chosen) = chosen else {
        return Ok(Pairing::Nobody);
    };
    let code = crate::http::routes::runners::make_code(store, chosen.id).await?;
    write(code_file, &format!("{}\n", code.code))?;
    Ok(Pairing::With(chosen.username.to_string()))
}

fn uid() -> u32 {
    nix::unistd::getuid().as_raw()
}

fn remove(path: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn write(path: &Path, text: &str) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

fn launchd_plist_path(home: &Path, unit: Unit) -> PathBuf {
    home.join(format!("Library/LaunchAgents/{}.plist", unit.launchd()))
}

fn install_launchd(home: &Path, unit: Unit, exe: &Path, args: &[String], path: &str, log: &Path) -> anyhow::Result<()> {
    let plist = launchd_plist_path(home, unit);
    write(&plist, &launchd_plist(unit.launchd(), exe, args, path, log))?;
    // Again from the start when it was installed before.
    let _ = launchctl(&["bootout", &format!("gui/{}/{}", uid(), unit.launchd())]);
    launchctl(&["bootstrap", &format!("gui/{}", uid()), &plist.to_string_lossy()])
}

/// A launch agent: started at login and again when it stops. The agents'
/// tmux server is its own process group and outlives it.
fn launchd_plist(label: &str, exe: &Path, args: &[String], path: &str, log: &Path) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let arguments: String = std::iter::once(exe.to_string_lossy().into_owned())
        .chain(args.iter().cloned())
        .map(|a| format!("<string>{}</string>", esc(&a)))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>{arguments}</array>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>{path}</string></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>AbandonProcessGroup</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#,
        path = esc(path),
        log = esc(&log.to_string_lossy()),
    )
}

fn launchctl(args: &[&str]) -> anyhow::Result<()> {
    let status = Command::new("launchctl")
        .args(args)
        .status()
        .context("running launchctl")?;
    anyhow::ensure!(status.success(), "launchctl {} failed", args.join(" "));
    Ok(())
}

fn systemd_unit_path(home: &Path, unit: Unit) -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".config"), PathBuf::from);
    config.join("systemd/user").join(unit.systemd())
}

fn install_systemd(home: &Path, unit: Unit, text: &str) -> anyhow::Result<()> {
    write(&systemd_unit_path(home, unit), text)?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", unit.systemd()])?;
    // Again from the start when it ran before: the new binary, the new unit.
    systemctl(&["restart", unit.systemd()])
}

/// A user unit. Only while you are logged in, unless lingering is on
/// (`loginctl enable-linger`). Started again when it stops: the runner
/// until the server answers and it is paired.
fn systemd_unit(description: &str, exe: &Path, args: &[String], path: &str) -> String {
    let quote = |s: &str| {
        format!(
            "\"{}\"",
            s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%")
        )
    };
    let command: Vec<String> = std::iter::once(exe.to_string_lossy().into_owned())
        .chain(args.iter().cloned())
        .map(|a| quote(&a))
        .collect();
    format!(
        "[Unit]\n\
         Description={description}\n\
         Documentation=https://stithy.topp.cc/docs/\n\
         After=network.target\n\
         \n\
         [Service]\n\
         ExecStart={command}\n\
         Environment={path}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         # The tmux server holding the agents must survive restarts.\n\
         KillMode=process\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        command = command.join(" "),
        path = quote(&format!("PATH={path}")),
    )
}

fn systemctl(args: &[&str]) -> anyhow::Result<()> {
    let status = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .status()
        .context("running systemctl --user")?;
    anyhow::ensure!(status.success(), "systemctl --user {} failed", args.join(" "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_quotes_what_it_runs() {
        let unit = systemd_unit(
            "Stithy",
            Path::new("/opt/my apps/stithyd"),
            &["serve".to_owned()],
            "/usr/bin:/home/a/50%",
        );
        assert!(unit.contains("ExecStart=\"/opt/my apps/stithyd\" \"serve\"\n"));
        assert!(unit.contains("Environment=\"PATH=/usr/bin:/home/a/50%%\"\n"));
        assert!(unit.contains("KillMode=process"));
    }

    #[test]
    fn the_plist_escapes_what_it_runs() {
        let plist = launchd_plist(
            LAUNCHD_LABEL,
            Path::new("/Users/a&b/stithyd"),
            &["serve".to_owned()],
            "/opt/homebrew/bin:/usr/bin",
            Path::new("/tmp/l"),
        );
        assert!(plist.contains("<string>/Users/a&amp;b/stithyd</string><string>serve</string>"));
        assert!(plist.contains("<key>AbandonProcessGroup</key><true/>"));
    }
}
