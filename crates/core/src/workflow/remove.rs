//! Taking columns out of a workflow with their wiring: what led into them
//! leads where they led, triggers that only waited for tasks from them go
//! with their chains, and a block (team or built-in) whose columns are all
//! gone takes the nodes it put elsewhere along.

use super::blocks::invalid;
use super::*;

impl Workflow {
    /// This workflow without the columns `ids`. Moves into them go where the
    /// work went from them (the column after, where they move to it).
    pub fn remove_states(&self, ids: &[String]) -> Result<BlockResult, WorkflowError> {
        if ids.is_empty() {
            return invalid("name the columns to remove");
        }
        for id in ids {
            if self.state(id).is_none() {
                return invalid(format!("there is no column {id:?}"));
            }
        }
        if ids.len() >= self.states.len() {
            return invalid("a workflow keeps at least one column");
        }
        let mut wf = self.clone();
        let mut issues = Vec::new();
        // Last first, so a block's columns hand their exits on to each other.
        let mut order: Vec<&String> = ids.iter().collect();
        order.sort_by_key(|id| std::cmp::Reverse(self.states.iter().position(|s| &s.id == *id)));
        order.dedup();
        for id in order {
            wf.remove_state(id, &mut issues);
        }
        wf.validate()?;
        Ok(BlockResult {
            workflow: wf,
            issues,
            back_to: None,
        })
    }

    /// Where work goes on from `id`: the column after it when it moves
    /// there, else the first it moves to in board order, else the column
    /// after it, else the one before.
    fn exit_of(&self, id: &str) -> Option<String> {
        let pos = self.states.iter().position(|s| s.id == id)?;
        let after = self.states.get(pos + 1).map(|s| s.id.clone());
        let mut targets: Vec<&str> = self
            .nodes
            .iter()
            .filter(|n| n.state == id)
            .filter_map(|n| match &n.step {
                Step::MoveTo { to, .. } if to != id => Some(to.as_str()),
                _ => None,
            })
            .collect();
        targets.sort_by_key(|t| self.states.iter().position(|s| s.id == *t));
        if let Some(a) = &after
            && targets.contains(&a.as_str())
        {
            return after;
        }
        let forward = targets
            .iter()
            .find(|t| self.states.iter().position(|s| s.id == **t) > Some(pos));
        forward
            .or(targets.first())
            .map(|t| (*t).to_owned())
            .or(after)
            .or_else(|| pos.checked_sub(1).map(|p| self.states[p].id.clone()))
    }

    fn remove_state(&mut self, id: &str, issues: &mut Vec<BlockIssue>) {
        let name = self.state(id).map_or_else(|| id.to_owned(), |s| s.name.clone());
        let exit = self.exit_of(id);
        let exit_name = exit.as_deref().and_then(|e| self.state(e)).map(|s| s.name.clone());
        let mut gone: HashSet<String> = self
            .nodes
            .iter()
            .filter(|n| n.state == id)
            .map(|n| n.id.clone())
            .collect();
        let refers = |f: &str| f == id || f.split_once(':').is_some_and(|(s, _)| s == id);
        for n in &mut self.nodes {
            if gone.contains(&n.id) {
                continue;
            }
            match &mut n.step {
                Step::MoveTo { to, .. } if to == id => match &exit {
                    // Into the column it's in: that would be no move at all.
                    Some(e) if *e == n.state => {
                        gone.insert(n.id.clone());
                        issues.push(BlockIssue {
                            state: n.state.clone(),
                            node: None,
                            text: format!(
                                "moved tasks on to {name}; nothing comes after it, so that move goes: add one where they should go now"
                            ),
                        });
                    }
                    Some(e) => {
                        *to = e.clone();
                        issues.push(BlockIssue {
                            state: n.state.clone(),
                            node: Some(n.id.clone()),
                            text: format!(
                                "moves to {} instead of {name}",
                                exit_name.clone().unwrap_or_else(|| e.clone())
                            ),
                        });
                    }
                    None => {
                        gone.insert(n.id.clone());
                    }
                },
                Step::RecordRound { then, then_stage, .. } if then.as_deref() == Some(id) => {
                    *then = exit.clone();
                    *then_stage = None;
                }
                Step::Entered { from } if from.iter().any(|f| refers(f)) => {
                    from.retain(|f| !refers(f));
                    // It only waited for tasks from there: it would now fire on any arrival.
                    if from.is_empty() {
                        gone.insert(n.id.clone());
                        issues.push(BlockIssue {
                            state: n.state.clone(),
                            node: Some(n.id.clone()),
                            text: format!("only ran for tasks arriving from {name}: it goes too"),
                        });
                    }
                }
                _ => {}
            }
        }
        // A block whose columns are all gone takes what it put elsewhere.
        let mut origins = Vec::new();
        for mut origin in std::mem::take(&mut self.origins) {
            if let Some(place) = origin.place_mut() {
                place.states.retain(|_, s| s != id);
                if place.states.is_empty() {
                    gone.extend(place.nodes.values().cloned());
                    gone.extend(place.skip_nodes.iter().cloned());
                    continue;
                }
            }
            origins.push(origin);
        }
        self.origins = origins;
        self.remove_chains(gone);
        self.states.retain(|s| s.id != id);
        if self.initial == id {
            self.initial = exit
                .filter(|e| self.state(e).is_some())
                .unwrap_or_else(|| self.states[0].id.clone());
        }
    }

