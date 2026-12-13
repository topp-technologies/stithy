//! Budgets per person: a person's limit per calendar month in a project
//! (its owners set it, in its settings) and across every project (an admin
//! sets it, on the Budgets page), at API prices. At 80% and at a limit, the
//! person and who manages the limit hear of it (the project's owners, or the
//! admins); with "pause", the person's agents stop there (a hold, which the
//! core keeps) until the limit allows them again: raised, or a new month.

use crate::kit::{Level, Month, dollars, limit, news, told_value};
use serde_json::{Value, json};

use crate::bindings::stithy::plugin::{holds, needs, tables, usage};
use crate::{Res, month, row, rows, s};

/// What a person's agents spent this month: in a project, or everywhere.
fn spent(person: &str, project: Option<&str>, m: &Month) -> Res<f64> {
    let mut filter = json!({"person": person, "since": m.start});
    if let Some(p) = project {
        filter["project"] = json!(p);
    }
    let sum: Value = serde_json::from_str(&usage::sum(&filter.to_string())?).map_err(|e| e.to_string())?;
    Ok(sum.get("cost_usd").and_then(Value::as_f64).unwrap_or(0.0))
}

fn member_id(project: &str, person: &str) -> String {
    format!("{project}:{person}")
}

fn member_key(project: &str, person: &str) -> String {
    format!("member:{project}:{person}")
}

fn person_key(person: &str) -> String {
    format!("person:{person}")
}

/// What was told this month, from "<month> <level>".
fn told_this_month<'a>(r: &'a Value, m: &Month) -> Option<&'a str> {
    s(r, "told")?
        .split_once(' ')
        .filter(|(month, _)| *month == m.key)
        .map(|(_, level)| level)
}

/// A limit as kept: a member's in a project, or a person's everywhere.
struct Limit {
    table: &'static str,
    id: String,
    person: String,
    /// The project of a member's limit.
    project: Option<String>,
    name: String,
    month_usd: Option<f64>,
    pause: bool,
    row: Value,
}

impl Limit {
    fn of(table: &'static str, r: Value) -> Option<Self> {
        let id = s(&r, "id")?.to_owned();
        let (person, project) = match table {
            "members" => (s(&r, "person")?.to_owned(), Some(s(&r, "project")?.to_owned())),
            _ => (id.clone(), None),
        };
        Some(Self {
            table,
            person,
            project,
            name: s(&r, "name").unwrap_or("Someone").to_owned(),
            month_usd: r.get("month_usd").and_then(Value::as_f64),
            pause: r.get("pause").and_then(Value::as_bool).unwrap_or(false),
            id,
            row: r,
        })
    }

    fn member(project: &str, person: &str) -> Res<Option<Self>> {
        Ok(row("members", &member_id(project, person))?.and_then(|r| Self::of("members", r)))
    }

    fn person(person: &str) -> Res<Option<Self>> {
        Ok(row("people", person)?.and_then(|r| Self::of("people", r)))
    }

    fn key(&self) -> String {
        match &self.project {
            Some(p) => member_key(p, &self.person),
            None => person_key(&self.person),
        }
    }

    /// Tells about it, and pauses the person's agents or lets them go on;
    /// `project`: where they spent, to tell in (a person's limit is
    /// everywhere, its notice in the project they spent in).
    fn check(&self, project: Option<&str>) -> Res<()> {
        let key = self.key();
        let Some(limit) = self.month_usd else {
            holds::clear(&key);
            needs::resolve(&key);
            return Ok(());
        };
        let m = month();
        let spent = spent(&self.person, self.project.as_deref(), &m)?;
        let level = Level::of(spent, limit);
        let paused = self.pause && level == Level::Reached;
        let name = &self.name;
        let (amounts, next) = (format!("{} of {}", dollars(spent), dollars(limit)), &m.next_label);
        if paused {
            let (reason, hold) = match &self.project {
                Some(p) => (
                    format!(
                        "{name} reached their budget in this project ({amounts}). Their agents here start again on {next} or when the limit is raised."
                    ),
                    json!({"project": p, "person": self.person}),
                ),
                None => (
                    // Read by the person themselves as much as by an admin: no "their".
                    format!(
                        "The monthly budget of {name} is used up ({amounts}). Agents of {name} start again on {next} or when an admin raises the limit."
                    ),
                    json!({"person": self.person}),
                ),
            };
            let mut hold = hold;
            hold["reason"] = json!(reason);
            hold["action"] = json!({"label": "Change the limit", "view": "limit"});
            holds::set(&key, &hold.to_string())?;
        } else {
            holds::clear(&key);
        }
        let told = told_this_month(&self.row, &m);
        if level == Level::Under {
            needs::resolve(&key);
            return Ok(());
        }
        let Some(project) = self.project.as_deref().or(project) else {
            return Ok(());
        };
        if !news(told, level, limit) {
            return Ok(());
        }
        let (title, link, managers) = match (&self.project, level, paused) {
            (Some(_), Level::Reached, true) => (
                format!("Agents of {name} paused: their budget here is reached"),
                format!("/p/{project}/settings#plugin-budgets-team-members"),
                "owners",
            ),
            (Some(_), Level::Reached, false) => (
                format!("{name} reached their budget here"),
                format!("/p/{project}/settings#plugin-budgets-team-members"),
                "owners",
            ),
            (Some(_), _, _) => (
                format!("{name} used most of their budget here"),
                format!("/p/{project}/settings#plugin-budgets-team-members"),
                "owners",
            ),
            (None, Level::Reached, true) => (
                format!("Agents of {name} paused: the monthly budget is used up"),
                "/apps/budgets-team/people".to_owned(),
                "admins",
            ),
            (None, Level::Reached, false) => (
                format!("{name} used up the monthly budget"),
                "/apps/budgets-team/people".to_owned(),
                "admins",
            ),
            (None, _, _) => (
                format!("{name} used most of the monthly budget"),
                "/apps/budgets-team/people".to_owned(),
                "admins",
            ),
        };
        let text = format!(
            "{amounts} this month{}",
            if paused {
                format!("; the agents go on {next} or when the limit is raised")
            } else {
                String::new()
            }
        );
        needs::raise(
            project,
            &key,
            &json!({"title": title, "text": text, "link": link, "to": [self.person, managers]}).to_string(),
        )?;
        tables::upsert(
            self.table,
            &json!({"id": self.id, "told": format!("{} {}", m.key, told_value(level, limit))}).to_string(),
        )?;
        Ok(())
    }
}

