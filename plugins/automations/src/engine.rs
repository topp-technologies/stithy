//! Runs: one starts from a trigger, its steps run through Stithy
//! (`steps.start`) and each one's end (`step-ended`) starts what follows.
//! A run never overlaps the one before it; a failure that nothing handles
//! fails the run, and the run ends once none of its steps runs.

use serde_json::{Value, json};
use stithy_core::Outcome;
use stithy_core::flow::{Flow, MAX_VISITS, RunEnd, name as node_name};
use stithy_core::workflow::{Node, Step as Kind};

use crate::bindings::stithy::plugin::{needs, steps, tables, views};
use crate::model::{Run, RunState, Step, Stored};
use crate::{Res, now, s, warn};

/// What a step passes on is kept to its last this many bytes.
const MAX_OUTPUT: usize = 64 * 1024;
/// A command's log is kept to its last this many bytes.
const MAX_LOG: usize = 256 * 1024;
/// A run waiting for approval is declined after this long.
pub const APPROVAL_SECS: i64 = 24 * 60 * 60;

/// What a run starts from.
#[derive(Debug, Clone, Default)]
pub struct Cause {
    pub label: String,
    pub input: String,
    /// The task an issue event is about.
    pub task: Option<String>,
    /// Who pressed Run now.
    pub by: Option<String>,
    /// The trigger node it starts from.
    pub trigger: String,
}

/// The project's open views look again.
pub fn changed(project: &str) {
    views::changed(Some(project), &json!({"automations": true}).to_string());
}

/// The end of `text`, at most `max` bytes.
pub fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut from = text.len() - max;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    format!("…\n{}", &text[from..])
}

/// What its team part, then the plugins implementing `before_run`, say before a run: skip it, ask someone first, or go.
enum Before {
    Go,
    Skip(String),
    Ask(Vec<String>),
}

fn before_run(stored: &Stored, run: &Run, starts_agent: bool) -> Before {
    let request = json!({
        "project": stored.project, "automation": stored.brief(),
        "run": {"id": run.id, "cause": run.cause, "by": run.started_by}, "starts_agent": starts_agent,
    });
    let mut ask = Vec::new();
    let answers = std::iter::once(crate::team::before_run(&request))
        .chain(crate::others("before_run", &request).into_iter().map(|(_, a)| a));
    for answer in answers {
        match answer {
            Ok(Value::Null) => {}
            Ok(a) if a.get("skip").is_some() => {
                return Before::Skip(s(&a, "skip").unwrap_or("A plugin held it back.").to_owned());
            }
            Ok(a) => ask.extend(
                a.get("ask")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str().map(str::to_owned)),
            ),
            Err(why) => return Before::Skip(why),
        }
    }
    if ask.is_empty() { Before::Go } else { Before::Ask(ask) }
}

/// Whom its steps run as: the person picked in its options, else another
/// plugin's choice (`run_as`), else `fallback` (its author, whoever pressed
/// Run now).
pub fn runs_as(stored: &Stored) -> Option<String> {
    let automation = stored.brief();
    crate::team::run_as(&automation).or_else(|| {
        let request = json!({"project": stored.project, "automation": automation});
        crate::others("run_as", &request)
            .into_iter()
            .find_map(|(_, a)| a.ok()?.as_str().map(str::to_owned))
    })
}

/// Starts a run, unless the one before it still runs (then it's noted as
/// skipped). Its first steps start at once.
pub fn start(stored: &Stored, cause: Cause) -> Res<Run> {
    let at = now();
    let mut run = Run {
        id: String::new(),
        project: stored.project.clone(),
        automation: stored.id.clone(),
        cause: cause.label.clone(),
        state: RunState::Running,
        started_at: at,
        ended_at: None,
        task: cause.task.clone(),
        session: None,
        log: None,
        error: None,
        cost_usd: None,
        input: Some(cause.input.clone()),
        trigger_node: Some(cause.trigger.clone()),
        started_by: cause.by.clone(),
    };
    run.add()?;
    // The one that runs now: a second can't take its place.
    let busy = tables::insert("running", &json!({"automation": stored.id, "run": run.id}).to_string()).is_err();
    let before = if busy {
        Before::Skip("The run before it was still running.".into())
    } else {
        before_run(stored, &run, stored.flow.starts_agent())
    };
    match before {
        Before::Skip(why) => {
            if !busy {
                let _ = tables::delete("running", &json!({"run": run.id}).to_string());
            }
            run.state = RunState::Skipped;
            run.ended_at = Some(at);
            run.error = Some(why);
            run.save()?;
        }
        // Run now doesn't ask.
        Before::Ask(people) if cause.by.is_none() => {
            run.state = RunState::Approval;
            run.save()?;
            needs::raise(
                &stored.project,
                &format!("approval:{}", run.id),
                &json!({
                    "title": format!("“{}” waits for your approval", stored.name),
                    "text": run.cause, "to": people,
                    "link": format!("/p/{}/views/automations/automations?at={}", stored.project, stored.id),
                })
                .to_string(),
            )?;
        }
        _ => {
            changed(&stored.project);
            go_on(stored, &mut run, &cause.trigger, &Outcome::Done, &Ctx::of_cause(&cause))?;
            return Ok(run);
        }
    }
    changed(&stored.project);
    Ok(run)
}

