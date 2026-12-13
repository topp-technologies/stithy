//! `stithyd demo-agent`: the tutorial's agent. It takes Claude Code's command
//! line, reports the same hooks and keeps a transcript in Claude's format, so
//! Stithy treats it like Claude. Instead of a model it follows a script for the
//! example project's tasks (see `tutorial/`): it makes the real changes, runs
//! the tests, writes plans and reviews, through the
//! same Stithy tools a real agent uses. Anything else gets a friendly note.
//!
//! With Claude Code's chat command line (`-p --input-format stream-json`)
//! it speaks Claude's stream-json instead of drawing a terminal, so the
//! tutorial's sessions are chats like any new session: behind Claude's
//! translator, asking Stithy before running a command (`can_use_tool`).

use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use crate::local_http;

mod paint;

/// Permission modes, cycled with Shift+Tab and shown below the input like Claude Code's.
const MODES: &[&str] = &["manual", "acceptEdits", "plan", "auto"];

/// How Stithy hands the assistant the user's answer to its proposal.
const REPLY_PREFIX: &str = "The user answers your proposed workflow change:";

/// What the user asked the assistant to change in its proposal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Revision {
    /// The button's new name, from quotes.
    label: Option<String>,
    /// No button: the tests run when a task arrives.
    automatic: bool,
}

impl Revision {
    fn of(answer: &str) -> Self {
        let lower = answer.to_lowercase();
        let automatic = ["automatically", "by itself", "by themselves", "every time"]
            .iter()
            .any(|w| lower.contains(w));
        let label = [('“', '”'), ('"', '"'), ('„', '“'), ('\'', '\'')]
            .iter()
            .find_map(|&(open, close)| {
                let start = answer.find(open)? + open.len_utf8();
                let len = answer[start..].find(close)?;
                Some(answer[start..start + len].trim().to_owned())
            })
            .filter(|l| !l.is_empty() && l.chars().count() <= 40);
        Self {
            label: label.filter(|_| !automatic),
            automatic,
        }
    }
}

fn footer(mode: &str) -> &'static str {
    match mode {
        "acceptEdits" => "⏵⏵ accept edits on (shift+tab to cycle)",
        "plan" => "⏸ plan mode on (shift+tab to cycle)",
        "auto" => "⏵⏵ auto mode on (shift+tab to cycle)",
        _ => "⏸ manual mode on · ? for shortcuts",
    }
}

const NOT_SCRIPTED: &str = "I'm Stithy's demo agent: I only know the tutorial's tasks (the item counter, the filters, \
the Clear done button, dark mode, and sorting open items first). For anything else, start a session with Claude Code or pi.";

pub fn run(args: Vec<String>) -> i32 {
    let mut agent = Agent::from_args(&args);
    if agent.chat {
        agent.report("SessionStart", json!({}));
        agent.chat_loop();
        agent.report("SessionEnd", json!({}));
        return 0;
    }
    let raw = RawMode::enter();
    agent.report("SessionStart", json!({}));
    agent.out(&paint::header(&agent.cwd.display().to_string()));
    agent.out(&paint::footer(footer(agent.mode())));
    if let Some(prompt) = agent.first_prompt.take() {
        agent.out(&format!("\n{}", paint::prompt(&prompt)));
        agent.answer(&prompt);
    }
    agent.input_loop();
    agent.report("SessionEnd", json!({}));
    drop(raw);
    0
}

/// The tutorial's tasks, found by their titles in a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Counter,
    Filters,
    ClearDone,
    Theme,
}

impl Job {
    fn find(text: &str) -> Option<Self> {
        let text = text.to_lowercase();
        [
            ("item counter", Self::Counter),
            ("clear done", Self::ClearDone),
            ("filters", Self::Filters),
            ("dark mode", Self::Theme),
        ]
        .into_iter()
        .find(|(key, _)| text.contains(key))
        .map(|(_, job)| job)
    }
}

/// Whether the demo agent can do the task with this title.
#[cfg(test)]
pub fn knows(title: &str) -> bool {
    Job::find(title).is_some()
}

/// What a prompt asks for, from the wording of Stithy's workflow prompts.
#[derive(Debug, PartialEq, Eq)]
enum Ask {
    Review {
        again: bool,
    },
    Plan,
    RevisePlan,
    Build,
    Feedback,
    /// The user writes to the assistant on the task.
    TaskChat,
    Chat,
}

fn ask_of(prompt: &str, known: bool) -> Ask {
    let p = prompt.to_lowercase();
    if p.starts_with("[stithy] task #") && p.contains("the user writes:") {
        return Ask::TaskChat;
    }
    if p.starts_with("review the changes for task") {
        return Ask::Review {
            again: p.contains("this is a re-review"),
        };
    }
    // The same reviewer, after the builder worked on its review.
    if p.starts_with("the builder worked on your review") {
        return Ask::Review { again: true };
    }
    if p.contains("write an implementation plan") {
        return Ask::Plan;
    }
    if p.starts_with("please revise the plan") {
        return Ask::RevisePlan;
    }
    if p.starts_with("the plan is approved") || p.contains("implement it") || p.starts_with("work on") {
        return Ask::Build;
    }
    if p.starts_with("review feedback") || p.starts_with("the reviewer asked for changes") || known {
        return Ask::Feedback;
    }
    if Job::find(&p).is_some() {
        return Ask::Build;
    }
    Ask::Chat
}

struct Agent {
    session_id: String,
    cwd: PathBuf,
    first_prompt: Option<String>,
    hook: Option<String>,
    transcript: Option<PathBuf>,
    entry: usize,
    mode: usize,
    /// The task it has worked on, for follow-ups that don't name it.
    job: Option<Job>,
    delay: Duration,
    /// What Stithy started it as, from its system prompt.
    role: Role,
    /// From a review: the tasks where someone ran the tests by hand.
    by_hand: Vec<i64>,
    /// From a review: the workflow as its prompt gave it.
    reviewed: Option<Value>,
    /// A chat: stream-json on stdin and stdout, no terminal.
    chat: bool,
    /// In a chat: the questions to Stithy so far, and messages read while
    /// waiting for an answer (a prompt typed meanwhile).
    asked: usize,
    queued: VecDeque<Value>,
}

/// The agents that don't work on a task's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Worker,
    /// The assistant on a project's board: creates tasks from a chat, and
    /// reviews a workflow and proposes a change.
    Assistant,
}

impl Role {
    fn of(system_prompt: Option<&str>) -> Self {
        match system_prompt.unwrap_or_default() {
            p if p.starts_with("You are the assistant of the project") => Self::Assistant,
            _ => Self::Worker,
        }
    }
}

/// The value after `name` on the command line.
fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == name)?;
    args.get(at + 1).map(String::as_str)
}

