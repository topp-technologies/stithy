//! What starts a run: a schedule (a timer of its own per trigger), a look
//! every minute at pushes, tags and CI, an issue a sync saw (events), a
//! webhook, another automation finishing (the engine), Run now (the page).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stithy_core::flow::{ChecksEvent, IssueAssignee, IssueEvent};
use stithy_core::workflow::Step as Kind;

use crate::bindings::stithy::plugin::{repository, tables, timers};
use crate::engine::{self, APPROVAL_SECS, Cause};
use crate::model::{Run, RunState, Stored};
use crate::{Res, now, s, warn};

/// How often a checks trigger asks the forge (whose API counts requests).
const CHECKS_EVERY: i64 = 120;

/// The timer of a schedule trigger.
pub fn schedule_timer(automation: &str, node: &str) -> String {
    format!("s.{automation}.{node}")
}

/// Sets the timers of its schedules (and cancels those it no longer has).
pub fn set_timers(stored: &Stored, before: Option<&Stored>) -> Res<()> {
    if let Some(before) = before {
        for (node, _) in before.flow.triggers() {
            timers::cancel(&schedule_timer(&before.id, &node.id));
        }
    }
    if !stored.enabled {
        return Ok(());
    }
    for (node, trigger) in stored.flow.triggers() {
        if let Kind::Schedule { cron } = trigger {
            timers::every(
                &schedule_timer(&stored.id, &node.id),
                cron,
                &json!({"automation": stored.id, "node": node.id}).to_string(),
            )?;
        }
    }
    Ok(())
}

pub fn cancel_timers(stored: &Stored) {
    for (node, _) in stored.flow.triggers() {
        timers::cancel(&schedule_timer(&stored.id, &node.id));
    }
}

/// One look a minute, set once (a repeating timer stays).
pub fn keep_looking() {
    if timers::next("look").is_some() {
        return;
    }
    if let Err(e) = timers::every("look", "* * * * *", "null") {
        warn(&format!("the look every minute couldn't be set: {e}"));
    }
}

pub fn timer(req: &Value) -> Res<()> {
    let name = s(req, "name").unwrap_or("");
    if name == "look" {
        return look(req.pointer("/payload/now").and_then(Value::as_i64).unwrap_or_else(now));
    }
    if name == "budgets" {
        return crate::team::budgets(req.pointer("/payload/now").and_then(Value::as_i64).unwrap_or_else(now));
    }
    if name.starts_with("s.") {
        let payload = req.get("payload").cloned().unwrap_or_default();
        let (Some(id), Some(node)) = (s(&payload, "automation"), s(&payload, "node")) else {
            return Ok(());
        };
        let Some(mut stored) = Stored::get(id)? else {
            timers::cancel(name);
            return Ok(());
        };
        if !stored.enabled || stored.flow.node(node).is_none() {
            timers::cancel(name);
            return Ok(());
        }
        stored.states.nodes.entry(node.to_owned()).or_default().fired_at = Some(now());
        stored.save_states()?;
        let cause = Cause {
            label: "Schedule".into(),
            trigger: node.to_owned(),
            ..Cause::default()
        };
        engine::start(&stored, cause)?;
    }
    Ok(())
}

