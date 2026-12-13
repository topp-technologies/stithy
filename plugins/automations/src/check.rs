//! What the editor sends, checked before it is kept. Stithy checks the
//! kinds and seals secrets (`steps.prepare`); this checks the triggers and
//! steps' own fields and the wiring.

use std::collections::{HashMap, HashSet};

use stithy_core::flow::{Flow, name as node_name};
use stithy_core::workflow::{MAX_COMMAND_MINUTES, Node, Step as Kind};

use crate::Res;
use crate::model::Stored;

pub fn save(name: &str, enabled: bool, flow: &Flow) -> Res<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("a name of 1 to 80 characters".into());
    }
    flow.check()?;
    let several = flow.actions().count() > 1;
    // With several steps, the message says which.
    let at = |node: &Node, why: String| {
        if several {
            format!("“{}”: {why}", node_name(node))
        } else {
            why
        }
    };
    for (node, trigger) in flow.triggers() {
        check_trigger(trigger).map_err(|why| at(node, why))?;
        if enabled && matches!(trigger, Kind::Finished { automation: None, .. }) {
            return Err(at(
                node,
                "pick the automation it runs after (Edit, then its trigger “Another automation finished”)".into(),
            ));
        }
    }
    for (node, action) in flow.actions() {
        check_action(action).map_err(|why| at(node, why))?;
    }
    Ok(())
}

/// A branch and remote git takes, as a push would name them.
fn git_names(remote: Option<&str>, branch: &str) -> Res<()> {
    stithy_core::GitOp::Push {
        cwd: std::path::PathBuf::from("/"),
        remote: remote.unwrap_or("origin").to_owned(),
        branch: branch.trim().to_owned(),
    }
    .check()
}

fn check_trigger(trigger: &Kind) -> Res<()> {
    match trigger {
        Kind::Schedule { cron } => {
            stithy_core::Schedule::parse(cron)?;
        }
        Kind::Issue { on, .. } if on.is_empty() => return Err("pick at least one issue event".into()),
        Kind::BranchPushed { branch, remote } => {
            if branch.trim().is_empty() {
                return Err("enter the branch to watch, such as “main”".into());
            }
            if branch.trim().starts_with('-') {
                return Err("a branch name can't start with “-”".into());
            }
            git_names(remote.as_deref(), branch)?;
        }
        Kind::Issue {
            matches: Some(pattern), ..
        } if !pattern.trim().is_empty() => {
            stithy_core::condition::passes(stithy_core::Test::Matches, pattern, "")
                .map_err(|why| format!("“Title or description matches”: {why}"))?;
        }
        Kind::Checks { on, .. } if on.is_empty() => {
            return Err("pick when it runs: CI goes red, back to green, or both".into());
        }
        Kind::Checks { branch, .. } if branch.trim().starts_with('-') => {
            return Err("a branch name can't start with “-”".into());
        }
        Kind::Finished { on, .. } if on.is_empty() => {
            return Err("pick when it runs: the other automation succeeded, failed, or both".into());
        }
        Kind::Tag { pattern, remote } => {
            let pattern = pattern.trim();
            if pattern.is_empty() {
                return Err("enter the tags to watch, such as “v*” (* matches any text)".into());
            }
            if pattern.starts_with('-') || pattern.contains(char::is_whitespace) {
                return Err("a tag pattern has no spaces and can't start with “-”".into());
            }
            git_names(remote.as_deref(), "main")?;
        }
        _ => {}
    }
    Ok(())
}

fn check_action(action: &Kind) -> Res<()> {
    match action {
        Kind::CreateTask { title, .. } if title.trim().is_empty() => Err("the task needs a title".into()),
        Kind::StartSession { prompt, .. } | Kind::AskAssistant { prompt } if prompt.trim().is_empty() => {
            Err("the prompt is empty".into())
        }
        Kind::RunCommand { command, .. } if command.trim().is_empty() => Err("the command is empty".into()),
        Kind::RunCommand {
            timeout_minutes: Some(m),
            ..
        } if *m == 0 || *m > MAX_COMMAND_MINUTES => {
            Err(format!("a command may run 1 to {MAX_COMMAND_MINUTES} minutes"))
        }
        Kind::If { test, pattern, .. } => stithy_core::condition::check_test(*test, pattern),
        _ => Ok(()),
    }
}

fn waits_for(flow: &Flow) -> Vec<String> {
    flow.triggers()
        .filter_map(|(_, t)| match t {
            Kind::Finished { automation, .. } => automation.clone(),
            _ => None,
        })
        .collect()
}

/// Refuses a flow whose "another automation finished" triggers point at
/// itself, at an automation of another project, or close a loop of
/// automations starting each other.
pub fn finished(project: &str, id: Option<&str>, flow: &Flow) -> Res<()> {
    let mine = waits_for(flow);
    if mine.is_empty() {
        return Ok(());
    }
    let all = Stored::of_project(project)?;
    for other in &mine {
        if Some(other.as_str()) == id {
            return Err("an automation can't start after itself".into());
        }
        if !all.iter().any(|a| a.id == *other) {
            return Err("“Another automation finished” names an automation that isn't in this project".into());
        }
    }
    // New: nothing waits for it yet, so no loop.
    let Some(id) = id else { return Ok(()) };
    // Who starts after whom: A → B when B waits for A.
    let mut after: HashMap<String, Vec<String>> = HashMap::new();
    for a in &all {
        let waits = if a.id == id { mine.clone() } else { waits_for(&a.flow) };
        for w in waits {
            after.entry(w).or_default().push(a.id.clone());
        }
    }
    let mut seen = HashSet::new();
    let mut queue = after.get(id).cloned().unwrap_or_default();
    while let Some(next) = queue.pop() {
        if next == id {
            let names: Vec<&str> = mine
                .iter()
                .filter_map(|m| all.iter().find(|a| a.id == *m).map(|a| a.name.as_str()))
                .collect();
            return Err(format!(
                "it would start itself again: it waits for “{}”, which (through others) waits for it",
                names.join("”, “")
            ));
        }
        if seen.insert(next.clone()) {
            queue.extend(after.get(&next).cloned().unwrap_or_default());
        }
    }
    Ok(())
}

/// The flow without what belongs to its project or place: an import source,
/// a workflow and column, who wrote a command, the automation it waits for.
pub fn portable(mut flow: Flow) -> Flow {
    for node in &mut flow.nodes {
        match &mut node.step {
            Kind::Issue { source, assignee, .. } => {
                *source = None;
                *assignee = None;
            }
            Kind::CreateTask { workflow, state, .. } => {
                *workflow = None;
                *state = None;
            }
            Kind::RunCommand { author, .. } => *author = None,
            Kind::Finished { automation, .. } => *automation = None,
            _ => {}
        }
    }
    flow
}
