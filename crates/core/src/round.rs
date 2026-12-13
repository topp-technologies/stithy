//! Review rounds: each time a reviewer agent hands a task's work back (or
//! approves it), recorded with its written review and line comments.

use serde::Serialize;
use ts_rs::TS;

use crate::{RoundId, SessionId, TaskId, Verdict};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct TaskRound {
    pub id: RoundId,
    pub task_id: TaskId,
    /// Which loop it belongs to (a workflow can have several), e.g. `review`.
    #[serde(rename = "loop")]
    pub loop_name: String,
    /// Rounds count up within a series; a series ends with an approval or a
    /// handover at the limit, and the next round starts a new one.
    pub series: i64,
    pub number: i64,
    pub verdict: Verdict,
    /// The reviewer's written review (Markdown).
    pub review: String,
    pub reviewer_session_id: Option<SessionId>,
    pub builder_session_id: Option<SessionId>,
    /// The `summary` document's version the builder had written by then.
    pub summary_version: Option<i64>,
    /// The workflow's round limit when it was recorded.
    pub limit: Option<i64>,
    /// The limit was reached: the task went to a person instead of back to the builder.
    pub handed_over: bool,
    /// When the reviewer started.
    pub started_at: i64,
    pub ended_at: i64,
}

impl TaskRound {
    /// Whether the next round starts a new series.
    pub fn ends_series(&self) -> bool {
        self.verdict == Verdict::Approved || self.handed_over
    }
}