/// What a step works with.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    /// The trigger's input.
    pub input: String,
    /// What the step before passed on.
    pub output: Option<String>,
    /// The issue's task, or the one a step before made.
    pub task: Option<String>,
    /// Who pressed Run now.
    pub by: Option<String>,
}

impl Ctx {
    fn of_cause(cause: &Cause) -> Self {
        Self {
            input: cause.input.clone(),
            output: None,
            task: cause.task.clone(),
            by: cause.by.clone(),
        }
    }

    /// As Stithy fills a step's text from it.
    pub fn json(&self, name: &str) -> Value {
        json!({
            "input": self.input, "output": self.output, "task": self.task,
            "values": {"automation.name": name}, "env": {"STITHY_AUTOMATION": name},
            "title": name, "actor": name,
        })
    }
}

/// Starts the steps that follow `from`, which ended with `outcome`; the run
/// ends when none runs.
fn go_on(stored: &Stored, run: &mut Run, from: &str, outcome: &Outcome, ctx: &Ctx) -> Res<()> {
    let next: Vec<Node> = stored.flow.next(from, outcome).into_iter().cloned().collect();
    for node in next {
        start_step(stored, run, &node, ctx)?;
    }
    settle(&run.id)
}

/// Notes a step and starts it through Stithy; a node that ran too often in
/// this run fails instead.
fn start_step(stored: &Stored, run: &mut Run, node: &Node, ctx: &Ctx) -> Res<()> {
    if node.step.trigger().is_some() {
        return Ok(());
    }
    // Ended meanwhile, e.g. stopped: nothing more starts.
    let Some(now_run) = Run::get(&run.id)? else {
        return Ok(());
    };
    if now_run.state != RunState::Running {
        return Ok(());
    }
    let visits = Step::of(&run.id)?.iter().filter(|s| s.node == node.id).count();
    let at = now();
    let mut step = Step {
        id: String::new(),
        run: run.id.clone(),
        node: node.id.clone(),
        state: "running".into(),
        started_at: at,
        ended_at: None,
        task: ctx.task.clone(),
        session: None,
        output: None,
        log: None,
        error: None,
        cost_usd: None,
        handle: None,
    };
    if visits >= MAX_VISITS {
        let error = format!("it ran {MAX_VISITS} times in this run already");
        step.state = Outcome::Failed.as_str().into();
        step.ended_at = Some(at);
        step.error = Some(error.clone());
        step.add()?;
        let mut now_run = now_run;
        if now_run.error.is_none() {
            now_run.error = Some(format!("“{}”: {error}", node_name(node)));
            now_run.save()?;
        }
        changed(&stored.project);
        return Ok(());
    }
    step.add()?;
    // A command runs as whoever wrote it (or the one picked), an agent
    // as the one picked, whoever pressed Run now or its author.
    let chosen = runs_as(stored);
    let person = match &node.step {
        Kind::RunCommand { author, .. } => chosen
            .clone()
            .or_else(|| author.map(|a| a.to_string()))
            .unwrap_or_else(|| stored.created_by.clone()),
        _ => chosen
            .or_else(|| ctx.by.clone())
            .unwrap_or_else(|| stored.created_by.clone()),
    };
    let node_json = serde_json::to_string(node).map_err(|e| e.to_string())?;
    match steps::start(
        &stored.project,
        &person,
        &node_json,
        &ctx.json(&stored.name).to_string(),
    ) {
        Ok(handle) => {
            step.handle = Some(handle);
            step.save()?;
        }
        Err(why) => {
            end_step(stored, step, End::failed(why))?;
        }
    }
    changed(&stored.project);
    Ok(())
}

/// How a step ended.
#[derive(Debug, Clone, Default)]
pub struct End {
    pub outcome: Outcome,
    pub output: Option<String>,
    pub error: Option<String>,
    pub task: Option<String>,
    pub session: Option<String>,
    pub log: Option<String>,
    pub cost_usd: Option<f64>,
}