/// Pushes, tags and CI; runs that waited too long for approval.
pub fn look(at: i64) -> Res<()> {
    for mut stored in Stored::enabled()? {
        let mut seen = false;
        let triggers: Vec<(String, Kind)> = stored.flow.triggers().map(|(n, t)| (n.id.clone(), t.clone())).collect();
        for (node, trigger) in triggers {
            let started = match trigger {
                Kind::BranchPushed { branch, remote } => pushed(&mut stored, &node, &branch, remote.as_deref()),
                Kind::Tag { pattern, remote } => tagged(&mut stored, &node, &pattern, remote.as_deref()),
                Kind::Checks { branch, on } => checked(&mut stored, &node, &branch, &on, at),
                _ => continue,
            };
            seen = true;
            match started {
                Ok(Some(cause)) => {
                    stored.save_states()?;
                    if let Err(e) = engine::start(&stored, cause) {
                        warn(&format!("“{}” failed to start: {e}", stored.name));
                    }
                }
                Ok(None) => {}
                Err(e) => warn(&format!("looking for “{}” failed: {e}", stored.name)),
            }
        }
        if seen {
            stored.save_states()?;
        }
    }
    // Waiting for approval too long: declined.
    for run in Run::in_state(RunState::Approval)? {
        if run.started_at + APPROVAL_SECS <= at
            && let Some(stored) = Stored::get(&run.automation)?
        {
            engine::decline(&stored, run, "Not approved within a day.".into())?;
        }
    }
    Ok(())
}

fn short(head: &str) -> &str {
    &head[..head.len().min(8)]
}

/// A push trigger: the branch's head on its remote, compared with the one seen before.
fn pushed(stored: &mut Stored, node: &str, branch: &str, remote: Option<&str>) -> Res<Option<Cause>> {
    let head = repository::remote_head(&stored.project, remote.unwrap_or("origin"), branch)?;
    let at = stored.states.nodes.entry(node.to_owned()).or_default();
    if head == at.head {
        return Ok(None);
    }
    let before = std::mem::replace(&mut at.head, head.clone());
    // The first look, or the branch is gone: nothing was pushed.
    let (Some(_), Some(new)) = (before, head) else {
        return Ok(None);
    };
    Ok(Some(Cause {
        label: format!("Push to {branch} ({})", short(&new)),
        input: new,
        trigger: node.to_owned(),
        ..Cause::default()
    }))
}

/// A tag trigger: the remote's tags matching the pattern; new ones start one run.
fn tagged(stored: &mut Stored, node: &str, pattern: &str, remote: Option<&str>) -> Res<Option<Cause>> {
    let tags = repository::remote_tags(&stored.project, remote.unwrap_or("origin"))?;
    let matching: Vec<(String, String)> = tags
        .into_iter()
        .filter(|(name, _)| glob(pattern.trim(), name))
        .collect();
    let names: Vec<String> = matching.iter().map(|(n, _)| n.clone()).collect();
    let at = stored.states.nodes.entry(node.to_owned()).or_default();
    if at.tags.as_ref() == Some(&names) {
        return Ok(None);
    }
    // The first look only notes them.
    let Some(before) = at.tags.replace(names) else {
        return Ok(None);
    };
    let new: Vec<&(String, String)> = matching.iter().filter(|(n, _)| !before.contains(n)).collect();
    let Some((first, _)) = new.first() else { return Ok(None) };
    let label = match new.len() {
        1 => format!("Tag {first} pushed"),
        n => format!("Tag {first} and {} more pushed", n - 1),
    };
    Ok(Some(Cause {
        label,
        input: new
            .iter()
            .map(|(n, c)| format!("{n} {c}"))
            .collect::<Vec<_>>()
            .join("\n"),
        trigger: node.to_owned(),
        ..Cause::default()
    }))
}

