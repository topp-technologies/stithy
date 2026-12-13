//! Knowledge for a team, and what an organisation has to answer for. Asked
//! directly where the hooks other plugins implement are asked, and before
//! them:
//!
//! - An entry limited to some people and groups: the others, and their
//!   agents, don't see it (`allowed`).
//! - Who reviews the agents' proposals (`may_review`).
//! - An entry shared with another project, as a copy there that follows it
//!   (`changed` says which copies to bring along; `may_edit` keeps a copy
//!   as its entry says).
//! - A record of every entry handed to an agent (`read`), the organisation's
//!   rules for what an entry may hold (`check`) and how long ended entries
//!   and the record are kept (a daily timer), from its configuration
//!   (`[plugin.knowledge]` in stithyd.toml, `config`).
//!
//! Kept in its tables `audience`, `reviewers`, `shares` and `reads`; its
//! pages (`views`): an entry's audience and shares, the project's reviewers
//! and its record of reads.

pub mod scan;
pub mod views;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::bindings::stithy::plugin::{config, people, tables, timers};
use crate::{now, s, warn};

pub type Res<T> = Result<T, String>;

/// The organisation's rules, its configuration (`[plugin.knowledge]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// Days ended (replaced, no longer true) and rejected entries are kept; none: for ever.
    pub keep_ended_days: Option<u32>,
    /// Days the record of reads is kept.
    pub keep_reads_days: u32,
    /// Proposals and entries are scanned for secrets and personal data.
    pub scan: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            keep_ended_days: None,
            keep_reads_days: 365,
            scan: true,
        }
    }
}

pub fn policy() -> Policy {
    serde_json::from_str(&config::get()).unwrap_or_default()
}

/// Once a day: what the policy keeps no longer goes.
pub fn keep_tidying() {
    if let Err(e) = timers::every("tidy", "41 3 * * *", "null") {
        warn(&format!("the daily tidying couldn't be set: {e}"));
    }
}