impl Agent {
    fn from_args(args: &[String]) -> Self {
        let own = option(args, "--session-id");
        let resumed = option(args, "--resume");
        let forked = args.iter().any(|a| a == "--fork-session");
        let session_id = own.or(resumed).unwrap_or("demo-session").to_owned();
        let settings: Value = option(args, "--settings")
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let hook = settings
            .pointer("/hooks/SessionStart/0/hooks/0/command")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let dash = args.iter().position(|a| a == "--");
        let first_prompt = dash.map(|at| args[at + 1..].join(" ")).filter(|p| !p.trim().is_empty());
        let mode = option(args, "--permission-mode")
            .and_then(|m| MODES.iter().position(|x| *x == m))
            .unwrap_or(0);
        let cwd = std::env::current_dir().unwrap_or_default();
        let transcript = stithy_core::paths::demo_transcript(&crate::runner::paths::process_env(), &cwd, &session_id);
        // A fork starts from a copy of the conversation it was forked from.
        if let (true, Some(from), Some(to)) = (forked, resumed, &transcript)
            && let Some(old) = stithy_core::paths::demo_transcript(&crate::runner::paths::process_env(), &cwd, from)
            && !to.exists()
        {
            if let Some(dir) = to.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::copy(old, to);
        }
        let delay = std::env::var("STITHY_DEMO_DELAY_MS")
            .ok()
            .and_then(|ms| ms.parse().ok())
            .map_or(Duration::from_millis(700), Duration::from_millis);
        let mut agent = Self {
            session_id,
            cwd,
            first_prompt,
            hook,
            transcript,
            entry: 0,
            mode,
            job: None,
            delay,
            role: Role::of(option(args, "--append-system-prompt")),
            by_hand: Vec::new(),
            reviewed: None,
            chat: option(args, "--input-format") == Some("stream-json"),
            asked: 0,
            queued: VecDeque::new(),
        };
        // Resumed: remember the task from the conversation so far.
        if let Some(text) = agent.transcript.as_ref().and_then(|t| std::fs::read_to_string(t).ok()) {
            agent.entry = text.lines().count();
            agent.job = Job::find(&text);
        }
        agent
    }