/// What a person's agent used: their limit in the project and everywhere.
fn used(payload: &Value) -> Res<()> {
    let (Some(project), Some(person)) = (s(payload, "project"), s(payload, "person")) else {
        return Ok(());
    };
    // Their name as it is now, to say whose budget it is.
    let name = s(payload, "person_name");
    for (table, id) in [("members", member_id(project, person)), ("people", person.to_owned())] {
        let Some(r) = row(table, &id)? else { continue };
        if let Some(name) = name.filter(|n| s(&r, "name") != Some(n)) {
            tables::upsert(table, &json!({"id": id, "name": name}).to_string())?;
        }
        if let Some(l) = row(table, &id)?.and_then(|r| Limit::of(table, r)) {
            l.check(Some(project))?;
        }
    }
    Ok(())
}

/// Looks at every limit again: the month may have turned.
pub fn recheck_all() -> Res<()> {
    for table in ["members", "people"] {
        for r in rows(table, &json!({}))? {
            if let Some(l) = Limit::of(table, r) {
                l.check(None)?;
            }
        }
    }
    Ok(())
}

pub fn event(req: &Value) -> Res<()> {
    let payload = req.get("payload").cloned().unwrap_or_default();
    match s(req, "name").unwrap_or("") {
        "usage.recorded" => used(&payload),
        "project.removed" => {
            if let Some(project) = s(&payload, "id").or_else(|| s(req, "project")) {
                for r in rows("members", &json!({"project": project}))? {
                    if let Some(person) = s(&r, "person") {
                        holds::clear(&member_key(project, person));
                        needs::resolve(&member_key(project, person));
                    }
                }
                tables::delete("members", &json!({"project": project}).to_string())?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// A limit for a view: whose, how much, and this month's spending.
fn shown(l: &Limit, m: &Month) -> Res<Value> {
    let spent = spent(&l.person, l.project.as_deref(), m)?;
    Ok(json!({
        "person": l.person,
        "name": l.name,
        "month_usd": l.month_usd,
        "pause": l.pause,
        "spent_usd": spent,
        "paused": l.pause && l.month_usd.is_some_and(|x| spent >= x),
    }))
}

/// The project's limits per person, for its settings.
fn members_view(project: &str, manages: bool) -> Res<Value> {
    let m = month();
    let mut limits = Vec::new();
    let mut pause = false;
    for r in rows("members", &json!({"project": project}))? {
        if let Some(l) = Limit::of("members", r) {
            pause |= l.pause;
            limits.push(shown(&l, &m)?);
        }
    }
    Ok(json!({"limits": limits, "pause": pause, "resets_on": m.next_day, "can_manage": manages}))
}

/// One person's limit everywhere, for the Budgets page.
fn person_view(person: &str, m: &Month) -> Res<Value> {
    match Limit::person(person)? {
        Some(l) => shown(&l, m),
        None => Ok(
            json!({"person": person, "month_usd": null, "pause": false, "spent_usd": spent(person, None, m)?, "paused": false}),
        ),
    }
}

/// The Budgets page: an admin's, everyone's limits; anyone's, their own.
fn people_view(viewer: &str, admin: bool) -> Res<Value> {
    let m = month();
    let mut people = Vec::new();
    if admin {
        for r in rows("people", &json!({}))? {
            if let Some(l) = Limit::of("people", r) {
                people.push(shown(&l, &m)?);
            }
        }
    }
    let mut own_here = Vec::new();
    for r in rows("members", &json!({"person": viewer}))? {
        if let Some(l) = Limit::of("members", r) {
            let mut v = shown(&l, &m)?;
            v["project"] = json!(l.project);
            own_here.push(v);
        }
    }
    Ok(json!({
        "admin": admin,
        "people": people,
        "own": person_view(viewer, &m)?,
        "own_in_projects": own_here,
        "resets_on": m.next_day,
    }))
}

/// What holds agents in a project, for the dialog its paused tasks offer.
fn held_view(project: &str, manages: bool) -> Res<Value> {
    let m = month();
    let held: Vec<Value> = serde_json::from_str(&holds::mine()).unwrap_or_default();
    let mut out = Vec::new();
    for h in held {
        let Some(person) = s(&h, "person") else { continue };
        let l = match s(&h, "project") {
            Some(p) if p == project => Limit::member(project, person)?,
            Some(_) => None,
            None => Limit::person(person)?,
        };
        if let Some(l) = l {
            let mut v = shown(&l, &m)?;
            v["across"] = json!(l.project.is_none());
            out.push(v);
        }
    }
    Ok(json!({"held": out, "resets_on": m.next_day, "can_manage": manages}))
}

fn amount(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

/// Keeps a limit (`None`: removes it) and looks at it again.
fn keep(table: &'static str, id: &str, mut r: Value, month_usd: Option<f64>) -> Res<()> {
    match month_usd {
        Some(_) => {
            r["id"] = json!(id);
            r["month_usd"] = json!(month_usd);
            tables::upsert(table, &r.to_string())?;
            if let Some(l) = row(table, id)?.and_then(|r| Limit::of(table, r)) {
                l.check(None)?;
            }
        }
        None => {
            let before = row(table, id)?.and_then(|r| Limit::of(table, r));
            tables::delete(table, &json!({"id": id}).to_string())?;
            if let Some(l) = before {
                holds::clear(&l.key());
                needs::resolve(&l.key());
            }
        }
    }
    Ok(())
}

pub fn view(req: &Value) -> Res<Value> {
    let ctx = req.get("context").cloned().unwrap_or_default();
    let args = req.get("args").cloned().unwrap_or_default();
    let manages = ctx.pointer("/viewer/manages").and_then(Value::as_bool).unwrap_or(false);
    let viewer = ctx
        .pointer("/viewer/id")
        .and_then(Value::as_str)
        .ok_or("who is looking?")?;
    let project = s(&ctx, "project");
    match s(req, "name").unwrap_or("") {
        "members" => members_view(project.ok_or("this view is a project's")?, manages),
        "save_members" => {
            let project = project.ok_or("this view is a project's")?;
            if !manages {
                return Err("only the project's owners set its limits per person".into());
            }
            let pause = args.get("pause").and_then(Value::as_bool).unwrap_or(false);
            let wanted = args
                .get("limits")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut kept = Vec::new();
            for w in &wanted {
                let person = s(w, "person").ok_or("a limit is a person's")?;
                let month_usd = limit(amount(w, "month_usd"), "A person's limit")?;
                let mut r = json!({"project": project, "person": person, "pause": pause});
                if let Some(name) = s(w, "name") {
                    r["name"] = json!(name);
                }
                keep("members", &member_id(project, person), r, month_usd)?;
                kept.push(person.to_owned());
            }
            for r in rows("members", &json!({"project": project}))? {
                if let Some(person) = s(&r, "person").filter(|p| !kept.iter().any(|k| k == p)) {
                    keep("members", &member_id(project, person), json!({}), None)?;
                }
            }
            members_view(project, manages)
        }
        "people" => people_view(viewer, project.is_none() && manages),
        "save_person" => {
            // Without a project, `manages` is an admin's.
            if project.is_some() || !manages {
                return Err("only admins set a person's limit across projects".into());
            }
            let person = s(&args, "person").ok_or("whose limit?")?;
            let month_usd = limit(amount(&args, "month_usd"), "The monthly limit")?;
            let pause = args.get("pause").and_then(Value::as_bool).unwrap_or(false);
            let mut r = json!({"pause": pause});
            if let Some(name) = s(&args, "name") {
                r["name"] = json!(name);
            }
            keep("people", person, r, month_usd)?;
            people_view(viewer, true)
        }
        "held" => held_view(project.ok_or("this view is a project's")?, manages),
        "raise_member" => {
            let project = project.ok_or("this view is a project's")?;
            if !manages {
                return Err("only the project's owners raise a limit per person".into());
            }
            let person = s(&args, "person").ok_or("whose limit?")?;
            let Some(l) = Limit::member(project, person)? else {
                return Err("they have no limit in this project".into());
            };
            let month_usd = limit(amount(&args, "month_usd"), "The limit")?;
            keep(
                "members",
                &l.id,
                json!({"project": project, "person": person, "pause": l.pause}),
                month_usd,
            )?;
            held_view(project, manages)
        }
        other => Err(format!("Team budgets' views don't call “{other}”")),
    }
}
