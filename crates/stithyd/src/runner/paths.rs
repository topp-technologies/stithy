//! Finding things as the daemon's own account: its variables, its programs.

use std::path::{Path, PathBuf};

use stithy_core::AccountEnv;

/// The process's own variables an adapter would see ([`stithy_core::shared_env_var`]):
/// for code that runs as the account itself (the runner, the demo agent).
pub fn process_env() -> AccountEnv {
    std::env::vars()
        .filter(|(name, _)| stithy_core::shared_env_var(name))
        .collect()
}

/// Finds `program` on `path` (a PATH value), then in `extra_dirs`.
pub fn find_program(program: &str, path: &str, extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
        return (path.is_absolute() && is_executable(&path)).then_some(path);
    }
    std::env::split_paths(path)
        .chain(extra_dirs.iter().cloned())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
