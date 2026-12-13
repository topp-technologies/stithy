//! The assistant's tools: on a board the project's tasks, agents and
//! workflows, on a task that task and its agents.

pub(super) mod board;
mod plugin_dev;
mod task;

use serde_json::Value;
use stithy_core::AgentSession;

use super::{AgentTools, ToolSpec, ask_user_spec};
use crate::services::ServiceResult;

/// The tools of an assistant's conversation: a task's, or a board's.
pub(super) fn specs(session: &AgentSession, asks_natively: bool) -> Vec<ToolSpec> {
    if session.task_id.is_none() {
        let mut specs = board::specs();
        specs.extend(plugin_dev::specs());
        return specs;
    }
    let mut specs = task::specs();
    // Agents with their own question tool use it; Stithy takes it over.
    if !asks_natively {
        specs.push(ask_user_spec());
    }
    specs
}

impl AgentTools {
    pub(super) async fn assistant_tool(
        &self,
        caller: &AgentSession,
        name: &str,
        args: &Value,
    ) -> ServiceResult<String> {
        if caller.task_id.is_none() && plugin_dev::NAMES.contains(&name) {
            return self.plugin_dev(caller, name, args).await;
        }
        if caller.task_id.is_none() {
            return self.board(caller, name, args).await;
        }
        self.on_task(caller, name, args).await
    }
}
