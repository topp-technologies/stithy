//! A harness's translation between Stithy's chat (the Agent Client
//! Protocol) and its agent's own protocol, run by `stithyd
//! acp-bridge` between the session's holder and the agent. Harness plugins
//! export it (`stithy:plugin/bridge`); it is pure: no account, no files.

/// Lines for either side, in order; each one JSON message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub to_agent: Vec<String>,
    pub to_client: Vec<String>,
}

impl Said {
    pub fn to_agent(line: impl Into<String>) -> Self {
        Self {
            to_agent: vec![line.into()],
            to_client: Vec::new(),
        }
    }

    pub fn to_client(line: impl Into<String>) -> Self {
        Self {
            to_agent: Vec::new(),
            to_client: vec![line.into()],
        }
    }

    /// Both, `self`'s first.
    pub fn and(mut self, other: Self) -> Self {
        self.to_agent.extend(other.to_agent);
        self.to_client.extend(other.to_client);
        self
    }
}

/// One session's translator; it keeps what it needs between lines.
pub trait ChatBridge: Send {
    /// A line from Stithy (ACP).
    fn client_said(&mut self, line: &str) -> Said;
    /// A line from the agent.
    fn agent_said(&mut self, line: &str) -> Said;
}