/// More than one person signs in on this server (asked as `person`).
pub fn several_people(person: &str) -> bool {
    people::request_as(person, "GET", "/system", None)
        .ok()
        .filter(|a| a.status < 300)
        .and_then(|a| serde_json::from_str::<Value>(&a.body).ok())
        .and_then(|v| v.get("multi_user").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn find(table: &str, filter: &Value) -> Res<Vec<Value>> {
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

fn one(table: &str, filter: &Value) -> Res<Option<Value>> {
    Ok(find(table, filter)?.into_iter().next())
}

pub fn ids(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Some people and groups: `{users: [id], groups: [id]}`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct People {
    pub users: Vec<String>,
    pub groups: Vec<String>,
}

impl People {
    pub fn of(row: &Value) -> Self {
        Self {
            users: ids(row.get("users")),
            groups: ids(row.get("groups")),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.users.is_empty() && self.groups.is_empty()
    }

    /// Whether `person` is one of them, by name or by a group of theirs.
    pub fn includes(&self, person: &str, groups: &[String]) -> bool {
        self.users.iter().any(|u| u == person) || self.groups.iter().any(|g| groups.contains(g))
    }

    pub fn json(&self) -> Value {
        json!({"users": self.users, "groups": self.groups})
    }
}

pub fn groups_of(person: &str) -> Vec<String> {
    people::groups(person)
}

/// Who an entry is limited to; empty: every member of the project.
pub fn audience(entry: &str) -> Res<People> {
    Ok(one("audience", &json!({"entry": entry}))?.map_or_else(People::default, |r| People::of(&r)))
}

pub fn set_audience(project: &str, entry: &str, people: &People) -> Res<()> {
    tables::delete("audience", &json!({"entry": entry}).to_string())?;
    if !people.is_empty() {
        tables::insert(
            "audience",
            &json!({"project": project, "entry": entry, "users": people.users, "groups": people.groups}).to_string(),
        )?;
    }
    Ok(())
}

pub fn reviewers(project: &str) -> Res<People> {
    Ok(one("reviewers", &json!({"project": project}))?.map_or_else(People::default, |r| People::of(&r)))
}

pub fn set_reviewers(project: &str, people: &People) -> Res<()> {
    tables::delete("reviewers", &json!({"project": project}).to_string())?;
    if !people.is_empty() {
        tables::insert(
            "reviewers",
            &json!({"project": project, "users": people.users, "groups": people.groups}).to_string(),
        )?;
    }
    Ok(())
}

/// The copies of an entry in other projects.
pub fn copies_of(entry: &str) -> Res<Vec<Value>> {
    find("shares", &json!({"entry": entry}))
}

/// The share an entry is the copy of, if it is one.
pub fn origin_of(copy: &str) -> Res<Option<Value>> {
    one("shares", &json!({"copy": copy}))
}

/// One of knowledge's own requests (`[[requests]]`), asked directly as `person`.
pub fn knowledge(request: &str, body: &Value, person: Option<&str>) -> Res<Value> {
    crate::answer_request(&json!({"name": request, "request": body, "person": person}))
}

/// Its answer to one of knowledge's hooks (null where it has none).
pub fn hook(name: &str, r: &Value) -> Res<Value> {
    let r = r.clone();
    let project = s(&r, "project").unwrap_or("");
    match name {
        "allowed" => allowed(&r),
        "may_review" => {
            let person = s(&r, "person").unwrap_or("");
            let reviewers = reviewers(project)?;
            if reviewers.is_empty() || reviewers.includes(person, &groups_of(person)) {
                Ok(Value::Null)
            } else {
                Err(
                    "Only the project's reviewers accept or reject proposals (Project settings → Reviewers and \
                     reads)."
                        .into(),
                )
            }
        }
        "may_edit" => {
            let entry = r.get("entry").cloned().unwrap_or_default();
            match origin_of(s(&entry, "id").unwrap_or(""))? {
                Some(share) => Err(format!(
                    "It follows {}: change that entry, or stop sharing it there to change this copy.",
                    s(&share, "follows").unwrap_or("an entry of another project")
                )),
                None => Ok(Value::Null),
            }
        }
        "read" => {
            read(&r)?;
            Ok(Value::Null)
        }
        "check" => check(&policy(), &r).map(|()| Value::Null),
        "changed" => changed(&r),
        "panels" => panels(&r),
        "filters" => filters(&r),
        _ => Ok(Value::Null),
    }
}

/// Of the entries asked about, those the person may see.
fn allowed(r: &Value) -> Res<Value> {
    let asked = ids(r.get("entries"));
    if asked.is_empty() {
        return Ok(json!([]));
    }
    let person = s(r, "person");
    // The project's owners see every entry.
    if let (Some(p), Some(project)) = (person, s(r, "project"))
        && people::manages(p, project)
    {
        return Ok(json!(asked));
    }
    let limited = find("audience", &json!({"entry": {"in": asked}}))?;
    let groups = person.map(groups_of).unwrap_or_default();
    let out: Vec<&String> = asked
        .iter()
        .filter(
            |id| match limited.iter().find(|row| s(row, "entry") == Some(id.as_str())) {
                None => true,
                Some(row) => person.is_some_and(|p| People::of(row).includes(p, &groups)),
            },
        )
        .collect();
    Ok(json!(out))
}

/// Entries handed to an agent, recorded.
fn read(r: &Value) -> Res<()> {
    let at = now();
    for e in r.get("entries").and_then(Value::as_array).into_iter().flatten() {
        let row = json!({
            "project": s(r, "project"), "entry": s(e, "id"), "number": e.get("number"),
            "task": s(r, "task"), "person": s(r, "person"), "model": s(r, "model"),
            "how": s(r, "how").unwrap_or("get"), "at": at,
        });
        if let Err(e) = tables::insert("reads", &row.to_string()) {
            warn(&format!("a read couldn't be recorded: {e}"));
        }
    }
    Ok(())
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// An entry before it is kept: nothing a secret or personal data.
pub fn check(policy: &Policy, r: &Value) -> Res<()> {
    if !policy.scan {
        return Ok(());
    }
    let e = r.get("entry").cloned().unwrap_or_default();
    let text = |k: &str| s(&e, k).unwrap_or("").to_owned();
    // Tags come lowercased: as typed they may have been upper case, as keys
    // and IBANs are, so they are read both ways.
    let tags = ids(e.get("tags")).join(" ");
    let mut fields: Vec<(&str, String)> = vec![
        ("the title", text("title")),
        ("the topic", text("topic")),
        ("the category", text("category")),
        ("the text", text("body")),
        ("the tags", format!("{tags}\n{}", tags.to_uppercase())),
    ];
    for src in e.get("sources").and_then(Value::as_array).into_iter().flatten() {
        fields.push(("a source", s(src, "reference").unwrap_or("").to_owned()));
        fields.extend(s(src, "url").map(|u| ("a source's link", u.to_owned())));
        fields.extend(s(src, "quote").map(|q| ("a source's quote", q.to_owned())));
    }
    for (field, text) in &fields {
        if let Some((found, at)) = scan::scan_at(text) {
            return Err(format!(
                "{} seems to hold {found} (“{at}”). Leave it out: knowledge is read by people and agents of the \
                 project. Name where it is kept instead (e.g. the vault's path).",
                capitalized(field)
            ));
        }
    }
    Ok(())
}

/// An entry changed: its copies follow it (knowledge brings them along),
/// and are seen by the same people.
fn changed(r: &Value) -> Res<Value> {
    let entry = r.get("entry").cloned().unwrap_or_default();
    let Some(id) = s(&entry, "id") else {
        return Ok(Value::Null);
    };
    let copies = copies_of(id)?;
    if copies.is_empty() {
        return Ok(Value::Null);
    }
    let people = audience(id)?;
    let mut follow = Vec::new();
    for c in &copies {
        if let (Some(target), Some(copy)) = (s(c, "target"), s(c, "copy")) {
            set_audience(target, copy, &people)?;
            follow.push(copy.to_owned());
        }
    }
    Ok(json!({ "follow": follow }))
}

/// What the list shows of entries (knowledge's `panels`): who sees one,
/// where it is shared, what it follows, as lines; and buttons for who may
/// limit or share it. Each opens the entry's dialog.
fn panels(r: &Value) -> Res<Value> {
    let Some(project) = s(r, "project") else {
        return Ok(json!({}));
    };
    let about: Vec<Value> = r.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
    let asked: Vec<String> = about.iter().filter_map(|e| s(e, "id").map(str::to_owned)).collect();
    if asked.is_empty() {
        return Ok(json!({}));
    }
    let actor = s(r, "actor");
    let manages = r.get("manages").and_then(Value::as_bool).unwrap_or(false);
    // Limiting an entry to some people needs more than one.
    let several = several_people(s(r, "person").unwrap_or(""));
    let limited = find("audience", &json!({"entry": {"in": asked}}))?;
    let shared = find("shares", &json!({"entry": {"in": asked}}))?;
    let copies = find("shares", &json!({"copy": {"in": asked}}))?;
    let mut out = serde_json::Map::new();
    let mut add = |id: &str, panel: Value| {
        if let Value::Array(list) = out.entry(id.to_owned()).or_insert_with(|| json!([])) {
            list.push(panel);
        }
    };
    let number = |id: &str| {
        about
            .iter()
            .find(|e| s(e, "id") == Some(id))
            .and_then(|e| e.get("number"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let open = |at: String, title: String| json!({"view": "entry", "at": at, "title": title});
    let about_it = |id: &str| {
        open(
            id.to_owned(),
            format!("K{}: who sees it, where it is shared", number(id)),
        )
    };
    for row in &limited {
        if let Some(id) = s(row, "entry") {
            let who = views::names(project, &People::of(row)).join(", ");
            add(id, json!({"title": "Only", "text": who, "open": about_it(id)}));
        }
    }
    let mut names = std::collections::HashMap::new();
    for row in &shared {
        if let (Some(id), Some(target)) = (s(row, "entry"), s(row, "target")) {
            let name = names
                .entry(target.to_owned())
                .or_insert_with(|| views::project_name(target))
                .clone();
            add(id, json!({"title": "Shared with", "text": name, "open": about_it(id)}));
        }
    }
    for row in &copies {
        if let Some(id) = s(row, "copy") {
            add(
                id,
                json!({"title": "Follows", "text": s(row, "follows"), "open": about_it(id)}),
            );
        }
    }
    // A copy is changed through the entry it follows: no buttons on it.
    for e in &about {
        let Some(id) = s(e, "id") else { continue };
        if copies.iter().any(|c| s(c, "copy") == Some(id)) {
            continue;
        }
        let n = number(id);
        if several && (manages || (actor.is_some() && s(e, "author") == actor)) {
            add(
                id,
                json!({"button": "Who sees it…", "open": open(id.to_owned(), format!("Who sees K{n}"))}),
            );
        }
        if s(e, "state") == Some("accepted") {
            add(
                id,
                json!({"button": "Share…", "open": open(format!("{id}#share"), format!("Share K{n}"))}),
            );
        }
    }
    Ok(Value::Object(out))
}

/// The filter it offers knowledge's list (`filters`): the project's entries
/// limited to some people, shared with other projects, or copied from one.
fn filters(r: &Value) -> Res<Value> {
    let Some(project) = s(r, "project") else {
        return Ok(json!([]));
    };
    let mut entries: Vec<String> = find("audience", &json!({"project": project}))?
        .iter()
        .chain(find("shares", &json!({"project": project}))?.iter())
        .filter_map(|row| s(row, "entry").map(str::to_owned))
        .collect();
    entries.extend(
        find("shares", &json!({"target": project}))?
            .iter()
            .filter_map(|row| s(row, "copy").map(str::to_owned)),
    );
    entries.sort();
    entries.dedup();
    Ok(json!([{"id": "limited", "name": "Limited or shared", "entries": entries}]))
}

/// What the policy keeps no longer, as of `now`: old reads, and ended entries (knowledge removes them).
pub fn tidy(policy: &Policy, now: i64) -> Res<()> {
    let day = 86_400;
    let before = now - i64::from(policy.keep_reads_days) * day;
    tables::delete("reads", &json!({"at": {"<": before}}).to_string())?;
    if let Some(days) = policy.keep_ended_days {
        knowledge("forget_ended", &json!({"before": now - i64::from(days) * day}), None)?;
    }
    Ok(())
}

/// A project was deleted: what was kept of it goes; its entries' copies elsewhere stay, following nothing.
pub fn forget_project(project: &str) -> Res<()> {
    for table in ["audience", "reviewers", "reads"] {
        tables::delete(table, &json!({"project": project}).to_string())?;
    }
    tables::delete("shares", &json!({"project": project}).to_string())?;
    tables::delete("shares", &json!({"target": project}).to_string())?;
    Ok(())
}