impl End {
    pub fn failed(error: String) -> Self {
        Self {
            outcome: Outcome::Failed,
            error: Some(error),
            ..Self::default()
        }
    }
}

/// One of the steps it started ended (op `step-ended`).
pub fn step_ended(req: &Value) -> Res<()> {
    let Some(handle) = s(req, "handle") else { return Ok(()) };
    let Some(step) = Step::by_handle(handle)? else {
        return Ok(());
    };
    let Some(run) = Run::get(&step.run)? else { return Ok(()) };
    let Some(stored) = Stored::get(&run.automation)? else {
        return Ok(());
    };
    let outcome: Outcome = req
        .get("outcome")
        .cloned()
        .and_then(|o| serde_json::from_value(o).ok())
        .unwrap_or(Outcome::Failed);
    let text = |k: &str| s(req, k).map(str::to_owned);
    let end = End {
        outcome,
        output: text("output"),
        error: text("error"),
        task: text("task"),
        session: text("session"),
        log: text("log"),
        cost_usd: req.get("cost_usd").and_then(Value::as_f64),
    };
    end_step(&stored, step, end)
}

/// Its agent or task, while the step still runs (`step-ended` with outcome "running").
fn note(step: &mut Step, end: &End) {
    step.task = end.task.clone().or(step.task.take());
    step.session = end.session.clone().or(step.session.take());
}

/// Ends a step and starts what follows it. A failure that nothing follows
/// fails the run (when the rest of it ended).
fn end_step(stored: &Stored, mut step: Step, end: End) -> Res<()> {
    if step.state != "running" {
        return Ok(());
    }
    let Some(mut run) = Run::get(&step.run)? else {
        return Ok(());
    };
    note(&mut step, &end);
    step.state = end.outcome.as_str().into();
    step.ended_at = Some(now());
    step.output = end.output.as_deref().map(|o| tail(o, MAX_OUTPUT));
    step.error = end.error.clone();
    step.log = end.log.as_deref().map(|l| tail(l, MAX_LOG));
    step.cost_usd = end.cost_usd;
    step.handle = None;
    step.save()?;
    let flow = &stored.flow;
    let handled = flow.handles_failure(&step.node);
    let failed = end.outcome == Outcome::Failed && !handled;
    run.task = step.task.clone().or(run.task);
    run.session = step.session.clone().or(run.session);
    run.log = step.log.clone().or(run.log);
    if failed && run.error.is_none() {
        let why = end.error.clone().unwrap_or_else(|| "it failed".into());
        // One step: its error as it is; more: which step said it.
        run.error = Some(match flow.node(&step.node) {
            Some(n) if flow.actions().count() > 1 => format!("“{}”: {why}", node_name(n)),
            _ => why,
        });
    }
    run.save()?;
    changed(&stored.project);
    if failed || run.state != RunState::Running {
        return settle(&run.id);
    }
    let ctx = Ctx {
        input: run.input.clone().unwrap_or_default(),
        output: step.output.clone(),
        task: step.task.clone().or(run.task.clone()),
        by: run.started_by.clone(),
    };
    go_on(stored, &mut run, &step.node, &end.outcome, &ctx)
}

/// Ends the run once none of its steps runs: failed when a failure went
/// nowhere, else succeeded.
pub fn settle(run_id: &str) -> Res<()> {
    let Some(run) = Run::get(run_id)? else { return Ok(()) };
    if run.state != RunState::Running || Step::of(run_id)?.iter().any(|s| s.state == "running") {
        return Ok(());
    }
    match run.error.clone() {
        Some(error) => finish(run, RunState::Failed, Some(error)),
        None => finish(run, RunState::Succeeded, None),
    }
}

