//! Stithy's demo agent (`stithyd demo-agent`): a scripted stand-in for Claude
//! Code for the tutorial. It takes Claude's command line, reports the same
//! hooks and keeps a transcript in Claude's format, so everything but launching
//! it and finding its transcripts is Claude's adapter.

use std::path::{Path, PathBuf};

use serde_json::Value;
use stithy_core::{
    AccountIo, AgentSignal, ChatImage, ChatItem, HarnessAdapter, HarnessDescriptor, HarnessId, HarnessInfo, ImageData,
    LaunchRequest, LaunchSpec, ModelInfo, SandboxPaths,
};

use crate::ClaudeAdapter;

/// The demo agent's one model.
pub use stithy_core::paths::DEMO_MODEL;

/// Runs `stithyd demo-agent` with Claude Code's command line.
pub struct DemoAdapter {
    claude: ClaudeAdapter,
}

impl DemoAdapter {
    pub fn new() -> Self {
        Self { claude: ClaudeAdapter }
    }
}

impl Default for DemoAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the demo agent keeps its transcripts, laid out like Claude's
pub use stithy_core::paths::{demo_dir, demo_transcript};

#[async_trait::async_trait]
impl HarnessAdapter for DemoAdapter {
    fn descriptor(&self) -> &HarnessDescriptor {
        &crate::descriptors::DEMO
    }

    async fn launch(&self, io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        let request = LaunchRequest {
            program: request.stithy_exe.clone(),
            ..request.clone()
        };
        let mut spec = self.claude.launch(io, &request).await;
        spec.argv.insert(1, "demo-agent".into());
        spec
    }

    async fn interpret(&self, payload: &Value) -> Vec<AgentSignal> {
        self.claude.interpret(payload).await
    }

    /// As a chat it speaks Claude's stream-json: Claude's translator.
    fn chat_bridge(&self, config: &str) -> Result<Box<dyn stithy_core::bridge::ChatBridge>, String> {
        self.claude.chat_bridge(config)
    }

    /// It is part of Stithy: always there, in Stithy's version.
    async fn info(&self, _io: &dyn AccountIo) -> HarnessInfo {
        HarnessInfo {
            harness: HarnessId::DEMO,
            installed: true,
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            path: None,
        }
    }

    async fn models(&self, _io: &dyn AccountIo) -> Vec<ModelInfo> {
        vec![ModelInfo {
            id: DEMO_MODEL.into(),
            label: "Demo".into(),
            group: "Stithy".into(),
        }]
    }

    /// Writes its transcripts there; the folder has to exist to be opened in the sandbox.
    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        let write: Vec<PathBuf> = demo_dir(&io.env().await).into_iter().collect();
        SandboxPaths {
            make: write.clone(),
            write,
            ..SandboxPaths::default()
        }
    }

    async fn permission_mode_on_screen(&self, screen: &str) -> Option<String> {
        self.claude.permission_mode_on_screen(screen).await
    }

    async fn default_transcript(&self, io: &dyn AccountIo, cwd: &Path, harness_session_id: &str) -> Option<PathBuf> {
        demo_transcript(&io.env().await, cwd, harness_session_id)
    }

    async fn parse_transcript(&self, content: &str) -> Vec<ChatItem> {
        self.claude.parse_transcript(content).await
    }

    async fn transcript_image(&self, content: &str, image: &ChatImage) -> Option<ImageData> {
        self.claude.transcript_image(content, image).await
    }

    async fn transcript_model(&self, content: &str) -> Option<String> {
        self.claude.transcript_model(content).await
    }

    async fn hook_reply(&self, hook: &stithy_core::HookContext) -> Option<Value> {
        self.claude.hook_reply(hook).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_io::{TestIo, block};

    #[test]
    fn launches_stithyd_demo_agent() {
        let adapter = DemoAdapter::new();
        let mut request = crate::test_io::request(
            stithy_core::LaunchMode::New {
                session_id: Some("s1".into()),
            },
            "claude",
        );
        request.stithy_exe = "/opt/stithy/stithyd".into();
        request.cwd = PathBuf::from("/srv/app");
        request.prompt = Some("hello".into());
        let spec = crate::test_io::launch(&adapter, &request);
        assert_eq!(
            &spec.argv[..4],
            ["/opt/stithy/stithyd", "demo-agent", "--session-id", "s1"]
        );
        assert_eq!(spec.argv.last().map(String::as_str), Some("hello"));
        let io = TestIo::home("/home/me");
        assert!(block(adapter.info(&io)).installed);
        let transcript = block(adapter.default_transcript(&io, Path::new("/srv/app"), "s1")).unwrap();
        assert_eq!(
            transcript,
            Path::new("/home/me/.local/share/stithy/demo/projects/-srv-app/s1.jsonl")
        );
    }
}
