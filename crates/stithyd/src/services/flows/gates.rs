//! Gates: asked before a task enters their state. Each says yes or no; one
//! that can't tell (no forge, unreachable, slower than [`DEADLINE`]) says
//! no unless it is set to let the task through.

use std::collections::HashMap;
use std::time::Duration;

use stithy_core::flow::GateVerdict;
use stithy_core::workflow::render_template;
use stithy_core::{Checks, Node, Project, Step, Task, Test, condition::passes};

use crate::services::ImportService;

/// How long a gate may take before it counts as not knowing.
pub const DEADLINE: Duration = Duration::from_secs(30);

/// What a gate looks at.
pub struct GateCtx<'a> {
    pub imports: &'a ImportService,
    pub project: &'a Project,
    pub task: &'a Task,
    /// The values its templates can use (a task's, its documents').
    pub values: &'a HashMap<String, String>,
}

/// What the gate says about letting the task in.
pub async fn judge(node: &Node, ctx: &GateCtx<'_>) -> GateVerdict {
    let name = stithy_core::flow::name(node);
    let verdict = |passed: bool, unsure: bool, reason: Option<String>| GateVerdict {
        node: node.id.clone(),
        name: name.clone(),
        passed,
        unsure,
        reason,
    };
    match &node.step {
        Step::Require {
            value,
            test,
            pattern,
            not,
            message,
        } => {
            let text = render_template(value, |key| ctx.values.get(key).cloned());
            match passes(*test, pattern, &text) {
                Ok(holds) if holds != *not => verdict(true, false, None),
                Ok(_) => verdict(
                    false,
                    false,
                    Some(message.clone().unwrap_or_else(|| needs(value, *test, pattern, *not))),
                ),
                Err(why) => verdict(false, true, Some(why)),
            }
        }
        Step::ChecksPassed { message, let_through } => {
            let unsure = |why: String| {
                let why = if *let_through {
                    format!("{why}; let through")
                } else {
                    why
                };
                verdict(*let_through, true, Some(why))
            };
            let Some(branch) = ctx.task.branch.as_deref() else {
                return unsure("the task has no branch yet".into());
            };
            let found =
                tokio::time::timeout(DEADLINE, super::checks::head_checks(ctx.imports, ctx.project, branch)).await;
            let refused = |why: String| verdict(false, false, Some(message.clone().unwrap_or(why)));
            match found {
                Err(_) => unsure(format!("CI didn't answer within {} s", DEADLINE.as_secs())),
                Ok(Err(e)) => unsure(format!("couldn't ask CI: {e:#}")),
                Ok(Ok(None)) => unsure(format!("no CI result for {branch} (no forge, or not pushed)")),
                Ok(Ok(Some((head, checks)))) => {
                    let short = &head[..head.len().min(7)];
                    match checks {
                        Checks::Passed => verdict(true, false, Some(format!("passed on {short}"))),
                        Checks::Pending => refused(format!("CI still runs on {short}")),
                        Checks::Failed(failed) => {
                            let names: Vec<&str> = failed.iter().map(|c| c.name.as_str()).collect();
                            refused(format!("{} failed on {short}", names.join(", ")))
                        }
                    }
                }
            }
        }
        _ => verdict(true, false, None),
    }
}

/// What a Require gate wants, in words: "doc.summary isn't empty".
fn needs(value: &str, test: Test, pattern: &str, not: bool) -> String {
    let value = value.replace("{{", "").replace("}}", "").trim().to_owned();
    match (test, not) {
        (Test::Empty, false) => format!("{value} must be empty"),
        (Test::Empty, true) => format!("{value} is empty"),
        (Test::Contains, false) => format!("{value} doesn't contain “{pattern}”"),
        (Test::Contains, true) => format!("{value} contains “{pattern}”"),
        (Test::Matches, false) => format!("{value} doesn't match “{pattern}”"),
        (Test::Matches, true) => format!("{value} matches “{pattern}”"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_says_what_was_wrong() {
        assert_eq!(needs("{{doc.summary}}", Test::Empty, "", true), "doc.summary is empty");
        assert_eq!(
            needs("{{output}}", Test::Contains, "ok", false),
            "output doesn't contain “ok”"
        );
    }
}
