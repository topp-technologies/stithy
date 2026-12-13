//! Reads harness transcripts (JSON lines) into chat items for the web UI.
//! Unknown entry types are skipped, so newer harness versions degrade to
//! showing less rather than failing.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use stithy_core::{ChatImage, ChatItem, ImageData};

use crate::clip;

/// Tool output beyond this is cut; the UI shows output collapsed anyway.
const MAX_OUTPUT_CHARS: usize = 8_000;

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn ts(entry: &Value) -> Option<String> {
    str_of(entry, "timestamp").map(str::to_owned)
}

/// One-line description of a tool call from its input.
pub(crate) fn tool_summary(input: &Value) -> Option<String> {
    [
        "command",
        "file_path",
        "path",
        "pattern",
        "query",
        "url",
        "description",
        "prompt",
    ]
    .iter()
    .find_map(|key| str_of(input, key))
    .map(|detail| clip(detail, 120))
}

fn truncate(text: String) -> String {
    let total = text.chars().count();
    if total <= MAX_OUTPUT_CHARS {
        return text;
    }
    let kept: String = text.chars().take(MAX_OUTPUT_CHARS).collect();
    format!("{kept}\n… ({} more characters)", total - MAX_OUTPUT_CHARS)
}

/// Text of a content field that is either a string or a list of blocks.
fn content_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| match str_of(b, "type") {
                Some("text") => str_of(b, "text").map(str::to_owned),
                Some("image") => Some("[image]".to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Text of the text blocks only.
fn text_blocks(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| str_of(b, "type") == Some("text"))
            .filter_map(|b| str_of(b, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// References to the image blocks of an entry's content.
fn image_refs(entry: Option<&str>, content: &Value) -> Vec<ChatImage> {
    let (Some(entry), Value::Array(blocks)) = (entry, content) else {
        return Vec::new();
    };
    let count = blocks.iter().filter(|b| str_of(b, "type") == Some("image")).count();
    (0..count)
        .map(|index| ChatImage {
            entry: entry.to_owned(),
            index,
        })
        .collect()
}

/// The `index`th image block of a content list.
fn nth_image(content: &Value, index: usize) -> Option<&Value> {
    content
        .as_array()?
        .iter()
        .filter(|b| str_of(b, "type") == Some("image"))
        .nth(index)
}

/// Text between `<tag>` and `</tag>`.
fn tag_content<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let start = text.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = text[start..].find(&format!("</{tag}>"))? + start;
    Some(text[start..end].trim())
}

/// What the chat says where the model stopped at its output limit.
fn cut_off_text(limit: Option<u64>) -> String {
    let at = limit.map_or_else(String::new, |n| format!(" ({n} tokens)"));
    format!("Cut off: the model reached its output limit{at}. Ask it to continue, or use a model with a higher limit.")
}

fn notice(text: impl Into<String>, error: bool) -> ChatItem {
    ChatItem::Notice {
        text: text.into(),
        error,
    }
}

/// Collects items and fills in tool results as they arrive.
#[derive(Default)]
struct Builder {
    items: Vec<ChatItem>,
    tools: HashMap<String, usize>,
}

impl Builder {
    fn push(&mut self, item: ChatItem) {
        if let ChatItem::Tool { id, .. } = &item {
            self.tools.insert(id.clone(), self.items.len());
        }
        self.items.push(item);
    }

    fn tool_result(&mut self, id: &str, text: String, error: bool, agent: Option<String>) {
        let Some(&index) = self.tools.get(id) else { return };
        if let ChatItem::Tool {
            output,
            is_error,
            subagent,
            ..
        } = &mut self.items[index]
        {
            *output = Some(truncate(text));
            *is_error = error;
            if agent.is_some() {
                *subagent = agent;
            }
        }
    }

    fn tool(&mut self, id: &str, name: &str, input: Value, ts: Option<String>) {
        self.push(ChatItem::Tool {
            id: id.to_owned(),
            name: name.to_owned(),
            summary: tool_summary(&input),
            input,
            output: None,
            is_error: false,
            subagent: None,
            ts,
        });
    }
}

/// Claude Code: `~/.claude/projects/<cwd>/<session>.jsonl` and sub-agent files.
pub fn parse_claude(content: &str) -> Vec<ChatItem> {
    let mut b = Builder::default();
    let mut seen = HashSet::new();
    for line in content.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(uuid) = str_of(&entry, "uuid")
            && !seen.insert(uuid.to_owned())
        {
            continue;
        }
        match str_of(&entry, "type") {
            Some("user") => claude_user(&mut b, &entry),
            Some("assistant") => claude_assistant(&mut b, &entry),
            Some("system") if str_of(&entry, "subtype") == Some("compact_boundary") => {
                b.push(notice("Conversation compacted", false));
            }
            _ => {}
        }
    }
    b.items
}

fn claude_user(b: &mut Builder, entry: &Value) {
    if entry.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return;
    }
    if entry.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let Some(content) = entry.get("message").and_then(|m| m.get("content")) else {
        return;
    };
    match content {
        Value::String(text) => claude_user_text(b, text, ts(entry)),
        Value::Array(blocks) => {
            let first = b.items.len();
            let agent = entry
                .get("toolUseResult")
                .and_then(|r| str_of(r, "agentId"))
                .map(str::to_owned);
            for block in blocks {
                match str_of(block, "type") {
                    Some("tool_result") => {
                        let id = str_of(block, "tool_use_id").unwrap_or_default();
                        let text = block.get("content").map(content_text).unwrap_or_default();
                        let error = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        b.tool_result(id, text, error, agent.clone());
                    }
                    Some("text") => {
                        if let Some(text) = str_of(block, "text") {
                            claude_user_text(b, text, ts(entry));
                        }
                    }
                    _ => {}
                }
            }
            let images = image_refs(str_of(entry, "uuid"), content);
            if !images.is_empty() {
                // The images belong to the message's text, when it has some.
                match b.items[first..].iter_mut().find(|i| matches!(i, ChatItem::User { .. })) {
                    Some(ChatItem::User { images: refs, .. }) => *refs = images,
                    _ => b.push(ChatItem::User {
                        text: String::new(),
                        ts: ts(entry),
                        images,
                    }),
                }
            }
        }
        _ => {}
    }
}

/// An image of a Claude Code transcript.
pub fn claude_image(content: &str, image: &ChatImage) -> Option<ImageData> {
    content.lines().find_map(|line| {
        if !line.contains(&image.entry) {
            return None;
        }
        let entry = serde_json::from_str::<Value>(line).ok()?;
        if str_of(&entry, "uuid") != Some(image.entry.as_str()) {
            return None;
        }
        let source = nth_image(entry.get("message")?.get("content")?, image.index)?.get("source")?;
        if str_of(source, "type") != Some("base64") {
            return None;
        }
        Some(ImageData {
            media_type: str_of(source, "media_type").unwrap_or("image/png").to_owned(),
            data: str_of(source, "data")?.to_owned(),
        })
    })
}

/// An image of a pi transcript.
pub fn pi_image(content: &str, image: &ChatImage) -> Option<ImageData> {
    content.lines().find_map(|line| {
        if !line.contains(&image.entry) {
            return None;
        }
        let entry = serde_json::from_str::<Value>(line).ok()?;
        if str_of(&entry, "id") != Some(image.entry.as_str()) {
            return None;
        }
        let block = nth_image(entry.get("message")?.get("content")?, image.index)?;
        Some(ImageData {
            media_type: str_of(block, "mimeType").unwrap_or("image/png").to_owned(),
            data: str_of(block, "data")?.to_owned(),
        })
    })
}

/// Plain prompts, or the markup Claude Code uses for commands and notifications.
fn claude_user_text(b: &mut Builder, text: &str, ts: Option<String>) {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.starts_with("<local-command-caveat>") || trimmed.starts_with("<system-reminder>") {
        return;
    }
    if let Some(name) = tag_content(trimmed, "command-name") {
        let args = tag_content(trimmed, "command-args").unwrap_or("");
        b.push(notice(format!("{name} {args}").trim_end(), false));
    } else if trimmed.starts_with("<local-command-stdout>") || trimmed.starts_with("<local-command-stderr>") {
        let out = tag_content(trimmed, "local-command-stdout")
            .or_else(|| tag_content(trimmed, "local-command-stderr"))
            .unwrap_or("");
        if !out.is_empty() {
            b.push(notice(out, false));
        }
    } else if trimmed.starts_with("<task-notification>") {
        let summary = tag_content(trimmed, "summary").unwrap_or("A background task finished");
        b.push(notice(summary, false));
    } else if let Some(cmd) = tag_content(trimmed, "bash-input") {
        b.push(notice(format!("! {cmd}"), false));
    } else if trimmed.starts_with("<bash-stdout>") || trimmed.starts_with("<bash-stderr>") {
        let out = [tag_content(trimmed, "bash-stdout"), tag_content(trimmed, "bash-stderr")]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !out.is_empty() {
            b.push(notice(out, false));
        }
    } else if trimmed.starts_with("[Request interrupted") {
        b.push(notice("Interrupted by the user", false));
    } else {
        b.push(ChatItem::User {
            text: strip_paste_markers(text),
            ts,
            images: Vec::new(),
        });
    }
}

/// Claude Code wraps pasted text (how Stithy delivers prompts) in
/// `<pasted_content id="N">…</pasted_content id="N">`; the chat shows it plain.
fn strip_paste_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = ["<pasted_content", "</pasted_content"]
        .iter()
        .filter_map(|m| rest.find(m))
        .min()
    {
        let Some(len) = rest[start..].find('>') else { break };
        out.push_str(&rest[..start]);
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out.trim().to_owned()
}

fn claude_assistant(b: &mut Builder, entry: &Value) {
    let Some(message) = entry.get("message") else { return };
    let api_error = entry.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true);
    let Some(Value::Array(blocks)) = message.get("content") else {
        return;
    };
    for block in blocks {
        match str_of(block, "type") {
            Some("text") => {
                let text = str_of(block, "text").unwrap_or_default();
                if text.trim().is_empty() {
                    continue;
                }
                if api_error {
                    b.push(notice(text, true));
                } else {
                    b.push(ChatItem::Assistant {
                        text: text.to_owned(),
                        ts: ts(entry),
                    });
                }
            }
            Some("thinking") => {
                let text = str_of(block, "thinking").unwrap_or_default();
                if !text.trim().is_empty() {
                    b.push(ChatItem::Thinking { text: text.to_owned() });
                }
            }
            Some("tool_use") => {
                let id = str_of(block, "id").unwrap_or_default();
                let name = str_of(block, "name").unwrap_or("tool");
                let input = block.get("input").cloned().unwrap_or(Value::Null);
                b.tool(id, name, input, ts(entry));
            }
            _ => {}
        }
    }
}

