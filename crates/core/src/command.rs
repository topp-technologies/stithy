//! A workflow's own commands ("Run a command"): each run of one, as the task
//! shows it while it runs and after.

use serde::Serialize;
use ts_rs::TS;

use crate::{CommandRunId, OutputId, TaskId, TaskTerminalId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CommandRunState {
    Running,
    Succeeded,
    /// It exited with another code than 0, or took too long.
    Failed,
    /// Someone stopped it.
    Stopped,
    /// The daemon stopped while it ran.
    Interrupted,
}

impl CommandRunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "stopped" => Self::Stopped,
            "interrupted" => Self::Interrupted,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CommandRun {
    pub id: CommandRunId,
    pub task_id: TaskId,
    /// The workflow node that started it.
    pub node_id: String,
    /// The name its triggers pick it by, e.g. `tests`.
    pub name: String,
    pub command: String,
    pub state: CommandRunState,
    pub exit_code: Option<i64>,
    /// It ran longer than its step allows.
    pub timed_out: bool,
    /// Its log, saved as one of the task's outputs.
    pub output_id: Option<OutputId>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

/// A terminal someone opened on a task to look at something or run commands
/// by hand: the account's own shell in the task's worktree. What it showed
/// is kept on the task when it ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct TaskTerminal {
    pub id: TaskTerminalId,
    pub task_id: TaskId,
    /// "Terminal 2" is the task's second.
    pub number: i64,
    /// Its name in the multiplexer.
    pub terminal: String,
    /// Where it started.
    pub cwd: String,
    /// It runs in the project's sandbox.
    pub sandboxed: bool,
    /// Who opened it (an actor, e.g. `user:<id>`).
    pub opened_by: String,
    /// Its log, saved as one of the task's outputs when it ended.
    pub output_id: Option<OutputId>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

impl TaskTerminal {
    /// "Terminal 2".
    pub fn title(&self) -> String {
        format!("Terminal {}", self.number)
    }
}
