//! A button that goes around a block: where a person moves tasks into the
//! block, a second button takes them where the work would go without it, as
//! deleting the block would wire it. Blocks a task enters on its own (after an
//! agent's turn) have no such place: a decision before them chooses instead.

use super::blocks::{PLAN_APPENDIX, invalid};
use super::*;

impl Workflow {
    /// This workflow with the block of `origin` (an index into `origins`)
    /// given a skip button with the text `skip`, or without one (`None`). A
    /// skip button set before is replaced.
    pub fn set_skip(&self, origin: usize, skip: Option<&str>) -> Result<BlockResult, WorkflowError> {
        let Some(place) = self.origins.get(origin).and_then(Origin::place) else {
            return invalid("that isn't a block of this workflow");
        };
        let name = self.origins[origin].name().to_owned();
        let mut wf = self.clone();
        let old: HashSet<String> = place.skip_nodes.iter().cloned().collect();
        wf.nodes.retain(|n| !old.contains(&n.id));
        wf.edges.retain(|e| !old.contains(&e.from) && !old.contains(&e.to));
        let set = |wf: &mut Workflow, skip: Option<String>, nodes: Vec<String>| {
            if let Some(p) = wf.origins[origin].place_mut() {
                p.skip = skip;
                p.skip_nodes = nodes;
            }
        };
        let Some(text) = skip.map(str::trim) else {
            set(&mut wf, None, Vec::new());
            wf.validate()?;
            return Ok(BlockResult {
                workflow: wf,
                issues: Vec::new(),
                back_to: None,
            });
        };
        if text.is_empty() {
            return invalid("the skip button needs a text");
        }
        if matches!(
            self.origins[origin],
            Origin::Builtin {
                block: Block::AiReview,
                ..
            }
        ) {
            return invalid(format!(
                "Tasks go into {name} on their own, when the builder is done: nobody presses a button there. Put a \
                 decision before it instead (Decide with an agent, or with a script)."
            ));
        }
        // Its columns, in board order; the first is where tasks come in.
        let cols: Vec<String> = wf
            .states
            .iter()
            .filter(|s| place.states.values().any(|v| *v == s.id))
            .map(|s| s.id.clone())
            .collect();
        let Some(entry) = cols.first().cloned() else {
            return invalid(format!("{name} has no columns left to skip"));
        };
        let mine = |state: &str| cols.iter().any(|c| c == state);
        let bypass = wf.remove_states(&cols)?.workflow;
        // The buttons people press to move tasks into it.
        let buttons: Vec<String> = wf
            .nodes
            .iter()
            .filter(|n| !mine(&n.state))
            .filter(|n| matches!(&n.step, Step::Button { by, .. } if by.people()))
            .filter(|n| {
                wf.planned(&n.id)
                    .iter()
                    .any(|m| matches!(&m.step, Step::MoveTo { to, .. } if *to == entry))
            })
            .map(|n| n.id.clone())
            .collect();
        if buttons.is_empty() {
            return invalid(format!(
                "Nobody moves tasks into {name} with a button: they go there on their own. Put a decision before it \
                 instead (Decide with an agent, or with a script)."
            ));
        }
        let mut added = Vec::new();
        let mut sources: Vec<String> = Vec::new();
        for id in &buttons {
            if bypass.node(id).is_none() {
                continue;
            }
            let state = wf.node(id).map(|n| n.state.clone()).unwrap_or_default();
            if !sources.contains(&state) {
                sources.push(state);
            }
            let copied = wf.copy_chain(&bypass, id, None, &mut added);
            if let Some(n) = wf.nodes.iter_mut().find(|n| n.id == copied) {
                n.label = Some(text.to_owned());
            }
        }
        // Where the skip buttons lead.
        let targets: HashSet<String> = added
            .iter()
            .filter_map(|id| match &wf.node(id)?.step {
                Step::MoveTo { to, .. } => Some(to.clone()),
                _ => None,
            })
            .collect();
        // What the columns after it start for tasks from the block, they start
        // for tasks that went around it too.
        let arrivals: Vec<String> = wf
            .nodes
            .iter()
            .filter(|n| targets.contains(&n.state) && !old.contains(&n.id))
            .filter(|n| matches!(&n.step, Step::Entered { from } if from.iter().any(|f| mine(f.split(':').next().unwrap_or(f)))))
            .map(|n| n.id.clone())
            .collect();
        let plan = matches!(self.origins[origin], Origin::Builtin { block: Block::Plan, .. });
        for id in arrivals {
            let from: Vec<String> = sources
                .iter()
                .filter(|s| wf.node(&id).is_some_and(|n| n.state != **s))
                .cloned()
                .collect();
            if from.is_empty() {
                continue;
            }
            let copied = wf.copy_chain(&bypass, &id, Some(from), &mut added);
            // Without the plan, the builder starts from the task as it is.
            if plan {
                let chain: HashSet<String> = wf.chain(&copied).iter().map(|n| n.id.clone()).collect();
                for n in wf.nodes.iter_mut().filter(|n| chain.contains(&n.id)) {
                    if let Step::StartSession { prompt, follow_up, .. } = &mut n.step {
                        *prompt = prompt.replace(PLAN_APPENDIX, "");
                        if follow_up.as_deref() == Some(BUILD_PROMPT) {
                            *follow_up = None;
                        }
                    }
                }
            }
        }
        set(&mut wf, Some(text.to_owned()), added);
        wf.validate()?;
        Ok(BlockResult {
            workflow: wf,
            issues: Vec::new(),
            back_to: None,
        })
    }

