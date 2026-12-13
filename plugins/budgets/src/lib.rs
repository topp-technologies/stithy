//! Budgets, as a plugin that comes with Stithy: a project's limit per
//! calendar month (in the server's time zone) and each task's limit over
//! its life, at API prices. At 80% and at a limit, the project's people
//! hear of it (a task's: its assignee); with "pause", the agents a reached
//! limit is about stop (a hold, which the core keeps) until the budget
//! allows them again: a limit raised, a task allowed more, a new month.
//! Turned off, it holds nothing.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({ path: "../../crates/plugin-host/wit", world: "app" });

    use super::Budgets;
    export!(Budgets);
}

use bindings::stithy::plugin::{holds, needs, tables, timers, usage, views};
use kit::{Level, Month, dollars, limit, month_of, news, told_value};
use serde_json::{Value, json};

mod kit;
mod team;

struct Budgets;

pub(crate) type Res<T> = Result<T, String>;

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|t| !t.trim().is_empty())
}

pub(crate) fn month() -> Month {
    month_of(now(), &timers::zone())
}

/// One row by id.
pub(crate) fn row(table: &str, id: &str) -> Res<Option<Value>> {
    let query = json!({"where": {"id": id}, "limit": 1});
    let rows: Vec<Value> =
        serde_json::from_str(&tables::find(table, &query.to_string())?).map_err(|e| e.to_string())?;
    Ok(rows.into_iter().next())
}

pub(crate) fn rows(table: &str, filter: &Value) -> Res<Vec<Value>> {
    let mut out = Vec::new();
    loop {
        let query = json!({"where": filter, "limit": 1000, "offset": out.len()});
        let page: Vec<Value> =
            serde_json::from_str(&tables::find(table, &query.to_string())?).map_err(|e| e.to_string())?;
        let n = page.len();
        out.extend(page);
        if n < 1000 {
            return Ok(out);
        }
    }
}

/// What agents spent: a project's since a time, or a task's over its life.
fn spent(filter: &Value) -> Res<f64> {
    let sum: Value = serde_json::from_str(&usage::sum(&filter.to_string())?).map_err(|e| e.to_string())?;
    Ok(sum.get("cost_usd").and_then(Value::as_f64).unwrap_or(0.0))
}

/// A project's limits as kept.
struct Limits {
    month_usd: Option<f64>,
    task_usd: Option<f64>,
    pause: bool,
    told: Value,
}

impl Limits {
    fn of(project: &str) -> Res<Self> {
        let r = row("projects", project)?.unwrap_or_default();
        Ok(Self {
            month_usd: r.get("month_usd").and_then(Value::as_f64),
            task_usd: r.get("task_usd").and_then(Value::as_f64),
            pause: r.get("pause").and_then(Value::as_bool).unwrap_or(false),
            told: r
                .get("told")
                .cloned()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({})),
        })
    }
}

/// A task as heard of: its number and own limit.
struct TaskRow {
    number: Option<i64>,
    own: Option<f64>,
    told: Option<String>,
}

impl TaskRow {
    fn of(task: &str) -> Res<Self> {
        let r = row("tasks", task)?.unwrap_or_default();
        Ok(Self {
            number: r.get("number").and_then(Value::as_i64),
            own: r.get("limit_usd").and_then(Value::as_f64),
            told: s(&r, "told").map(str::to_owned),
        })
    }

    fn name(&self) -> String {
        self.number.map_or_else(|| "The task".to_owned(), |n| format!("#{n}"))
    }
}

fn month_key(project: &str) -> String {
    format!("month:{project}")
}

fn task_key(task: &str) -> String {
    format!("task:{task}")
}

/// Tells about the project's month and pauses or lets its agents go on.
fn check_month(project: &str, limits: &mut Limits) -> Res<()> {
    let key = month_key(project);
    let Some(limit) = limits.month_usd else {
        holds::clear(&key);
        needs::resolve(&key);
        return Ok(());
    };
    let m = month();
    let spent = spent(&json!({"project": project, "since": m.start}))?;
    let level = Level::of(spent, limit);
    // What was told is this month's only.
    let told = (s(&limits.told, "month") == Some(m.key.as_str()))
        .then(|| s(&limits.told, "level").map(str::to_owned))
        .flatten();
    let paused = limits.pause && level == Level::Reached;
    if paused {
        holds::set(
            &key,
            &json!({
                "project": project,
                "reason": format!(
                    "The project reached this month's budget ({} of {}). Its agents start again on {} or when the limit is raised.",
                    dollars(spent),
                    dollars(limit),
                    m.next_label
                ),
                "action": {"label": "Change the budget", "view": "limits"},
            })
            .to_string(),
        )?;
    } else {
        holds::clear(&key);
    }
    if level == Level::Under {
        needs::resolve(&key);
    } else if news(told.as_deref(), level, limit) {
        let title = match (level, paused) {
            (Level::Reached, true) => "Agents paused: this month's budget is reached",
            (Level::Reached, false) => "This month's budget is reached",
            _ => "Most of this month's budget is used",
        };
        let text = format!(
            "{} of {} this month{}",
            dollars(spent),
            dollars(limit),
            if paused {
                format!("; its agents go on {} or when the limit is raised", m.next_label)
            } else {
                String::new()
            }
        );
        needs::raise(
            project,
            &key,
            &json!({"title": title, "text": text, "link": format!("/p/{project}/settings#plugin-budgets-settings")})
                .to_string(),
        )?;
        limits.told = json!({"month": m.key, "level": told_value(level, limit)});
        tables::upsert("projects", &json!({"id": project, "told": limits.told}).to_string())?;
    }
    Ok(())
}