/// A checks trigger: the checks on the branch's head, every [`CHECKS_EVERY`]
/// seconds. Fires when a new head goes red, and when it is green again after red.
fn checked(stored: &mut Stored, node: &str, branch: &str, on: &[ChecksEvent], at: i64) -> Res<Option<Cause>> {
    let state = stored.states.nodes.entry(node.to_owned()).or_default();
    if state.polled_at.is_some_and(|t| at - t < CHECKS_EVERY) {
        return Ok(None);
    }
    state.polled_at = Some(at);
    let Some(found) = repository::checks(&stored.project, branch.trim())? else {
        return Ok(None);
    };
    let found: Value = serde_json::from_str(&found).map_err(|e| e.to_string())?;
    let (Some(head), Some(outcome)) = (s(&found, "head"), s(&found, "outcome")) else {
        return Ok(None);
    };
    let branch = s(&found, "branch").unwrap_or(branch).to_owned();
    let event = checks_event(state.head.as_deref(), state.checks.as_deref(), head, outcome);
    state.head = Some(head.to_owned());
    state.checks = Some(outcome.to_owned());
    let Some(event) = event.filter(|e| on.contains(e)) else {
        return Ok(None);
    };
    Ok(Some(Cause {
        label: match event {
            ChecksEvent::Failed => format!("CI red on {branch} ({})", short(head)),
            ChecksEvent::Recovered => format!("CI green again on {branch} ({})", short(head)),
        },
        input: format!("{}\n\nBranch {branch}, commit {head}.", s(&found, "text").unwrap_or("")),
        trigger: node.to_owned(),
        ..Cause::default()
    }))
}

/// What a branch's checks mean for a checks trigger, from what it saw
/// before: a new red head, or green after red. Nothing on the first look,
/// nor while it stays as it was.
pub fn checks_event(
    head_before: Option<&str>,
    outcome_before: Option<&str>,
    head: &str,
    outcome: &str,
) -> Option<ChecksEvent> {
    head_before?;
    if head_before == Some(head) && outcome_before == Some(outcome) {
        return None;
    }
    match outcome {
        "failed" if head_before != Some(head) || outcome_before != Some("failed") => Some(ChecksEvent::Failed),
        "passed" if outcome_before == Some("failed") => Some(ChecksEvent::Recovered),
        _ => None,
    }
}

/// Whether `text` matches a pattern where `*` stands for any text (and nothing else is special).
pub fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let [first, middle @ .., last] = parts.as_slice() else {
        return pattern == text;
    };
    if parts.len() == 1 {
        return pattern == text;
    }
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// What Stithy tells it of: issues a sync saw, a project deleted.
pub fn event(req: &Value) -> Res<()> {
    let payload = req.get("payload").cloned().unwrap_or_default();
    let event = match s(req, "name") {
        Some("issue.imported") => IssueEvent::Imported,
        Some("issue.closed") => IssueEvent::Closed,
        Some("issue.commented") => IssueEvent::Commented,
        Some("project.removed") => {
            if let Some(project) = s(&payload, "id") {
                forget_project(project)?;
            }
            return Ok(());
        }
        _ => return Ok(()),
    };
    on_issue(&payload, event)
}

fn forget_project(project: &str) -> Res<()> {
    for stored in Stored::of_project(project)? {
        cancel_timers(&stored);
        tables::delete("steps", &json!({"run": {"in": run_ids(&stored.id)?}}).to_string())?;
        tables::delete("running", &json!({"automation": stored.id}).to_string())?;
    }
    for table in ["runs", "automations", "proposals"] {
        tables::delete(table, &json!({"project": project}).to_string())?;
    }
    Ok(())
}

fn run_ids(automation: &str) -> Res<Vec<String>> {
    Ok(crate::find("runs", &json!({"automation": automation}))?
        .iter()
        .filter_map(|r| s(r, "id").map(str::to_owned))
        .collect())
}