/// Ends a run (and any step of it still running) and tells about a failure.
pub fn finish(mut run: Run, outcome: RunState, error: Option<String>) -> Res<()> {
    let at = now();
    let steps = Step::of(&run.id)?;
    for mut step in steps.iter().filter(|s| s.state == "running").cloned() {
        if let Some(handle) = step.handle.take() {
            steps::stop(&handle);
        }
        step.state = Outcome::Failed.as_str().into();
        step.ended_at = Some(at);
        step.error = Some(error.clone().unwrap_or_else(|| "the run ended".into()));
        step.save()?;
    }
    run.state = outcome;
    run.ended_at = Some(at);
    let costs: Vec<f64> = steps.iter().filter_map(|s| s.cost_usd).collect();
    run.cost_usd = (!costs.is_empty()).then(|| costs.iter().sum());
    run.error = error.clone().or(run.error);
    run.save()?;
    tables::delete("running", &json!({"run": run.id}).to_string())?;
    let Some(stored) = Stored::get(&run.automation)? else {
        return Ok(());
    };
    changed(&stored.project);
    let told = json!({
        "project": stored.project, "automation": {"id": stored.id, "name": stored.name},
        "run": {"id": run.id, "state": run.state, "error": run.error, "cost_usd": run.cost_usd},
    });
    if let Err(e) = crate::team::ended(&stored.project, &told) {
        warn(&format!("its budget on a run's end: {e}"));
    }
    for (plugin, answer) in crate::others("ended", &told) {
        if let Err(e) = answer {
            warn(&format!("{plugin} on a run's end: {e}"));
        }
    }
    if matches!(outcome, RunState::Succeeded | RunState::Failed) {
        after_finished(&stored, &run, outcome)?;
    }
    if let Some(error) = error.filter(|_| outcome == RunState::Failed) {
        needs::raise(
            &stored.project,
            &format!("automation:{}:{}", stored.id, run.started_at),
            &json!({
                "title": format!("“{}” failed", stored.name), "text": error,
                "to": [stored.created_by],
                "link": format!("/p/{}/views/automations/automations?at={}", stored.project, stored.id),
            })
            .to_string(),
        )?;
    }
    Ok(())
}

/// Starts the project's automations that wait for `finished` to end so.
fn after_finished(finished: &Stored, run: &Run, outcome: RunState) -> Res<()> {
    let end = if outcome == RunState::Succeeded {
        RunEnd::Succeeded
    } else {
        RunEnd::Failed
    };
    // What its last step passed on, else why it failed.
    let output = Step::of(&run.id)?
        .iter()
        .rev()
        .find_map(|s| s.output.clone().filter(|o| !o.trim().is_empty()))
        .or(run.error.clone())
        .unwrap_or_default();
    for stored in Stored::of_project(&finished.project)? {
        if !stored.enabled || stored.id == finished.id {
            continue;
        }
        for (node, trigger) in stored.flow.triggers() {
            let Kind::Finished { automation, on } = trigger else {
                continue;
            };
            if automation.as_deref() != Some(finished.id.as_str()) || !on.contains(&end) {
                continue;
            }
            let cause = Cause {
                label: format!(
                    "“{}” {}",
                    finished.name,
                    if end == RunEnd::Succeeded {
                        "succeeded"
                    } else {
                        "failed"
                    }
                ),
                input: output.clone(),
                trigger: node.id.clone(),
                ..Cause::default()
            };
            if let Err(e) = start(&stored, cause) {
                warn(&format!("an automation after another failed to start: {e}"));
            }
        }
    }
    Ok(())
}

/// A run waiting for approval goes on; `by` approved it.
pub fn approve(stored: &Stored, mut run: Run, by: &str) -> Res<Run> {
    if !stored.enabled {
        return Err("the automation is paused: resume it to run this".into());
    }
    run.state = RunState::Running;
    run.cause = format!("{} · approved by {by}", run.cause);
    // Its agents' spending counts from now.
    run.started_at = now();
    run.save()?;
    needs::resolve(&format!("approval:{}", run.id));
    let trigger = run
        .trigger_node
        .clone()
        .or_else(|| stored.flow.triggers().next().map(|(n, _)| n.id.clone()))
        .unwrap_or_default();
    let ctx = Ctx {
        input: run.input.clone().unwrap_or_default(),
        output: None,
        task: run.task.clone(),
        by: None,
    };
    changed(&stored.project);
    go_on(stored, &mut run, &trigger, &Outcome::Done, &ctx)?;
    Ok(Run::get(&run.id)?.unwrap_or(run))
}

/// A run waiting for approval is declined.
pub fn decline(stored: &Stored, mut run: Run, why: String) -> Res<Run> {
    run.state = RunState::Declined;
    run.ended_at = Some(now());
    run.error = Some(why);
    run.save()?;
    tables::delete("running", &json!({"run": run.id}).to_string())?;
    needs::resolve(&format!("approval:{}", run.id));
    changed(&stored.project);
    Ok(run)
}

/// The flow's steps whose text a person checks: `prepare` seals secrets and checks kinds.
pub fn prepared(project: &str, flow: &mut Flow) -> Res<()> {
    let nodes = serde_json::to_string(&flow.nodes).map_err(|e| e.to_string())?;
    let kept = steps::prepare(project, &nodes)?;
    flow.nodes = serde_json::from_str(&kept).map_err(|e| e.to_string())?;
    Ok(())
}
