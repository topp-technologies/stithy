//! ACP agents an admin adds in Settings → Agents: each is a harness
//! of its own, `acp-<slug>`, built here from its entry rather than from a
//! plugin. The admin entering the command is the grant a plugin's
//! `programs` permission is otherwise. Its variables (keys and the like) are
//! each runner's own, in its `runner.toml`: the server never sets them.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use stithy_core::acp_agent::{AcpAgent, AcpAgentInput, slug};
use stithy_core::{
    AccountIo, AgentSignal, HarnessAdapter, HarnessDescriptor, LaunchRequest, LaunchSpec, ModelInfo, SandboxPaths,
    now_unix,
};
use stithy_store::{Store, StoreError};

use super::harnesses::Harnesses;
use super::{ServiceError, ServiceResult};

/// The harness of an ACP agent an admin added.
pub struct ConfiguredAcp {
    agent: AcpAgent,
    descriptor: HarnessDescriptor,
}

#[async_trait::async_trait]
impl HarnessAdapter for ConfiguredAcp {
    fn descriptor(&self) -> &HarnessDescriptor {
        &self.descriptor
    }

    /// The command as the account found it, and its arguments.
    async fn launch(&self, _io: &dyn AccountIo, request: &LaunchRequest) -> LaunchSpec {
        let program = if request.program.is_empty() {
            self.agent.command.clone()
        } else {
            request.program.clone()
        };
        LaunchSpec {
            bridge: None,
            argv: std::iter::once(program)
                .chain(self.agent.args.iter().cloned())
                .collect(),
            env: Vec::new(),
            harness_session_id: None,
        }
    }

    async fn interpret(&self, _payload: &Value) -> Vec<AgentSignal> {
        Vec::new()
    }

    /// The agent says which it has, once a session started ([`stithy_core::LearnedHarness`]).
    async fn models(&self, _io: &dyn AccountIo) -> Vec<ModelInfo> {
        Vec::new()
    }

    /// Its own files, writable in the sandbox, made if missing.
    async fn sandbox_paths(&self, io: &dyn AccountIo) -> SandboxPaths {
        let env = io.env().await;
        let write: Vec<PathBuf> = self
            .agent
            .files
            .iter()
            .filter_map(|f| stithy_core::fence::expand(f, &env))
            .collect();
        SandboxPaths {
            make: write.clone(),
            write,
            ..SandboxPaths::default()
        }
    }
}

#[derive(Clone)]
pub struct AcpAgentService {
    store: Store,
    harnesses: Harnesses,
}

impl AcpAgentService {
    /// Its agents become harnesses now.
    pub async fn start(store: Store, harnesses: Harnesses) -> anyhow::Result<Self> {
        let service = Self { store, harnesses };
        service.reload().await?;
        Ok(service)
    }

    pub async fn list(&self) -> ServiceResult<Vec<AcpAgent>> {
        Ok(self.store.acp_agents().all().await?)
    }

    pub async fn add(&self, input: AcpAgentInput) -> ServiceResult<AcpAgent> {
        let input = input.normalize().map_err(ServiceError::Invalid)?;
        let slug = slug(&input.name).map_err(ServiceError::Invalid)?;
        let id = stithy_core::HarnessId::new(&format!("{}{slug}", stithy_core::acp_agent::PREFIX))
            .map_err(ServiceError::Invalid)?;
        if self.harnesses.get(&id).is_some() {
            return Err(ServiceError::Conflict(format!(
                "{} is already an agent here",
                input.name
            )));
        }
        let agent = made(slug, input);
        match self.store.acp_agents().add(&agent, now_unix()).await {
            Err(StoreError::Conflict) => {
                return Err(ServiceError::Conflict(format!(
                    "{} is already an agent here",
                    agent.name
                )));
            }
            other => other?,
        }
        self.reload().await?;
        Ok(agent)
    }

    pub async fn update(&self, slug: &str, input: AcpAgentInput) -> ServiceResult<AcpAgent> {
        let input = input.normalize().map_err(ServiceError::Invalid)?;
        let agent = made(slug.to_owned(), input);
        if !self.store.acp_agents().update(&agent).await? {
            return Err(ServiceError::NotFound);
        }
        self.reload().await?;
        Ok(agent)
    }

    /// Not while one of its sessions runs.
    pub async fn remove(&self, slug: &str) -> ServiceResult<()> {
        let old = self.store.acp_agents().get(slug).await?.ok_or(ServiceError::NotFound)?;
        let harness = old.harness();
        if self
            .store
            .sessions()
            .list_running()
            .await?
            .iter()
            .any(|s| s.harness == harness)
        {
            return Err(ServiceError::Conflict(format!(
                "{} has sessions running: stop them first",
                old.name
            )));
        }
        self.store.acp_agents().remove(slug).await?;
        self.reload().await?;
        Ok(())
    }

    /// The agents as harnesses, again.
    async fn reload(&self) -> ServiceResult<()> {
        let mut adapters: Vec<Arc<dyn HarnessAdapter>> = Vec::new();
        for agent in self.store.acp_agents().all().await? {
            adapters.push(Arc::new(ConfiguredAcp {
                descriptor: agent.descriptor(),
                agent,
            }));
        }
        self.harnesses.set_configured(adapters);
        Ok(())
    }
}

/// The entry from what an admin entered.
fn made(slug: String, input: AcpAgentInput) -> AcpAgent {
    AcpAgent {
        slug,
        name: input.name,
        command: input.command,
        args: input.args,
        files: input.files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> AcpAgentInput {
        AcpAgentInput {
            name: "Gemini CLI".into(),
            command: "gemini".into(),
            args: vec!["--experimental-acp".into()],
            files: vec!["~/.gemini".into()],
        }
    }

    #[tokio::test]
    async fn an_agent_an_admin_adds_is_a_harness() {
        let store = stithy_store::testing::store().await;
        let harnesses = Harnesses::default();
        let service = AcpAgentService::start(store.clone(), harnesses.clone()).await.unwrap();

        let agent = service.add(input()).await.unwrap();
        assert_eq!(agent.slug, "gemini-cli");
        assert!(matches!(service.add(input()).await, Err(ServiceError::Conflict(_))));

        let id = agent.harness();
        let adapter = harnesses.get(&id).expect("a harness");
        assert_eq!(
            harnesses.catalog().get(&id).unwrap().transport,
            stithy_core::Transport::Acp
        );
        let io = crate::services::sessions::NoAccount;
        let request = LaunchRequest {
            chat: false,
            program: "/usr/bin/gemini".into(),
            stithy_exe: "stithyd".into(),
            asset_dir: PathBuf::new(),
            mode: stithy_core::LaunchMode::New { session_id: None },
            cwd: PathBuf::from("/tmp"),
            prompt: None,
            model: None,
            hook_command: Vec::new(),
            mcp_command: None,
            system_prompt: None,
            profile: None,
            attachments_dir: None,
            permission_mode: None,
            kit: Default::default(),
        };
        let spec = adapter.launch(&io, &request).await;
        assert_eq!(spec.argv, ["/usr/bin/gemini", "--experimental-acp"]);
        // Its variables are the runner's to set.
        assert!(spec.env.is_empty());

        let mut changed = input();
        changed.args.clear();
        service.update("gemini-cli", changed).await.unwrap();
        let spec = harnesses.get(&id).unwrap().launch(&io, &request).await;
        assert_eq!(spec.argv, ["/usr/bin/gemini"]);

        service.remove("gemini-cli").await.unwrap();
        assert!(harnesses.get(&id).is_none());
    }
}