    /// Removes `gone` and what only they led to.
    fn remove_chains(&mut self, mut gone: HashSet<String>) {
        loop {
            let led: HashSet<&str> = self
                .edges
                .iter()
                .filter(|e| gone.contains(&e.from))
                .map(|e| e.to.as_str())
                .collect();
            let orphans: Vec<String> = led
                .into_iter()
                .filter(|to| !gone.contains(*to))
                .filter(|to| !self.edges.iter().any(|e| e.to == *to && !gone.contains(&e.from)))
                .map(str::to_owned)
                .collect();
            if orphans.is_empty() {
                break;
            }
            gone.extend(orphans);
        }
        self.nodes.retain(|n| !gone.contains(&n.id));
        self.edges.retain(|e| !gone.contains(&e.from) && !gone.contains(&e.to));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(wf: &Workflow) -> Vec<&str> {
        wf.states.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn a_removed_block_leaves_its_neighbours_connected() {
        let wf = Workflow::plan_build_review();
        let plan: Vec<String> = wf
            .states
            .iter()
            .filter(|s| s.id.contains("plan"))
            .map(|s| s.id.clone())
            .collect();
        assert!(!plan.is_empty(), "{:?}", ids(&wf));
        let result = wf.remove_states(&plan).unwrap();
        let out = &result.workflow;
        assert!(out.states.iter().all(|s| !s.id.contains("plan")), "{:?}", ids(out));
        // Nothing refers to the removed columns, and it is a valid workflow.
        for n in &out.nodes {
            if let Step::MoveTo { to, .. } = &n.step {
                assert!(out.state(to).is_some(), "{} moves to {to}", n.id);
            }
            if let Step::Entered { from } = &n.step {
                assert!(from.iter().all(|f| !f.contains("plan")), "{}: {from:?}", n.id);
            }
        }
        // What started planning starts the next column instead.
        assert!(
            result.issues.iter().any(|i| i.text.starts_with("moves to")),
            "{:?}",
            result.issues
        );
        assert!(
            out.edges
                .iter()
                .all(|e| out.nodes.iter().any(|n| n.id == e.from) && out.nodes.iter().any(|n| n.id == e.to))
        );
    }

    #[test]
    fn removing_a_column_moves_its_arrivals_on_and_drops_waiters_for_it() {
        let mut wf = Workflow::simple();
        let first = wf.states[0].id.clone();
        let middle = wf.states[1].id.clone();
        let last = wf.states[2].id.clone();
        let node = |id: &str, state: &str, step: Step| Node {
            id: id.into(),
            state: state.into(),
            label: Some(id.into()),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        wf.nodes = vec![
            node(
                "start",
                &first,
                Step::Button {
                    input: None,
                    by: PressedBy::People,
                },
            ),
            node(
                "to-middle",
                &first,
                Step::MoveTo {
                    to: middle.clone(),
                    stage: None,
                },
            ),
            node(
                "finish",
                &middle,
                Step::Button {
                    input: None,
                    by: PressedBy::People,
                },
            ),
            node(
                "to-last",
                &middle,
                Step::MoveTo {
                    to: last.clone(),
                    stage: None,
                },
            ),
            node(
                "from-middle",
                &last,
                Step::Entered {
                    from: vec![middle.clone()],
                },
            ),
            node(
                "note",
                &last,
                Step::SendPrompt {
                    prompt: "welcome".into(),
                    role: None,
                    at_most: None,
                },
            ),
        ];
        let edge = |from: &str, to: &str| Edge::then(from, to);
        wf.edges = vec![
            edge("start", "to-middle"),
            edge("finish", "to-last"),
            edge("from-middle", "note"),
        ];
        wf.validate().unwrap();
        let out = wf.remove_states(std::slice::from_ref(&middle)).unwrap().workflow;
        let kept: Vec<&str> = wf
            .states
            .iter()
            .map(|s| s.id.as_str())
            .filter(|s| *s != middle)
            .collect();
        assert_eq!(ids(&out), kept);
        let to = out.nodes.iter().find(|n| n.id == "to-middle").unwrap();
        assert_eq!(
            to.step,
            Step::MoveTo {
                to: last.clone(),
                stage: None
            }
        );
        // The trigger only waited for tasks from the removed column: gone, with its chain.
        assert!(out.nodes.iter().all(|n| n.id != "from-middle" && n.id != "note"));
        assert!(wf.remove_states(&[]).is_err());
        assert!(wf.remove_states(&["nope".into()]).is_err());
        let all: Vec<String> = wf.states.iter().map(|s| s.id.clone()).collect();
        assert!(wf.remove_states(&all).is_err());

        // The last column gone: the move into it from the one before would go nowhere; it goes, said.
        let mut three = wf.clone();
        three.states.retain(|s| s.id == first || s.id == middle || s.id == last);
        three.validate().unwrap();
        let result = three.remove_states(std::slice::from_ref(&last)).unwrap();
        assert!(result.workflow.nodes.iter().all(|n| n.id != "to-last"));
        assert!(
            result
                .issues
                .iter()
                .any(|i| i.state == middle && i.text.contains("nothing comes after it")),
            "{:?}",
            result.issues
        );
    }
}
