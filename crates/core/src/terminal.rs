use std::io::{Read, Write};
use std::path::Path;

/// A live connection to a terminal, e.g. a web client attached to an agent.
pub trait TerminalAttachment: Send {
    /// The output stream. Can be taken once; reads block.
    fn take_reader(&mut self) -> anyhow::Result<Box<dyn Read + Send>>;
    /// The input stream. Can be taken once.
    fn take_writer(&mut self) -> anyhow::Result<Box<dyn Write + Send>>;
    fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()>;
    /// Detaches; the terminal itself keeps running.
    fn close(&mut self);
}

/// A single key pressed in a terminal, e.g. to answer an agent's prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Enter,
    Escape,
    /// Shift+Tab, e.g. to cycle Claude Code's permission modes.
    BackTab,
    /// The down arrow, e.g. to the next choice of a menu.
    Down,
}

/// Where agent processes live: persistent terminals that both the daemon and
/// SSH users can attach to. Backed by tmux; the trait is the seam for other
/// places agents may run in later.
#[async_trait::async_trait]
pub trait TerminalHost: Send + Sync {
    /// The multiplexer's name, e.g. `tmux`.
    fn kind(&self) -> &'static str;
    /// Writes the multiplexer config the host relies on. Run once by the daemon
    /// before creating terminals; clients that only attach don't need it.
    fn prepare(&self) -> anyhow::Result<()> {
        Ok(())
    }
    /// Whether one Shift+wheel event scrolls the terminal's history by a single
    /// line right now (tmux with Stithy's config, unless the program in it
    /// takes mouse events itself). Otherwise touch scrolling sends plain wheel
    /// events, each scrolling a few lines.
    async fn scrolls_by_line(&self, _name: &str) -> bool {
        false
    }
    /// The installed multiplexer's version; fails when it is missing.
    async fn version(&self) -> anyhow::Result<String>;
    async fn create(&self, name: &str, cwd: &Path, argv: &[String], env: &[(String, String)]) -> anyhow::Result<()>;
    async fn exists(&self, name: &str) -> anyhow::Result<bool>;
    /// Names of all live terminals.
    async fn list(&self) -> anyhow::Result<Vec<String>>;
    /// A human-readable label (e.g. `demo#3 Fix login`) for SSH users listing terminals.
    async fn set_label(&self, _name: &str, _label: &str) -> anyhow::Result<()> {
        Ok(())
    }
    /// Live terminals as (name, label); the label is empty when none was set.
    async fn labels(&self) -> anyhow::Result<Vec<(String, String)>> {
        Ok(self.list().await?.into_iter().map(|n| (n, String::new())).collect())
    }
    async fn kill(&self, name: &str) -> anyhow::Result<()>;
    /// Types text into the terminal, optionally followed by Enter.
    async fn send_text(&self, name: &str, text: &str, submit: bool) -> anyhow::Result<()>;
    /// Presses one key in the terminal.
    async fn send_key(&self, name: &str, key: Key) -> anyhow::Result<()>;
    /// Current screen content as plain text.
    async fn capture(&self, name: &str) -> anyhow::Result<String>;
    /// Everything the terminal still holds, its scrollback and the screen,
    /// as plain text. Only the screen where the multiplexer keeps no history.
    async fn capture_history(&self, name: &str) -> anyhow::Result<String> {
        self.capture(name).await
    }
    fn attach(&self, name: &str, cols: u16, rows: u16) -> anyhow::Result<Box<dyn TerminalAttachment>>;
    /// The command an SSH user runs to attach to the same terminal.
    async fn attach_argv(&self, name: &str) -> anyhow::Result<Vec<String>>;
    /// [`Self::attach_argv`] as a shell command line, for display.
    async fn attach_command(&self, name: &str) -> String {
        match self.attach_argv(name).await {
            Ok(argv) => shell_join(&argv),
            Err(_) => String::new(),
        }
    }
}

/// What Claude Code sets for the commands it runs. When the daemon was
/// started from one (say, a developer's own agent), terminal hosts drop them,
/// or every agent's Claude Code would take itself for a child session and
/// save no transcript, leaving Stithy's chat view empty. Its settings
/// (`CLAUDE_CODE_USE_BEDROCK`, ...) stay.
pub const PARENT_AGENT_ENV: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
];

/// Stithy's variables an agent may still get from the daemon's environment:
/// knobs of the demo agent, not settings of the daemon.
const KEPT_STITHY_ENV: &[&str] = &["STITHY_DEMO_DELAY_MS"];

/// Whether a variable of the daemon's own environment stays out of what it
/// starts for agents (their terminals, their git operations, workflow
/// commands): the daemon's settings (`STITHY_*`: its data folder, database
/// URL, ...), [`PARENT_AGENT_ENV`] and [`DIRENV_STATE`]. What a session
/// needs from Stithy it gets set explicitly.
pub fn not_for_agents(name: &str) -> bool {
    (name.starts_with("STITHY_") && !KEPT_STITHY_ENV.contains(&name))
        || PARENT_AGENT_ENV.contains(&name)
        || DIRENV_STATE.contains(&name)
}

/// What direnv loaded in the shell the daemon was started in: with it, the
/// `direnv exec` that loads a project's environment would first take that
/// shell's away, `PATH` and all. Its settings (`DIRENV_CONFIG`) stay.
const DIRENV_STATE: [&str; 4] = ["DIRENV_DIR", "DIRENV_FILE", "DIRENV_DIFF", "DIRENV_WATCHES"];

/// The variables of the daemon's environment its agents don't get (see
/// [`not_for_agents`]), to remove from a command it starts for them.
pub fn daemon_only_env() -> Vec<std::ffi::OsString> {
    std::env::vars_os()
        .map(|(key, _)| key)
        .filter(|key| key.to_str().is_some_and(not_for_agents))
        .collect()
}

/// Joins argv into a command line a POSIX shell splits back into the same words.
pub fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            let plain = !arg.is_empty()
                && arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c));
            if plain {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{not_for_agents, shell_join};

    #[test]
    fn agents_dont_get_the_daemons_settings() {
        for name in [
            "STITHY_DATABASE_URL",
            "STITHY_DATA_DIR",
            "STITHY_PASSWORD",
            "CLAUDECODE",
            "DIRENV_DIFF",
            "DIRENV_DIR",
        ] {
            assert!(not_for_agents(name), "{name}");
        }
        for name in [
            "PATH",
            "HOME",
            "CLAUDE_CODE_USE_BEDROCK",
            "STITHY_DEMO_DELAY_MS",
            "MY_STITHY_X",
            "DIRENV_CONFIG",
        ] {
            assert!(!not_for_agents(name), "{name}");
        }
    }

    #[test]
    fn joins_shell_words() {
        let argv = ["tmux", "-L", "stithy", "attach", "-t", "a b", "it's"].map(String::from);
        assert_eq!(shell_join(&argv), r"tmux -L stithy attach -t 'a b' 'it'\''s'");
    }
}