/// Tells about a task's limit and pauses or lets its agents go on.
fn check_task(project: &str, task: &str, limits: &Limits) -> Res<()> {
    let key = task_key(task);
    let mut t = TaskRow::of(task)?;
    let Some(limit) = t.own.or(limits.task_usd) else {
        holds::clear(&key);
        needs::resolve(&key);
        return Ok(());
    };
    let spent = spent(&json!({"task": task}))?;
    let level = Level::of(spent, limit);
    let paused = limits.pause && level == Level::Reached;
    let name = t.name();
    if paused {
        holds::set(
            &key,
            &json!({
                "task": task,
                "reason": format!(
                    "{name} reached its budget ({} of {}); allow more on the task to go on.",
                    dollars(spent),
                    dollars(limit)
                ),
                "action": {"label": "Allow more", "view": "allow"},
            })
            .to_string(),
        )?;
    } else {
        holds::clear(&key);
    }
    if level == Level::Under {
        needs::resolve(&key);
        if t.told.is_some() {
            tables::upsert("tasks", &json!({"id": task, "told": null}).to_string())?;
        }
    } else if news(t.told.as_deref(), level, limit) {
        let title = match (level, paused) {
            (Level::Reached, true) => format!("{name} paused: budget reached"),
            (Level::Reached, false) => format!("{name} reached its budget"),
            _ => format!("{name} used most of its budget"),
        };
        let text = format!(
            "{} of {}{}",
            dollars(spent),
            dollars(limit),
            if paused { "; allow more to go on" } else { "" }
        );
        needs::raise(
            project,
            &key,
            &json!({"title": title, "text": text, "task": task, "link": format!("/p/{project}/tasks/{task}")})
                .to_string(),
        )?;
        t.told = Some(told_value(level, limit));
        tables::upsert(
            "tasks",
            &json!({"id": task, "project": project, "told": t.told}).to_string(),
        )?;
    }
    Ok(())
}

/// What an agent used: the project's month and the task's limit.
fn used(payload: &Value) -> Res<()> {
    let Some(project) = s(payload, "project") else {
        return Ok(());
    };
    let mut limits = Limits::of(project)?;
    check_month(project, &mut limits)?;
    if let Some(task) = s(payload, "task") {
        if let Some(number) = payload.get("number").and_then(Value::as_i64) {
            tables::upsert(
                "tasks",
                &json!({"id": task, "project": project, "number": number}).to_string(),
            )?;
        }
        check_task(project, task, &limits)?;
    }
    Ok(())
}

/// The tasks of a project it paused or told about, and those with their own limit.
fn known_tasks(project: &str) -> Res<Vec<String>> {
    let mut out: Vec<String> = rows("tasks", &json!({"project": project}))?
        .iter()
        .filter(|r| r.get("limit_usd").is_some_and(|l| !l.is_null()) || s(r, "told").is_some())
        .filter_map(|r| s(r, "id").map(str::to_owned))
        .collect();
    let held: Vec<Value> = serde_json::from_str(&holds::mine()).unwrap_or_default();
    for h in held {
        if let Some(task) = s(&h, "task")
            && s(&h, "project") == Some(project)
            && !out.iter().any(|t| t == task)
        {
            out.push(task.to_owned());
        }
    }
    Ok(out)
}

/// Looks at everything again: the month may have turned.
fn recheck_all() -> Res<()> {
    for p in rows("projects", &json!({}))? {
        let Some(project) = s(&p, "id") else { continue };
        let mut limits = Limits::of(project)?;
        check_month(project, &mut limits)?;
    }
    Ok(())
}

