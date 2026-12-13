//! `stithyd hook`: relays a harness hook payload (stdin) to the daemon.
//!
//! The terminal environment of each session carries `STITHY_HOOK_URL` and
//! `STITHY_HOOK_TOKEN`. This runs on every hook event, so it uses short
//! timeouts and never prints or fails.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::local_http;

const MAX_PAYLOAD: u64 = 1024 * 1024;

pub fn forward_stdin() {
    let (Ok(url), Ok(token)) = (std::env::var("STITHY_HOOK_URL"), std::env::var("STITHY_HOOK_TOKEN")) else {
        return;
    };
    let mut body = Vec::new();
    if std::io::stdin().take(MAX_PAYLOAD).read_to_end(&mut body).is_err() {
        return;
    }
    // Waiting for the response keeps state transitions in order. The daemon
    // may answer the hook with the harness's reply (a read-only agent refused,
    // questions it took over), which the harness reads from stdout.
    match local_http::request("POST", &url, &token, Some(&body), Duration::from_secs(3)) {
        Ok(res) if res.status == 200 && serde_json::from_slice::<serde_json::Value>(&res.body).is_ok() => {
            let _ = std::io::stdout().write_all(&res.body);
            println!();
        }
        // A person's runner that is away (restarting) or not connected to
        // Stithy: kept, and sent once it is.
        Ok(res) if res.status == 502 || res.status == 503 => spool(&token, &body),
        Err(_) => spool(&token, &body),
        Ok(_) => {}
    }
}

/// Where a person's runner keeps hooks it couldn't pass on (`STITHY_HOOK_SPOOL`).
pub const SPOOL_ENV: &str = "STITHY_HOOK_SPOOL";

/// One hook kept for later: what the runner sends when it can.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Spooled {
    pub token: String,
    pub body: String,
}

/// Keeps a hook in the runner's spool, one line per hook, in order. Hooks
/// that ask before a tool runs are left out: by then they were answered.
fn spool(token: &str, body: &[u8]) {
    let (Ok(dir), Ok(session)) = (std::env::var(SPOOL_ENV), std::env::var("STITHY_SESSION_ID")) else {
        return;
    };
    let Ok(text) = std::str::from_utf8(body) else { return };
    let event = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("hook_event_name").and_then(|e| e.as_str()).map(str::to_owned));
    if matches!(event.as_deref(), Some("PreToolUse" | "PermissionRequest")) {
        return;
    }
    let Ok(line) = serde_json::to_string(&Spooled {
        token: token.to_owned(),
        body: text.to_owned(),
    }) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::path::Path::new(&dir).join(format!("{session}.jsonl")))
    {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

/// Claude Code's status line: forwards its input (context use, plan limits)
/// as a `StatusLine` event, then prints the status line the user set up
/// (`STITHY_STATUSLINE_COMMAND`), given the same input.
pub fn status_line() {
    let mut body = Vec::new();
    if std::io::stdin().take(MAX_PAYLOAD).read_to_end(&mut body).is_err() {
        return;
    }
    if let (Ok(url), Ok(token)) = (std::env::var("STITHY_HOOK_URL"), std::env::var("STITHY_HOOK_TOKEN"))
        && let Ok(serde_json::Value::Object(mut event)) = serde_json::from_slice(&body)
    {
        event.insert("hook_event_name".into(), "StatusLine".into());
        if let Ok(event) = serde_json::to_vec(&event) {
            // Claude Code waits for the status line; keep it short.
            let _ = local_http::request("POST", &url, &token, Some(&event), Duration::from_secs(1));
        }
    }
    let Ok(command) = std::env::var("STITHY_STATUSLINE_COMMAND") else {
        return;
    };
    let Ok(mut child) = Command::new("sh")
        .args(["-c", &command])
        .env_remove("STITHY_STATUSLINE_COMMAND")
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&body);
    }
    let _ = child.wait();
}
