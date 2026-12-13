//! What Anthropic models cost per token, to put a price on Claude Code's
//! transcripts (which record tokens, not money).
//!
//! First-party API prices in US dollars per million tokens, as published on
//! platform.claude.com/docs/en/about-claude/pricing (checked 2026-11-07).
//! With a subscription they are what the tokens would have cost; on Bedrock
//! or Vertex the real prices differ.

/// One model's prices, $ per million tokens.
struct Price {
    /// Matched against the start of the model id (`claude-opus-5-5[1m]` is Opus 5.5).
    prefix: &'static str,
    input: f64,
    output: f64,
    /// Cache reads; most models charge a tenth of the input price.
    cache_read: f64,
    /// Prices of a request whose input exceeds `LONG_INPUT` tokens, if they differ.
    long: Option<(f64, f64)>,
}

/// Input tokens above which a model's long-context prices apply.
const LONG_INPUT: i64 = 100_000;

const fn p(prefix: &'static str, input: f64, output: f64) -> Price {
    Price {
        prefix,
        input,
        output,
        cache_read: input / 10.0,
        long: None,
    }
}

/// Longer prefixes first, so `claude-opus-5-5` isn't taken for `claude-opus-5`.
const PRICES: &[Price] = &[
    Price {
        cache_read: 0.25,
        ..p("claude-fable-5-1", 10.0, 50.0)
    },
    Price {
        cache_read: 0.25,
        ..p("claude-mythos-5-1", 10.0, 50.0)
    },
    p("claude-fable-5", 10.0, 50.0),
    p("claude-mythos-5", 10.0, 50.0),
    // Opus 5.5 and Sonnet 5.5 read the cache at 0.05× the input price.
    Price {
        cache_read: 0.20,
        ..p("claude-opus-5-5", 4.0, 20.0)
    },
    p("claude-opus-5", 5.0, 25.0),
    p("claude-opus-4-8", 5.0, 25.0),
    p("claude-opus-4-7", 5.0, 25.0),
    p("claude-opus-4-6", 5.0, 25.0),
    p("claude-opus-4-5", 5.0, 25.0),
    Price {
        cache_read: 0.10,
        ..p("claude-sonnet-5-5", 2.0, 10.0)
    },
    p("claude-sonnet-5", 2.0, 10.0),
    p("claude-sonnet-4-6", 3.0, 15.0),
    p("claude-sonnet-4-5", 3.0, 15.0),
    Price {
        long: Some((0.50, 2.50)),
        ..p("claude-haiku-5-5", 0.10, 0.50)
    },
    p("claude-haiku-4-5", 1.0, 5.0),
];

/// The built-in prices, for showing them (long-context prices left out).
pub fn table() -> Vec<crate::usage::ModelPrice> {
    PRICES
        .iter()
        .map(|p| crate::usage::ModelPrice {
            model: p.prefix.into(),
            input: p.input,
            output: p.output,
            cache_read: Some(p.cache_read),
        })
        .collect()
}

/// The tokens of one model response, as its usage reports them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tokens {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    /// Cache writes kept 5 minutes (1.25× the input price).
    pub cache_write_5m: i64,
    /// Cache writes kept an hour (2× the input price).
    pub cache_write_1h: i64,
    /// Fast mode, at twice the price.
    pub fast: bool,
}

/// What one response cost, or `None` for a model without a known price.
pub fn cost(model: &str, t: &Tokens) -> Option<f64> {
    let model = model.strip_prefix("anthropic/").unwrap_or(model);
    let price = PRICES.iter().find(|p| model.starts_with(p.prefix))?;
    let all_input = t.input + t.cache_read + t.cache_write_5m + t.cache_write_1h;
    let (input, output, cache_read) = match price.long {
        Some((input, output)) if all_input > LONG_INPUT => (input, output, input / 10.0),
        _ => (price.input, price.output, price.cache_read),
    };
    let per_million = t.input as f64 * input
        + t.output as f64 * output
        + t.cache_read as f64 * cache_read
        + t.cache_write_5m as f64 * input * 1.25
        + t.cache_write_1h as f64 * input * 2.0;
    let speed = if t.fast { 2.0 } else { 1.0 };
    Some(per_million / 1_000_000.0 * speed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn prices_by_model() {
        let million_in = Tokens {
            input: 1_000_000,
            ..Tokens::default()
        };
        assert!(close(cost("claude-opus-5-5", &million_in), 4.0));
        assert!(close(cost("claude-opus-5-5[1m]", &million_in), 4.0));
        assert!(close(cost("claude-opus-5", &million_in), 5.0));
        assert!(close(cost("anthropic/claude-sonnet-5-5", &million_in), 2.0));
        assert_eq!(cost("gpt-5", &million_in), None);
        assert_eq!(cost("<synthetic>", &million_in), None);
    }

    #[test]
    fn caches_fast_mode_and_long_inputs() {
        let t = Tokens {
            cache_read: 1_000_000,
            cache_write_5m: 1_000_000,
            cache_write_1h: 1_000_000,
            ..Tokens::default()
        };
        // 0.20 + 4 × 1.25 + 4 × 2
        assert!(close(cost("claude-opus-5-5", &t), 13.2));
        // Sonnet 5.5 reads at 0.05× too: 0.1 + 2.5 + 4
        assert!(close(cost("claude-sonnet-5-5", &t), 6.6));
        // Sonnet 5 at the usual tenth: 0.2 + 2.5 + 4
        assert!(close(cost("claude-sonnet-5", &t), 6.7));
        let fast = Tokens {
            output: 1_000_000,
            fast: true,
            ..Tokens::default()
        };
        assert!(close(cost("claude-opus-5-5", &fast), 40.0));
        let short = Tokens {
            input: 50_000,
            ..Tokens::default()
        };
        assert!(close(cost("claude-haiku-5-5", &short), 0.005));
        let long = Tokens {
            input: 200_000,
            ..Tokens::default()
        };
        assert!(close(cost("claude-haiku-5-5", &long), 0.1));
    }
}