/// claude: the model of the last reply (synthetic ones are named `<synthetic>`).
pub fn claude_model(content: &str) -> Option<String> {
    content.lines().rev().find_map(|line| {
        let entry = serde_json::from_str::<Value>(line).ok()?;
        if str_of(&entry, "type") != Some("assistant") {
            return None;
        }
        let model = str_of(entry.get("message")?, "model")?;
        (!model.starts_with('<')).then(|| model.to_owned())
    })
}

/// pi: the last model change or the model of the last reply.
pub fn pi_model(content: &str) -> Option<String> {
    content.lines().rev().find_map(|line| {
        let entry = serde_json::from_str::<Value>(line).ok()?;
        match str_of(&entry, "type")? {
            // pi names it `modelId`, omp `model` (`provider/id`).
            "model_change" => str_of(&entry, "modelId")
                .or_else(|| str_of(&entry, "model"))
                .map(str::to_owned),
            "message" => {
                let message = entry.get("message")?;
                (str_of(message, "role") == Some("assistant"))
                    .then(|| str_of(message, "model").map(str::to_owned))
                    .flatten()
            }
            _ => None,
        }
    })
}

/// omp: like pi, with the provider in front (`anthropic/claude-…`), as omp names models.
pub fn omp_model(content: &str) -> Option<String> {
    content.lines().rev().find_map(|line| {
        let entry = serde_json::from_str::<Value>(line).ok()?;
        match str_of(&entry, "type")? {
            "model_change" => str_of(&entry, "model").map(str::to_owned),
            "message" => {
                let message = entry.get("message")?;
                if str_of(message, "role") != Some("assistant") {
                    return None;
                }
                let model = str_of(message, "model")?;
                Some(match str_of(message, "provider") {
                    Some(provider) if !model.contains('/') => format!("{provider}/{model}"),
                    _ => model.to_owned(),
                })
            }
            _ => None,
        }
    })
}

