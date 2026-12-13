//! The places of a workflow (a state, or a stage of one) and which of them
//! a person decides in.

use crate::{Step, Workflow};

impl Workflow {
    /// Places where a person decides: states between the first and the last
    /// (for a state with stages, each of its stages, as `state:stage`), with
    /// buttons, none of them for agents, and no agent started on arrival.
    pub fn gate_states(&self) -> Vec<String> {
        let inner = self.states.len().saturating_sub(1);
        let mut out = Vec::new();
        for (i, s) in self.states.iter().enumerate() {
            if i == 0 || i >= inner || s.id == self.initial {
                continue;
            }
            if s.stages.is_empty() {
                if self.decided_by_a_person(&s.id, None) {
                    out.push(s.id.clone());
                }
                continue;
            }
            for stage in &s.stages {
                if self.decided_by_a_person(&s.id, Some(&stage.id)) {
                    out.push(place_key(&s.id, Some(&stage.id)));
                }
            }
        }
        out
    }

    fn decided_by_a_person(&self, state: &str, stage: Option<&str>) -> bool {
        let here = |n: &&crate::Node| {
            n.state == state && (n.stages.is_empty() || stage.is_some_and(|s| n.stages.iter().any(|x| x == s)))
        };
        let buttons: Vec<_> = self
            .nodes
            .iter()
            .filter(here)
            .filter_map(|n| match n.step {
                Step::Button { by, .. } => Some(by.people()),
                _ => None,
            })
            .collect();
        // What runs when the task arrives here: entering the state (into its
        // first stage), or entering this stage.
        let first = self.first_stage(state) == stage;
        let starts_agent = self
            .nodes
            .iter()
            .filter(here)
            .filter(|n| matches!(n.step, Step::Entered { .. }) && (first || !n.stages.is_empty()))
            .flat_map(|t| self.chain(&t.id))
            .any(|n| matches!(n.step, Step::StartSession { .. } | Step::SendPrompt { .. }));
        // Only people press its buttons, and no agent starts on arrival.
        !buttons.is_empty() && buttons.iter().all(|people| *people) && !starts_agent
    }
}

/// How a place is named where friction, time and usage are kept per place:
/// the state, or `state:stage`.
pub fn place_key(state: &str, stage: Option<&str>) -> String {
    match stage {
        Some(stage) => format!("{state}:{stage}"),
        None => state.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_persons_steps_are_detected() {
        assert_eq!(
            Workflow::plan_build_review().gate_states(),
            ["plan_review", "code_review"]
        );
        assert_eq!(Workflow::build_review().gate_states(), ["review:yours"]);
        assert_eq!(
            Workflow::pull_request_flow().gate_states(),
            ["review:yours", "pull_request:commits", "pull_request:comments"]
        );
        assert_eq!(
            Workflow::plan_build_review().gate_states(),
            ["plan_review", "code_review"]
        );
        assert!(Workflow::simple().gate_states().is_empty());
    }
}
