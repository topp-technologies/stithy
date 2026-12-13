//! What workflows and automations share about their graphs: how a node
//! ended (the outcome its edges go on by) and the test of an `If` node.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// How a node ended, and so which of its edges go on.
///
/// Saved as a word: `done`, `failed`, `yes`, `no`, or the name of the way a
/// decision took (any other word).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, TS)]
#[ts(
    rename = "FlowOutcome",
    type = "\"done\" | \"failed\" | \"yes\" | \"no\" | (string & {})"
)]
pub enum Outcome {
    /// A trigger fired, a step did its part.
    #[default]
    Done,
    /// A step failed: a command's exit or time, an agent that couldn't, an
    /// action that went wrong.
    Failed,
    /// An `If` held.
    Yes,
    /// An `If` didn't hold.
    No,
    /// A decision took the way with this name.
    Choice(String),
}

/// The words outcomes are saved as; a decision's ways are named otherwise.
pub const RESERVED_OUTCOMES: &[&str] = &["done", "failed", "yes", "no"];

impl Outcome {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Yes => "yes",
            Self::No => "no",
            Self::Choice(name) => name,
        }
    }

    /// From its saved word.
    pub fn parse(word: &str) -> Self {
        match word {
            "done" => Self::Done,
            "failed" => Self::Failed,
            "yes" => Self::Yes,
            "no" => Self::No,
            other => Self::Choice(other.to_owned()),
        }
    }

    /// For messages: "then", "if it fails", "yes", "no", or the way's name.
    pub fn words(&self) -> &str {
        match self {
            Self::Done => "then",
            Self::Failed => "if it fails",
            Self::Yes => "yes",
            Self::No => "no",
            Self::Choice(name) => name,
        }
    }
}

impl Serialize for Outcome {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Outcome {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let word = String::deserialize(d)?;
        if word.trim().is_empty() {
            return Err(serde::de::Error::custom("an outcome is a word"));
        }
        Ok(Self::parse(&word))
    }
}

/// What an `If` tests its text for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "FlowTest")]
pub enum Test {
    /// It contains the pattern, in any case.
    Contains,
    /// The pattern, a regular expression, matches somewhere in it.
    Matches,
    /// It is empty (or only spaces).
    Empty,
}

/// `{{output}}`: an `If` tests what the step before passed on, unless told otherwise.
pub fn output_value() -> String {
    "{{output}}".into()
}

/// Whether `text` passes `test` with `pattern`; a bad regular expression is an error.
pub fn passes(test: Test, pattern: &str, text: &str) -> Result<bool, String> {
    Ok(match test {
        Test::Empty => text.trim().is_empty(),
        Test::Contains => text.to_lowercase().contains(&pattern.to_lowercase()),
        // In any case, as Contains.
        Test::Matches => regex_automata::meta::Regex::builder()
            .syntax(regex_automata::util::syntax::Config::new().case_insensitive(true))
            .build(pattern)
            .map_err(|e| {
                format!(
                    "the pattern isn't a regular expression ({})",
                    regex_error(&e.syntax_error().map_or_else(|| e.to_string(), ToString::to_string))
                )
            })?
            .is_match(text),
    })
}

/// Whether an `If`'s test can run: something to look for, a pattern that parses.
pub fn check_test(test: Test, pattern: &str) -> Result<(), String> {
    match test {
        Test::Empty => Ok(()),
        _ if pattern.trim().is_empty() => Err("enter what to look for".into()),
        Test::Matches => passes(test, pattern, "").map(|_| ()),
        Test::Contains => Ok(()),
    }
}

/// The gist of a regex error: its last "error: …" line, without the engine's framing.
pub fn regex_error(full: &str) -> String {
    full.lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("error: "))
        .unwrap_or_else(|| full.trim_start_matches("error parsing pattern 0: "))
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_and_their_errors() {
        assert_eq!(passes(Test::Contains, "FAIL", "tests failed"), Ok(true));
        assert_eq!(passes(Test::Matches, r"^\d+ passed$", "12 passed"), Ok(true));
        assert_eq!(passes(Test::Matches, "^fail", "FAILED: 2"), Ok(true));
        assert_eq!(passes(Test::Empty, "", "  \n"), Ok(true));
        assert_eq!(passes(Test::Empty, "", "x"), Ok(false));
        let err = check_test(Test::Matches, "[a").unwrap_err();
        assert!(err.contains("unclosed character class"), "{err}");
        assert_eq!(check_test(Test::Contains, "  "), Err("enter what to look for".into()));
        assert_eq!(check_test(Test::Empty, ""), Ok(()));
    }

    #[test]
    fn outcomes_are_words() {
        for (o, w) in [
            (Outcome::Done, "\"done\""),
            (Outcome::No, "\"no\""),
            (Outcome::Choice("skip_review".into()), "\"skip_review\""),
        ] {
            assert_eq!(serde_json::to_string(&o).unwrap(), w);
            assert_eq!(serde_json::from_str::<Outcome>(w).unwrap(), o);
        }
        assert!(serde_json::from_str::<Outcome>("\"\"").is_err());
    }
}
