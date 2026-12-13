//! Tokens and cost an agent used, read from its transcript.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Tokens of one kind or another, and what they cost at API prices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct TokenUsage {
    /// Input tokens not read from the cache.
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    /// What the priced tokens cost, in US dollars at the providers' API prices
    /// (with a subscription, what they would have cost).
    pub cost_usd: f64,
    /// Tokens of models without a known price, not in `cost_usd`.
    #[serde(default)]
    pub unpriced_tokens: i64,
}

impl TokenUsage {
    pub fn tokens(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    pub fn is_empty(&self) -> bool {
        self.tokens() == 0 && self.cost_usd == 0.0
    }

    pub fn add(&mut self, other: &Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.cost_usd += other.cost_usd;
        self.unpriced_tokens += other.unpriced_tokens;
    }

    /// What `self` adds to `before`; never below zero (a transcript that was
    /// rewritten or compacted counts from scratch).
    pub fn since(&self, before: &Self) -> Self {
        let d = |a: i64, b: i64| (a - b).max(0);
        Self {
            input: d(self.input, before.input),
            output: d(self.output, before.output),
            cache_read: d(self.cache_read, before.cache_read),
            cache_write: d(self.cache_write, before.cache_write),
            cost_usd: (self.cost_usd - before.cost_usd).max(0.0),
            unpriced_tokens: d(self.unpriced_tokens, before.unpriced_tokens),
        }
    }
}

/// The usage of one model in a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ModelUsage {
    pub model: String,
    pub usage: TokenUsage,
}

/// The sum over models.
pub fn total(models: &[ModelUsage]) -> TokenUsage {
    let mut sum = TokenUsage::default();
    for m in models {
        sum.add(&m.usage);
    }
    sum
}

/// Adds `usage` to the entry for `model`, keeping the list sorted by model.
pub fn add_to(models: &mut Vec<ModelUsage>, model: &str, usage: &TokenUsage) {
    match models.binary_search_by(|m| m.model.as_str().cmp(model)) {
        Ok(i) => models[i].usage.add(usage),
        Err(i) => models.insert(
            i,
            ModelUsage {
                model: model.to_owned(),
                usage: *usage,
            },
        ),
    }
}

/// Per model, what `now` adds to `before`, leaving out models that added nothing.
pub fn since(now: &[ModelUsage], before: &[ModelUsage]) -> Vec<ModelUsage> {
    now.iter()
        .filter_map(|m| {
            let prior = before
                .iter()
                .find(|b| b.model == m.model)
                .map(|b| b.usage)
                .unwrap_or_default();
            let usage = m.usage.since(&prior);
            (!usage.is_empty()).then(|| ModelUsage {
                model: m.model.clone(),
                usage,
            })
        })
        .collect()
}

/// A price set on the server for models whose id starts with `model`: it
/// replaces the built-in API price, or prices a model without one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ModelPrice {
    /// The start of the model id, e.g. `claude-sonnet-5` or `us.anthropic.`.
    pub model: String,
    /// US dollars per million tokens.
    pub input: f64,
    pub output: f64,
    /// Cache reads; a tenth of the input price when not set.
    #[serde(default)]
    #[ts(optional)]
    pub cache_read: Option<f64>,
}

impl ModelPrice {
    /// What `u`'s tokens cost at this price. Cache writes cost 1.25× the
    /// input price (the transcript's totals don't tell longer-kept ones apart).
    pub fn cost(&self, u: &TokenUsage) -> f64 {
        let cache_read = self.cache_read.unwrap_or(self.input / 10.0);
        (u.input as f64 * self.input
            + u.output as f64 * self.output
            + u.cache_read as f64 * cache_read
            + u.cache_write as f64 * self.input * 1.25)
            / 1_000_000.0
    }
}

/// The price that applies to `model`: the longest matching prefix.
pub fn price_for<'a>(prices: &'a [ModelPrice], model: &str) -> Option<&'a ModelPrice> {
    prices
        .iter()
        .filter(|p| !p.model.is_empty() && model.starts_with(p.model.as_str()))
        .max_by_key(|p| p.model.len())
}

/// `usage` with the server's prices applied where one matches.
pub fn repriced(prices: &[ModelPrice], usage: &[ModelUsage]) -> Vec<ModelUsage> {
    usage
        .iter()
        .map(|m| match price_for(prices, &m.model) {
            Some(p) => ModelUsage {
                model: m.model.clone(),
                usage: TokenUsage {
                    cost_usd: p.cost(&m.usage),
                    unpriced_tokens: 0,
                    ..m.usage
                },
            },
            None => m.clone(),
        })
        .collect()
}

/// An amount for people, the same everywhere: "$4.10", and below a cent
/// "<$0.01" (as the web UI shows run and session costs).
pub fn dollars(usd: f64) -> String {
    if usd > 0.0 && usd < 0.01 {
        return "<$0.01".into();
    }
    format!("${usd:.2}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_prices_replace_the_table() {
        let prices = vec![
            ModelPrice {
                model: "claude".into(),
                input: 1.0,
                output: 2.0,
                cache_read: None,
            },
            ModelPrice {
                model: "claude-x".into(),
                input: 10.0,
                output: 20.0,
                cache_read: Some(0.5),
            },
        ];
        assert_eq!(price_for(&prices, "claude-x-1").unwrap().input, 10.0);
        assert_eq!(price_for(&prices, "claude-y").unwrap().input, 1.0);
        assert!(price_for(&prices, "gpt").is_none());
        let used = vec![ModelUsage {
            model: "claude-x-1".into(),
            usage: TokenUsage {
                input: 1_000_000,
                output: 1_000_000,
                cache_read: 2_000_000,
                cache_write: 1_000_000,
                cost_usd: 0.0,
                unpriced_tokens: 5_000_000,
            },
        }];
        let r = repriced(&prices, &used);
        assert!((r[0].usage.cost_usd - (10.0 + 20.0 + 1.0 + 12.5)).abs() < 1e-9);
        assert_eq!(r[0].usage.unpriced_tokens, 0);
    }

    #[test]
    fn dollars_for_people() {
        assert_eq!(dollars(4.1), "$4.10");
        assert_eq!(dollars(0.0), "$0.00");
        assert_eq!(dollars(0.01), "$0.01");
        assert_eq!(dollars(0.00800954), "<$0.01");
        assert_eq!(dollars(0.0123), "$0.01");
        assert_eq!(dollars(0.25), "$0.25");
    }

    fn u(input: i64, cost: f64) -> TokenUsage {
        TokenUsage {
            input,
            cost_usd: cost,
            ..TokenUsage::default()
        }
    }

    #[test]
    fn differences_per_model() {
        let mut before = Vec::new();
        add_to(&mut before, "b", &u(10, 0.1));
        let mut now = before.clone();
        add_to(&mut now, "b", &u(5, 0.05));
        add_to(&mut now, "a", &u(3, 0.0));
        let diff = since(&now, &before);
        assert_eq!(diff.len(), 2);
        assert_eq!(diff[0].model, "a");
        assert_eq!(diff[1].usage.input, 5);
        assert!((diff[1].usage.cost_usd - 0.05).abs() < 1e-9);
        assert_eq!(total(&now).input, 18);
        // A shorter transcript never gives negative usage.
        assert!(since(&before, &now).is_empty());
    }
}
