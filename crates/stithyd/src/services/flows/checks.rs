//! A branch's CI, as the project's forge reports it, and what a remote has:
//! for the CI passed gate, and for plugins (`repository.checks`,
//! `remote-head`, `remote-tags`).

use std::time::Duration;

use stithy_core::{Checks, Project};

use crate::services::ImportService;

/// The branch's head on `origin` and its checks, pending ones too; none
/// without such a branch or without a forge.
pub async fn head_checks(
    imports: &ImportService,
    project: &Project,
    branch: &str,
) -> anyhow::Result<Option<(String, Checks)>> {
    let Some(head) = remote_head(&project.path, "origin", branch).await? else {
        return Ok(None);
    };
    let Some((source, creds)) = imports.forge_for_project(project).await? else {
        return Ok(None);
    };
    let found = imports.importer(&source).commit_checks(&source, &creds, &head).await?;
    Ok(found.map(|c| (head, c)))
}

/// The commit `branch` points at on `remote`, as `git ls-remote` tells;
/// `None` when there is no such branch.
pub async fn remote_head(dir: &std::path::Path, remote: &str, branch: &str) -> anyhow::Result<Option<String>> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.current_dir(dir)
        .args(["ls-remote", "--", remote, &format!("refs/heads/{branch}")])
        // Never wait for a password nobody will type.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output()).await??;
    anyhow::ensure!(
        out.status.success(),
        "git ls-remote: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.split_whitespace().next().map(str::to_owned)))
}

/// The remote's tags with their commits (the peeled one of an annotated tag).
pub async fn remote_tags(dir: &std::path::Path, remote: &str) -> anyhow::Result<Vec<(String, String)>> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.current_dir(dir)
        .args(["ls-remote", "--tags", "--", remote])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output()).await??;
    anyhow::ensure!(
        out.status.success(),
        "git ls-remote: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let mut tags: Vec<(String, String)> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some((commit, name)) = line.split_once('\t') else {
            continue;
        };
        let Some(name) = name.strip_prefix("refs/tags/") else {
            continue;
        };
        match name.strip_suffix("^{}") {
            // An annotated tag: its commit rather than the tag object.
            Some(name) => match tags.iter_mut().find(|(n, _)| n == name) {
                Some(entry) => entry.1 = commit.to_owned(),
                None => tags.push((name.to_owned(), commit.to_owned())),
            },
            None if !tags.iter().any(|(n, _)| n == name) => tags.push((name.to_owned(), commit.to_owned())),
            None => {}
        }
    }
    tags.sort();
    Ok(tags)
}
