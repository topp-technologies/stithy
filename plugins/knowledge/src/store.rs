//! Knowledge in its tables: `entries`, their `sources` and `disputes`, and
//! each project's `settings`.

use serde_json::{Value, json};

use crate::bindings::stithy::plugin::tables;
use crate::model::{Check, Dispute, Entry, Kind, Label, McpCall, Settings, Source, State};

pub type Res<T> = Result<T, String>;

fn find(table: &str, query: &Value) -> Res<Vec<Value>> {
    let rows = tables::find(table, &query.to_string())?;
    serde_json::from_str(&rows).map_err(|e| e.to_string())
}

/// Every row `filter` matches, a thousand at a time.
fn all(table: &str, filter: &Value, order: &[&str]) -> Res<Vec<Value>> {
    let mut out = Vec::new();
    loop {
        let page = find(
            table,
            &json!({"where": filter, "order": order, "limit": 1000, "offset": out.len()}),
        )?;
        let n = page.len();
        out.extend(page);
        if n < 1000 {
            return Ok(out);
        }
    }
}

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn int(row: &Value, key: &str) -> Option<i64> {
    row.get(key).and_then(Value::as_i64)
}

fn entry_of(row: &Value) -> Res<Entry> {
    let state = text(row, "state").unwrap_or_default();
    Ok(Entry {
        id: text(row, "id").ok_or("an entry without an id")?,
        project_id: text(row, "project").unwrap_or_default(),
        number: int(row, "number").unwrap_or_default(),
        title: text(row, "title").unwrap_or_default(),
        body: text(row, "body").unwrap_or_default(),
        category: text(row, "category").unwrap_or_default(),
        tags: row
            .get("tags")
            .and_then(|t| serde_json::from_value(t.clone()).ok())
            .unwrap_or_default(),
        topic: text(row, "topic"),
        label: Label::of_rank(int(row, "label").unwrap_or(1)),
        state: State::parse(&state).ok_or_else(|| format!("an entry in the state “{state}”"))?,
        sources: Vec::new(),
        disputes: Vec::new(),
        task_id: text(row, "task"),
        author: text(row, "author").unwrap_or_default(),
        session_id: text(row, "session"),
        model: text(row, "model"),
        replaces: text(row, "replaces"),
        superseded_by: text(row, "superseded_by"),
        reviewed_by: text(row, "reviewed_by"),
        reviewed_at: int(row, "reviewed_at"),
        created_at: int(row, "created_at").unwrap_or_default(),
        updated_at: int(row, "updated_at").unwrap_or_default(),
        uses: int(row, "uses").unwrap_or_default(),
        last_used_at: int(row, "last_used_at"),
        ended_at: int(row, "ended_at"),
        person: text(row, "person"),
    })
}

fn entry_row(k: &Entry) -> Value {
    json!({
        "id": k.id,
        "project": k.project_id,
        "number": k.number,
        "title": k.title,
        "body": k.body,
        "category": k.category,
        "tags": k.tags,
        "tag_words": k.tags.join(" "),
        "topic": k.topic,
        "label": k.label.rank(),
        "state": k.state.as_str(),
        "task": k.task_id,
        "author": k.author,
        "session": k.session_id,
        "model": k.model,
        "replaces": k.replaces,
        "superseded_by": k.superseded_by,
        "reviewed_by": k.reviewed_by,
        "reviewed_at": k.reviewed_at,
        "created_at": k.created_at,
        "updated_at": k.updated_at,
        "uses": k.uses,
        "last_used_at": k.last_used_at,
        "ended_at": k.ended_at,
        "person": k.person,
    })
}

