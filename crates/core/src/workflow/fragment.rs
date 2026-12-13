//! Blocks of your own: columns cut out of one workflow and wired into
//! another, the way the built-in blocks are. What the columns refer to
//! outside them becomes a placeholder: the column before (`$prev`), the one
//! after (`$next`), where "Request changes" goes (`$back`), or another
//! column by its id (`$col:<id>`). What the column the work goes back to
//! does for tasks from the block ("address the review") is carried along
//! under `$back`.

use std::collections::{BTreeMap, BTreeSet};

use super::blocks::{Issues, invalid};
use super::*;

const PREV: &str = "$prev";
const NEXT: &str = "$next";
const BACK: &str = "$back";
const COL: &str = "$col:";

/// Columns of a workflow, to add to others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BlockFragment {
    pub states: Vec<WorkflowState>,
    /// The nodes of its columns, and under `$back` what the column that
    /// Request changes returns to does for tasks from them.
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// The role of the agent that builds where the work goes back to; the
    /// target's builder takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub builder_role: Option<String>,
}

/// Where a block was put: the columns around it, and the ids its columns
/// and nodes got.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(rename = "BlockPlace")]
pub struct Placed {
    pub after: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub back_to: Option<String>,
    /// The block's column and node ids → theirs in the workflow.
    pub states: BTreeMap<String, String>,
    pub nodes: BTreeMap<String, String>,
    /// The text of the button that goes around the block, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub skip: Option<String>,
    /// The nodes that button (and the arrivals it needs) are made of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub skip_nodes: Vec<String>,
}

/// A team template or block a workflow was made from, or a built-in block
/// added to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(rename = "WorkflowOrigin")]
pub enum Origin {
    Workflow {
        id: String,
        name: String,
        version: u32,
    },
    Block {
        id: String,
        name: String,
        version: u32,
        place: Placed,
    },
    /// A built-in block (Plan, Your review, Pull request): where it went, so
    /// it can be removed as one.
    Builtin {
        block: super::Block,
        name: String,
        place: Placed,
    },
}

impl Origin {
    /// The team library entry's id; empty for a built-in block.
    pub fn id(&self) -> &str {
        match self {
            Self::Workflow { id, .. } | Self::Block { id, .. } => id,
            Self::Builtin { .. } => "",
        }
    }

    pub fn version(&self) -> u32 {
        match self {
            Self::Workflow { version, .. } | Self::Block { version, .. } => *version,
            Self::Builtin { .. } => 0,
        }
    }

    /// Where a block went, for a team or built-in block.
    pub fn place(&self) -> Option<&Placed> {
        match self {
            Self::Block { place, .. } | Self::Builtin { place, .. } => Some(place),
            Self::Workflow { .. } => None,
        }
    }

    /// The block's name, as the editor shows it.
    pub fn name(&self) -> &str {
        match self {
            Self::Workflow { name, .. } | Self::Block { name, .. } | Self::Builtin { name, .. } => name,
        }
    }

    pub fn place_mut(&mut self) -> Option<&mut Placed> {
        match self {
            Self::Block { place, .. } | Self::Builtin { place, .. } => Some(place),
            Self::Workflow { .. } => None,
        }
    }
}

/// The state references a step holds, `true` for those that move a task.
fn refs_mut(step: &mut Step) -> Vec<(&mut String, bool)> {
    match step {
        Step::MoveTo { to, .. } => vec![(to, true)],
        Step::Entered { from } => from.iter_mut().map(|f| (f, false)).collect(),
        Step::RecordRound { then: Some(then), .. } => vec![(then, true)],
        _ => Vec::new(),
    }
}

fn refs(step: &Step) -> Vec<(&str, bool)> {
    match step {
        Step::MoveTo { to, .. } => vec![(to.as_str(), true)],
        Step::Entered { from } => from.iter().map(|f| (f.as_str(), false)).collect(),
        Step::RecordRound { then: Some(then), .. } => vec![(then.as_str(), true)],
        _ => Vec::new(),
    }
}

