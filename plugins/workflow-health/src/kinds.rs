//! The kinds of friction: what each is called, and how much it counts.

#[cfg(test)]
pub const ALL: [&str; 10] = [
    "round_limit",
    "sent_back",
    "step_failed",
    "agent_crashed",
    "agent_stuck",
    "manual_move",
    "change_request",
    "noted",
    "by_hand",
    "gate_refused",
];

/// How much it counts in the health numbers.
pub fn weight(kind: &str) -> i64 {
    match kind {
        "round_limit" => 3,
        "sent_back" | "step_failed" | "agent_crashed" | "noted" => 2,
        _ => 1,
    }
}

/// In words, for people and the reviewer.
pub fn label(kind: &str) -> &'static str {
    match kind {
        "round_limit" => "review hit its round limit",
        "sent_back" => "sent back by a person",
        "step_failed" => "a step failed",
        "agent_crashed" => "an agent crashed",
        "agent_stuck" => "an agent got stuck",
        "manual_move" => "moved by hand",
        "change_request" => "change asked for in the chat",
        "noted" => "the user complained",
        "by_hand" => "commands run by hand",
        "gate_refused" => "a gate refused a move",
        _ => "something else",
    }
}

/// The kind an event of the core's records; `task.feedback` says its own.
pub fn of_event(event: &str, kind: Option<&str>) -> Option<&'static str> {
    Some(match event {
        "step.failed" => "step_failed",
        "gate.refused" => "gate_refused",
        "rounds.used_up" => "round_limit",
        "terminal.closed" => "by_hand",
        "task.feedback" => match kind? {
            "noted" => "noted",
            "change_request" => "change_request",
            _ => return None,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_words_and_a_weight() {
        for k in ALL {
            assert_ne!(label(k), "something else", "{k}");
            assert!(weight(k) >= 1);
        }
        assert_eq!(of_event("task.feedback", Some("noted")), Some("noted"));
        assert_eq!(of_event("task.feedback", None), None);
        assert_eq!(of_event("rounds.used_up", None), Some("round_limit"));
    }
}