    /// Adds a copy of the chain trigger `id` starts, with new ids: its nodes
    /// as `bypass` has them where it has them (moves into the block go on
    /// past it), else as here; `from` replaces an arrival's columns. Notes the
    /// new ids in `added`; returns the trigger's.
    fn copy_chain(
        &mut self,
        bypass: &Workflow,
        id: &str,
        from: Option<Vec<String>>,
        added: &mut Vec<String>,
    ) -> String {
        let source = |id: &str| bypass.node(id).or_else(|| self.node(id)).cloned();
        let ids: Vec<String> = std::iter::once(id.to_owned())
            .chain(self.chain(id).into_iter().map(|n| n.id.clone()))
            .collect();
        let below = self
            .nodes
            .iter()
            .filter(|n| self.node(id).is_some_and(|t| t.state == n.state))
            .map(|n| n.y)
            .fold(0.0, f64::max)
            + ROW;
        let mut renamed: HashMap<String, String> = HashMap::new();
        let mut nodes = Vec::new();
        for old in &ids {
            let Some(mut n) = source(old) else { continue };
            let new = self.unique_id(&format!("skip-{old}"));
            // Unique among the copies too.
            let new = (2..)
                .map(|k| if k == 2 { new.clone() } else { format!("{new}-{k}") })
                .find(|c| !nodes.iter().any(|m: &Node| m.id == *c))
                .unwrap_or(new);
            renamed.insert(old.clone(), new.clone());
            if old == id
                && let (Some(from), Step::Entered { from: f }) = (&from, &mut n.step)
            {
                *f = from.clone();
            }
            n.id = new;
            n.y += below;
            nodes.push(n);
        }
        let edges: Vec<Edge> = self
            .edges
            .iter()
            .chain(bypass.edges.iter())
            .filter_map(|e| {
                Some(Edge {
                    from: renamed.get(&e.from)?.clone(),
                    to: renamed.get(&e.to)?.clone(),
                    on: e.on.clone(),
                })
            })
            .collect();
        for e in edges {
            if !self.edges.contains(&e) {
                self.edges.push(e);
            }
        }
        added.extend(nodes.iter().map(|n| n.id.clone()));
        self.nodes.extend(nodes);
        renamed.remove(id).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_origin(wf: &Workflow) -> usize {
        wf.origins
            .iter()
            .position(|o| matches!(o, Origin::Builtin { block: Block::Plan, .. }))
            .expect("the plan block")
    }

    #[test]
    fn a_skip_button_goes_around_the_plan_to_a_builder_without_one() {
        let wf = Workflow::plan_build_review();
        let r = wf.set_skip(plan_origin(&wf), Some("Skip planning")).unwrap();
        let out = &r.workflow;
        let backlog = out.buttons("backlog", None);
        let labels: Vec<_> = backlog.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Start planning", "Skip planning"]);
        let skip = &backlog[1];
        assert_eq!(skip.to.as_deref(), Some("building"));
        // Arriving from Backlog starts a builder, from the task without a plan.
        let start = skip
            .steps
            .iter()
            .find_map(|n| match &n.step {
                Step::StartSession { prompt, follow_up, .. } => Some((prompt, follow_up)),
                _ => None,
            })
            .expect("a builder starts");
        assert!(!start.0.contains("doc.plan"), "{}", start.0);
        assert_eq!(start.1, &None);
        // The plan's way is as it was.
        assert_eq!(backlog[0].to.as_deref(), Some("planning"));
        let place = out.origins[plan_origin(out)].place().unwrap();
        assert_eq!(place.skip.as_deref(), Some("Skip planning"));
        assert!(!place.skip_nodes.is_empty());

        // Again, with another text: replaced, not added.
        let again = out.set_skip(plan_origin(out), Some("Just build")).unwrap().workflow;
        let labels: Vec<_> = again.buttons("backlog", None).into_iter().map(|b| b.label).collect();
        assert_eq!(labels, ["Start planning", "Just build"]);
        // Taken away, the workflow is as before.
        let none = again.set_skip(plan_origin(&again), None).unwrap().workflow;
        assert_eq!(none, wf);
    }

    #[test]
    fn deleting_the_block_takes_its_skip_button_along() {
        let wf = Workflow::plan_build_review();
        let wf = wf.set_skip(plan_origin(&wf), Some("Skip planning")).unwrap().workflow;
        let cols: Vec<String> = wf.origins[plan_origin(&wf)]
            .place()
            .unwrap()
            .states
            .values()
            .cloned()
            .collect();
        let out = wf.remove_states(&cols).unwrap().workflow;
        let labels: Vec<_> = out.buttons("backlog", None).into_iter().map(|b| b.label).collect();
        assert_eq!(labels, ["Start planning"]);
    }

    #[test]
    fn a_pull_request_can_be_skipped_by_accepting_straight_to_done() {
        let wf = Workflow::compose(&Composition {
            finish: FinishChoice::PullRequest,
            ..Composition::default()
        });
        let at = wf
            .origins
            .iter()
            .position(|o| {
                matches!(
                    o,
                    Origin::Builtin {
                        block: Block::PullRequest,
                        ..
                    }
                )
            })
            .unwrap();
        let out = wf.set_skip(at, Some("Done without a pull request")).unwrap().workflow;
        let review = out.buttons("code_review", None);
        let skip = review
            .iter()
            .find(|b| b.label == "Done without a pull request")
            .expect("the skip button");
        assert_eq!(skip.to.as_deref(), Some("done"));
    }

    #[test]
    fn blocks_tasks_enter_on_their_own_have_no_skip_button() {
        let wf = Workflow::build_review();
        let ai = wf
            .origins
            .iter()
            .position(|o| {
                matches!(
                    o,
                    Origin::Builtin {
                        block: Block::AiReview,
                        ..
                    }
                )
            })
            .unwrap();
        let err = wf.set_skip(ai, Some("Skip")).unwrap_err();
        assert!(err.0.contains("Put a decision before it"), "{err}");
        // Your review comes after the builder's turn, too.
        let wf = Workflow::plan_build_review();
        let review = wf
            .origins
            .iter()
            .position(|o| {
                matches!(
                    o,
                    Origin::Builtin {
                        block: Block::Review,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(
            wf.set_skip(review, Some("Skip"))
                .unwrap_err()
                .0
                .contains("on their own")
        );
        assert!(wf.set_skip(99, Some("Skip")).is_err());
        assert!(wf.set_skip(plan_origin(&wf), Some("  ")).is_err());
    }
}
