//! Harnesses that speak the Agent Client Protocol: Stithy starts the
//! agent's program, under its holder, and talks to it; there are no hooks,
//! screens or transcripts to read. An adapter only says what the agent is,
//! how to start it and what it needs in the sandbox.

use std::path::PathBuf;

use serde_json::Value;
use stithy_core::{
    AccountIo, AgentSignal, HarnessAdapter, HarnessDescriptor, HarnessId, HarnessInfo, LaunchRequest, LaunchSpec,
    ModelInfo, SandboxPaths,
};

use crate::demo_dir;

/// Stithy's scripted ACP agent (`stithyd acp-demo-agent`), for the tests
/// and for trying a session without a terminal with no account anywhere.
pub struct AcpDemoAdapter;

#[async_trait::async_trait]
impl HarnessAdapter for AcpDemoAdapter {
    fn descriptor(&self) -> &HarnessDescriptor {
        &crate::descriptors::DEMO_ACP
    }

    async fn launch(&self, _io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        LaunchSpec {
            bridge: None,
            argv: vec![request.stithy_exe.clone(), "acp-demo-agent".into()],
            env: Vec::new(),
            harness_session_id: None,
        }
    }

    async fn interpret(&self, _payload: &Value) -> Vec<AgentSignal> {
        Vec::new()
    }

    /// It is part of Stithy: always there, in Stithy's version.
    async fn info(&self, _io: &dyn AccountIo) -> HarnessInfo {
        HarnessInfo {
            harness: self.descriptor().id.clone(),
            installed: true,
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            path: None,
        }
    }

    async fn models(&self, _io: &dyn AccountIo) -> Vec<ModelInfo> {
        [("demo", "Demo"), ("demo-fast", "Demo (fast)")]
            .iter()
            .map(|(id, label)| ModelInfo {
                id: (*id).into(),
                label: (*label).into(),
                group: "Stithy".into(),
            })
            .collect()
    }

    /// It keeps its conversations there, for `session/load`.
    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        let write: Vec<PathBuf> = demo_dir(&io.env().await).map(|d| d.join("acp")).into_iter().collect();
        SandboxPaths {
            make: write.clone(),
            write,
            ..SandboxPaths::default()
        }
    }
}

/// GitHub Copilot CLI, as `copilot --acp --stdio`. It signs in and keeps
/// its conversations in `$COPILOT_HOME` (`~/.copilot`).
pub struct CopilotAdapter;

#[async_trait::async_trait]
impl HarnessAdapter for CopilotAdapter {
    fn descriptor(&self) -> &HarnessDescriptor {
        &crate::descriptors::COPILOT
    }

    async fn launch(&self, _io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        LaunchSpec {
            bridge: None,
            argv: vec![request.program.clone(), "--acp".into(), "--stdio".into()],
            env: Vec::new(),
            harness_session_id: None,
        }
    }

    async fn interpret(&self, _payload: &Value) -> Vec<AgentSignal> {
        Vec::new()
    }

    /// It says which it has once a session started.
    async fn models(&self, _io: &dyn AccountIo) -> Vec<ModelInfo> {
        Vec::new()
    }

    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        let env = io.env().await;
        let place = if env.get("COPILOT_HOME").is_some_and(|v| !v.is_empty()) {
            "$COPILOT_HOME"
        } else {
            "~/.copilot"
        };
        let write: Vec<PathBuf> = stithy_core::fence::expand(place, &env).into_iter().collect();
        SandboxPaths {
            make: write.clone(),
            write,
            ..SandboxPaths::default()
        }
    }
}

/// Copilot's harness id.
pub fn copilot_id() -> HarnessId {
    HarnessId::new("copilot").expect("a valid id")
}

/// The demo ACP harness's id.
pub fn demo_acp_id() -> HarnessId {
    HarnessId::new("demo-acp").expect("a valid id")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_io::{TestIo, block};

    #[test]
    fn launches_stithyd_acp_demo_agent() {
        let mut request = crate::test_io::request(stithy_core::LaunchMode::New { session_id: None }, "stithyd");
        request.stithy_exe = "/opt/stithy/stithyd".into();
        request.prompt = Some("not on the command line".into());
        let spec = crate::test_io::launch(&AcpDemoAdapter, &request);
        assert_eq!(spec.argv, ["/opt/stithy/stithyd", "acp-demo-agent"]);
        assert_eq!(AcpDemoAdapter.descriptor().transport, stithy_core::Transport::Acp);
        let io = TestIo::home("/home/me");
        let paths = block(AcpDemoAdapter.sandbox_paths(&io));
        assert_eq!(paths.write, [PathBuf::from("/home/me/.local/share/stithy/demo/acp")]);

        let mut request =
            crate::test_io::request(stithy_core::LaunchMode::New { session_id: None }, "/usr/bin/copilot");
        request.prompt = Some("not on the command line".into());
        assert_eq!(
            crate::test_io::launch(&CopilotAdapter, &request).argv,
            ["/usr/bin/copilot", "--acp", "--stdio"]
        );
        assert_eq!(
            block(CopilotAdapter.sandbox_paths(&io)).write,
            [PathBuf::from("/home/me/.copilot")]
        );
        assert!(CopilotAdapter.descriptor().caveat.is_some());
    }
}