fn source_of(row: &Value) -> Source {
    Source {
        kind: Kind::parse(&text(row, "kind").unwrap_or_default()).unwrap_or(Kind::Person),
        reference: text(row, "reference").unwrap_or_default(),
        url: text(row, "url"),
        commit: text(row, "at_commit"),
        quote: text(row, "quote"),
        check: Check::parse(&text(row, "check_state").unwrap_or_default()),
        checked_at: int(row, "checked_at"),
        fingerprint: text(row, "fingerprint"),
        snapshot: text(row, "snapshot"),
        current: text(row, "now_text"),
        checked_commit: text(row, "checked_commit"),
        mcp: row
            .get("mcp")
            .filter(|m| !m.is_null())
            .and_then(|m| serde_json::from_value::<McpCall>(m.clone()).ok()),
        note: text(row, "note"),
    }
}

fn source_columns(s: &Source) -> Value {
    json!({
        "kind": s.kind.as_str(),
        "reference": s.reference,
        "url": s.url,
        "at_commit": s.commit,
        "quote": s.quote,
        "check_state": s.check.as_str(),
        "checked_at": s.checked_at,
        "fingerprint": s.fingerprint,
        "snapshot": s.snapshot,
        "now_text": s.current,
        "checked_commit": s.checked_commit,
        "mcp": s.mcp,
        "note": s.note,
    })
}

fn dispute_of(row: &Value) -> Dispute {
    Dispute {
        id: text(row, "id").unwrap_or_default(),
        knowledge_id: text(row, "entry").unwrap_or_default(),
        number: int(row, "number").unwrap_or_default(),
        against_id: text(row, "against"),
        against_number: int(row, "against_number"),
        source: row
            .get("source")
            .filter(|s| !s.is_null())
            .and_then(|s| serde_json::from_value(s.clone()).ok()),
        reason: text(row, "reason").unwrap_or_default(),
        raised_by: text(row, "raised_by").unwrap_or_default(),
        created_at: int(row, "created_at").unwrap_or_default(),
        resolved: int(row, "resolved_at").is_some(),
        resolution: text(row, "resolution"),
        resolved_by: text(row, "resolved_by"),
        resolved_at: int(row, "resolved_at"),
    }
}

/// The sources and open disputes of these entries, put on them.
fn complete(project: &str, mut entries: Vec<Entry>, all_of_project: bool) -> Res<Vec<Entry>> {
    if entries.is_empty() {
        return Ok(entries);
    }
    let ids: Vec<&str> = entries.iter().map(|k| k.id.as_str()).collect();
    let (sources, disputes) = if all_of_project {
        (
            all("sources", &json!({"project": project}), &["position"])?,
            all(
                "disputes",
                &json!({"project": project, "resolved_at": {"null": true}}),
                &["created_at"],
            )?,
        )
    } else {
        let mut sources = Vec::new();
        let mut disputes = Vec::new();
        for chunk in ids.chunks(200) {
            sources.extend(all("sources", &json!({"entry": {"in": chunk}}), &["position"])?);
            disputes.extend(all(
                "disputes",
                &json!({"entry": {"in": chunk}, "resolved_at": {"null": true}}),
                &["created_at"],
            )?);
            disputes.extend(all(
                "disputes",
                &json!({"against": {"in": chunk}, "resolved_at": {"null": true}}),
                &["created_at"],
            )?);
        }
        (sources, disputes)
    };
    for row in &sources {
        let Some(entry) = text(row, "entry") else { continue };
        if let Some(k) = entries.iter_mut().find(|k| k.id == entry) {
            k.sources.push(source_of(row));
        }
    }
    for row in &disputes {
        let d = dispute_of(row);
        for k in entries
            .iter_mut()
            .filter(|k| k.id == d.knowledge_id || d.against_id.as_deref() == Some(&k.id))
        {
            if !k.disputes.iter().any(|x| x.id == d.id) {
                k.disputes.push(d.clone());
            }
        }
    }
    Ok(entries)
}

/// Every entry of the project, newest change first, with sources and open disputes.
pub fn project(project: &str) -> Res<Vec<Entry>> {
    let rows = all("entries", &json!({"project": project}), &["-updated_at", "-number"])?;
    let entries = rows.iter().map(entry_of).collect::<Res<Vec<_>>>()?;
    complete(project, entries, true)
}

