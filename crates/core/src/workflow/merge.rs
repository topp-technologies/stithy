//! A three-way merge of workflows, for updating one made from a team
//! template or block: what only the new version changed is taken, what only
//! you changed is kept, and where both changed the same column or node yours
//! stays and is reported.

use std::collections::{BTreeSet, HashMap};

use super::*;

/// A node without its place in the editor: moving a node isn't changing it.
fn content(n: &Node) -> Node {
    Node {
        x: 0.0,
        y: 0.0,
        ..n.clone()
    }
}

impl Workflow {
    /// `self` (yours) merged with the change from `base` to `theirs`;
    /// `name` names theirs in what clashed.
    pub fn merge3(
        &self,
        base: &Workflow,
        theirs: &Workflow,
        name: &str,
    ) -> Result<(Workflow, Vec<BlockIssue>), WorkflowError> {
        let mut issues = Vec::new();
        let clash = |state: &str, node: Option<&str>, what: &str| BlockIssue {
            state: state.to_owned(),
            node: node.map(str::to_owned),
            text: format!("{name} changed {what} too; your version is kept."),
        };
        let mut out = self.clone();

        // Columns, in your order; theirs that are new go after the one before them in theirs.
        let base_states: HashMap<&str, &WorkflowState> = base.states.iter().map(|s| (s.id.as_str(), s)).collect();
        let their_states: HashMap<&str, &WorkflowState> = theirs.states.iter().map(|s| (s.id.as_str(), s)).collect();
        let mut states = Vec::new();
        for o in &self.states {
            match (base_states.get(o.id.as_str()), their_states.get(o.id.as_str())) {
                (Some(b), Some(t)) => {
                    if o == *b {
                        states.push((*t).clone());
                    } else {
                        if t != b && o != *t {
                            issues.push(clash(&o.id, None, "this column"));
                        }
                        states.push(o.clone());
                    }
                }
                (Some(b), None) => {
                    if o != *b {
                        issues.push(BlockIssue {
                            state: o.id.clone(),
                            node: None,
                            text: format!("{name} removed this column, but you changed it, so it stays."),
                        });
                        states.push(o.clone());
                    }
                }
                (None, Some(t)) => {
                    if o != *t {
                        issues.push(clash(&o.id, None, "this column"));
                    }
                    states.push(o.clone());
                }
                (None, None) => states.push(o.clone()),
            }
        }
        for (i, t) in theirs.states.iter().enumerate() {
            if states.iter().any(|s| s.id == t.id) || base_states.contains_key(t.id.as_str()) {
                continue;
            }
            let at = theirs.states[..i]
                .iter()
                .rev()
                .find_map(|p| states.iter().position(|s| s.id == p.id).map(|k| k + 1))
                .unwrap_or(0);
            states.insert(at, t.clone());
        }
        out.states = states;

        // Nodes: the same, by id, positions aside.
        let base_nodes: HashMap<&str, &Node> = base.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let their_nodes: HashMap<&str, &Node> = theirs.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let mut nodes = Vec::new();
        for o in &self.nodes {
            let mine = content(o);
            match (base_nodes.get(o.id.as_str()), their_nodes.get(o.id.as_str())) {
                (Some(b), Some(t)) => {
                    let (b, t2) = (content(b), content(t));
                    if mine == b {
                        // Theirs, where you placed it.
                        nodes.push(Node {
                            x: o.x,
                            y: o.y,
                            ..(*t).clone()
                        });
                    } else {
                        if t2 != b && mine != t2 {
                            issues.push(clash(&o.state, Some(&o.id), "this node"));
                        }
                        nodes.push(o.clone());
                    }
                }
                (Some(b), None) => {
                    if mine != content(b) {
                        issues.push(BlockIssue {
                            state: o.state.clone(),
                            node: Some(o.id.clone()),
                            text: format!("{name} removed this node, but you changed it, so it stays."),
                        });
                        nodes.push(o.clone());
                    }
                }
                (None, Some(t)) => {
                    if mine != content(t) {
                        issues.push(clash(&o.state, Some(&o.id), "this node"));
                    }
                    nodes.push(o.clone());
                }
                (None, None) => nodes.push(o.clone()),
            }
        }
        for t in &theirs.nodes {
            if nodes.iter().any(|n| n.id == t.id) {
                continue;
            }
            match base_nodes.get(t.id.as_str()) {
                // You removed it; it stays removed, unless they changed it.
                Some(b) => {
                    if content(b) != content(t) {
                        issues.push(BlockIssue {
                            state: t.state.clone(),
                            node: None,
                            text: format!(
                                "{name} changed a node you removed ({}); it stays removed.",
                                t.label.as_deref().unwrap_or(t.step.describe())
                            ),
                        });
                    }
                }
                None => nodes.push(t.clone()),
            }
        }
        // A column that's gone takes its nodes along.
        let columns: BTreeSet<&str> = out.states.iter().map(|s| s.id.as_str()).collect();
        nodes.retain(|n| n.state == ANY_STATE || columns.contains(n.state.as_str()));
        out.nodes = nodes;

        // Edges: theirs added, theirs removed, as long as both ends are there.
        let key = |e: &Edge| (e.from.clone(), e.to.clone());
        let base_edges: BTreeSet<_> = base.edges.iter().map(key).collect();
        let their_edges: BTreeSet<_> = theirs.edges.iter().map(key).collect();
        let ids: BTreeSet<&str> = out.nodes.iter().map(|n| n.id.as_str()).collect();
        let mut edges: Vec<Edge> = self
            .edges
            .iter()
            .filter(|e| !(base_edges.contains(&key(e)) && !their_edges.contains(&key(e))))
            .cloned()
            .collect();
        for e in &theirs.edges {
            if !base_edges.contains(&key(e)) && !edges.iter().any(|x| key(x) == key(e)) {
                edges.push(e.clone());
            }
        }
        edges.retain(|e| ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()));
        out.edges = edges;

        // The workflow's own settings.
        macro_rules! field {
            ($f:ident, $what:expr) => {
                if self.$f == base.$f {
                    out.$f = theirs.$f.clone();
                } else if theirs.$f != base.$f && theirs.$f != self.$f {
                    issues.push(clash(&self.initial, None, $what));
                }
            };
        }
        field!(name, "the workflow's name");
        field!(initial, "the column new tasks start in");
        field!(free_moves, "whether tasks can be moved anywhere by hand");
        out.validate()?;
        Ok((out, issues))
    }
}