fn event(req: &Value) -> Res<()> {
    let payload = req.get("payload").cloned().unwrap_or_default();
    match s(req, "name").unwrap_or("") {
        "usage.recorded" => used(&payload),
        "task.removed" => {
            if let Some(task) = s(&payload, "task") {
                tables::delete("tasks", &json!({"id": task}).to_string())?;
                holds::clear(&task_key(task));
                needs::resolve(&task_key(task));
            }
            Ok(())
        }
        "project.removed" => {
            if let Some(project) = s(&payload, "id").or_else(|| s(req, "project")) {
                tables::delete("tasks", &json!({"project": project}).to_string())?;
                tables::delete("projects", &json!({"id": project}).to_string())?;
                holds::clear(&month_key(project));
                needs::resolve(&month_key(project));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The project's budget, for its settings and the "Budget" dialog.
fn project_view(project: &str, manages: bool) -> Res<Value> {
    let limits = Limits::of(project)?;
    let m = month();
    let spent = spent(&json!({"project": project, "since": m.start}))?;
    Ok(json!({
        "month_usd": limits.month_usd,
        "task_usd": limits.task_usd,
        "pause": limits.pause,
        "month_spent_usd": spent,
        "resets_on": m.next_day,
        "paused": limits.pause && limits.month_usd.is_some_and(|l| spent >= l),
        "can_manage": manages,
    }))
}

/// A task's budget, for its tab and the "Allow more" dialog.
fn task_view(project: &str, task: &str, manages: bool) -> Res<Value> {
    let limits = Limits::of(project)?;
    let t = TaskRow::of(task)?;
    let spent = spent(&json!({"task": task}))?;
    let limit_usd = t.own.or(limits.task_usd);
    Ok(json!({
        "limit_usd": limit_usd,
        "own_limit": t.own.is_some(),
        "task_usd": limits.task_usd,
        "spent_usd": spent,
        "paused": limits.pause && limit_usd.is_some_and(|l| spent >= l),
        "can_manage": manages,
    }))
}

fn amount(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

fn view(req: &Value) -> Res<Value> {
    let ctx = req.get("context").cloned().unwrap_or_default();
    let args = req.get("args").cloned().unwrap_or_default();
    let project = s(&ctx, "project").ok_or("this view is a project's")?;
    let manages = ctx.pointer("/viewer/manages").and_then(Value::as_bool).unwrap_or(false);
    let task = s(&args, "task").or_else(|| s(&ctx, "task"));
    match s(req, "name").unwrap_or("") {
        "project" => project_view(project, manages),
        "save" => {
            if !manages {
                return Err("only the project's owners change its budget".into());
            }
            let month_usd = limit(amount(&args, "month_usd"), "The monthly limit")?;
            let task_usd = limit(amount(&args, "task_usd"), "The limit per task")?;
            let pause = args.get("pause").and_then(Value::as_bool).unwrap_or(false);
            tables::upsert(
                "projects",
                &json!({"id": project, "month_usd": month_usd, "task_usd": task_usd, "pause": pause}).to_string(),
            )?;
            let mut limits = Limits::of(project)?;
            check_month(project, &mut limits)?;
            for task in known_tasks(project)? {
                check_task(project, &task, &limits)?;
            }
            project_view(project, manages)
        }
        "task" => task_view(project, task.ok_or("which task?")?, manages),
        "allow" => {
            let task = task.ok_or("which task?")?;
            if !manages {
                return Err("only the project's owners allow a task more".into());
            }
            let own = limit(amount(&args, "limit_usd"), "The task's limit")?;
            let mut r = json!({"id": task, "project": project, "limit_usd": own});
            if let Some(number) = args.get("number").and_then(Value::as_i64) {
                r["number"] = json!(number);
            }
            tables::upsert("tasks", &r.to_string())?;
            check_task(project, task, &Limits::of(project)?)?;
            // Its other open views (the task's details beside the dialog) show the new limit.
            views::changed(Some(project), &json!({"task": task}).to_string());
            task_view(project, task, manages)
        }
        other => Err(format!("Budgets' views don't call “{other}”")),
    }
}

impl bindings::Guest for Budgets {
    fn call(op: String, request: String) -> Result<String, String> {
        let req: Value = serde_json::from_str(&request).map_err(|e| format!("the request isn't JSON: {e}"))?;
        // A look every few minutes: a month that turned lets agents go on.
        if timers::next("months").is_none() {
            timers::every("months", "*/5 * * * *", "null")?;
        }
        let out = match op.as_str() {
            "event" => {
                event(&req)?;
                team::event(&req)?;
                Value::Null
            }
            "timer" => {
                recheck_all()?;
                team::recheck_all()?;
                Value::Null
            }
            // Budgets per person: a project's, everyone's, and one person's limit.
            "view"
                if matches!(
                    req.pointer("/context/view").and_then(Value::as_str),
                    Some("members" | "people" | "limit")
                ) =>
            {
                team::view(&req)?
            }
            "view" => view(&req)?,
            other => return Err(format!("Budgets isn't called for “{other}”")),
        };
        Ok(out.to_string())
    }
}
