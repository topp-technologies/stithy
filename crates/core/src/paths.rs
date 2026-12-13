//! Where things are in an account, from its variables ([`AccountEnv`]): the
//! same for the daemon, its runners and the harness plugins, which see the
//! account only through them.

use std::path::{Path, PathBuf};

use crate::AccountEnv;

/// The account's home directory.
pub fn home(env: &AccountEnv) -> Option<PathBuf> {
    env.get("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

/// An absolute path the variable `name` holds.
pub fn path_var(env: &AccountEnv, name: &str) -> Option<PathBuf> {
    env.get(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Where the account keeps files sent to its agents along with prompts, one
/// directory per session: `$XDG_DATA_HOME/stithy/attachments`, by default
/// `~/.local/share/stithy/attachments`.
pub fn attachments_root(env: &AccountEnv) -> Option<PathBuf> {
    data_root(env).map(|dir| dir.join("attachments"))
}

/// Where the account keeps what its sessions are started with (the sandbox's
/// arguments), one directory per session: `$XDG_DATA_HOME/stithy/kits`.
pub fn kits_root(env: &AccountEnv) -> Option<PathBuf> {
    data_root(env).map(|dir| dir.join("kits"))
}

/// Where the account keeps the tutorial's example projects:
/// `$XDG_DATA_HOME/stithy/tutorial`, by default `~/.local/share/stithy/tutorial`.
pub fn tutorial_root(env: &AccountEnv) -> Option<PathBuf> {
    data_root(env).map(|dir| dir.join("tutorial"))
}

/// Where the account keeps plugin collections:
/// `$XDG_DATA_HOME/stithy/plugin-collections`.
pub fn plugin_collections_root(env: &AccountEnv) -> Option<PathBuf> {
    data_root(env).map(|dir| dir.join("plugin-collections"))
}

/// Where the account keeps what sandboxed agents keep in `/tmp` from one
/// session to the next (see [`SandboxPaths::kept_tmp`]):
/// `$XDG_CACHE_HOME/stithy/sandbox-tmp`, by default `~/.cache/stithy/sandbox-tmp`.
///
/// [`SandboxPaths::kept_tmp`]: crate::SandboxPaths::kept_tmp
pub fn sandbox_tmp_root(env: &AccountEnv) -> Option<PathBuf> {
    xdg_root(env, "XDG_CACHE_HOME", ".cache").map(|dir| dir.join("sandbox-tmp"))
}

pub fn data_root(env: &AccountEnv) -> Option<PathBuf> {
    xdg_root(env, "XDG_DATA_HOME", ".local/share")
}

/// `$<var>/stithy`, by default `~/<fallback>/stithy`.
fn xdg_root(env: &AccountEnv, var: &str, fallback: &str) -> Option<PathBuf> {
    path_var(env, var)
        .or_else(|| home(env).map(|h| h.join(fallback)))
        .map(|dir| dir.join("stithy"))
}

/// Image types that harnesses take as image attachments.
pub fn is_image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// The model the demo harness reports.
pub const DEMO_MODEL: &str = "demo";

/// Where the demo harness keeps its conversations: `$XDG_DATA_HOME/stithy/demo`.
pub fn demo_dir(env: &AccountEnv) -> Option<PathBuf> {
    data_root(env).map(|dir| dir.join("demo"))
}

/// The transcript of a demo session working in `cwd`, where Claude Code would keep it.
pub fn demo_transcript(env: &AccountEnv, cwd: &Path, session_id: &str) -> Option<PathBuf> {
    Some(
        demo_dir(env)?
            .join("projects")
            .join(claude_project_dir_name(cwd))
            .join(format!("{session_id}.jsonl")),
    )
}

/// Claude Code's directory name for a working directory.
pub fn claude_project_dir_name(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}
