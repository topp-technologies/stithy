//! When an agent a step waits for is done with its turn, and how it went:
//! the same for a workflow's step and an automation's.

use stithy_core::{AgentSession, Outcome, SessionState};
use stithy_store::Store;

use crate::services::{ServiceResult, SessionManager};

/// Why a step whose agent exited failed.
pub const EXITED: &str = "the agent exited before its turn ended";

/// How an agent's turn ended for the step waiting on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnEnd {
    /// Done, or failed (it said it couldn't, or exited).
    pub outcome: Outcome,
    /// What it passes on: its last answer, or why it failed in the agent's
    /// own words when it said so.
    pub output: String,
    /// Why it failed, for the run's history.
    pub error: Option<String>,
}

impl TurnEnd {
    fn failed(output: String, error: String) -> Self {
        Self {
            outcome: Outcome::Failed,
            output,
            error: Some(error),
        }
    }
}

/// The turn's end, when the session went from `from` to its state now:
/// none while it works, waits for someone, or hasn't had a turn yet.
pub async fn turn_end(
    sessions: &SessionManager,
    store: &Store,
    session: &AgentSession,
    from: SessionState,
) -> ServiceResult<Option<TurnEnd>> {
    Ok(match (from, session.state) {
        (SessionState::Working, SessionState::Idle) => Some(idle(sessions, session).await?),
        (f, SessionState::Exited) if f != SessionState::Exited => Some(exited(sessions, store, session).await?),
        _ => None,
    })
}

/// The same, from the session as it is now (after a restart, with no
/// transition to go by).
pub async fn turn_end_now(
    sessions: &SessionManager,
    store: &Store,
    session: &AgentSession,
) -> ServiceResult<Option<TurnEnd>> {
    Ok(match session.state {
        // Idle before its first prompt: not done yet.
        SessionState::Idle if !sessions.finished_a_turn(session.id).await? => None,
        SessionState::Idle => Some(idle(sessions, session).await?),
        SessionState::Exited => Some(exited(sessions, store, session).await?),
        _ => None,
    })
}

async fn idle(sessions: &SessionManager, session: &AgentSession) -> ServiceResult<TurnEnd> {
    Ok(match sessions.failure(session.id).await? {
        Some(why) => TurnEnd::failed(why.clone(), format!("the agent couldn't do it: {why}")),
        None => TurnEnd {
            outcome: Outcome::Done,
            output: sessions.last_message(session.id).await?.unwrap_or_default(),
            error: None,
        },
    })
}

async fn exited(sessions: &SessionManager, store: &Store, session: &AgentSession) -> ServiceResult<TurnEnd> {
    // A hold (a budget's) stopped it: that is the reason, not a crash.
    let held = store
        .held_stops()
        .list()
        .await?
        .iter()
        .any(|(s, _, _)| *s == session.id);
    let why = if held {
        match sessions
            .check_usage(session.project_id, session.task_id, session.user_id)
            .await
        {
            Err(e) => format!("paused: {e}"),
            Ok(()) => "paused".to_owned(),
        }
    } else {
        EXITED.to_owned()
    };
    Ok(TurnEnd::failed(why.clone(), why))
}