fn split(r: &str) -> (&str, Option<&str>) {
    match r.split_once(':') {
        // `$col:<id>` holds a colon of its own.
        Some(("$col", rest)) => match rest.split_once(':') {
            Some((id, stage)) => (&r[..COL.len() + id.len()], Some(stage)),
            None => (r, None),
        },
        Some((state, stage)) => (state, Some(stage)),
        None => (r, None),
    }
}

fn join(state: &str, stage: Option<&str>) -> String {
    match stage {
        Some(s) => format!("{state}:{s}"),
        None => state.to_owned(),
    }
}

pub(super) fn set_role(step: &mut Step, new: Option<&str>) {
    let new = new.map(str::to_owned);
    match step {
        Step::AgentFinished { role }
        | Step::AgentWaiting { role }
        | Step::SessionExited { role }
        | Step::StartSession { role, .. }
        | Step::SendPrompt { role, .. }
        | Step::SetMode { role, .. }
        | Step::CaptureDocument { role, .. }
        | Step::StopSessions { role } => *role = new,
        _ => {}
    }
}

/// The block's columns and nodes as they are in a workflow, unwired.
struct Instance {
    states: Vec<WorkflowState>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    place: Placed,
}

impl Workflow {
    /// Columns `first` to `last` as a block, and what of theirs stays here.
    pub fn extract_block(&self, first: &str, last: &str) -> Result<(BlockFragment, Vec<BlockIssue>), WorkflowError> {
        let f = self.column(first)?;
        let l = self.column(last)?;
        if l < f {
            return invalid("the last column comes before the first");
        }
        if f == 0 {
            return invalid("a block goes after a column: start it after the first column");
        }
        let inside: Vec<String> = self.states[f..=l].iter().map(|s| s.id.clone()).collect();
        let is_inside = |id: &str| inside.iter().any(|s| s == id);
        let prev = self.states[f - 1].id.clone();
        let next = self.states.get(l + 1).map(|s| s.id.clone());
        let index = |id: &str| self.states.iter().position(|s| s.id == id);
        // Where its work goes back to: the nearest earlier column it moves tasks to.
        let back = self
            .nodes
            .iter()
            .filter(|n| is_inside(&n.state))
            .flat_map(|n| refs(&n.step))
            .filter(|(_, mv)| *mv)
            .filter_map(|(r, _)| index(split(r).0).filter(|i| *i < f))
            .max()
            .map(|i| self.states[i].id.clone());
        let mut issues = Vec::new();
        let mut far = BTreeSet::new();
        let place = |r: &str, mv: bool, far: &mut BTreeSet<String>| -> String {
            let (state, stage) = split(r);
            if is_inside(state) {
                return r.to_owned();
            }
            let p = if mv && back.as_deref() == Some(state) {
                BACK.to_owned()
            } else if state == prev {
                PREV.to_owned()
            } else if next.as_deref() == Some(state) {
                NEXT.to_owned()
            } else if back.as_deref() == Some(state) {
                BACK.to_owned()
            } else {
                far.insert(state.to_owned());
                format!("{COL}{state}")
            };
            join(&p, stage)
        };

        let mut nodes: Vec<Node> = Vec::new();
        for n in self.nodes.iter().filter(|n| is_inside(&n.state)) {
            let mut n = n.clone();
            for (r, mv) in refs_mut(&mut n.step) {
                *r = place(r, mv, &mut far);
            }
            nodes.push(n);
        }
        // What the column the work goes back to does for tasks from the block.
        let mut carried = BTreeSet::new();
        if let Some(back) = &back {
            for t in self.nodes.iter().filter(|n| &n.state == back) {
                if let Step::Entered { from } = &t.step
                    && from.iter().any(|r| is_inside(split(r).0))
                {
                    for c in std::iter::once(t).chain(self.chain(&t.id)) {
                        carried.insert(c.id.clone());
                    }
                }
            }
            for n in self.nodes.iter().filter(|n| carried.contains(&n.id)) {
                let mut n = n.clone();
                n.state = BACK.into();
                for (r, mv) in refs_mut(&mut n.step) {
                    *r = place(r, mv, &mut far);
                }
                nodes.push(n);
            }
        }
        let ids: BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        let edges = self
            .edges
            .iter()
            .filter(|e| ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()))
            .cloned()
            .collect();
        for state in &far {
            issues.push(BlockIssue {
                state: first.into(),
                node: None,
                text: format!(
                    "moves tasks on to {name}, outside the block. Where the block is added, they go to \
                     {name} there if it has one, else to the column after the block.",
                    name = self.state_name(state)
                ),
            });
        }
        // What stays: other columns that react to the block or move into it.
        for n in self
            .nodes
            .iter()
            .filter(|n| !is_inside(&n.state) && !carried.contains(&n.id))
        {
            for (r, mv) in refs(&n.step) {
                let state = split(r).0;
                if !is_inside(state) {
                    continue;
                }
                // The wiring a block brings anyway: the column before moves into
                // its first column, the one after waits for its last.
                let wiring = (mv && n.state == prev && state == first)
                    || (!mv && next.as_deref() == Some(n.state.as_str()) && state == last);
                if wiring {
                    continue;
                }
                // Shown after the column's name, once per column and text.
                let text = format!(
                    "{} {}: this stays in this workflow, the block doesn't bring it.",
                    if mv { "moves tasks to" } else { "reacts to tasks from" },
                    self.state_name(state)
                );
                if !issues.iter().any(|i| i.state == n.state && i.text == text) {
                    issues.push(BlockIssue {
                        state: n.state.clone(),
                        node: Some(n.id.clone()),
                        text,
                    });
                }
                break;
            }
        }
        let builder_role = back.as_deref().and_then(|b| self.builder_role(b).0);
        let states = self.states[f..=l].to_vec();
        Ok((
            BlockFragment {
                states,
                nodes,
                edges,
                builder_role,
            },
            issues,
        ))
    }

    /// The block added after `after`, wired in like the built-in ones.
    pub fn insert_block(
        &self,
        frag: &BlockFragment,
        after: &str,
        back_to: Option<&str>,
    ) -> Result<(BlockResult, Placed), WorkflowError> {
        if frag.states.is_empty() {
            return invalid("the block has no columns");
        }
        let mut wf = self.clone();
        let ai = wf.column(after)?;
        let next = wf.next_of(after);
        let uses = |p: &str| {
            frag.nodes
                .iter()
                .flat_map(|n| refs(&n.step))
                .any(|(r, _)| split(r).0 == p)
        };
        if uses(NEXT) && next.is_none() {
            return invalid(format!(
                "the block moves tasks on, but nothing comes after {}",
                wf.state_name(after)
            ));
        }
        let carries = frag.nodes.iter().any(|n| n.state == BACK);
        let back = if carries || uses(BACK) {
            Some(wf.back_to(back_to, ai)?)
        } else {
            None
        };
        let mut place = Placed {
            after: after.into(),
            next: next.clone(),
            back_to: back.clone(),
            ..Placed::default()
        };
        let mut issues = Vec::new();
        let inst = wf.instantiate(frag, &mut place, &mut issues, true);
        // The columns go in after `after`, in order.
        for (k, s) in inst.states.into_iter().enumerate() {
            wf.states.insert(ai + 1 + k, s);
        }
        wf.nodes.extend(inst.nodes);
        wf.edges.extend(inst.edges);
        place = inst.place;
        let first = place.states[&frag.states[0].id].clone();
        let last = place.states[&frag.states.last().expect("columns").id].clone();
        if let Some(b) = &next {
            wf.redirect(after, b, &first, &mut issues);
            let rewired = wf.rewrite_from(b, after, std::slice::from_ref(&last));
            wf.rewired_issues(b, after, &last, rewired, &mut issues);
        }
        if let Some(back) = &back
            && carries
        {
            let carried: Vec<String> = frag
                .nodes
                .iter()
                .filter(|n| n.state == BACK && n.step.trigger().is_some())
                .map(|n| place.nodes[&n.id].clone())
                .collect();
            let (role, roles) = wf.builder_role(back);
            // Agents there before the block came: not the ones it brings.
            let brought: BTreeSet<&String> = place.nodes.values().collect();
            let started = wf
                .nodes
                .iter()
                .any(|n| &n.state == back && !brought.contains(&n.id) && matches!(n.step, Step::StartSession { .. }));
            if let Some(node) = carried.first() {
                wf.builder_issues(back, node, started, &roles, role.as_deref(), &mut issues);
            }
            let forward = wf.next_of(back).unwrap_or_else(|| first.clone());
            wf.ensure_finish(back, role.as_deref(), &forward, &mut issues);
        }
        wf.validate()?;
        Ok((
            BlockResult {
                workflow: wf,
                issues,
                back_to: back,
            },
            place,
        ))
    }

    /// The block's columns and nodes with the ids `place` gave them (fresh
    /// ones for what it hasn't), its references resolved; not wired in.
    fn instantiate(&self, frag: &BlockFragment, place: &mut Placed, issues: &mut Issues, report: bool) -> Instance {
        let harness = self.agent_harness();
        let target_role = place.back_to.as_deref().and_then(|b| self.builder_role(b).0);
        let mut taken_states: BTreeSet<String> = self.states.iter().map(|s| s.id.clone()).collect();
        let mut taken_nodes: BTreeSet<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
        // Ids it already has stay theirs.
        for id in place.states.values() {
            taken_states.remove(id);
        }
        for id in place.nodes.values() {
            taken_nodes.remove(id);
        }
        let fresh = |base: &str, taken: &mut BTreeSet<String>| {
            let base: String = base.chars().take(36).collect();
            let mut id = base.clone();
            let mut n = 2;
            while taken.contains(&id) {
                id = format!("{base}_{n}");
                n += 1;
            }
            taken.insert(id.clone());
            id
        };
        let mut states = Vec::new();
        for s in &frag.states {
            let id = match place.states.get(&s.id) {
                Some(id) => id.clone(),
                None => fresh(&s.id, &mut taken_states),
            };
            place.states.insert(s.id.clone(), id.clone());
            states.push(WorkflowState { id, ..s.clone() });
        }
        let fallback = place.next.clone().unwrap_or_else(|| place.after.clone());
        let stage_of = |state: &str, stage: &str, states: &[WorkflowState]| {
            states
                .iter()
                .chain(&self.states)
                .find(|s| s.id == state)
                .is_some_and(|s| s.stages.iter().any(|x| x.id == stage))
        };
        let back_y = place
            .back_to
            .as_deref()
            .map(|b| {
                self.nodes
                    .iter()
                    .filter(|n| n.state == b && !place.nodes.values().any(|v| v == &n.id))
                    .map(|n| n.y + ROW)
                    .fold(0.0, f64::max)
            })
            .unwrap_or(0.0);
        let mut nodes = Vec::new();
        for n in &frag.nodes {
            let id = match place.nodes.get(&n.id) {
                Some(id) => id.clone(),
                None => fresh(&n.id, &mut taken_nodes),
            };
            place.nodes.insert(n.id.clone(), id.clone());
            let mut node = n.clone();
            node.id = id;
            if n.state == BACK {
                node.state = place.back_to.clone().unwrap_or_else(|| place.after.clone());
                node.y += back_y;
            } else {
                node.state = place.states[&n.state].clone();
            }
            for (r, _) in refs_mut(&mut node.step) {
                let (state, stage) = split(r);
                let target = if let Some(id) = place.states.get(state) {
                    id.clone()
                } else if state == PREV {
                    place.after.clone()
                } else if state == NEXT {
                    fallback.clone()
                } else if state == BACK {
                    place.back_to.clone().unwrap_or_else(|| place.after.clone())
                } else if let Some(id) = state.strip_prefix(COL) {
                    if self.state(id).is_some() {
                        id.to_owned()
                    } else {
                        if report {
                            issues.push(BlockIssue {
                                state: node.state.clone(),
                                node: Some(node.id.clone()),
                                text: format!(
                                    "This led to a column {id:?}, which this workflow doesn't have: it goes to \
                                     {} now. Check it.",
                                    self.state_name(&fallback)
                                ),
                            });
                        }
                        fallback.clone()
                    }
                } else {
                    state.to_owned()
                };
                let stage = stage.filter(|s| {
                    let ok = stage_of(&target, s, &states);
                    if !ok && report {
                        issues.push(BlockIssue {
                            state: node.state.clone(),
                            node: Some(node.id.clone()),
                            text: format!(
                                "This waited for the stage {s:?} of {}, which it doesn't have here: it now \
                                 waits for the whole column.",
                                self.state_name(&target)
                            ),
                        });
                    }
                    ok
                });
                *r = join(&target, stage);
            }
            if frag.builder_role.is_some() && node.step.role() == frag.builder_role.as_deref() {
                set_role(&mut node.step, target_role.as_deref());
            }
            super::set_harness(&mut node.step, &harness);
            nodes.push(node);
        }
        let edges = frag
            .edges
            .iter()
            .filter_map(|e| {
                Some(Edge {
                    from: place.nodes.get(&e.from)?.clone(),
                    to: place.nodes.get(&e.to)?.clone(),
                    on: e.on.clone(),
                })
            })
            .collect();
        // What the block no longer has is no longer the block's.
        let kept_states: BTreeSet<&str> = frag.states.iter().map(|s| s.id.as_str()).collect();
        let kept_nodes: BTreeSet<&str> = frag.nodes.iter().map(|n| n.id.as_str()).collect();
        place.states.retain(|k, _| kept_states.contains(k.as_str()));
        place.nodes.retain(|k, _| kept_nodes.contains(k.as_str()));
        Instance {
            states,
            nodes,
            edges,
            place: place.clone(),
        }
    }

    /// This workflow with the block's columns, nodes and edges (those of
    /// `place`) swapped for `inst`.
    fn with_instance(&self, old: &Placed, inst: &Instance) -> Workflow {
        let mut wf = self.clone();
        let old_states: BTreeSet<&str> = old.states.values().map(String::as_str).collect();
        let old_nodes: BTreeSet<&str> = old.nodes.values().map(String::as_str).collect();
        // New columns go where the block's first one is, else after `after`.
        let at = wf
            .states
            .iter()
            .position(|s| old_states.contains(s.id.as_str()))
            .or_else(|| wf.states.iter().position(|s| s.id == old.after).map(|i| i + 1))
            .unwrap_or(wf.states.len());
        let kept: Vec<WorkflowState> = wf
            .states
            .iter()
            .filter(|s| !old_states.contains(s.id.as_str()))
            .cloned()
            .collect();
        let before = wf.states[..at]
            .iter()
            .filter(|s| !old_states.contains(s.id.as_str()))
            .count();
        wf.states = kept[..before]
            .iter()
            .cloned()
            .chain(inst.states.iter().cloned())
            .chain(kept[before..].iter().cloned())
            .collect();
        wf.edges
            .retain(|e| !(old_nodes.contains(e.from.as_str()) && old_nodes.contains(e.to.as_str())));
        wf.nodes.retain(|n| !old_nodes.contains(n.id.as_str()));
        wf.nodes.extend(inst.nodes.iter().cloned());
        wf.edges.extend(inst.edges.iter().cloned());
        wf
    }

    /// The block placed at `place` updated from `old` to `new`: what you
    /// changed of it is kept (and reported where the new version changed it
    /// too), the rest becomes the new version. Returns where it is now.
    pub fn update_block(
        &self,
        place: &Placed,
        old: &BlockFragment,
        new: &BlockFragment,
        name: &str,
    ) -> Result<(Workflow, Vec<BlockIssue>, Placed), WorkflowError> {
        let mut quiet = Vec::new();
        let mut base_place = place.clone();
        let base = self.instantiate(old, &mut base_place, &mut quiet, false);
        let mut issues = Vec::new();
        let mut new_place = place.clone();
        let theirs = self.instantiate(new, &mut new_place, &mut issues, true);
        let base_wf = self.with_instance(place, &base);
        let theirs_wf = self.with_instance(place, &theirs);
        let (merged, mut clashes) = self.merge3(&base_wf, &theirs_wf, name)?;
        issues.append(&mut clashes);
        Ok((merged, issues, theirs.place))
    }
}

#[cfg(test)]
mod tests;
