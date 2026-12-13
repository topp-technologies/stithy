//! What automations do once a second person signs in, and what an
//! organisation has to answer for. Asked directly where the hooks other
//! plugins implement are asked, and before them:
//!
//! - Whom it runs as (`run_as`): one of the project's people or a service
//!   account an owner picked, instead of its author (`may_save` says who may
//!   pick whom).
//! - Asking before a run that starts an agent (`before_run`): its author and
//!   the project's owners approve it.
//! - A monthly budget (`before_run` holds a run at it, a look every minute
//!   stops one that reaches it, `ended` warns at 80%, `panels` shows it).
//! - The runs of the automations in every project one sees (its page).
//!
//! The options live in the automation (`options`): `run_as`, `ask_first`,
//! `month_usd`; the editor shows them as `fields` says, once the server has
//! a second person.

use serde_json::{Value, json};

use crate::bindings::stithy::plugin::{needs, people, tables, timers};
use crate::{Res, now, s, warn};

/// Sets the look at budgets, every minute.
pub fn keep_looking() {
    if let Err(e) = timers::every("budgets", "* * * * *", "null") {
        warn(&format!("the look at budgets couldn't be set: {e}"));
    }
}

/// More than one person signs in on this server (asked as `person`).
fn several_people(person: &str) -> bool {
    people::request_as(person, "GET", "/system", None)
        .ok()
        .filter(|a| a.status < 300)
        .and_then(|a| serde_json::from_str::<Value>(&a.body).ok())
        .and_then(|v| v.get("multi_user").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// The first second of `now`'s calendar month (UTC).
fn month_start(now: i64) -> (i64, String) {
    let days = now.div_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    ((days - (day - 1)) * 86_400, format!("{year}-{month:02}"))
}

fn usd(amount: f64) -> String {
    format!("${amount:.2}")
}

/// Its options as the automation keeps them.
struct Options {
    run_as: Option<String>,
    ask_first: bool,
    month_usd: Option<f64>,
}

impl Options {
    fn of(v: &Value) -> Self {
        Self {
            run_as: s(v, "run_as").map(str::to_owned),
            ask_first: v.get("ask_first").and_then(Value::as_bool).unwrap_or(false),
            month_usd: v.get("month_usd").and_then(Value::as_f64).filter(|m| *m > 0.0),
        }
    }
}

/// One of automations' own requests (`[[requests]]`), asked directly.
fn automations(request: &str, body: &Value) -> Res<Value> {
    crate::views::request(&json!({"name": request, "request": body}))
}

/// What its runs spent this month, those running included.
fn month_spent(automation: &str, at: i64) -> Res<f64> {
    let (since, _) = month_start(at);
    Ok(
        automations("spent", &json!({"automation": automation, "since": since}))?
            .as_f64()
            .unwrap_or(0.0),
    )
}

/// Who approves its runs and hears of its budget: its author and the project's owners.
fn approvers(project: &str, author: &str) -> Vec<String> {
    let mut out = vec![author.to_owned()];
    let Ok(answer) = people::request_as(author, "GET", &format!("/projects/{project}/people"), None) else {
        return out;
    };
    let list: Value = serde_json::from_str(&answer.body).unwrap_or_default();
    for p in list.as_array().into_iter().flatten() {
        if let Some(id) = s(p, "id")
            && id != author
            && people::manages(id, project)
        {
            out.push(id.to_owned());
        }
    }
    out
}

/// The options it adds to the editor, once the server has a second person.
pub fn fields(r: &Value) -> Value {
    if !several_people(s(r, "person").unwrap_or("")) {
        return json!([]);
    }
    json!([
        {"key": "run_as", "label": "Runs as", "type": "person", "choices": run_as_choices(r),
         "hint": "Its agents and commands run as this member of the project, a service account say (add one under the project's Members). Empty: its author (an agent as whoever pressed Run now)."},
        {"key": "ask_first", "label": "Ask before each run", "type": "bool",
         "hint": "A run that starts an agent waits until its author or an owner approves it. Run now doesn't ask."},
        {"key": "month_usd", "label": "Monthly budget (US$)", "type": "number",
         "hint": "What its agents may spend per calendar month (UTC), at API prices. At it, runs are skipped and a running agent stops."},
    ])
}

/// Whom the automation (`{options}`) runs as, if someone was picked.
pub fn run_as(automation: &Value) -> Option<String> {
    Options::of(automation.get("options").unwrap_or(&Value::Null)).run_as
}

/// Before a run: skip it at its budget, or ask its author and the owners
/// first (`{skip}`, `{ask}`, or null to go).
pub fn before_run(r: &Value) -> Res<Value> {
    let project = s(r, "project").unwrap_or("");
    let automation = r.get("automation").cloned().unwrap_or_default();
    let options = Options::of(automation.get("options").unwrap_or(&Value::Null));
    let starts_agent = r.get("starts_agent").and_then(Value::as_bool).unwrap_or(false);
    if !starts_agent {
        return Ok(Value::Null);
    }
    let id = s(&automation, "id").unwrap_or("");
    if let Some(limit) = options.month_usd
        && month_spent(id, now())? >= limit
    {
        return Ok(json!({"skip": format!("It reached its budget of {} this month.", usd(limit))}));
    }
    if options.ask_first {
        return Ok(json!({"ask": approvers(project, s(&automation, "created_by").unwrap_or(""))}));
    }
    Ok(Value::Null)
}

/// Whom an automation may run as: oneself; for the project's owners and
/// admins also its other members, service accounts among them (one runs in
/// a project it is a member of).
fn run_as_choices(r: &Value) -> Value {
    let (project, person) = (s(r, "project").unwrap_or(""), s(r, "person").unwrap_or(""));
    let manages = r.get("manages").and_then(Value::as_bool).unwrap_or(false);
    let name = |u: &Value| {
        s(u, "display_name")
            .or_else(|| s(u, "username"))
            .unwrap_or("someone")
            .to_owned()
    };
    let mut out = Vec::new();
    for u in members(person, project) {
        let Some(id) = s(&u, "id") else { continue };
        if u.get("disabled").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let service = u.get("service").and_then(Value::as_bool).unwrap_or(false);
        if manages || id == person {
            let what = if id == person {
                " (you)"
            } else if service {
                " (service account)"
            } else {
                ""
            };
            out.push(json!({"value": id, "label": format!("{}{what}", name(&u))}));
        }
    }
    json!(out)
}

/// The project's members (service accounts among them), as the person sees them.
fn members(person: &str, project: &str) -> Vec<Value> {
    people::request_as(person, "GET", &format!("/projects/{project}/members"), None)
        .ok()
        .filter(|a| a.status < 300)
        .and_then(|a| serde_json::from_str::<Value>(&a.body).ok())
        .and_then(|v| v.get("members").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|m| m.get("user").cloned())
        .collect()
}

pub fn may_save(r: &Value) -> Res<()> {
    let project = s(r, "project").unwrap_or("");
    let person = s(r, "person").unwrap_or("");
    let manages = r.get("manages").and_then(Value::as_bool).unwrap_or(false);
    let wanted = Options::of(r.get("options").unwrap_or(&Value::Null));
    let had = Options::of(r.get("before").unwrap_or(&Value::Null));
    if !manages && had.run_as.as_deref().is_some_and(|h| h != person) {
        return Err(
            "it runs as someone an owner picked; only the project's owners and admins change it (you may pause it)"
                .into(),
        );
    }
    if let Some(limit) = r.pointer("/options/month_usd").and_then(Value::as_f64)
        && (!limit.is_finite() || limit <= 0.0)
    {
        return Err("a budget is more than $0".into());
    }
    let Some(id) = wanted.run_as.filter(|w| Some(w) != had.run_as.as_ref() && w != person) else {
        return Ok(());
    };
    if !manages {
        return Err("only the project's owners and admins pick someone else to run as".into());
    }
    // One of the project's people, or a service account.
    let known = members(person, project).iter().any(|p| s(p, "id") == Some(id.as_str()));
    let users = people::request_as(person, "GET", "/users", None)?;
    let users: Value = serde_json::from_str(&users.body).unwrap_or_default();
    let user = users
        .as_array()
        .into_iter()
        .flatten()
        .find(|u| s(u, "id") == Some(id.as_str()));
    match user {
        None => Err("no such user to run as".into()),
        Some(u) if u.get("disabled").and_then(Value::as_bool).unwrap_or(false) => {
            Err(format!("{} is disabled", s(u, "username").unwrap_or("they")))
        }
        // Its steps run with that account's access: in the project, as a member.
        Some(u) if !known => Err(format!(
            "{} isn't one of the project's members: add them under the project's Members first",
            s(u, "username").unwrap_or("they")
        )),
        Some(_) => Ok(()),
    }
}

/// What the list shows: what each automation with a budget spent this month,
/// and the team library once several people sign in.
pub fn panels(project: &str, r: &Value) -> Res<Value> {
    let several = several_people(s(r, "person").unwrap_or(""));
    let ids: Vec<&str> = r
        .get("automations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut out = serde_json::Map::new();
    // The team library: adding one of its automations, saving one to it.
    if several {
        out.insert(
            "*".into(),
            json!([{"title": "Team library", "text": "add an automation from it", "icon": "library", "link": format!("/library/items?category=automations/automation&project={project}&back=/p/{project}/views/automations/automations")}]),
        );
    }
    for id in ids {
        let Ok(automation) = automations("automation", &json!({"id": id})) else {
            continue;
        };
        let shared = json!([{"title": "Team library", "text": "save it there", "icon": "library",
                    "link": format!("/library/items?category=automations/automation&project={project}&save={id}&back=/p/{project}/views/automations/automations")}]);
        out.insert(id.to_owned(), if several { shared } else { json!([]) });
        let options = Options::of(automation.get("options").unwrap_or(&Value::Null));
        let Some(Value::Array(list)) = out.get_mut(id) else {
            continue;
        };
        if let Some(limit) = options.month_usd {
            let spent = month_spent(id, now())?;
            list.push(
                json!({"title": "This month", "text": format!("{} of {}", usd(spent), usd(limit)), "link": null}),
            );
        }
        if options.ask_first {
            list.push(json!({"title": "Asks first", "text": "before each run that starts an agent", "link": null}));
        }
    }
    Ok(Value::Object(out))
}

/// A run ended: at 80% of its budget, its people hear of it once a month.
pub fn ended(project: &str, r: &Value) -> Res<()> {
    let Some(id) = r.pointer("/automation/id").and_then(Value::as_str) else {
        return Ok(());
    };
    let automation = automations("automation", &json!({"id": id}))?;
    let options = Options::of(automation.get("options").unwrap_or(&Value::Null));
    let Some(limit) = options.month_usd else { return Ok(()) };
    let at = now();
    let spent = month_spent(id, at)?;
    if spent < limit * 0.8 {
        return Ok(());
    }
    let (_, month) = month_start(at);
    let key = format!("most:{month}:{limit}");
    let told: Vec<Value> = serde_json::from_str(&tables::find(
        "told",
        &json!({"where": {"automation": id}}).to_string(),
    )?)
    .unwrap_or_default();
    if told.first().and_then(|t| s(t, "key")) == Some(key.as_str()) {
        return Ok(());
    }
    tables::upsert("told", &json!({"automation": id, "key": key}).to_string())?;
    let name = r
        .pointer("/automation/name")
        .and_then(Value::as_str)
        .unwrap_or("An automation");
    let author = s(&automation, "created_by").unwrap_or("").to_owned();
    needs::raise(
        project,
        &format!("automation-budget:{id}:{month}"),
        &json!({
            "title": format!("“{name}” used most of its budget"),
            "text": format!("{} of {} this month.", usd(spent), usd(limit)),
            "to": approvers(project, &author),
            "link": format!("/p/{project}/views/automations/automations?at={id}"),
        })
        .to_string(),
    )?;
    Ok(())
}

/// Runs with a budget: a run's agents stop once the month's spending reaches it.
pub fn budgets(at: i64) -> Res<()> {
    let running = automations("running", &json!({}))?;
    for run in running.as_array().into_iter().flatten() {
        let automation = run.get("automation").cloned().unwrap_or_default();
        let Some(limit) = Options::of(automation.get("options").unwrap_or(&Value::Null)).month_usd else {
            continue;
        };
        let id = s(&automation, "id").unwrap_or("");
        if month_spent(id, at)? >= limit {
            let error = format!(
                "It reached its budget of {} this month; its agent was stopped.",
                usd(limit)
            );
            automations("stop", &json!({"run": run.get("run"), "error": error}))?;
        }
    }
    Ok(())
}

/// The runs page: the newest runs of the automations in every project one sees.
pub fn runs_view(req: &Value) -> Res<Value> {
    let person = req.pointer("/context/viewer/id").and_then(Value::as_str);
    match s(req, "name").unwrap_or("") {
        "runs" => crate::views::request(&json!({"name": "runs", "request": {"limit": 100}, "person": person})),
        other => Err(format!("the runs page doesn't call “{other}”")),
    }
}
