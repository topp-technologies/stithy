//! A runner's own settings (`~/.config/stithy/runner.toml`): what its
//! person lets the server do on their machine. The server can't
//! change them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use stithy_core::fence::FilePlace;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RunnerConfig {
    /// Folders whose repositories agents may work from: a repository there
    /// whose remote is a project's is used for it (worktrees beside, in the
    /// runner's data folder). Empty: only clones the runner makes.
    pub folders: Vec<PathBuf>,
    /// A project's remote and the repository of yours to use for it, where
    /// the folders don't find it: `"git@host:team/app.git" = "~/src/app"`.
    pub repos: BTreeMap<String, PathBuf>,
    /// Runs the workflow and automation commands its person wrote.
    pub commands: bool,
    /// Starts agents only in the sandbox (bubblewrap).
    pub sandbox: bool,
    /// The harness programs it starts, each as found on PATH (and in
    /// `~/.local/bin`, `~/bin` and the Nix profile). Stithy builds the
    /// agents' command lines; the runner starts nothing else. By default
    /// those of Stithy's own harness plugins (their manifests' `programs`,
    /// built in); another harness's are added here.
    pub harness_programs: Vec<String>,
    /// The harnesses' places Stithy may read (their conversations,
    /// sub-agents' notes, settings), each with the files it may read there
    /// or all of them: `~/.claude`, `$CLAUDE_CONFIG_DIR`, `{ place =
    /// "~/.claude", files = ["*.jsonl", "settings.json"] }`. By default
    /// the places of Stithy's own harness plugins (their manifests' `files`).
    pub harness_files: Vec<FilePlace>,
    /// Where it keeps its checkouts and state; by default
    /// `$XDG_DATA_HOME/stithy-runner`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<PathBuf>,
    /// The shell of terminals opened on tasks; by default the account's
    /// login shell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    /// Variables for a harness program, by its name or path, set whenever
    /// it starts here: an agent's keys and the like, which never pass
    /// through the server. `[env.gemini]` with `GEMINI_API_KEY = "…"`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, BTreeMap<String, String>>,
}

/// What Stithy's own harness plugins start and read (`build.rs`).
mod defaults {
    include!(concat!(env!("OUT_DIR"), "/harness_defaults.rs"));
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            repos: BTreeMap::new(),
            commands: true,
            sandbox: false,
            harness_programs: defaults::HARNESS_PROGRAMS.iter().map(|&p| p.to_owned()).collect(),
            // Their conversations (.jsonl), sub-agents' notes (.meta.json)
            // and settings.
            harness_files: defaults::HARNESS_FILES
                .iter()
                .map(|&place| FilePlace::Matching {
                    place: place.into(),
                    files: ["*.jsonl", "*.meta.json", "settings.json"].map(String::from).to_vec(),
                })
                .collect(),
            data_dir: None,
            shell: None,
            env: BTreeMap::new(),
        }
    }
}

/// `~/x` as a path in `home`.
fn expand(path: &Path, home: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path.to_owned(),
    }
}

impl RunnerConfig {
    /// The default file: `$XDG_CONFIG_HOME/stithy/runner.toml`.
    pub fn default_path(home: &Path) -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
            .join("stithy/runner.toml")
    }

    /// Reads the file; the defaults when it is missing. Paths with `~` are
    /// made the home's.
    pub fn load(path: &Path, home: &Path) -> anyhow::Result<Self> {
        let mut config: Self = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("invalid {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(anyhow::Error::new(e).context(format!("reading {}", path.display()))),
        };
        for place in &config.harness_files {
            stithy_core::fence::check_place(place.place()).map_err(|e| anyhow::anyhow!("harness_files: {e}"))?;
            if let FilePlace::Matching { files, .. } = place
                && files.iter().any(|f| f.is_empty() || f.contains('/'))
            {
                anyhow::bail!("harness_files: the files of {} are names, like *.jsonl", place.place());
            }
        }
        config.folders = config.folders.iter().map(|p| expand(p, home)).collect();
        for repo in config.repos.values_mut() {
            *repo = expand(repo, home);
        }
        config.data_dir = config.data_dir.as_deref().map(|p| expand(p, home));
        Ok(config)
    }

    pub fn data_dir(&self, home: &Path) -> PathBuf {
        self.data_dir.clone().unwrap_or_else(|| {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".local/share"))
                .join("stithy-runner")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runners_settings() {
        let dir = tempfile::tempdir().unwrap();
        let home = Path::new("/home/c");
        let missing = RunnerConfig::load(&dir.path().join("none.toml"), home).unwrap();
        assert!(missing.commands && !missing.sandbox && missing.folders.is_empty());
        let file = dir.path().join("runner.toml");
        std::fs::write(
            &file,
            "folders = [\"~/src\"]\ncommands = false\nsandbox = true\n[repos]\n\"git@h:t/a.git\" = \"~/a\"\n",
        )
        .unwrap();
        let config = RunnerConfig::load(&file, home).unwrap();
        assert_eq!(config.folders, vec![PathBuf::from("/home/c/src")]);
        assert_eq!(config.repos["git@h:t/a.git"], PathBuf::from("/home/c/a"));
        assert!(!config.commands && config.sandbox);
        std::fs::write(&file, "umask = \"0002\"\n").unwrap();
        assert!(RunnerConfig::load(&file, home).is_err(), "unknown settings are refused");
    }
}
