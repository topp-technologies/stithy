//! What team knowledge's pages ask, as the person looking: an entry's
//! audience and shares (the `sharing` page), the project's reviewers and its
//! record of reads (the `settings` section).

use serde_json::{Value, json};

use super::{self as team, People, Res, ids};
use crate::bindings::stithy::plugin::{api, tables};
use crate::s;

/// Who looks, and where.
struct Viewer<'a> {
    project: &'a str,
    person: &'a str,
    username: &'a str,
    manages: bool,
}

fn get(path: &str) -> Res<Value> {
    let r = api::request("GET", path, None)?;
    if r.status >= 300 {
        return Err(format!("{path}: HTTP {}", r.status));
    }
    serde_json::from_str(&r.body).map_err(|e| e.to_string())
}

/// The project's people: `[{id, name}]`.
fn people(project: &str) -> Vec<Value> {
    get(&format!("/projects/{project}/people"))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|p| json!({"id": p.get("id"), "name": s(p, "display_name").or(s(p, "username"))}))
        .collect()
}

/// The server's groups: `[{id, name}]` (none where groups aren't kept).
fn groups() -> Vec<Value> {
    get("/groups")
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|g| json!({"id": g.get("id"), "name": g.get("name")}))
        .collect()
}

/// The projects the person looking works in: `[{id, name}]`.
fn projects() -> Vec<Value> {
    get("/projects")
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|p| json!({"id": p.get("id"), "name": p.get("name")}))
        .collect()
}

pub fn project_name(id: &str) -> String {
    projects()
        .iter()
        .find(|p| s(p, "id") == Some(id))
        .and_then(|p| s(p, "name").map(str::to_owned))
        .unwrap_or_else(|| "another project".to_owned())
}

/// Some people and groups by name, people first.
pub fn names(project: &str, who: &People) -> Vec<String> {
    let people = people(project);
    let groups = groups();
    let name = |list: &[Value], id: &str| {
        list.iter()
            .find(|x| s(x, "id") == Some(id))
            .and_then(|x| s(x, "name").map(str::to_owned))
            .unwrap_or_else(|| "someone".to_owned())
    };
    who.users
        .iter()
        .map(|u| name(&people, u))
        .chain(who.groups.iter().map(|g| name(&groups, g)))
        .collect()
}

/// Entries of knowledge by id: `[{id, project, number, title, state, author}]`.
fn entries(list: &[String], person: &str) -> Res<Vec<Value>> {
    let found = team::knowledge("entries", &json!({ "ids": list }), Some(person))?;
    Ok(found.as_array().cloned().unwrap_or_default())
}

/// The entry, of the view's project, as the person may see it.
fn entry(who: &Viewer<'_>, id: &str) -> Res<Value> {
    let e = entries(&[id.to_owned()], who.person)?
        .into_iter()
        .next()
        .ok_or("There is no such entry, or it isn't yours to see.")?;
    if s(&e, "project") != Some(who.project) {
        return Err("That entry is another project's.".into());
    }
    Ok(e)
}

/// People named that are of the project, groups that are the server's.
fn checked(project: &str, args: &Value) -> Res<People> {
    let people = people(project);
    let groups = groups();
    let mut out = People::default();
    for u in ids(args.get("users")) {
        if !people.iter().any(|p| s(p, "id") == Some(u.as_str())) {
            return Err("Someone named isn't a member of the project.".into());
        }
        if !out.users.contains(&u) {
            out.users.push(u);
        }
    }
    for g in ids(args.get("groups")) {
        if !groups.iter().any(|x| s(x, "id") == Some(g.as_str())) {
            return Err("A group named isn't one of this server.".into());
        }
        if !out.groups.contains(&g) {
            out.groups.push(g);
        }
    }
    Ok(out)
}

