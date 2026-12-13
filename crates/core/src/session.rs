use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ProfileId, ProjectId, SessionId, SubrunId, TaskId, UserId, WorktreeId};

/// Which harness runs an agent: `claude`, `pi`, `omp`, `demo`, or one a
/// plugin brings. What it can do is in its [`crate::HarnessDescriptor`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS)]
#[serde(transparent)]
#[ts(type = "string")]
pub struct HarnessId(std::borrow::Cow<'static, str>);

impl HarnessId {
    /// Claude Code. These name Stithy's harness plugins, for them and for
    /// tests: the daemon names none (it asks the catalog).
    pub const CLAUDE: Self = Self::builtin("claude");
    pub const PI: Self = Self::builtin("pi");
    /// Oh My Pi (`omp`), a pi fork with approvals and its own plan mode.
    pub const OMP: Self = Self::builtin("omp");
    /// Whichever the server prefers ([`crate::HarnessCatalog::preferred`]):
    /// what workflows and agents made by Stithy name, resolved where they
    /// are made into one that runs, and when an agent starts.
    pub const DEFAULT: Self = Self::builtin("default");
    /// Stithy's own scripted agent for the tutorial: free, instant, and only
    /// good for the example project's tasks.
    pub const DEMO: Self = Self::builtin("demo");

    const fn builtin(id: &'static str) -> Self {
        Self(std::borrow::Cow::Borrowed(id))
    }

    /// An id: 1–40 of `a-z`, `0-9`, `-` and `_`, starting with a letter.
    pub fn new(id: &str) -> Result<Self, String> {
        let ok = id.len() <= 40
            && id.starts_with(|c: char| c.is_ascii_lowercase())
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'));
        if ok {
            Ok(Self(std::borrow::Cow::Owned(id.to_owned())))
        } else {
            Err(format!("invalid harness id {id:?}"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HarnessId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for HarnessId {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl<'de> Deserialize<'de> for HarnessId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::new(&id).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    /// Launched, no signal from the harness yet.
    Starting,
    /// The agent is running a turn.
    Working,
    /// The agent needs the user: a permission prompt or question.
    Waiting,
    /// The turn finished; the agent waits for the next prompt.
    Idle,
    /// The process ended. The session can be resumed.
    Exited,
}

/// How a session relates to its parent in the session tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Relation {
    /// A top-level session.
    Root,
    /// Created by forking the parent's conversation.
    Fork,
    /// Started on behalf of the parent agent through Stithy.
    Spawned,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AgentSession {
    pub id: SessionId,
    pub project_id: ProjectId,
    pub worktree_id: WorktreeId,
    /// The task the session works on, if any.
    pub task_id: Option<TaskId>,
    pub harness: HarnessId,
    /// The model it was started with, then the one its transcript last named.
    /// `None` until known (the harness's default).
    pub model: Option<String>,
    /// The profile it was started with.
    pub profile_id: Option<ProfileId>,
    /// The app user it runs for: who started it, or whose agent spawned it.
    pub user_id: Option<UserId>,
    /// The runner it runs on (its id); always set for new sessions (`None`: from before Stithy ran agents only on runners).
    pub run_as: Option<String>,
    /// The harness's own conversation id, once known.
    pub harness_session_id: Option<String>,
    pub parent_id: Option<SessionId>,
    pub relation: Relation,
    pub title: String,
    pub state: SessionState,
    /// Short human-friendly number within the project (`#3`).
    pub number: i64,
    /// tmux session name while running.
    pub terminal: String,
    /// What the agent is doing right now, e.g. "Bash: cargo test".
    pub activity: Option<String>,
    /// Claude Code's permission mode (`manual`, `acceptEdits`, `plan`, `auto`, ...)
    /// as last seen; None until known or for harnesses without modes.
    pub permission_mode: Option<String>,
    /// While a turn runs: when the agent last showed a sign of progress (a
    /// hook, a transcript write), set once it has shown none for a while. It
    /// may be stuck, or running something long and quiet.
    pub quiet_since: Option<i64>,
    /// While a usage limit stops it: when Stithy sends it on (unix seconds),
    /// the limit's reset or a retry.
    pub resume_at: Option<i64>,
    /// The library agent it runs as (see [`crate::library`]).
    pub agent: Option<String>,
    /// Its part in the task's workflow, e.g. `builder` or `reviewer`.
    pub role: Option<String>,
    /// The plugin it develops (its id), in the collection that is its
    /// project (role [`crate::collection::PLUGIN_DEV_ROLE`]).
    pub plugin_id: Option<String>,
    /// It runs in a sandbox (see [`crate::sandbox`]): only its worktree is writable.
    pub sandboxed: bool,
    /// A chat over ACP rather than a terminal.
    #[serde(default)]
    pub chat: bool,
    /// Why not, when it was started without one (none for sessions started
    /// before Stithy had a sandbox).
    pub unsandboxed: Option<crate::sandbox::Unsandboxed>,
    /// Who started it when not a person, as a timeline actor
    /// (`<plugin>:<label>`, e.g. `automations:Nightly`); `None`:
    /// [`Self::user_id`] did.
    pub started_by: Option<String>,
    /// How its agent ended, when Stithy saw it end (see [`exit_wrapper`]).
    pub exit: Option<SessionExit>,
    /// The tokens it used and their cost, as its transcript last showed.
    pub spent: Option<crate::TokenUsage>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// How an agent's process ended: its exit code and the last lines it printed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SessionExit {
    pub code: i64,
    pub output: String,
}

/// What the terminal shows when the agent is gone; [`parse_exit`] looks for it.
const EXIT_LINE: &str = "⏹ The agent exited with code ";

/// How long the terminal stays after the agent, for Stithy to read why it
/// ended; then it closes by itself.
const EXIT_LINGER_SECS: u32 = 600;

/// Lines of the screen kept as an exit's output.
const EXIT_OUTPUT_LINES: usize = 40;

/// `argv` in a shell that, once the agent exits, prints its exit code and
/// keeps the terminal (and so the agent's last output) open for a while.
pub fn exit_wrapper(argv: Vec<String>) -> Vec<String> {
    wrap_exit(argv, EXIT_LINE)
}

/// What a task's terminal shows once its shell exited.
pub const SHELL_EXIT_LINE: &str = "⏹ The shell exited with code ";

/// [`exit_wrapper`] for a task's terminal: once the shell exits, the
/// terminal stays a while with what it showed, for Stithy to keep.
pub fn shell_exit_wrapper(argv: Vec<String>) -> Vec<String> {
    wrap_exit(argv, SHELL_EXIT_LINE)
}

/// Whether a task terminal's screen shows that its shell exited.
pub fn shell_exited(screen: &str) -> bool {
    screen.lines().any(|l| l.trim_end().starts_with(SHELL_EXIT_LINE))
}

fn wrap_exit(argv: Vec<String>, line: &str) -> Vec<String> {
    let script = format!(r#""$@"; code=$?; printf '\n{line}%d\n' "$code"; exec sleep {EXIT_LINGER_SECS}"#);
    let mut wrapped = vec!["sh".to_owned(), "-c".to_owned(), script, "sh".to_owned()];
    wrapped.extend(argv);
    wrapped
}

/// The exit on a terminal's screen, once [`exit_wrapper`] printed it.
pub fn parse_exit(screen: &str) -> Option<SessionExit> {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    let at = lines.iter().rposition(|l| l.starts_with(EXIT_LINE))?;
    let code = lines[at][EXIT_LINE.len()..].trim().parse().ok()?;
    let before = &lines[..at];
    let end = before.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
    let start = end.saturating_sub(EXIT_OUTPUT_LINES);
    Some(SessionExit {
        code,
        output: before[start..end].join("\n"),
    })
}

/// A sub-agent running inside a session's process (e.g. Claude's Task tool).
/// Observed from hooks and transcripts; not separately controllable.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Subrun {
    pub id: SubrunId,
    pub session_id: SessionId,
    /// The harness's id for the sub-agent.
    pub agent_id: String,
    pub agent_type: Option<String>,
    pub description: Option<String>,
    pub state: SessionState,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

macro_rules! str_enum {
    ($ty:ty { $($variant:ident => $s:literal),* $(,)? }) => {
        impl $ty {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),* }
            }
        }
        impl fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
        impl FromStr for $ty {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($s => Ok(Self::$variant),)*
                    other => Err(format!("unknown {}: {other}", stringify!($ty))),
                }
            }
        }
    };
}

str_enum!(SessionState {
    Starting => "starting",
    Working => "working",
    Waiting => "waiting",
    Idle => "idle",
    Exited => "exited",
});
str_enum!(Relation { Root => "root", Fork => "fork", Spawned => "spawned" });

impl SessionState {
    pub fn is_running(self) -> bool {
        self != Self::Exited
    }
}

#[cfg(test)]
mod exit_tests {
    use super::*;

    #[test]
    fn the_wrapper_runs_the_agent_then_reports_its_exit() {
        use std::io::BufRead;
        let wrapped = exit_wrapper(vec!["sh".into(), "-c".into(), "echo boom; exit 3".into()]);
        let mut child = std::process::Command::new(&wrapped[0])
            .args(&wrapped[1..])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // It lingers after the agent: read until the exit line, then stop it.
        let mut screen = String::new();
        for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines() {
            let line = line.unwrap();
            screen.push_str(&line);
            screen.push('\n');
            if line.starts_with(EXIT_LINE) {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            parse_exit(&screen),
            Some(SessionExit {
                code: 3,
                output: "boom".into()
            })
        );
    }

    #[test]
    fn the_exit_is_read_from_the_screen() {
        let screen = "line 1\nError: no API key\n\n⏹ The agent exited with code 1\n\n";
        assert_eq!(
            parse_exit(screen),
            Some(SessionExit {
                code: 1,
                output: "line 1\nError: no API key".into()
            })
        );
        assert_eq!(parse_exit("still working\n> "), None);
        // Only the last lines are kept.
        let long: String = (0..100).map(|i| format!("{i}\n")).collect::<String>() + "⏹ The agent exited with code 0\n";
        let exit = parse_exit(&long).unwrap();
        assert_eq!(exit.output.lines().count(), 40);
        assert!(exit.output.ends_with("99"));
    }
}
