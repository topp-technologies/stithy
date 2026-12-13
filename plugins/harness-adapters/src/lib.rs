//! Harness adapters: how to launch each coding agent and how to read the events
//! its instrumentation reports.

mod acp;
mod claude;
mod claude_chat;
mod demo;
pub mod descriptors;
mod omp;
mod pi;
mod pi_chat;
#[cfg(test)]
mod test_io;
mod transcript;
mod usage;

pub use acp::{AcpDemoAdapter, CopilotAdapter, copilot_id, demo_acp_id};
pub use claude::{ClaudeAdapter, WRITE_TOOLS as CLAUDE_WRITE_TOOLS};
pub use demo::{DEMO_MODEL, DemoAdapter, demo_dir, demo_transcript};
pub use omp::{OMP_AGENT_DIR_ENV, OMP_EXTENSION_SOURCE, OmpAdapter};
pub use pi::{PI_EXTENSION_SOURCE, PiAdapter};

pub use stithy_core::paths::{
    attachments_root, data_root, home, is_image_name, kits_root, path_var, sandbox_tmp_root, tutorial_root,
};
pub use stithy_core::prices;

/// Shortens a string for one-line display.
pub(crate) fn clip(s: &str, max: usize) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    if line.chars().count() <= max {
        line.to_owned()
    } else {
        format!("{}…", line.chars().take(max - 1).collect::<String>())
    }
}

/// What a session that a usage limit stopped shows.
pub const LIMIT_ACTIVITY: &str = "Usage limit reached";

/// The signals of a pi or omp turn's end (`agent_settled`, `agent_end`):
/// its last message, then idle, or waiting when it ended badly.
pub(crate) fn pi_turn_end(payload: &serde_json::Value) -> Vec<stithy_core::AgentSignal> {
    use stithy_core::{AgentSignal, SessionState};
    let field = |key: &str| payload.get(key).and_then(serde_json::Value::as_str);
    let mut signals = Vec::new();
    if let Some(text) = field("last_message").filter(|t| !t.trim().is_empty()) {
        signals.push(AgentSignal::LastMessage { text: text.to_owned() });
    }
    let waiting = |activity: String| AgentSignal::State {
        state: SessionState::Waiting,
        activity: Some(activity),
    };
    // A turn that ended badly needs the user, as a question would.
    match field("stop_reason") {
        Some("length") => signals.push(waiting("Cut off at the model's output limit".into())),
        Some("error") => {
            let message = field("error_message").unwrap_or("");
            match limit_reset(message, now_unix()) {
                Some(resets_at) => {
                    signals.push(waiting(LIMIT_ACTIVITY.into()));
                    signals.push(AgentSignal::LimitReached { resets_at });
                }
                None if message.is_empty() => signals.push(waiting("The model call failed".into())),
                None => signals.push(waiting(format!("The model call failed: {}", clip(message, 80)))),
            }
        }
        _ => signals.push(AgentSignal::State {
            state: SessionState::Idle,
            activity: None,
        }),
    }
    signals
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Whether a failed model call's error is a usage or rate limit: `None`
/// when it isn't; otherwise when the limit resets (unix seconds), if the
/// error says (`X-RateLimit-Reset`, in seconds or milliseconds, or
/// `Retry-After`, in seconds from `now`).
pub(crate) fn limit_reset(message: &str, now: i64) -> Option<Option<i64>> {
    let lower = message.to_lowercase();
    let is_limit = lower.starts_with("429")
        || lower.contains("\"code\":429")
        || lower.contains(" 429 ")
        || [
            "rate limit",
            "rate_limit",
            "ratelimit",
            "usage limit",
            "too many requests",
            "quota",
        ]
        .iter()
        .any(|p| lower.contains(p));
    if !is_limit {
        return None;
    }
    // The number after a header's name, as JSON (`"x-ratelimit-reset":"17…"`) or text.
    let number_after = |name: &str| {
        let rest = &lower[lower.find(name)? + name.len()..];
        let rest = rest.trim_start_matches(|c: char| c == '"' || c == ':' || c == '=' || c.is_whitespace());
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<i64>().ok()
    };
    let reset = number_after("x-ratelimit-reset")
        .map(|n| match n {
            n if n > 100_000_000_000 => n / 1000,
            // Some send the seconds left rather than a time.
            n if n < 1_000_000_000 => now + n,
            n => n,
        })
        .or_else(|| number_after("retry-after").map(|n| now + n))
        .filter(|&at| at > now);
    Some(reset)
}

/// Quotes argv for a POSIX shell (Claude runs hook commands through one).
pub(crate) fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/-_.=:,+@".contains(c))
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_join_quotes() {
        let argv = [
            "/bin/stithyd".to_owned(),
            "hook".into(),
            "it's here".into(),
            String::new(),
        ];
        assert_eq!(shell_join(&argv), r"/bin/stithyd hook 'it'\''s here' ''");
    }

    #[test]
    fn limit_errors_and_their_reset() {
        let now = 1_794_930_000;
        // OpenRouter's free models: the reset in milliseconds, as JSON.
        let openrouter = r#"429: {"message":"Rate limit exceeded: free-models-per-day.","code":429,"metadata":{"headers":{"X-RateLimit-Limit":"50","X-RateLimit-Remaining":"0","X-RateLimit-Reset":"1794960000000"}}}"#;
        assert_eq!(limit_reset(openrouter, now), Some(Some(1_794_960_000)));
        assert_eq!(
            limit_reset("429 Too Many Requests, retry-after: 30", now),
            Some(Some(now + 30))
        );
        assert_eq!(limit_reset("rate_limit_error: slow down", now), Some(None));
        // A reset already past says nothing.
        assert_eq!(
            limit_reset(r#"429 {"x-ratelimit-reset":"1700000000"}"#, now),
            Some(None)
        );
        assert_eq!(limit_reset("400 bad request", now), None);
        assert_eq!(limit_reset("overloaded_error", now), None);
    }

    #[test]
    fn clip_shortens() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("0123456789abc", 5), "0123…");
        assert_eq!(clip("first\nsecond", 20), "first");
    }
}