/// Runs the project's issue automations for what a sync saw on a task's issue.
fn on_issue(payload: &Value, event: IssueEvent) -> Res<()> {
    let task = payload.get("task").cloned().unwrap_or_default();
    let (Some(project), Some(task_id)) = (s(&task, "project_id"), s(&task, "id")) else {
        return Ok(());
    };
    let source = s(payload, "source");
    for stored in Stored::of_project(project)? {
        if !stored.enabled {
            continue;
        }
        let hit = stored.flow.triggers().find(|(_, trigger)| match trigger {
            Kind::Issue { on, source: only, .. } => {
                on.contains(&event)
                    && issue_passes(trigger, &task)
                    && only.is_none_or(|o| Some(o.to_string().as_str()) == source)
            }
            _ => false,
        });
        // One run per event, even with two triggers that match it.
        let Some((node, _)) = hit else { continue };
        let what = match event {
            IssueEvent::Imported => "New issue",
            IssueEvent::Closed => "Issue closed",
            IssueEvent::Commented => "New comment",
        };
        let text = |k: &str| s(&task, k).unwrap_or("").to_owned();
        let cause = Cause {
            label: format!("{what} on #{}", task.get("number").and_then(Value::as_i64).unwrap_or(0)),
            input: s(payload, "text").map_or_else(
                || format!("{}\n\n{}", text("title"), text("description")),
                str::to_owned,
            ),
            task: Some(task_id.to_owned()),
            by: None,
            trigger: node.id.clone(),
        };
        engine::start(&stored, cause)?;
    }
    Ok(())
}

/// Whether an issue's task passes an issue trigger's filters.
pub fn issue_passes(trigger: &Kind, task: &Value) -> bool {
    let Kind::Issue {
        labels,
        not_labels,
        matches,
        assignee,
        ..
    } = trigger
    else {
        return false;
    };
    let task_labels: Vec<String> = task
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| l.as_str().map(str::to_lowercase))
        .collect();
    let has = |pattern: &String| {
        let pattern = pattern.trim().to_lowercase();
        task_labels.iter().any(|l| glob(&pattern, l))
    };
    if !labels.is_empty() && !labels.iter().any(has) {
        return false;
    }
    if not_labels.iter().any(has) {
        return false;
    }
    if let Some(pattern) = matches.as_deref().filter(|p| !p.trim().is_empty()) {
        let text = format!(
            "{}\n{}",
            s(task, "title").unwrap_or(""),
            s(task, "description").unwrap_or("")
        );
        let pattern = format!("(?i){pattern}");
        if !stithy_core::condition::passes(stithy_core::Test::Matches, &pattern, &text).unwrap_or(false) {
            return false;
        }
    }
    let assigned = s(task, "assignee_id");
    match assignee {
        None => true,
        Some(IssueAssignee::Unassigned) => assigned.is_none(),
        Some(IssueAssignee::User { id }) => assigned == Some(id.to_string().as_str()),
    }
}

pub fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Equal without telling how much of it was.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A webhook: `POST /api/plugins/automations/hooks/run/<token>`, its body the input.
pub fn webhook(req: &Value) -> Res<Value> {
    let answer = |status: u16, body: Value| {
        Ok(json!({"status": status, "headers": [["content-type", "application/json"]], "body": body.to_string()}))
    };
    if s(req, "method") != Some("POST") {
        return answer(405, json!({"error": "send a POST"}));
    }
    // The token is the address's last part (…/hooks/run/<token>).
    let token = s(req, "path").unwrap_or("").trim_matches('/').to_owned();
    if token.is_empty() {
        return answer(
            401,
            json!({"error": "the address needs its token (…/hooks/run/<token>)"}),
        );
    }
    let hashed = hash(&token);
    for stored in Stored::enabled()? {
        let hit = stored.flow.triggers().find(|(node, trigger)| {
            matches!(trigger, Kind::Webhook)
                && stored
                    .states
                    .nodes
                    .get(&node.id)
                    .and_then(|st| st.token_hash.as_deref())
                    .is_some_and(|h| same(h, &hashed))
        });
        let Some((node, _)) = hit else { continue };
        let body = s(req, "body").unwrap_or("");
        if body.len() > 64 * 1024 {
            return answer(413, json!({"error": "the body is longer than 64 KiB"}));
        }
        let cause = Cause {
            label: "Webhook".into(),
            input: body.to_owned(),
            trigger: node.id.clone(),
            ..Cause::default()
        };
        let run = engine::start(&stored, cause)?;
        return answer(202, json!({"run": run.id, "state": run.state}));
    }
    answer(404, json!({"error": "no automation that is on has this token"}))
}