pub fn call(req: &Value) -> Res<Value> {
    let ctx = req.get("context").cloned().unwrap_or_default();
    let viewer = ctx.get("viewer").cloned().unwrap_or_default();
    let who = Viewer {
        project: s(&ctx, "project").ok_or("team knowledge's pages are a project's")?,
        person: s(&viewer, "id").ok_or("nobody is looking")?,
        username: s(&viewer, "username").unwrap_or(""),
        manages: viewer.get("manages").and_then(Value::as_bool).unwrap_or(false),
    };
    let mut name = s(req, "name").unwrap_or("").to_owned();
    let mut args = req.get("args").cloned().unwrap_or_default();
    // Through the frame's transport: `/team/<call>` with its arguments as the body.
    if name == "api" {
        name = s(&args, "path")
            .and_then(|p| p.strip_prefix("/team/"))
            .unwrap_or("")
            .to_owned();
        args = args.get("body").cloned().unwrap_or_default();
    }
    let id = s(&args, "id").unwrap_or("");
    match name.as_str() {
        "entry" => sharing(&who, id),
        "set_audience" => {
            let e = entry(&who, id)?;
            let author = s(&e, "author").and_then(|a| a.strip_prefix("user:"));
            if author != Some(who.username) && !who.manages {
                return Err("Only whoever wrote it and the project's owners say who sees it.".into());
            }
            if team::origin_of(id)?.is_some() {
                return Err("It is a shared copy: who sees it follows the entry it copies.".into());
            }
            let mut people = checked(who.project, &args)?;
            // Whoever limits it keeps seeing it.
            if !people.is_empty() && !people.includes(who.person, &team::groups_of(who.person)) {
                people.users.push(who.person.to_owned());
            }
            team::set_audience(who.project, id, &people)?;
            // Its copies are for the same people.
            for c in team::copies_of(id)? {
                if let (Some(target), Some(copy)) = (s(&c, "target"), s(&c, "copy")) {
                    team::set_audience(target, copy, &people)?;
                }
            }
            sharing(&who, id)
        }
        "share" => {
            let e = entry(&who, id)?;
            let target = s(&args, "project").ok_or("share with which project?")?;
            if s(&e, "state") != Some("accepted") {
                return Err("Only an accepted entry is shared.".into());
            }
            if target == who.project {
                return Err("It is in that project already.".into());
            }
            if team::origin_of(id)?.is_some() {
                return Err("It is a shared copy: share the entry it follows.".into());
            }
            if team::copies_of(id)?.iter().any(|c| s(c, "target") == Some(target)) {
                return Err("It is shared with that project already.".into());
            }
            if !projects().iter().any(|p| s(p, "id") == Some(target)) {
                return Err("You don't work in that project.".into());
            }
            let follows = format!(
                "K{} of {}",
                e.get("number").and_then(Value::as_i64).unwrap_or(0),
                project_name(who.project)
            );
            let copy = team::knowledge(
                "copy",
                &json!({"entry": id, "project": target, "follows": follows}),
                Some(who.person),
            )?;
            let copy_id = s(&copy, "id").ok_or("knowledge made no copy")?;
            tables::insert(
                "shares",
                &json!({
                    "project": who.project, "entry": id, "number": e.get("number"), "target": target,
                    "copy": copy_id, "copy_number": copy.get("number"), "follows": follows,
                })
                .to_string(),
            )?;
            // Limited to some people: so is the copy.
            let people = team::audience(id)?;
            team::set_audience(target, copy_id, &people)?;
            sharing(&who, id)
        }
        "unshare" => {
            entry(&who, id)?;
            let target = s(&args, "project").ok_or("stop sharing with which project?")?;
            // The copy there is kept, following nothing.
            tables::delete("shares", &json!({"entry": id, "target": target}).to_string())?;
            sharing(&who, id)
        }
        "settings" => settings(&who),
        "set_reviewers" => {
            if !who.manages {
                return Err("Only the project's owners say who reviews.".into());
            }
            let people = checked(who.project, &args)?;
            team::set_reviewers(who.project, &people)?;
            settings(&who)
        }
        "reads" => {
            if !who.manages {
                return Err("Only the project's owners see who read its knowledge.".into());
            }
            let mut filter = json!({"project": who.project});
            if let Some(before) = args.get("before").and_then(Value::as_i64) {
                filter["at"] = json!({ "<": before });
            }
            let query = json!({"where": filter, "order": ["-at"], "limit": 200});
            let rows: Value =
                serde_json::from_str(&tables::find("reads", &query.to_string())?).map_err(|e| e.to_string())?;
            Ok(rows)
        }
        other => Err(format!("team knowledge's pages don't call “{other}”")),
    }
}

/// An entry's audience and shares, with what the pickers offer.
fn sharing(who: &Viewer<'_>, id: &str) -> Res<Value> {
    let e = entry(who, id)?;
    let author = s(&e, "author").and_then(|a| a.strip_prefix("user:"));
    let origin = team::origin_of(id)?;
    let shares: Vec<Value> = team::copies_of(id)?
        .iter()
        .map(|c| {
            let target = s(c, "target").unwrap_or("");
            json!({"project_id": target, "project": project_name(target), "number": c.get("copy_number")})
        })
        .collect();
    Ok(json!({
        "entry": e,
        "audience": team::audience(id)?.json(),
        "shares": shares,
        "follows": origin.as_ref().and_then(|o| s(o, "follows")),
        "may_limit": origin.is_none() && (author == Some(who.username) || who.manages),
        "people": people(who.project),
        "groups": groups(),
        "projects": projects().into_iter().filter(|p| s(p, "id") != Some(who.project)).collect::<Vec<_>>(),
    }))
}

fn settings(who: &Viewer<'_>) -> Res<Value> {
    Ok(json!({
        "reviewers": team::reviewers(who.project)?.json(),
        "people": people(who.project),
        "groups": groups(),
        "can_manage": who.manages,
    }))
}
