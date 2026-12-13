//! The tokens a transcript records, per model, with their cost.

use std::collections::HashMap;

use serde_json::Value;
use stithy_core::{ModelUsage, TokenUsage, usage};

use crate::prices::{self, Tokens};

fn int(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn usage_of(model: &str, t: &Tokens, reported_cost: Option<f64>) -> TokenUsage {
    let mut u = TokenUsage {
        input: t.input,
        output: t.output,
        cache_read: t.cache_read,
        cache_write: t.cache_write_5m + t.cache_write_1h,
        ..TokenUsage::default()
    };
    match reported_cost.filter(|c| *c > 0.0).or_else(|| prices::cost(model, t)) {
        Some(cost) => u.cost_usd = cost,
        None => u.unpriced_tokens = u.tokens(),
    }
    u
}

/// Claude Code: each response's `message.usage`, priced from the table.
/// A response is written once per content block, all with the same id and
/// usage, so each id counts once (its last line, which is the most complete).
pub fn claude(content: &str) -> Vec<ModelUsage> {
    let mut by_id: HashMap<String, (String, Tokens)> = HashMap::new();
    let mut anonymous = Vec::new();
    for line in content.lines() {
        // Cheap filter before parsing: most lines aren't responses.
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(message) = entry.get("message") else { continue };
        let Some(u) = message.get("usage") else { continue };
        let model = message.get("model").and_then(Value::as_str).unwrap_or_default();
        if model.starts_with('<') {
            continue; // <synthetic>: messages Claude Code made up, not a model's.
        }
        let creation = u.get("cache_creation");
        let (write_5m, write_1h) = match creation {
            Some(c) => (int(c, "ephemeral_5m_input_tokens"), int(c, "ephemeral_1h_input_tokens")),
            None => (int(u, "cache_creation_input_tokens"), 0),
        };
        let tokens = Tokens {
            input: int(u, "input_tokens"),
            output: int(u, "output_tokens"),
            cache_read: int(u, "cache_read_input_tokens"),
            cache_write_5m: write_5m,
            cache_write_1h: write_1h,
            fast: u.get("speed").and_then(Value::as_str) == Some("fast"),
        };
        match message.get("id").and_then(Value::as_str) {
            Some(id) => {
                by_id.insert(id.to_owned(), (model.to_owned(), tokens));
            }
            None => anonymous.push((model.to_owned(), tokens)),
        }
    }
    let mut models = Vec::new();
    for (model, tokens) in by_id.into_values().chain(anonymous) {
        usage::add_to(&mut models, &model, &usage_of(&model, &tokens, None));
    }
    models
}

/// pi and omp: each reply's `usage`, with the cost they computed. Every
/// branch of the session tree counts, since each cost tokens.
pub fn pi(content: &str, provider_prefix: bool) -> Vec<ModelUsage> {
    let mut models = Vec::new();
    for line in content.lines() {
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        let Some(message) = entry.get("message") else { continue };
        if message.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(u) = message.get("usage") else { continue };
        let id = message.get("model").and_then(Value::as_str).unwrap_or("unknown");
        let model = match message.get("provider").and_then(Value::as_str) {
            Some(provider) if provider_prefix && !id.contains('/') => format!("{provider}/{id}"),
            _ => id.to_owned(),
        };
        let tokens = Tokens {
            input: int(u, "input"),
            output: int(u, "output"),
            cache_read: int(u, "cacheRead"),
            cache_write_5m: int(u, "cacheWrite"),
            ..Tokens::default()
        };
        let cost = u.get("cost").and_then(|c| c.get("total")).and_then(Value::as_f64);
        usage::add_to(&mut models, &model, &usage_of(id, &tokens, cost));
    }
    models
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn claude_counts_each_response_once() {
        let line = |id: &str, model: &str, usage: Value| {
            json!({"type": "assistant", "message": {"id": id, "model": model, "usage": usage}}).to_string()
        };
        let content = [
            line(
                "m1",
                "claude-opus-5-5",
                json!({"input_tokens": 10, "output_tokens": 1, "cache_read_input_tokens": 0}),
            ),
            // The same response again, for its next content block.
            line(
                "m1",
                "claude-opus-5-5",
                json!({"input_tokens": 10, "output_tokens": 100, "cache_read_input_tokens": 0}),
            ),
            line(
                "m2",
                "claude-opus-5-5",
                json!({"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 1_000_000,
                       "cache_creation_input_tokens": 300,
                       "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 1_000_000}}),
            ),
            line("m3", "<synthetic>", json!({"input_tokens": 5})),
            line("m4", "some-new-model", json!({"input_tokens": 7, "output_tokens": 3})),
            r#"{"type":"user","message":{"content":"hi"}}"#.into(),
        ]
        .join("\n");
        let models = claude(&content);
        assert_eq!(models.len(), 2, "{models:?}");
        let opus = &models[0].usage;
        assert_eq!(models[0].model, "claude-opus-5-5");
        assert_eq!(
            (opus.input, opus.output, opus.cache_read, opus.cache_write),
            (10, 100, 1_000_000, 1_000_000)
        );
        // 10 × 4 + 100 × 20 per million, a million reads at 0.20, a million 1-hour writes at 8.
        assert!(
            (opus.cost_usd - (0.00204 + 0.20 + 8.0)).abs() < 1e-9,
            "{}",
            opus.cost_usd
        );
        assert_eq!(opus.unpriced_tokens, 0);
        let other = &models[1].usage;
        assert_eq!((other.cost_usd, other.unpriced_tokens), (0.0, 10));
    }

    #[test]
    fn pi_takes_its_own_cost() {
        let content = include_str!("../tests/fixtures/omp-session.jsonl");
        let models = pi(content, true);
        assert_eq!(models.len(), 1, "{models:?}");
        assert_eq!(models[0].model, "anthropic/claude-haiku-4-5");
        let u = &models[0].usage;
        assert!(u.tokens() > 0);
        assert_eq!(u.unpriced_tokens, 0);
        // Its own cost where it gave one, else the price table.
        assert!(u.cost_usd > 0.0);
        let reported = r#"{"type":"message","message":{"role":"assistant","provider":"openai","model":"gpt-x","usage":{"input":100,"output":10,"cost":{"total":0.5}}}}"#;
        let models = pi(reported, false);
        assert_eq!(models[0].model, "gpt-x");
        assert!((models[0].usage.cost_usd - 0.5).abs() < 1e-9);
        let free = r#"{"type":"message","message":{"role":"assistant","provider":"local","model":"llama","usage":{"input":100,"output":10,"cost":{"total":0}}}}"#;
        assert_eq!(pi(free, false)[0].usage.unpriced_tokens, 110);
    }
}