/// The project's entries whose words match `text`, the best first (ids only).
pub fn search(project: &str, words: &str) -> Res<Vec<String>> {
    let rows = tables::search(
        "entries",
        words,
        &json!({"where": {"project": project}, "limit": 1000}).to_string(),
    )?;
    let rows: Vec<Value> = serde_json::from_str(&rows).map_err(|e| e.to_string())?;
    Ok(rows.iter().filter_map(|r| text(r, "id")).collect())
}

pub fn get(id: &str) -> Res<Option<Entry>> {
    let Some(row) = find("entries", &json!({"where": {"id": id}, "limit": 1}))?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let k = entry_of(&row)?;
    let project = k.project_id.clone();
    Ok(complete(&project, vec![k], false)?.pop())
}

pub fn by_number(project: &str, number: i64) -> Res<Option<Entry>> {
    let Some(row) = find(
        "entries",
        &json!({"where": {"project": project, "number": number}, "limit": 1}),
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    Ok(complete(project, vec![entry_of(&row)?], false)?.pop())
}

/// Entries whose checkable sources weren't looked at since `before`: their ids.
pub fn due_for_check(before: i64, limit: usize) -> Res<Vec<String>> {
    let rows = find(
        "sources",
        &json!({
            "where": {"kind": {"in": ["code", "url", "issue", "mcp"]}, "checked_at": {"<": before}},
            "order": ["checked_at"],
            "limit": 1000,
        }),
    )?;
    let mut out: Vec<String> = Vec::new();
    for id in rows.iter().filter_map(|r| text(r, "entry")) {
        if !out.contains(&id) {
            out.push(id);
        }
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// Adds the entry with the project's next number; returns that number.
pub fn add(k: &mut Entry) -> Res<i64> {
    for _ in 0..8 {
        let last = find(
            "entries",
            &json!({"where": {"project": k.project_id}, "order": ["-number"], "limit": 1}),
        )?;
        k.number = last.first().and_then(|r| int(r, "number")).unwrap_or(0) + 1;
        let row = entry_row(k);
        let mut row = row.as_object().cloned().unwrap_or_default();
        row.remove("id");
        match tables::insert("entries", &Value::Object(row).to_string()) {
            Ok(id) => {
                k.id = id;
                set_sources(k)?;
                return Ok(k.number);
            }
            Err(e) if e.contains("unique") => continue,
            Err(e) => return Err(e),
        }
    }
    Err("the project's next number was taken again and again; try once more".into())
}

/// Saves the entry's own columns.
pub fn update(k: &Entry) -> Res<()> {
    let mut set = entry_row(k);
    if let Some(o) = set.as_object_mut() {
        o.remove("id");
    }
    tables::update("entries", &json!({"id": k.id}).to_string(), &set.to_string())?;
    Ok(())
}

/// Puts the entry's sources in place of the ones it had.
pub fn set_sources(k: &Entry) -> Res<()> {
    tables::delete("sources", &json!({"entry": k.id}).to_string())?;
    for (i, s) in k.sources.iter().enumerate() {
        let mut row = source_columns(s);
        if let Some(o) = row.as_object_mut() {
            o.insert("project".into(), json!(k.project_id));
            o.insert("entry".into(), json!(k.id));
            o.insert("position".into(), json!(i));
        }
        tables::insert("sources", &row.to_string())?;
    }
    Ok(())
}

/// Saves what a check found of the source at `position`, unless another
/// check saved since `before` (then its finding stands): whether it saved.
pub fn set_source_check(entry: &str, position: usize, s: &Source, before: Option<i64>) -> Res<bool> {
    let checked = match before {
        Some(at) => json!(at),
        None => json!({"null": true}),
    };
    let n = tables::update(
        "sources",
        &json!({"entry": entry, "position": position, "checked_at": checked}).to_string(),
        &source_columns(s).to_string(),
    )?;
    Ok(n > 0)
}

/// Counts the entries as read in full.
pub fn used(entries: &[Entry], now: i64) -> Res<()> {
    for k in entries {
        tables::update(
            "entries",
            &json!({"id": k.id}).to_string(),
            &json!({"uses": k.uses + 1, "last_used_at": now}).to_string(),
        )?;
    }
    Ok(())
}

/// The entries that ended before `before` (replaced, no longer true, rejected).
pub fn ended_before(before: i64) -> Res<Vec<Entry>> {
    all("entries", &json!({"ended_at": {"<": before}}), &["ended_at"])?
        .iter()
        .map(entry_of)
        .collect()
}

/// Everything of a project that was deleted.
pub fn forget_project(project: &str) -> Res<()> {
    let of = json!({ "project": project }).to_string();
    for table in ["sources", "disputes", "entries", "settings"] {
        tables::delete(table, &of)?;
    }
    Ok(())
}

pub fn delete(k: &Entry) -> Res<()> {
    tables::delete("sources", &json!({"entry": k.id}).to_string())?;
    tables::delete("disputes", &json!({"entry": k.id}).to_string())?;
    tables::update(
        "disputes",
        &json!({"against": k.id}).to_string(),
        &json!({"against": null}).to_string(),
    )?;
    tables::delete("entries", &json!({"id": k.id}).to_string())?;
    Ok(())
}

pub fn add_dispute(project: &str, d: &Dispute) -> Res<String> {
    tables::insert(
        "disputes",
        &json!({
            "project": project,
            "entry": d.knowledge_id,
            "number": d.number,
            "against": d.against_id,
            "against_number": d.against_number,
            "source": d.source,
            "reason": d.reason,
            "raised_by": d.raised_by,
            "created_at": d.created_at,
        })
        .to_string(),
    )
}

pub fn dispute(id: &str) -> Res<Option<Dispute>> {
    Ok(find("disputes", &json!({"where": {"id": id}, "limit": 1}))?
        .first()
        .map(dispute_of))
}

/// Settles an open dispute: false when it was settled already.
pub fn resolve_dispute(id: &str, resolution: &str, actor: &str, now: i64) -> Res<bool> {
    let n = tables::update(
        "disputes",
        &json!({"id": id, "resolved_at": {"null": true}}).to_string(),
        &json!({"resolution": resolution, "resolved_by": actor, "resolved_at": now}).to_string(),
    )?;
    Ok(n > 0)
}

/// Settles the open disputes about an entry (either side).
pub fn resolve_disputes_of(entry: &str, resolution: &str, actor: &str, now: i64) -> Res<()> {
    let set = json!({"resolution": resolution, "resolved_by": actor, "resolved_at": now}).to_string();
    tables::update(
        "disputes",
        &json!({"entry": entry, "resolved_at": {"null": true}}).to_string(),
        &set,
    )?;
    tables::update(
        "disputes",
        &json!({"against": entry, "resolved_at": {"null": true}}).to_string(),
        &set,
    )?;
    Ok(())
}

pub fn settings(project: &str) -> Res<Settings> {
    Ok(find("settings", &json!({"where": {"project": project}, "limit": 1}))?
        .first()
        .and_then(|r| r.get("settings"))
        .and_then(|s| serde_json::from_value(s.clone()).ok())
        .unwrap_or_default())
}

pub fn set_settings(project: &str, s: &Settings) -> Res<()> {
    let existing = find("settings", &json!({"where": {"project": project}, "limit": 1}))?;
    match existing.first().and_then(|r| text(r, "id")) {
        Some(id) => {
            tables::update(
                "settings",
                &json!({"id": id}).to_string(),
                &json!({"settings": s}).to_string(),
            )?;
        }
        None => {
            tables::insert("settings", &json!({"project": project, "settings": s}).to_string())?;
        }
    }
    Ok(())
}
