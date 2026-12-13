//! An account for the adapters' tests: the files are real, the variables
//! and programs are the test's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use stithy_core::{
    AccountEnv, AccountIo, HarnessAdapter, LaunchRequest, LaunchSpec, ProgramOutput, ProgramRun, RunnerResult,
};

#[derive(Default)]
pub struct TestIo {
    pub env: AccountEnv,
    /// Programs on PATH, by name, and what they print.
    pub programs: BTreeMap<String, String>,
}

impl TestIo {
    pub fn home(home: &str) -> Self {
        Self {
            env: [("HOME".to_owned(), home.to_owned())].into(),
            ..Self::default()
        }
    }

    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.env.insert(name.to_owned(), value.to_owned());
        self
    }
}

#[async_trait::async_trait]
impl AccountIo for TestIo {
    async fn env(&self) -> AccountEnv {
        self.env.clone()
    }

    async fn find_program(&self, name: &str) -> Option<PathBuf> {
        self.programs.contains_key(name).then(|| Path::new("/bin").join(name))
    }

    async fn run_program(&self, run: &ProgramRun) -> RunnerResult<ProgramOutput> {
        let name = run.program.file_name().map(|n| n.to_string_lossy().into_owned());
        Ok(match name.and_then(|n| self.programs.get(&n)) {
            Some(out) => ProgramOutput {
                code: Some(0),
                stdout: out.clone(),
            },
            None => ProgramOutput::default(),
        })
    }

    async fn read_file(&self, path: &Path, max_bytes: u64) -> RunnerResult<Option<String>> {
        let too_big = std::fs::metadata(path).is_ok_and(|m| m.len() > max_bytes);
        Ok((!too_big).then(|| std::fs::read_to_string(path).ok()).flatten())
    }

    async fn list_dir(&self, path: &Path) -> RunnerResult<Vec<String>> {
        let mut names: Vec<String> = std::fs::read_dir(path)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        Ok(names)
    }
}

/// Runs an async adapter call to its end.
pub fn block<T>(f: impl std::future::Future<Output = T>) -> T {
    futures::executor::block_on(f)
}

/// The adapter's command line for `request`, in an account with home `/home/me`.
pub fn launch(adapter: &dyn HarnessAdapter, request: &LaunchRequest) -> LaunchSpec {
    block(adapter.launch(&TestIo::home("/home/me"), request))
}

/// A request with the parts every test needs.
pub fn request(mode: stithy_core::LaunchMode, program: &str) -> LaunchRequest {
    LaunchRequest {
        chat: false,
        program: program.to_owned(),
        stithy_exe: "/usr/bin/stithyd".into(),
        asset_dir: PathBuf::from("/data/assets"),
        mode,
        cwd: PathBuf::from("/tmp"),
        prompt: None,
        model: None,
        hook_command: vec!["/usr/bin/stithyd".into(), "hook".into()],
        mcp_command: None,
        system_prompt: None,
        profile: None,
        attachments_dir: None,
        permission_mode: None,
        kit: Default::default(),
    }
}

/// Runs a future to its end, for tests of the adapters' async methods that wait on nothing.
pub trait Now: std::future::Future + Sized {
    fn now(self) -> Self::Output {
        futures::executor::block_on(self)
    }
}

impl<F: std::future::Future> Now for F {}