    fn mode(&self) -> &'static str {
        MODES[self.mode]
    }

    /// Prints a line (the terminal is in raw mode: explicit carriage returns).
    fn out(&self, text: &str) {
        if cfg!(test) || self.chat {
            return;
        }
        let mut stdout = std::io::stdout();
        let _ = write!(stdout, "{}\r\n", text.replace('\n', "\r\n"));
        let _ = stdout.flush();
    }

    fn pause(&self) {
        std::thread::sleep(self.delay);
    }

    fn record(&mut self, kind: &str, message: Value) {
        let Some(path) = &self.transcript else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let line = json!({
            "type": kind,
            "uuid": format!("{}-{}", self.session_id, self.entry),
            "sessionId": self.session_id,
            "timestamp": time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            "message": message,
        });
        self.entry += 1;
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }

    /// One stream-json message, in a chat.
    fn emit(&self, mut message: Value) {
        if cfg!(test) || !self.chat {
            return;
        }
        message["session_id"] = json!(self.session_id);
        let mut stdout = std::io::stdout();
        let _ = writeln!(stdout, "{message}");
        let _ = stdout.flush();
    }

    fn say(&mut self, text: &str) {
        self.out(&format!("\n{}", paint::say(text)));
        self.emit(json!({
            "type": "stream_event", "parent_tool_use_id": null,
            "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } },
        }));
        self.emit(json!({
            "type": "assistant", "parent_tool_use_id": null,
            "message": { "model": stithy_core::paths::DEMO_MODEL, "content": [{ "type": "text", "text": text }] },
        }));
        self.record(
            "assistant",
            json!({ "model": stithy_core::paths::DEMO_MODEL, "content": [{ "type": "text", "text": text }] }),
        );
    }

    /// Reports a hook event; like Claude Code, returns the reason when a
    /// PreToolUse hook denies the call.
    fn report(&self, event: &str, extra: Value) -> Option<String> {
        let hook = self.hook.as_ref()?;
        let mut payload = json!({
            "hook_event_name": event,
            "session_id": self.session_id,
            "cwd": self.cwd,
            "permission_mode": if self.mode() == "manual" { "default" } else { self.mode() },
        });
        if let Some(t) = &self.transcript {
            payload["transcript_path"] = json!(t);
        }
        if let (Some(p), Value::Object(extra)) = (payload.as_object_mut(), extra) {
            p.extend(extra);
        }
        let mut child = Command::new("sh")
            .args(["-c", hook])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload.to_string().as_bytes());
        }
        let out = child.wait_with_output().ok()?;
        let first = String::from_utf8_lossy(&out.stdout).lines().next()?.to_owned();
        let decision: Value = serde_json::from_str(&first).ok()?;
        let specific = decision.get("hookSpecificOutput")?;
        (specific.get("permissionDecision")?.as_str()? == "deny").then(|| {
            specific
                .get("permissionDecisionReason")
                .and_then(Value::as_str)
                .unwrap_or("denied")
                .to_owned()
        })
    }

    /// One tool call, as Claude records it: reported first (a read-only agent
    /// may be refused), then run. The result, or none when it was refused.
    fn tool(
        &mut self,
        name: &str,
        label: &str,
        input: Value,
        shown: Option<String>,
        run: impl FnOnce(&Self) -> (String, bool),
    ) -> Option<String> {
        let id = format!("toolu_{}_{}", self.session_id.replace('-', ""), self.entry);
        self.pause();
        self.out(&format!("\n{}", paint::tool(label)));
        let used = json!({ "model": stithy_core::paths::DEMO_MODEL, "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] });
        self.emit(json!({ "type": "assistant", "parent_tool_use_id": null, "message": used }));
        self.record("assistant", used);
        let refused = self.report("PreToolUse", json!({ "tool_name": name, "tool_input": input }));
        let (result, failed) = match &refused {
            Some(reason) => (format!("Blocked: {reason}"), true),
            None => run(self),
        };
        match shown {
            Some(shown) if !failed => self.out(&shown),
            _ => self.out(&paint::result(&result, failed)),
        }
        let returned = json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": result, "is_error": failed }] });
        self.emit(json!({ "type": "user", "parent_tool_use_id": null, "message": returned }));
        self.record("user", returned);
        if refused.is_some() {
            return None;
        }
        self.report(
            "PostToolUse",
            json!({ "tool_name": name, "tool_input": input, "tool_response": result }),
        );
        Some(result)
    }

    fn path(&self, file: &str) -> PathBuf {
        self.cwd.join(file)
    }

    fn read(&mut self, file: &str) -> Option<String> {
        let path = self.path(file);
        let shown = std::fs::read_to_string(&path).ok().map(|text| paint::read(&text));
        self.tool(
            "Read",
            &format!("Read({file})"),
            json!({ "file_path": path }),
            shown,
            |_| match std::fs::read_to_string(&path) {
                Ok(text) => (
                    text.lines()
                        .enumerate()
                        .map(|(i, l)| format!("{:>6}\t{l}", i + 1))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    false,
                ),
                Err(e) => (format!("{file}: {e}"), true),
            },
        )
    }

    /// Replaces `old` with `new` in `file`; does nothing when `new` is there already.
    fn edit(&mut self, file: &str, old: &str, new: &str) -> bool {
        let path = self.path(file);
        let input = json!({ "file_path": path, "old_string": old, "new_string": new });
        let shown = std::fs::read_to_string(&path)
            .ok()
            .filter(|text| !text.contains(new))
            .and_then(|text| text.find(old).map(|at| text[..at].matches('\n').count() + 1))
            .map(|line| paint::diff(file, line, old, new));
        self.tool("Edit", &format!("Update({file})"), input, shown, |_| {
            let Ok(text) = std::fs::read_to_string(&path) else {
                return (format!("{file} does not exist"), true);
            };
            if text.contains(new) {
                return (format!("{file} already has this change"), false);
            }
            if !text.contains(old) {
                return (format!("String to replace not found in {file}"), true);
            }
            match std::fs::write(&path, text.replacen(old, new, 1)) {
                Ok(()) => (
                    format!("The file {} has been updated successfully.", path.display()),
                    false,
                ),
                Err(e) => (e.to_string(), true),
            }
        })
        .is_some()
    }

    /// Adds `text` at the end of `file`, once: an Edit of its last line, as an agent makes it.
    fn append(&mut self, file: &str, text: &str) -> bool {
        let path = self.path(file);
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        if current.contains(text.trim()) {
            return true;
        }
        let last = current.trim_end().lines().last().unwrap_or_default().to_owned();
        let new = format!("{last}{}", text.trim_end());
        let input = json!({ "file_path": path, "old_string": last, "new_string": new });
        let line = current.trim_end().lines().count();
        let shown = Some(paint::diff(file, line, &last, &new));
        self.tool(
            "Edit",
            &format!("Update({file})"),
            input,
            shown,
            |_| match std::fs::write(&path, format!("{}{}\n", current.trim_end(), text.trim_end())) {
                Ok(()) => (
                    format!("The file {} has been updated successfully.", path.display()),
                    false,
                ),
                Err(e) => (e.to_string(), true),
            },
        )
        .is_some()
    }

    fn write(&mut self, file: &str, content: &str) -> bool {
        let path = self.path(file);
        let input = json!({ "file_path": path, "content": content });
        let shown = Some(paint::result(
            &format!("Wrote {} lines to {file}", content.lines().count()),
            false,
        ));
        self.tool(
            "Write",
            &format!("Write({file})"),
            input,
            shown,
            |_| match std::fs::write(&path, content) {
                Ok(()) => (format!("File created successfully at: {}", path.display()), false),
                Err(e) => (e.to_string(), true),
            },
        )
        .is_some()
    }

    /// Runs a shell command, asking first unless the mode lets it run on its
    /// own; in a chat it always asks Stithy, whose mode decides.
    fn bash(&mut self, command: &str, description: &str) -> Option<String> {
        if (self.chat || !matches!(self.mode(), "auto")) && !self.permission(command, description) {
            self.say(&format!("Okay, I won't run `{command}`."));
            return None;
        }
        let input = json!({ "command": command, "description": description });
        let cwd = self.cwd.clone();
        self.tool("Bash", &format!("Bash({command})"), input, None, move |_| {
            let have = |program: &str| {
                Command::new("sh")
                    .args(["-c", &format!("command -v {program}")])
                    .stdout(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            };
            if command.starts_with("node") && !have("node") {
                return ("node isn't installed here, so the tests can't run.".into(), true);
            }
            match Command::new("sh").args(["-c", command]).current_dir(&cwd).output() {
                Ok(out) => {
                    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                    text.push_str(&String::from_utf8_lossy(&out.stderr));
                    (summarize_tests(&text), !out.status.success())
                }
                Err(e) => (e.to_string(), true),
            }
        })
    }

    /// Asks before running `command`, like Claude Code: Enter allows, Escape
    /// denies; in a chat Stithy answers (`can_use_tool`).
    fn permission(&mut self, command: &str, description: &str) -> bool {
        if self.chat {
            return self.ask_stithy("Bash", json!({ "command": command, "description": description }));
        }
        self.report(
            "PermissionRequest",
            json!({ "tool_name": "Bash", "tool_input": { "command": command } }),
        );
        self.out(&format!("\n{}", paint::permission(command, description)));
        let mut stdin = std::io::stdin();
        let mut buf = [0u8; 64];
        loop {
            let Ok(n) = stdin.read(&mut buf) else { return false };
            if n == 0 {
                return false;
            }
            let chunk = &buf[..n];
            if chunk.contains(&b'\r') || chunk.contains(&b'\n') || chunk.starts_with(b"1") {
                return true;
            }
            if chunk == b"\x1b" || chunk.starts_with(b"2") || chunk.contains(&3) {
                return false;
            }
        }
    }

    /// Calls one of Stithy's agent tools (the MCP server's), as `mcp__stithy__<name>`.
    fn stithy(&mut self, name: &str, args: Value) -> Option<Value> {
        let url = std::env::var("STITHY_AGENT_URL").ok();
        let token = std::env::var("STITHY_HOOK_TOKEN").ok();
        let label = format!("Stithy({name})");
        let mut answer = None;
        let result = self.tool(&format!("mcp__stithy__{name}"), &label, args.clone(), None, |_| {
            let (Some(url), Some(token)) = (url, token) else {
                return ("Stithy's tools aren't available here".into(), true);
            };
            let body = args.to_string();
            match local_http::request(
                "POST",
                &format!("{url}/tools/{name}"),
                &token,
                Some(body.as_bytes()),
                Duration::from_secs(30),
            ) {
                Ok(res) => {
                    let value: Value = serde_json::from_slice(&res.body).unwrap_or_default();
                    // Stithy's tools endpoint answers `{text, is_error}`; MCP's `content` too.
                    let text = value
                        .get("text")
                        .or_else(|| value.pointer("/content/0/text"))
                        .and_then(Value::as_str)
                        .unwrap_or("done")
                        .to_owned();
                    let failed = res.status >= 400 || value.get("is_error").and_then(Value::as_bool) == Some(true);
                    (text, failed)
                }
                Err(e) => (e.to_string(), true),
            }
        });
        if let Some(text) = result {
            answer = Some(json!(text));
        }
        answer
    }

    fn answer(&mut self, prompt: &str) {
        self.report("UserPromptSubmit", json!({ "prompt": prompt }));
        self.record("user", json!({ "role": "user", "content": prompt }));
        let reply = self.work(prompt);
        self.pause();
        self.say(&reply);
        self.report("Stop", json!({ "last_assistant_message": reply }));
        self.out(&format!("\n{}", paint::footer(footer(self.mode()))));
        self.emit(json!({
            "type": "result", "subtype": "success", "is_error": false, "stop_reason": "end_turn", "result": reply,
        }));
    }

    /// The next stream-json message: one read while waiting first. `None` at the end of input.
    fn next_message(&mut self) -> Option<Value> {
        if let Some(message) = self.queued.pop_front() {
            return Some(message);
        }
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            if stdin.lock().read_line(&mut line).ok()? == 0 {
                return None;
            }
            if let Ok(message) = serde_json::from_str(line.trim()) {
                return Some(message);
            }
        }
    }

    /// Answers one of Claude's control requests from Stithy's translator;
    /// whether it was an interrupt.
    fn control(&mut self, message: &Value) -> bool {
        let id = message.get("request_id").cloned().unwrap_or(Value::Null);
        let request = message.get("request").cloned().unwrap_or_default();
        let claude_mode = |mode: &str| {
            if mode == "manual" {
                "default".to_owned()
            } else {
                mode.to_owned()
            }
        };
        let (response, interrupted) = match request.get("subtype").and_then(Value::as_str) {
            Some("initialize") => (
                json!({
                    "models": [{ "value": stithy_core::paths::DEMO_MODEL, "displayName": "Demo", "supportedEffortLevels": [] }],
                    "current_permission_mode": claude_mode(self.mode()),
                }),
                false,
            ),
            Some("set_permission_mode") => {
                let wanted = request.get("mode").and_then(Value::as_str).unwrap_or("default");
                let wanted = if wanted == "default" { "manual" } else { wanted };
                if let Some(at) = MODES.iter().position(|m| *m == wanted) {
                    self.mode = at;
                }
                (json!({ "mode": claude_mode(self.mode()) }), false)
            }
            Some("interrupt") => (json!({}), true),
            _ => (json!({}), false),
        };
        self.emit(json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": id, "response": response },
        }));
        interrupted
    }

    /// Asks Stithy whether a tool may run; prompts sent meanwhile wait their turn.
    fn ask_stithy(&mut self, tool: &str, input: Value) -> bool {
        self.asked += 1;
        let id = format!("demo-ask-{}", self.asked);
        // The id the tool's call gets next (see `tool`).
        let tool_use_id = format!("toolu_{}_{}", self.session_id.replace('-', ""), self.entry);
        self.emit(json!({
            "type": "control_request", "request_id": id,
            "request": { "subtype": "can_use_tool", "tool_name": tool, "input": input, "tool_use_id": tool_use_id },
        }));
        while let Some(message) = self.next_message() {
            match message.get("type").and_then(Value::as_str) {
                Some("control_response") if message.pointer("/response/request_id") == Some(&json!(id)) => {
                    return message.pointer("/response/response/behavior").and_then(Value::as_str) == Some("allow");
                }
                Some("control_request") => {
                    if self.control(&message) {
                        return false;
                    }
                }
                Some("user") => self.queued.push_back(message),
                _ => {}
            }
        }
        false
    }

    /// The chat: control requests answered, each user message a turn.
    fn chat_loop(&mut self) {
        let mut started = false;
        while let Some(message) = self.next_message() {
            match message.get("type").and_then(Value::as_str) {
                Some("control_request") => {
                    self.control(&message);
                }
                Some("user") => {
                    let texts: Vec<String> = match message.pointer("/message/content") {
                        Some(Value::Array(blocks)) => blocks
                            .iter()
                            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                            .filter_map(|b| b.get("text").and_then(Value::as_str).map(str::to_owned))
                            .collect(),
                        Some(Value::String(text)) => vec![text.clone()],
                        _ => Vec::new(),
                    };
                    let Some((prompt, instructions)) = texts.split_last() else {
                        continue;
                    };
                    // Stithy's instructions come as the first prompt's first text blocks.
                    if !started && !instructions.is_empty() {
                        self.role = Role::of(Some(&instructions.join("\n\n")));
                    }
                    if !started {
                        started = true;
                        self.emit(json!({
                            "type": "system", "subtype": "init", "model": stithy_core::paths::DEMO_MODEL,
                            "permissionMode": if self.mode() == "manual" { "default" } else { self.mode() },
                            "cwd": self.cwd,
                        }));
                    }
                    self.answer(prompt.trim());
                }
                _ => {}
            }
        }
    }

    /// Does what the prompt asks; the last message of the turn.
    fn work(&mut self, prompt: &str) -> String {
        // Workflow health's reviewer, an agent of its own in the project.
        if prompt.starts_with(REPLY_PREFIX) || prompt.starts_with("Review the workflow") {
            return self.review_workflow(prompt);
        }
        match self.role {
            Role::Assistant => return self.assist(prompt),
            Role::Worker => {}
        }
        let ask = ask_of(prompt, self.job.is_some());
        if ask == Ask::TaskChat {
            return self.on_task(prompt);
        }
        let job = Job::find(prompt).or(self.job);
        if matches!(ask, Ask::Chat) || job.is_none() {
            return NOT_SCRIPTED.into();
        }
        let job = job.expect("checked");
        self.job = Some(job);
        match ask {
            Ask::Plan => self.plan(job),
            Ask::RevisePlan => self.revise_plan(job),
            Ask::Build => self.build(job),
            Ask::Feedback => {
                let done = self.rework(job);
                // Says on each comment's thread what it did; the one who wrote it closes it.
                for id in comment_ids(prompt) {
                    self.stithy(
                        "reply_to_review_comment",
                        json!({ "id": id, "kind": "fixed", "body": "Done: the change is in." }),
                    );
                }
                done
            }
            Ask::Review { again } => self.review(job, again, prompt),
            Ask::TaskChat | Ask::Chat => unreachable!(),
        }
    }

    /// As the assistant on a task: says where the task stands, or sends it
    /// back with a change the user asks for.
    fn on_task(&mut self, prompt: &str) -> String {
        let said = prompt
            .split_once("The user writes:")
            .map_or(prompt, |(_, text)| text)
            .trim()
            .to_owned();
        let wants = said.to_lowercase();
        let task: Value = self
            .stithy("get_task", json!({}))
            .and_then(|v| v.as_str().and_then(|t| serde_json::from_str(t).ok()))
            .unwrap_or_default();
        let place = task
            .get("stage")
            .and_then(Value::as_str)
            .or_else(|| task.get("state").and_then(Value::as_str))
            .unwrap_or("its first state")
            .to_owned();
        let buttons = task
            .get("buttons")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let label = |b: &Value| b.get("label").and_then(Value::as_str).unwrap_or_default().to_owned();
        if wants.contains("change") || wants.contains("also ") {
            let back = buttons.iter().find(|b| {
                let l = label(b).to_lowercase();
                b.get("input").is_some_and(|i| !i.is_null())
                    && (l.contains("request changes") || l.contains("rework") || l.contains("change"))
            });
            return match back {
                Some(button) => {
                    let id = button.get("id").and_then(Value::as_str).unwrap_or_default();
                    self.stithy("press_task_button", json!({ "button": id, "input": said }));
                    format!("Sent it back with your request ({}).", label(button))
                }
                None => format!(
                    "The task is in {place}; there's no step to send it back from here. Ask me again once it waits for your review."
                ),
            };
        }
        let next: Vec<String> = buttons.iter().map(label).collect();
        match (wants.contains("where") || wants.contains("status"), next.is_empty()) {
            (true, true) => format!("The task is in {place}."),
            (true, false) => format!("The task is in {place}. Next: {}.", next.join(", ")),
            _ => "I'm the demo assistant: ask me where the task stands, or for a change (\"also handle …\").".into(),
        }
    }

    /// As the board assistant: creates the task it's asked for, or says
    /// what's on the board.
    fn assist(&mut self, prompt: &str) -> String {
        let said = prompt
            .split_once("The user writes:")
            .map_or(prompt, |(_, text)| text)
            .trim()
            .to_owned();
        if let Some(title) = task_title(&said) {
            self.say("I'll add it to the board.");
            let description = format!("Asked for in the assistant: “{said}”");
            return match self.stithy("create_task", json!({ "title": title, "description": description })) {
                Some(_) => format!("Added “{title}” to the Backlog. Open it from the board to start it."),
                None => "I couldn't add the task.".into(),
            };
        }
        let lower = said.to_lowercase();
        if lower.contains("board") || lower.contains("task") || lower.contains("what") {
            let list: Value = self
                .stithy("list_tasks", json!({}))
                .and_then(|v| v.as_str().and_then(|t| serde_json::from_str(t).ok()))
                .unwrap_or_default();
            let tasks = list.get("tasks").and_then(Value::as_array).cloned().unwrap_or_default();
            let titles: Vec<String> = tasks
                .iter()
                .filter_map(|t| t.get("title").and_then(Value::as_str))
                .map(|t| format!("“{t}”"))
                .collect();
            return format!(
                "{} tasks on the board: {}. Ask me to “Add a task: …” and I'll create it.",
                titles.len(),
                titles.join(", ")
            );
        }
        "I'm the demo assistant: ask me to “Add a task: …”, or what's on the board.".into()
    }

    /// Reviewing a workflow: people ran the tests by hand, so it proposes a
    /// "Run the tests" button next to Accept.
    fn review_workflow(&mut self, prompt: &str) -> String {
        if let Some(answer) = prompt.strip_prefix(REPLY_PREFIX) {
            let answer = answer.split("\n\nRevise it").next().unwrap_or(answer).trim();
            let wish = Revision::of(answer);
            if wish == Revision::default() {
                return "I can call the button something else (give me the name in quotes, e.g. “Check it”), or have \
                        the tests run by themselves when a task arrives (say “automatically”). Tell me which, or \
                        apply it as it is."
                    .into();
            }
            self.say("Let me change the proposal as you said.");
            let by_hand = self.by_hand.clone();
            return self.propose_tests(&by_hand, &wish);
        }
        self.say("Let me look at where tasks were held up, and at the workflow.");
        self.reviewed = reviewed_workflow(prompt);
        let by_hand = tasks_with_friction(prompt, "commands run by hand");
        self.by_hand.clone_from(&by_hand);
        self.propose_tests(&by_hand, &Revision::default())
    }

    /// Proposes running the tests next to Accept: as a button (by default
    /// “Run the tests”), or by themselves when a task arrives.
    fn propose_tests(&mut self, by_hand: &[i64], wish: &Revision) -> String {
        let Some(mut workflow) = self.reviewed.clone() else {
            return "I couldn't read the workflow.".into();
        };
        let board = workflow["name"].clone();
        let nodes = workflow["nodes"].as_array().cloned().unwrap_or_default();
        if nodes.iter().any(|n| n["type"] == "run_command") {
            return "The workflow runs a command already; nothing needs changing.".into();
        }
        let Some(accept) = nodes
            .iter()
            .find(|n| n["type"] == "button" && n["label"] == "Accept")
            .cloned()
        else {
            return "This workflow has no Accept button to put a test run next to; nothing to change.".into();
        };
        let state = accept["state"].clone();
        let below = nodes
            .iter()
            .filter(|n| n["state"] == state)
            .filter_map(|n| n["y"].as_f64())
            .fold(0.0, f64::max)
            + 110.0;
        let x = accept["x"].as_f64().unwrap_or_default();
        let label = wish.label.clone().unwrap_or_else(|| "Run the tests".into());
        let mut button = if wish.automatic {
            json!({ "id": "run-tests", "state": state, "x": x, "y": below, "type": "entered", "from": [] })
        } else {
            json!({
                "id": "run-tests", "state": state, "label": label, "x": x, "y": below,
                "type": "button", "agent": false,
            })
        };
        if let Some(stages) = accept.get("stages") {
            button["stages"] = stages.clone();
        }
        let command = json!({
            "id": "run-tests-command", "state": state, "x": x + 260.0, "y": below,
            "type": "run_command", "label": "tests", "command": "node --test",
        });
        if let Some(list) = workflow["nodes"].as_array_mut() {
            list.extend([button, command]);
        }
        if let Some(edges) = workflow["edges"].as_array_mut() {
            edges.push(json!({ "from": "run-tests", "to": "run-tests-command" }));
        }
        let why = match by_hand {
            [] => "Tests are what people check by hand before they accept a task.".to_owned(),
            numbers => format!(
                "In a terminal on {} someone ran `node --test` by hand before accepting.",
                numbers.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ")
            ),
        };
        let (summary, what, done) = if wish.automatic {
            (
                "The tests run by themselves when a task arrives where Accept is: `node --test` in the task's \
                 worktree in the background, and its log goes on the task's timeline."
                    .to_owned(),
                "Tests that run by themselves when a task arrives for review".to_owned(),
                "I changed it: the tests now run by themselves when a task arrives, no button. It's on the board \
                 for you to apply."
                    .to_owned(),
            )
        } else {
            (
                format!(
                    "A **{label}** button next to Accept: it runs `node --test` in the task's worktree in the \
                     background, and its log goes on the task's timeline."
                ),
                format!("A “{label}” button next to Accept"),
                if wish.label.is_some() {
                    format!("I changed it: the button is called “{label}” now. It's on the board for you to apply.")
                } else {
                    format!("I proposed a “{label}” button next to Accept; it's on the board for you to apply.")
                },
            )
        };
        let proposed = self.stithy(
            "workflow_health_propose",
            json!({
                "board": board,
                "workflow": workflow,
                "summary": summary,
                "changes": [{ "what": what, "why": why, "tasks": by_hand }],
            }),
        );
        match proposed {
            Some(_) => done,
            None => "I couldn't propose the change.".into(),
        }
    }

    fn plan(&mut self, job: Job) -> String {
        self.say("Let me look at the code first.");
        let file = if job == Job::Theme { "style.css" } else { "todo.js" };
        self.read(file);
        if job == Job::Counter {
            self.bash("node --test", "Run the tests");
            // Something a later task should know, with where it came from: a person reviews it.
            self.stithy(
                "knowledge_propose",
                json!({
                    "title": "The list is kept in the browser's localStorage",
                    "body": "app.js reads the items from `localStorage` under the key `todo` when the page loads and writes them back after every change. There is no server.",
                    "category": "Architecture",
                    "tags": ["storage"],
                    "sources": [{ "kind": "code", "ref": "app.js:6-9" }],
                }),
            );
        }
        self.stithy(
            "set_task_document",
            json!({ "name": "plan", "content": plan_text(job) }),
        );
        match job {
            Job::Counter => "The plan is saved: `remaining()` in todo.js counts every item, done or not; it should count only the items still to do. The test \"counts only the items still to do\" fails until then.".into(),
            Job::Theme => "The plan is saved: two new files, dark.css and print.css. index.html already links both.".into(),
            _ => "The plan is saved.".into(),
        }
    }

    fn revise_plan(&mut self, job: Job) -> String {
        let plan = format!(
            "{}\n\n_Revised after your feedback: the tests stay the judge of done._\n",
            plan_text(job)
        );
        self.stithy("set_task_document", json!({ "name": "plan", "content": plan }));
        "I've revised the plan. (I'm a demo agent, so I noted your feedback rather than rethinking it.)".into()
    }

    fn build(&mut self, job: Job) -> String {
        match job {
            Job::Counter => {
                self.edit(
                    "todo.js",
                    "  return items.length;",
                    "  return items.filter((item) => !item.done).length;",
                );
                self.test_run();
                "Fixed the item counter: `remaining()` now counts only the items that aren't done, and all tests pass."
                    .into()
            }
            Job::Filters => {
                self.append("todo.js", FILTER_FN);
                self.edit("index.html", "      </form>\n", &format!("      </form>\n{FILTER_NAV}"));
                self.add_import("app.js", "./todo.js", "visible");
                self.edit(
                    "app.js",
                    "let items = JSON.parse(localStorage.getItem(\"todo\") ?? \"[]\");\n",
                    "let items = JSON.parse(localStorage.getItem(\"todo\") ?? \"[]\");\nlet filter = \"all\";\n",
                );
                self.edit(
                    "app.js",
                    "...items.map((item) => {",
                    "...visible(items, filter).map((item) => {",
                );
                self.edit("app.js", "\nrender();\n", &format!("\n{FILTER_WIRING}render();\n"));
                self.add_import("test/todo.test.js", "../todo.js", "visible");
                self.append("test/todo.test.js", FILTER_TEST);
                self.test_run();
                "Added the filters: All, Active and Done above the list, with `visible()` in todo.js and a test for it."
                    .into()
            }
            Job::ClearDone => {
                self.append("todo.js", CLEAR_FN);
                self.edit("index.html", "        <span id=\"count\"></span>\n", "        <span id=\"count\"></span>\n        <button id=\"clear\" type=\"button\">Clear done</button>\n");
                self.add_import("app.js", "./todo.js", "clearDone");
                self.edit("app.js", "\nrender();\n", "\ndocument.getElementById(\"clear\").addEventListener(\"click\", () => update(clearDone(items)));\n\nrender();\n");
                self.add_import("test/todo.test.js", "../todo.js", "clearDone");
                self.append("test/todo.test.js", CLEAR_TEST);
                self.test_run();
                "Added a Clear done button next to the counter; `clearDone()` in todo.js removes the done items, with a test.".into()
            }
            Job::Theme => {
                self.write("dark.css", DARK_CSS);
                self.write("print.css", PRINT_CSS);
                // Only styles changed, but the project says to run the tests after a change.
                self.test_run();
                "Added dark.css (darker colours when the system is in dark mode) and print.css (when printing, only the list shows, black on white).".into()
            }
        }
    }

    fn rework(&mut self, job: Job) -> String {
        let note = "(I'm a demo agent, so I made the change the tutorial suggests rather than reading your comments.)";
        match job {
            Job::Counter => {
                self.edit(
                    "todo.js",
                    // Rewrites the line the tutorial has the user comment on, so the comment shows it changed.
                    "export function countLabel(n) {\n  return n === 1 ? \"1 item left\" : `${n} items left`;\n",
                    "export function countLabel(left) {\n  if (left === 0) return \"All done!\";\n  return left === 1 ? \"1 item left\" : `${left} items left`;\n",
                );
                self.append("test/todo.test.js", ALL_DONE_TEST);
                self.test_run();
                format!("Done: when nothing is left, the counter now says \"All done!\", with a test. {note}")
            }
            Job::Filters => {
                self.append("style.css", FILTER_CSS);
                format!("Done: the filter that's not selected is greyed out, so the current one stands out. {note}")
            }
            Job::ClearDone => {
                self.edit(
                    "app.js",
                    "  count.textContent = countLabel(remaining(items));\n",
                    "  count.textContent = countLabel(remaining(items));\n  document.getElementById(\"clear\").hidden = !items.some((item) => item.done);\n",
                );
                format!("Done: Clear done is hidden while no item is done. {note}")
            }
            Job::Theme => {
                self.edit(
                    "dark.css",
                    "    --line: #2c2824;\n",
                    "    --line: #2c2824;\n    --accent: #ff8c4a;\n",
                );
                format!("Done: the accent is a little lighter in dark mode, for contrast. {note}")
            }
        }
    }

    /// As the reviewer: the first round asks for a change on one line, the next approves.
    fn review(&mut self, job: Job, again: bool, prompt: &str) -> String {
        if again {
            // The builder answered each thread: close them, then approve.
            for id in comment_ids(prompt) {
                self.stithy("resolve_review_comment", json!({ "id": id }));
            }
            self.stithy("press_task_button", json!({ "button": "approve" }));
            return "Approved: the change I asked for is in.".into();
        }
        let (path, needle, body) = match job {
            Job::ClearDone => (
                "index.html",
                "id=\"clear\"",
                "Hide this button while no item is done: it does nothing then.",
            ),
            Job::Counter => (
                "todo.js",
                "export function countLabel",
                "Say \"All done!\" when nothing is left.",
            ),
            Job::Filters => (
                "style.css",
                "li button",
                "Show which filter is selected; all three look the same now.",
            ),
            Job::Theme => (
                "dark.css",
                "--line",
                "Lighten the accent a little in dark mode, for contrast.",
            ),
        };
        self.read(path);
        let line = std::fs::read_to_string(self.path(path))
            .ok()
            .and_then(|text| text.lines().position(|l| l.contains(needle)))
            .map_or(1, |at| at + 1);
        self.stithy(
            "add_review_comment",
            json!({ "path": path, "line": line, "body": body }),
        );
        let review = format!("Looks good overall; one thing to change before it's done: {body}");
        self.stithy(
            "press_task_button",
            json!({ "button": "request_changes", "input": review }),
        );
        "I've asked for one change; see my comment.".into()
    }

    fn test_run(&mut self) {
        self.bash("node --test", "Run the tests");
    }

    /// Adds `name` to the `import { … } from "<module>"` of `file`.
    fn add_import(&mut self, file: &str, module: &str, name: &str) {
        let Ok(text) = std::fs::read_to_string(self.path(file)) else {
            return;
        };
        let end = format!(" }} from \"{module}\";");
        let Some(line) = text.lines().find(|l| l.ends_with(&end)) else {
            return;
        };
        if line.contains(&format!(" {name},")) || line.contains(&format!(" {name} }}")) {
            return;
        }
        let new = line.replace(&end, &format!(", {name}{end}"));
        self.edit(file, line, &new);
    }

    fn input_loop(&mut self) {
        let mut stdin = std::io::stdin();
        let mut line: Vec<u8> = Vec::new();
        let mut pasting: Option<Vec<u8>> = None;
        let mut buf = [0u8; 4096];
        let prompt = |line: &[u8]| {
            let mut stdout = std::io::stdout();
            let _ = write!(stdout, "{}", paint::input(&String::from_utf8_lossy(line)));
            let _ = stdout.flush();
        };
        prompt(&line);
        loop {
            let Ok(n) = stdin.read(&mut buf) else { return };
            if n == 0 {
                return;
            }
            let mut data = &buf[..n];
            while !data.is_empty() {
                if let Some(paste) = pasting.as_mut() {
                    match find(data, b"\x1b[201~") {
                        Some(end) => {
                            paste.extend_from_slice(&data[..end]);
                            // tmux sends a paste's line breaks as Enter (CR).
                            line.extend(paste.iter().map(|b| if *b == b'\r' { b'\n' } else { *b }));
                            pasting = None;
                            data = &data[end + 6..];
                            prompt(&line);
                        }
                        None => {
                            paste.extend_from_slice(data);
                            data = &[];
                        }
                    }
                    continue;
                }
                if data.starts_with(b"\x1b[200~") {
                    pasting = Some(Vec::new());
                    data = &data[6..];
                    continue;
                }
                if data.starts_with(b"\x1b[Z") {
                    data = &data[3..];
                    self.mode = (self.mode + 1) % MODES.len();
                    // The mode line is the one above the input: rewritten in place.
                    self.out(&format!("\r\x1b[K\x1b[A\r\x1b[K{}", paint::footer(footer(self.mode()))));
                    prompt(&line);
                    continue;
                }
                let c = data[0];
                data = &data[1..];
                match c {
                    b'\r' | b'\n' => {
                        let text = String::from_utf8_lossy(&line).trim().to_owned();
                        line.clear();
                        self.out("");
                        if text == "exit" || text == "/exit" {
                            return;
                        }
                        if !text.is_empty() {
                            self.answer(&text);
                        }
                        prompt(&line);
                    }
                    0x1b => {
                        // The rest of an escape sequence (arrow keys and the like).
                        if data.first() == Some(&b'[') {
                            let end = data
                                .iter()
                                .position(|b| b.is_ascii_alphabetic() || *b == b'~')
                                .map_or(data.len(), |p| p + 1);
                            data = &data[end..];
                        }
                    }
                    0x7f | 0x08 => {
                        line.pop();
                        prompt(&line);
                    }
                    0x03 | 0x04 => return,
                    c if c >= b' ' => {
                        line.push(c);
                        prompt(&line);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The task a board assistant is asked for: "Add a task: Show dates" gives "Show dates".
fn task_title(said: &str) -> Option<String> {
    let lower = said.to_lowercase();
    let at = ["add a task", "create a task", "new task", "add task"]
        .iter()
        .find_map(|p| lower.find(p).map(|at| at + p.len()))?;
    let title = said[at..]
        .trim_start_matches(|c: char| matches!(c, ':' | ',' | '-' | '“' | '"') || c.is_whitespace())
        .trim_end_matches(|c: char| c == '.' || c == '”' || c == '"' || c.is_whitespace());
    let mut chars = title.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// The review comments a prompt names, as `[comment <id>]`.
fn comment_ids(prompt: &str) -> Vec<String> {
    prompt
        .split("[comment ")
        .skip(1)
        .filter_map(|rest| rest.split_once(']').map(|(id, _)| id.trim().to_owned()))
        .filter(|id| id.parse::<uuid::Uuid>().is_ok())
        .collect()
}

/// The workflow a review's prompt gives as JSON (after “… as it is:”).
fn reviewed_workflow(prompt: &str) -> Option<Value> {
    let start = prompt.find("” as it is:\n\n")? + "” as it is:\n\n".len();
    let rest = &prompt[start..];
    let end = rest.find("\n}")? + 2;
    serde_json::from_str(&rest[..end]).ok()
}

/// The numbers of the tasks a review's prompt lists with friction of `kind`.
fn tasks_with_friction(prompt: &str, kind: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut current = None;
    for line in prompt.lines() {
        if let Some(rest) = line.strip_prefix("- #") {
            current = rest.split_whitespace().next().and_then(|n| n.parse::<i64>().ok());
        } else if line.starts_with("  - ")
            && line.contains(kind)
            && let Some(n) = current
            && !out.contains(&n)
        {
            out.push(n);
        }
    }
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// `node --test`'s TAP output, down to what failed and the totals.
fn summarize_tests(output: &str) -> String {
    let wanted: Vec<&str> = output
        .lines()
        .filter(|l| l.starts_with("not ok") || l.starts_with("# pass") || l.starts_with("# fail"))
        .collect();
    if wanted.is_empty() {
        output.trim().to_owned()
    } else {
        wanted.join("\n")
    }
}

/// Puts the terminal into raw mode for as long as it lives (when it is one).
struct RawMode(Option<nix::sys::termios::Termios>);

impl RawMode {
    fn enter() -> Self {
        use nix::sys::termios::{SetArg, cfmakeraw, tcgetattr, tcsetattr};
        let stdin = std::io::stdin();
        let Ok(saved) = tcgetattr(&stdin) else {
            return Self(None);
        };
        let mut raw = saved.clone();
        cfmakeraw(&mut raw);
        // Raw input, but keep output processing as it was: `out` adds the CRs itself.
        let _ = tcsetattr(&stdin, SetArg::TCSANOW, &raw);
        // Bracketed paste, like Claude Code.
        print!("\x1b[?2004h");
        Self(Some(saved))
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        if let Some(saved) = &self.0 {
            use nix::sys::termios::{SetArg, tcsetattr};
            print!("\x1b[?2004l");
            let _ = std::io::stdout().flush();
            let _ = tcsetattr(std::io::stdin(), SetArg::TCSANOW, saved);
        }
    }
}

fn plan_text(job: Job) -> String {
    match job {
        Job::Counter => "## Fix the item counter\n\n\
            `remaining()` in `todo.js` returns `items.length`, so items that are done still count as left.\n\n\
            1. Count only the items that aren't done: `items.filter((item) => !item.done).length`.\n\
            2. Run `node --test`: \"counts only the items still to do\" fails now and should pass.\n"
            .into(),
        Job::Filters => "## Add filters\n\n\
            1. `visible(items, filter)` in `todo.js` for \"all\", \"active\" and \"done\", with a test.\n\
            2. Three buttons above the list in `index.html`; `app.js` keeps the chosen filter and renders only those items.\n"
            .into(),
        Job::ClearDone => "## Add a Clear done button\n\n\
            1. `clearDone(items)` in `todo.js`, with a test.\n\
            2. A button next to the counter in `index.html`, wired up in `app.js`.\n"
            .into(),
        Job::Theme => "## Dark mode and print styles\n\n\
            Two new files:\n\n\
            1. **Dark mode**: `dark.css`, darker values for style.css's colour variables in `@media (prefers-color-scheme: dark)`.\n\
            2. **Print styles**: `print.css`, only the list, black on white.\n\n\
            `index.html` links both already.\n"
            .into(),
    }
}

const FILTER_FN: &str = r#"

/** The items a filter shows: "all", "active" or "done". */
export function visible(items, filter) {
  if (filter === "active") return items.filter((item) => !item.done);
  if (filter === "done") return items.filter((item) => item.done);
  return items;
}
"#;

const FILTER_NAV: &str = r#"      <nav id="filters">
        <button type="button" data-filter="all" aria-pressed="true">All</button>
        <button type="button" data-filter="active" aria-pressed="false">Active</button>
        <button type="button" data-filter="done" aria-pressed="false">Done</button>
      </nav>
"#;

const FILTER_WIRING: &str = r##"for (const button of document.querySelectorAll("#filters button")) {
  button.addEventListener("click", () => {
    filter = button.dataset.filter;
    for (const other of document.querySelectorAll("#filters button")) {
      other.setAttribute("aria-pressed", String(other === button));
    }
    render();
  });
}

"##;

const FILTER_TEST: &str = r#"

test("filters the list", () => {
  let items = addItem(addItem([], "Open"), "Finished");
  items = toggle(items, items[1].id);
  assert.deepEqual(visible(items, "active").map((i) => i.text), ["Open"]);
  assert.deepEqual(visible(items, "done").map((i) => i.text), ["Finished"]);
  assert.equal(visible(items, "all").length, 2);
});
"#;

const FILTER_CSS: &str = r##"

#filters {
  display: flex;
  gap: 0.4rem;
  margin-top: 0.75rem;
}

#filters button[aria-pressed="false"] {
  background: none;
  color: var(--muted);
}
"##;

const CLEAR_FN: &str = r#"

/** The list without the items that are done. */
export function clearDone(items) {
  return items.filter((item) => !item.done);
}
"#;

const CLEAR_TEST: &str = r#"

test("clears the items that are done", () => {
  let items = addItem(addItem([], "Keep"), "Drop");
  items = toggle(items, items[1].id);
  assert.deepEqual(clearDone(items).map((i) => i.text), ["Keep"]);
});
"#;

const ALL_DONE_TEST: &str = r#"

test("says when everything is done", () => {
  assert.equal(countLabel(0), "All done!");
});
"#;

const DARK_CSS: &str = "/* Darker colours when the system is in dark mode; style.css has the light ones. */
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #161412;
    --fg: #ece7e1;
    --muted: #9a938b;
    --line: #2c2824;
  }
}
";

const PRINT_CSS: &str = "/* Printing: only the list, black on white. */
form,
nav,
li button,
li input,
#clear {
  display: none;
}

body {
  background: white;
  color: black;
}

main {
  max-width: none;
  margin: 0;
}
";

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn agent(dir: &Path) -> Agent {
        Agent {
            session_id: "demo-test".into(),
            cwd: dir.to_owned(),
            first_prompt: None,
            hook: None,
            transcript: Some(dir.join(".transcript.jsonl")),
            entry: 0,
            // Auto: runs the tests without asking.
            mode: 3,
            job: None,
            delay: Duration::ZERO,
            role: Role::Worker,
            by_hand: Vec::new(),
            reviewed: None,
            chat: false,
            asked: 0,
            queued: VecDeque::new(),
        }
    }

    fn template(dir: &Path) {
        for (name, text) in crate::services::tutorial::TEMPLATE {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    fn tests_pass(dir: &Path) -> Option<bool> {
        let node = Command::new("sh").args(["-c", "command -v node"]).output().ok()?;
        if !node.status.success() {
            return None;
        }
        Some(
            Command::new("node")
                .arg("--test")
                .current_dir(dir)
                .output()
                .unwrap()
                .status
                .success(),
        )
    }

    #[test]
    fn knows_the_assistant_by_its_system_prompt() {
        assert_eq!(
            Role::of(Some("You are the assistant of the project “x” in Stithy")),
            Role::Assistant
        );
        assert_eq!(Role::of(Some("You are the assistant on task #3 “x”")), Role::Worker);
        assert_eq!(Role::of(Some("You work on task #3.")), Role::Worker);
        assert_eq!(Role::of(None), Role::Worker);
        assert_eq!(
            task_title("Add a task: show the date.").as_deref(),
            Some("Show the date")
        );
        assert_eq!(
            task_title("please create a task “Undo a delete”").as_deref(),
            Some("Undo a delete")
        );
        assert_eq!(task_title("What's on the board?"), None);
        let digest = "By task:\n- #1 “Fix the item counter” (done):\n  - Code review: commands run by hand — In Terminal 1\n\
                      - #3 “Other” (not done yet):\n  - Review: sent back by a person — x\n";
        assert_eq!(tasks_with_friction(digest, "commands run by hand"), vec![1]);
    }

    #[test]
    fn the_assistant_reads_what_a_reply_asks_of_its_proposal() {
        let wish = |text: &str| Revision::of(text);
        assert_eq!(
            wish("Call it “Check it” please"),
            Revision {
                label: Some("Check it".into()),
                automatic: false
            }
        );
        assert_eq!(wish(r#"name it "Tests""#).label.as_deref(), Some("Tests"));
        assert_eq!(
            wish("Could it run automatically?"),
            Revision {
                label: None,
                automatic: true
            }
        );
        assert!(wish("every time a task comes in").automatic);
        assert_eq!(wish("Why node --test?"), Revision::default());

        // Nothing it can change: it says what it can, and proposes nothing.
        let dir = tempfile::tempdir().unwrap();
        let mut assistant = agent(dir.path());
        let answer = assistant.review_workflow(&format!(
            "{REPLY_PREFIX}\n\nWhy node --test?\n\nRevise it (propose_workflow again) or explain why not."
        ));
        assert!(answer.contains("in quotes"), "{answer}");
    }

    #[test]
    fn reads_prompts_like_stithys_workflows() {
        assert_eq!(
            ask_of("Review the changes for task #3: x", false),
            Ask::Review { again: false }
        );
        assert_eq!(
            ask_of(
                "Review the changes for task #3: x\n\nThis is a re-review: in round 1",
                false
            ),
            Ask::Review { again: true }
        );
        assert_eq!(
            ask_of("The builder worked on your review. Their summary:\nDone.", false),
            Ask::Review { again: true }
        );
        assert_eq!(
            ask_of("…Investigate the codebase and write an implementation plan. …", false),
            Ask::Plan
        );
        assert_eq!(ask_of("The plan is approved. Implement it now:", true), Ask::Build);
        assert_eq!(ask_of("thanks, also handle empty lists", true), Ask::Feedback);
        assert_eq!(ask_of("write me a poem", false), Ask::Chat);
        assert_eq!(
            ask_of(
                "[Stithy] Task #3 is in Review; nothing new in its activity.\n\nThe user writes:\n\nWhere are we?",
                true
            ),
            Ask::TaskChat
        );
        assert_eq!(Job::find("Task #1: Fix the item counter"), Some(Job::Counter));
        assert_eq!(Job::find("Add a Clear done button"), Some(Job::ClearDone));
    }

    #[test]
    fn does_the_tutorials_tasks_for_real() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        template(dir);
        assert!(
            !tests_pass(dir).unwrap_or(false),
            "the counter test fails before the fix"
        );
        let mut a = agent(dir);
        let reply = a.work("You are working on task #1: Fix the item counter\n\nImplement it.");
        assert!(reply.starts_with("Fixed the item counter"), "{reply}");
        a.work("Please also say when everything is done");
        for prompt in [
            "Work on Add filters: All, Active, Done",
            "Work on Add a Clear done button",
            "Task #4: Dark mode and print styles\n\nYour part (1 of 2): Dark mode",
            "Task #4: Dark mode and print styles\n\nYour part (2 of 2): Print styles",
        ] {
            a.job = None;
            a.work(prompt);
        }
        a.job = Some(Job::ClearDone);
        a.work("The reviewer asked for changes (review round 1 of 3)");
        let app = std::fs::read_to_string(dir.join("app.js")).unwrap();
        assert!(
            app.contains("visible(items, filter)") && app.contains("clearDone(items)") && app.contains(".hidden =")
        );
        assert!(app.contains("import { addItem, countLabel, remaining, remove, toggle, visible, clearDone } from"));
        assert!(dir.join("dark.css").exists() && dir.join("print.css").exists());
        assert!(
            std::fs::read_to_string(dir.join("todo.js"))
                .unwrap()
                .contains("All done!")
        );
        if let Some(pass) = tests_pass(dir) {
            assert!(pass, "the tests pass after the agent's changes");
        }
        // Each change is in the transcript, as Claude would record it.
        let transcript = std::fs::read_to_string(dir.join(".transcript.jsonl")).unwrap();
        let items = tokio::runtime::Runtime::new().unwrap().block_on(async {
            let harnesses = crate::testing::shipped_harnesses().await;
            harnesses
                .get(&stithy_core::HarnessId::DEMO)
                .unwrap()
                .parse_transcript(&transcript)
                .await
        });
        assert!(items.len() > 20, "{}", items.len());

        // Anything else: a note, and nothing changed.
        let mut other = agent(dir);
        assert_eq!(other.work("write me a poem"), NOT_SCRIPTED);
    }
}