/// pi: a tree of entries; the conversation is the path from the last entry to the root.
pub fn parse_pi(content: &str) -> Vec<ChatItem> {
    let entries: Vec<Value> = content
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let index: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| str_of(e, "id").map(|id| (id, i)))
        .collect();
    let mut path = Vec::new();
    let mut next = entries.iter().rposition(|e| str_of(e, "id").is_some());
    let mut guard = HashSet::new();
    while let Some(i) = next {
        if !guard.insert(i) {
            break;
        }
        path.push(i);
        next = str_of(&entries[i], "parentId").and_then(|p| index.get(p).copied());
    }
    path.reverse();

    let mut b = Builder::default();
    for &i in &path {
        let entry = &entries[i];
        match str_of(entry, "type") {
            Some("message") => {
                if let Some(message) = entry.get("message") {
                    pi_message(&mut b, message, str_of(entry, "id"), ts(entry));
                }
            }
            Some("model_change") => {
                if let Some(model) = str_of(entry, "modelId").or_else(|| str_of(entry, "model")) {
                    b.push(notice(format!("Model: {model}"), false));
                }
            }
            Some("compaction") => b.push(notice("Conversation compacted", false)),
            _ => {}
        }
    }
    b.items
}

fn pi_message(b: &mut Builder, message: &Value, entry: Option<&str>, ts: Option<String>) {
    let content = message.get("content").cloned().unwrap_or(Value::Null);
    match str_of(message, "role") {
        Some("user") => {
            let text = text_blocks(&content);
            let images = image_refs(entry, &content);
            if !text.trim().is_empty() || !images.is_empty() {
                b.push(ChatItem::User { text, ts, images });
            }
        }
        Some("assistant") => {
            if let Value::Array(blocks) = &content {
                for block in blocks {
                    match str_of(block, "type") {
                        Some("text") => {
                            let text = str_of(block, "text").unwrap_or_default();
                            if !text.trim().is_empty() {
                                b.push(ChatItem::Assistant {
                                    text: text.to_owned(),
                                    ts: ts.clone(),
                                });
                            }
                        }
                        Some("thinking") => {
                            let text = str_of(block, "thinking").unwrap_or_default();
                            if !text.trim().is_empty() {
                                b.push(ChatItem::Thinking { text: text.to_owned() });
                            }
                        }
                        Some("toolCall") => {
                            let id = str_of(block, "id").unwrap_or_default();
                            let name = str_of(block, "name").unwrap_or("tool");
                            let input = block.get("arguments").cloned().unwrap_or(Value::Null);
                            b.tool(id, name, input, ts.clone());
                        }
                        _ => {}
                    }
                }
            }
            match str_of(message, "stopReason") {
                Some("error") => {
                    let text = str_of(message, "errorMessage").unwrap_or("The model call failed");
                    b.push(notice(clip(text, 400), true));
                }
                Some("length") => {
                    let limit = message.pointer("/usage/output").and_then(Value::as_u64);
                    b.push(notice(cut_off_text(limit), true));
                }
                _ => {}
            }
        }
        Some("toolResult") => {
            let id = str_of(message, "toolCallId").unwrap_or_default();
            let error = message.get("isError").and_then(Value::as_bool).unwrap_or(false);
            b.tool_result(id, content_text(&content), error, None);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn lines(entries: &[Value]) -> String {
        entries.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn claude_pasted_prompt() {
        let content = lines(&[json!({"type": "user", "uuid": "p1", "message": {"role": "user",
            "content": "\n\n<pasted_content id=\"7\">\nRevise the plan:\n\nshorter\n</pasted_content id=\"7\">\n"}})]);
        assert_eq!(
            parse_claude(&content),
            vec![ChatItem::User {
                text: "Revise the plan:\n\nshorter".into(),
                ts: None,
                images: vec![],
            }]
        );
    }

    #[test]
    fn claude_conversation() {
        let content = lines(&[
            json!({"type": "permission-mode", "permissionMode": "default"}),
            json!({"type": "user", "uuid": "u1", "timestamp": "t1", "message": {"role": "user", "content": "list files"}}),
            json!({"type": "user", "uuid": "u0", "isMeta": true, "message": {"role": "user", "content": "<local-command-caveat>x</local-command-caveat>"}}),
            json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "content": [{"type": "thinking", "thinking": ""}]}}),
            json!({"type": "assistant", "uuid": "a2", "message": {"id": "m1", "content": [
                {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls -la", "description": "List"}}
            ]}}),
            json!({"type": "user", "uuid": "u2", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": "a\nb", "is_error": false}
            ]}}),
            json!({"type": "assistant", "uuid": "a3", "message": {"content": [
                {"type": "tool_use", "id": "t2", "name": "Agent", "input": {"description": "Say hi", "prompt": "hi"}}
            ]}}),
            json!({"type": "user", "uuid": "u3", "toolUseResult": {"agentId": "abc", "status": "async_launched"},
                   "message": {"content": [{"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "launched"}]}]}}),
            json!({"type": "assistant", "uuid": "a3", "message": {"content": [{"type": "text", "text": "dup"}]}}),
            json!({"type": "user", "uuid": "u4", "message": {"content": "<command-name>/model</command-name>\n<command-args>haiku</command-args>"}}),
            json!({"type": "user", "uuid": "u5", "message": {"content": [{"type": "text", "text": "[Request interrupted by user for tool use]"}]}}),
            json!({"type": "assistant", "uuid": "a4", "isApiErrorMessage": true, "message": {"content": [{"type": "text", "text": "API Error: 500"}]}}),
            json!({"type": "assistant", "uuid": "a5", "message": {"content": [{"type": "text", "text": "Done."}]}}),
        ]);
        let items = parse_claude(&content);
        assert_eq!(items.len(), 7, "{items:#?}");
        assert_eq!(
            items[0],
            ChatItem::User {
                text: "list files".into(),
                ts: Some("t1".into()),
                images: vec![],
            }
        );
        match &items[1] {
            ChatItem::Tool {
                name, summary, output, ..
            } => {
                assert_eq!(name, "Bash");
                assert_eq!(summary.as_deref(), Some("ls -la"));
                assert_eq!(output.as_deref(), Some("a\nb"));
            }
            other => panic!("{other:?}"),
        }
        match &items[2] {
            ChatItem::Tool { subagent, output, .. } => {
                assert_eq!(subagent.as_deref(), Some("abc"));
                assert_eq!(output.as_deref(), Some("launched"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(items[3], notice("/model haiku", false));
        assert_eq!(items[4], notice("Interrupted by the user", false));
        assert_eq!(items[5], notice("API Error: 500", true));
        assert!(matches!(&items[6], ChatItem::Assistant { text, .. } if text == "Done."));
    }

    #[test]
    fn claude_images() {
        let content = lines(&[
            json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAA"}},
                {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "BBB"}},
                {"type": "text", "text": "what is this?"}
            ]}}),
            json!({"type": "user", "uuid": "u2", "message": {"role": "user", "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "CCC"}}
            ]}}),
        ]);
        let image = |entry: &str, index| ChatImage {
            entry: entry.into(),
            index,
        };
        assert_eq!(
            parse_claude(&content),
            vec![
                ChatItem::User {
                    text: "what is this?".into(),
                    ts: None,
                    images: vec![image("u1", 0), image("u1", 1)],
                },
                ChatItem::User {
                    text: String::new(),
                    ts: None,
                    images: vec![image("u2", 0)],
                },
            ]
        );
        let jpeg = claude_image(&content, &image("u1", 1)).unwrap();
        assert_eq!((jpeg.media_type.as_str(), jpeg.data.as_str()), ("image/jpeg", "BBB"));
        assert_eq!(claude_image(&content, &image("u2", 0)).unwrap().data, "CCC");
        assert_eq!(claude_image(&content, &image("u2", 1)), None);
        assert_eq!(claude_image(&content, &image("nope", 0)), None);
    }

    #[test]
    fn pi_images() {
        let content = lines(&[
            json!({"type": "message", "id": "m1", "parentId": null, "message": {"role": "user", "content": [
                {"type": "text", "text": "look"},
                {"type": "image", "mimeType": "image/webp", "data": "WWW"}
            ]}}),
        ]);
        let image = ChatImage {
            entry: "m1".into(),
            index: 0,
        };
        assert_eq!(
            parse_pi(&content),
            vec![ChatItem::User {
                text: "look".into(),
                ts: None,
                images: vec![image.clone()],
            }]
        );
        assert_eq!(
            pi_image(&content, &image),
            Some(ImageData {
                media_type: "image/webp".into(),
                data: "WWW".into()
            })
        );
    }

    #[test]
    fn pi_follows_the_current_branch() {
        let content = lines(&[
            json!({"type": "session", "id": "s", "cwd": "/tmp"}),
            json!({"type": "model_change", "id": "1", "parentId": null, "modelId": "sonnet"}),
            json!({"type": "message", "id": "2", "parentId": "1", "message": {"role": "user", "content": [{"type": "text", "text": "hey"}]}}),
            json!({"type": "message", "id": "3", "parentId": "2", "message": {"role": "assistant", "content": [{"type": "text", "text": "abandoned"}]}}),
            json!({"type": "message", "id": "4", "parentId": "2", "message": {"role": "assistant", "content": [
                {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}
            ]}}),
            json!({"type": "message", "id": "5", "parentId": "4", "message": {"role": "toolResult", "toolCallId": "c1", "toolName": "bash",
                   "content": [{"type": "text", "text": "out"}], "isError": true}}),
            json!({"type": "message", "id": "6", "parentId": "5", "message": {"role": "assistant", "content": [], "stopReason": "error", "errorMessage": "400 bad"}}),
            json!({"type": "message", "id": "7", "parentId": "6", "message": {"role": "assistant", "content": [{"type": "text", "text": "Let me think"}],
                   "stopReason": "length", "usage": {"output": 4096}}}),
        ]);
        let items = parse_pi(&content);
        assert_eq!(items.len(), 6, "{items:#?}");
        assert_eq!(items[0], notice("Model: sonnet", false));
        assert!(matches!(&items[1], ChatItem::User { text, .. } if text == "hey"));
        assert!(matches!(&items[2], ChatItem::Tool { output: Some(o), is_error: true, .. } if o == "out"));
        assert_eq!(items[3], notice("400 bad", true));
        assert_eq!(items[5], notice(cut_off_text(Some(4096)), true));
        assert!(cut_off_text(Some(4096)).contains("(4096 tokens)"));
    }

    #[test]
    fn models_from_transcripts() {
        let claude = lines(&[
            json!({"type": "assistant", "message": {"model": "claude-sonnet-5-5", "content": []}}),
            json!({"type": "assistant", "message": {"model": "claude-opus-5-5", "content": []}}),
            json!({"type": "assistant", "message": {"model": "<synthetic>", "content": []}}),
            json!({"type": "user", "message": {"content": "hi"}}),
        ]);
        assert_eq!(claude_model(&claude).as_deref(), Some("claude-opus-5-5"));
        let pi = lines(&[
            json!({"type": "model_change", "id": "1", "modelId": "moonshotai/kimi-k2.6"}),
            json!({"type": "message", "id": "2", "message": {"role": "user", "content": "hi"}}),
        ]);
        assert_eq!(pi_model(&pi).as_deref(), Some("moonshotai/kimi-k2.6"));
        assert_eq!(claude_model(""), None);
    }

    #[test]
    fn long_output_is_cut() {
        let text = truncate("x".repeat(MAX_OUTPUT_CHARS + 10));
        assert!(text.ends_with("(10 more characters)"));
    }
}
