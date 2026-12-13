//! What knowledge does: entries proposed, added, changed, reviewed,
//! disputed and settled; their sources checked; what agents start with.

use serde_json::{Value, json};

use crate::bindings::stithy::plugin::{hooks, labels, timers, views};
use crate::freshness::{self, Ctx};
use crate::model::{Check, DECISION, Dispute, Entry, Input, Kind, Label, Settings, Settle, Source, State};
use crate::store::{self, Res};
use crate::{now, warn};

/// Sources read in full are checked again when the last check is older than this.
pub const CHECK_ON_USE: i64 = 3600;
/// Every source in use is checked at least this often.
pub const CHECK_DAILY: i64 = 24 * 3600;
/// How long reading entries spends on their checks, in seconds.
const CHECK_BUDGET: i64 = 20;

const MAX_TITLE: usize = 120;
const MAX_TAGS: usize = 8;
const MAX_TAG: usize = 30;
const MAX_SOURCES: usize = 8;
const MAX_QUOTE: usize = 600;
/// What an agent sees of a body in a search.
const EXCERPT: usize = 160;
const MAX_TOPIC: usize = 40;
const MAX_REASON: usize = 600;

/// Who reads: an agent of the project (on a task or not), on a model, for a person.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub project: &'a str,
    pub task: Option<&'a str>,
    pub model: Option<&'a str>,
    pub person: Option<&'a str>,
}

/// The most closed label a model may read (Stithy knows where models run).
pub fn max_label(model: Option<&str>) -> Label {
    Label::parse(&labels::reads_up_to(model)).unwrap_or(Label::Internal)
}

/// The most open label an entry may have, whatever the project says.
pub fn label_floor() -> Label {
    Label::parse(&labels::floor()).unwrap_or(Label::Public)
}

/// Tells the views (and the counts beside their names) that the project's knowledge changed.
pub fn changed(project: &str) {
    views::changed(Some(project), &json!({"knowledge": true}).to_string());
}

/// Every implementer's answer to one of knowledge's hooks.
fn ask(hook: &str, request: &Value) -> Vec<Result<Value, String>> {
    ask_each(hook, request).into_iter().map(|(_, answer)| answer).collect()
}

/// Each answer to a hook, with whose it is: its own team part's first, then
/// each plugin that implements it.
fn ask_each(hook: &str, request: &Value) -> Vec<(String, Result<Value, String>)> {
    let own = ("knowledge".to_owned(), crate::team::hook(hook, request));
    let others = hooks::call(hook, &request.to_string()).into_iter().map(|a| {
        let answer = a
            .answer
            .and_then(|text| serde_json::from_str(&text).map_err(|e| format!("{}: {e}", a.plugin)));
        (a.plugin, answer)
    });
    std::iter::once(own).chain(others).collect()
}

/// Who looks at a list, as other plugins' hooks are told.
pub struct Looker<'a> {
    pub person: &'a str,
    /// `user:<username>`, as entries name their author.
    pub actor: &'a str,
    pub manages: bool,
}

/// The first refusal of a hook that may refuse.
fn refused(hook: &str, request: &Value) -> Res<()> {
    ask(hook, request).into_iter().find_map(Result::err).map_or(Ok(()), Err)
}

/// Of these entries, those `person` may see: another plugin may limit
/// entries to some people (none: everyone sees them all).
pub fn for_person(project: &str, person: Option<&str>, entries: Vec<Entry>) -> Vec<Entry> {
    let Some(person) = person else {
        return entries;
    };
    if entries.is_empty() {
        return entries;
    }
    let ids: Vec<&str> = entries.iter().map(|k| k.id.as_str()).collect();
    let mut keep: Option<Vec<String>> = None;
    for answer in ask(
        "allowed",
        &json!({"project": project, "person": person, "entries": ids}),
    ) {
        match answer {
            Ok(Value::Array(list)) => {
                let list: Vec<String> = list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
                keep = Some(match keep {
                    Some(k) => k.into_iter().filter(|id| list.contains(id)).collect(),
                    None => list,
                });
            }
            Ok(_) => {}
            // A plugin that couldn't say: nothing limited is shown.
            Err(e) => {
                warn(&format!("who may read entries couldn't be told: {e}"));
                keep = Some(Vec::new());
            }
        }
    }
    match keep {
        Some(keep) => entries.into_iter().filter(|k| keep.contains(&k.id)).collect(),
        None => entries,
    }
}

/// Whether `person` may accept and reject proposals, or why not.
pub fn may_review(project: &str, person: &str) -> Res<()> {
    refused("may_review", &json!({"project": project, "person": person}))
}

/// Tells other plugins that entries were handed to an agent.
fn read_by(reader: &Reader<'_>, entries: &[&Entry], how: &str) {
    if entries.is_empty() {
        return;
    }
    let list: Vec<Value> = entries
        .iter()
        .map(|k| json!({"id": k.id, "number": k.number, "label": k.label}))
        .collect();
    let _ = ask(
        "read",
        &json!({"project": reader.project, "task": reader.task, "person": reader.person, "model": reader.model, "entries": list, "how": how}),
    );
}

/// Other plugins hear an entry changed; the copies one names take its text, label and end.
fn entry_changed(entry: &Entry) {
    for answer in ask("changed", &json!({"project": entry.project_id, "entry": entry})) {
        let follow = match answer {
            Ok(a) => a.get("follow").and_then(Value::as_array).cloned().unwrap_or_default(),
            Err(e) => {
                warn(&format!("a plugin hearing of K{}: {e}", entry.number));
                continue;
            }
        };
        for copy in follow.iter().filter_map(Value::as_str) {
            if let Err(e) = follow_entry(entry, copy) {
                warn(&format!("a copy couldn't follow K{}: {e}", entry.number));
            }
        }
    }
}

/// A copy takes its entry's text, tags, topic and label, and ends when it ends.
fn follow_entry(entry: &Entry, copy: &str) -> Res<()> {
    let Some(old) = store::get(copy)? else {
        return Ok(());
    };
    if old.id == entry.id {
        return Ok(());
    }
    let categories = store::settings(&old.project_id)?.categories;
    let ended = !matches!(entry.state, State::Accepted | State::Proposed);
    let now = now();
    let updated = Entry {
        title: entry.title.clone(),
        body: entry.body.clone(),
        category: if categories.contains(&entry.category) {
            entry.category.clone()
        } else {
            old.category.clone()
        },
        tags: entry.tags.clone(),
        topic: entry.topic.clone(),
        label: entry.label,
        state: if ended { State::Superseded } else { old.state },
        ended_at: if ended {
            entry.ended_at.or(Some(now))
        } else {
            old.ended_at
        },
        updated_at: now,
        ..old
    };
    store::update(&updated)?;
    changed(&updated.project_id);
    Ok(())
}

/// What other plugins add to these entries as a list shows them, by entry
/// id: lines and buttons. What one opens (`open`: a view of the place
/// `dialog`) is always the answering plugin's own.
pub fn panels(project: &str, who: &Looker<'_>, entries: &[Entry]) -> Value {
    let mut out = serde_json::Map::new();
    if entries.is_empty() {
        return Value::Object(out);
    }
    let about: Vec<Value> = entries
        .iter()
        .map(|k| json!({"id": k.id, "number": k.number, "state": k.state, "author": k.author}))
        .collect();
    let request =
        json!({"project": project, "person": who.person, "actor": who.actor, "manages": who.manages, "entries": about});
    for (plugin, answer) in ask_each("panels", &request) {
        match answer {
            Ok(Value::Object(by_entry)) => {
                for (id, list) in by_entry {
                    let Some(list) = list.as_array() else { continue };
                    let list = list.iter().cloned().map(|mut item| {
                        if let Some(open) = item.get_mut("open").and_then(Value::as_object_mut) {
                            open.insert("plugin".into(), json!(plugin));
                        }
                        item
                    });
                    if let Value::Array(have) = out.entry(id).or_insert_with(|| json!([])) {
                        have.extend(list);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => warn(&format!("what another plugin adds to entries: {e}")),
        }
    }
    Value::Object(out)
}

/// A filter another plugin offers for the list ("Limited or shared"): the
/// entries it lets through.
pub struct Filter {
    /// `<plugin>/<id>`.
    pub key: String,
    pub name: String,
    pub entries: Vec<String>,
}

/// The filters other plugins offer for the project's list.
pub fn filters(project: &str, who: &Looker<'_>) -> Vec<Filter> {
    let request = json!({"project": project, "person": who.person, "actor": who.actor, "manages": who.manages});
    let mut out = Vec::new();
    for (plugin, answer) in ask_each("filters", &request) {
        match answer {
            Ok(Value::Array(list)) => {
                for f in list {
                    let (Some(id), Some(name)) = (
                        f.get("id").and_then(Value::as_str),
                        f.get("name").and_then(Value::as_str),
                    ) else {
                        continue;
                    };
                    let entries = f
                        .get("entries")
                        .and_then(Value::as_array)
                        .map(|l| l.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                        .unwrap_or_default();
                    out.push(Filter {
                        key: format!("{plugin}/{id}"),
                        name: name.to_owned(),
                        entries,
                    });
                }
            }
            Ok(_) => {}
            Err(e) => warn(&format!("another plugin's filters: {e}")),
        }
    }
    out
}

/// A copy, in `project`, of an accepted entry another plugin shares there.
pub fn copy(entry: &Entry, project: &str, follows: &str, actor: &str) -> Res<Entry> {
    if entry.state != State::Accepted {
        return Err("only an accepted entry is copied".into());
    }
    let categories = store::settings(project)?.categories;
    let category = if categories.contains(&entry.category) {
        entry.category.clone()
    } else {
        categories.first().cloned().unwrap_or_else(|| entry.category.clone())
    };
    let input = crate::model::Input {
        title: entry.title.clone(),
        body: entry.body.clone(),
        category,
        tags: entry.tags.clone(),
        topic: entry.topic.clone(),
        label: Some(entry.label),
        sources: vec![Source::new(crate::model::Kind::Entry, follows)],
    };
    add(project, actor, None, input)
}

/// Which entries to list.
#[derive(Default)]
pub struct Query<'a> {
    pub states: &'a [State],
    /// What an agent on this task may read: accepted entries and the task's
    /// own proposals (with `states` empty: those alone).
    pub visible_to: Option<Option<&'a str>>,
    pub task: Option<&'a str>,
    pub category: Option<&'a str>,
    pub tag: Option<&'a str>,
    pub text: Option<&'a str>,
    pub stale: bool,
    pub disputed: bool,
    pub topic: Option<&'a str>,
    pub max_label: Option<Label>,
    pub label: Option<Label>,
    pub limit: usize,
}

/// The project's entries a query finds: the best matches first with words, else the newest.
pub fn list(project: &str, all: &[Entry], q: &Query<'_>) -> Res<Vec<Entry>> {
    // "K8" (or "8") is that entry, by its number; other text is searched.
    let number = q
        .text
        .map(str::trim)
        .and_then(|t| t.strip_prefix(['K', 'k']).unwrap_or(t).parse::<i64>().ok());
    let order: Option<Vec<String>> = match (number, q.text) {
        (Some(n), _) => Some(all.iter().filter(|k| k.number == n).map(|k| k.id.clone()).collect()),
        (None, Some(t)) if !t.trim().is_empty() => Some(store::search(project, t)?),
        _ => None,
    };
    let fits = |k: &Entry| -> bool {
        let state_ok = match q.visible_to {
            Some(task) => k.visible_to(task),
            None => q.states.is_empty() || q.states.contains(&k.state),
        };
        state_ok
            && q.task.is_none_or(|t| k.task_id.as_deref() == Some(t))
            && q.category.is_none_or(|c| k.category.eq_ignore_ascii_case(c))
            && q.tag.is_none_or(|t| k.tags.iter().any(|x| x.eq_ignore_ascii_case(t)))
            && q.topic
                .is_none_or(|t| k.topic.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(t.trim())))
            && (!q.stale || k.is_stale())
            && (!q.disputed || k.is_disputed())
            && q.max_label.is_none_or(|m| k.label <= m)
            && q.label.is_none_or(|l| k.label == l)
    };
    let limit = if q.limit == 0 { 500 } else { q.limit };
    let out: Vec<Entry> = match order {
        Some(ids) => ids
            .iter()
            .filter_map(|id| all.iter().find(|k| &k.id == id))
            .filter(|k| fits(k))
            .take(limit)
            .cloned()
            .collect(),
        None => all.iter().filter(|k| fits(k)).take(limit).cloned().collect(),
    };
    Ok(out)
}

/// The project's topics, of entries in use.
pub fn topics(all: &[Entry]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in all
        .iter()
        .filter(|k| matches!(k.state, State::Accepted | State::Proposed))
        .filter_map(|k| k.topic.clone())
    {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
            out.push(t);
        }
    }
    out.sort_by_key(|t| t.to_lowercase());
    out
}

/// What `reader` may list: accepted entries (and its task's proposals) up to its model's label.
pub fn readable<'a>(reader: &Reader<'a>) -> Query<'a> {
    Query {
        visible_to: Some(reader.task),
        max_label: Some(max_label(reader.model)),
        ..Query::default()
    }
}

pub fn set_settings(project: &str, s: Settings) -> Res<Settings> {
    let mut categories: Vec<String> = Vec::new();
    for c in s.categories.iter().map(|c| c.trim()).filter(|c| !c.is_empty()) {
        if c.chars().count() > 40 {
            return Err(format!("the category “{c}” is longer than 40 characters"));
        }
        if !categories.iter().any(|x| x.eq_ignore_ascii_case(c)) {
            categories.push(c.to_owned());
        }
    }
    if categories.is_empty() {
        return Err("give at least one category".into());
    }
    if categories.len() > 30 {
        return Err("at most 30 categories".into());
    }
    if s.guidelines.chars().count() > 2000 {
        return Err("the guidelines are longer than 2000 characters".into());
    }
    if !(100..=4000).contains(&s.max_chars) {
        return Err("the longest text is between 100 and 4000 characters".into());
    }
    if s.index_tokens > 8000 {
        return Err("the list at an agent's start takes at most 8000 tokens".into());
    }
    let mut mcp_safe: Vec<String> = s
        .mcp_safe
        .iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| t.split_once('/').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty()))
        .collect();
    mcp_safe.sort();
    mcp_safe.dedup();
    if mcp_safe.len() > 200 {
        return Err("at most 200 MCP tools".into());
    }
    let settings = Settings {
        guidelines: s.guidelines.trim().to_owned(),
        categories,
        mcp_safe,
        ..s
    };
    store::set_settings(project, &settings)?;
    changed(project);
    Ok(settings)
}

/// An entry as given, cleaned, with at least the label floor, and checked by other plugins.
fn vet(project: &str, input: Input, settings: &Settings) -> Res<Input> {
    let mut input = clean(input, settings)?;
    let label = input.label.unwrap_or(settings.default_label);
    input.label = Some(label.max(label_floor()));
    refused(
        "check",
        &json!({"project": project, "entry": {
            "title": input.title, "body": input.body, "category": input.category, "tags": input.tags,
            "topic": input.topic, "sources": input.sources,
        }}),
    )?;
    Ok(input)
}

fn blank(project: &str, input: Input, settings: &Settings, state: State, author: &str) -> Entry {
    let now = now();
    Entry {
        id: String::new(),
        project_id: project.to_owned(),
        number: 0,
        title: input.title,
        body: input.body,
        category: input.category,
        tags: input.tags,
        topic: input.topic,
        label: input.label.unwrap_or(settings.default_label),
        state,
        sources: input.sources,
        disputes: Vec::new(),
        task_id: None,
        author: author.to_owned(),
        session_id: None,
        model: None,
        replaces: None,
        superseded_by: None,
        reviewed_by: None,
        reviewed_at: None,
        created_at: now,
        updated_at: now,
        uses: 0,
        last_used_at: None,
        ended_at: None,
        person: None,
    }
}

/// Who proposes: an agent, on a task or not, in its working copy.
pub struct Agent<'a> {
    pub project: &'a str,
    /// Whose agent it is.
    pub person: Option<&'a str>,
    pub task: Option<&'a str>,
    pub number: i64,
    pub session: Option<&'a str>,
    pub model: Option<&'a str>,
    pub worktree: Option<&'a str>,
}

/// How a proposal went.
pub enum Proposed {
    Saved(Box<Entry>),
    /// Not saved: these look like the same thing.
    Similar(Vec<Entry>),
}

/// An agent's proposal, checked against the project's guidelines; similar
/// entries are shown instead of saving a second one.
pub fn propose(
    agent: &Agent<'_>,
    input: Input,
    replaces: Option<i64>,
    new_anyway: bool,
    seen: &[Value],
) -> Res<Proposed> {
    let project = agent.project;
    let settings = store::settings(project)?;
    let mut input = vet(project, input, &settings)?;
    if input.body.chars().count() > settings.max_chars as usize {
        return Err(format!(
            "The text has {} characters; the project allows {}. Shorten it to the fact itself. The project's \
             guidelines: {}",
            input.body.chars().count(),
            settings.max_chars,
            settings.guidelines
        ));
    }
    if input.sources.is_empty() {
        return Err(
            "Name where it came from in `sources`: the code (path and lines), the page, the issue, the file or the \
             user's answer."
                .into(),
        );
    }
    for s in &mut input.sources {
        match s.kind {
            Kind::Person => {
                return Err("a person's word is an `answer` source, with what they said as the quote".into());
            }
            Kind::Code => code_source(s, project, agent.worktree)?,
            Kind::Mcp => mcp_source(s, seen)?,
            _ => {}
        }
    }
    let replaces = match replaces {
        Some(n) => Some(
            store::by_number(project, n)?
                .filter(|k| k.state == State::Accepted)
                .ok_or_else(|| format!("K{n} isn't an accepted entry to replace"))?
                .id,
        ),
        None => None,
    };
    if replaces.is_none() && !new_anyway {
        let similar = similar(project, agent.task, &input.title)?;
        if !similar.is_empty() {
            return Ok(Proposed::Similar(similar));
        }
    }
    let mut entry = blank(
        project,
        input,
        &settings,
        State::Proposed,
        &format!("agent:#{}", agent.number),
    );
    entry.task_id = agent.task.map(str::to_owned);
    entry.session_id = agent.session.map(str::to_owned);
    entry.model = agent.model.map(str::to_owned);
    entry.person = agent.person.map(str::to_owned);
    entry.replaces = replaces;
    store::add(&mut entry)?;
    changed(project);
    capture_later(&entry);
    Ok(Proposed::Saved(Box::new(entry)))
}

/// Words that carry meaning: "an", "the" and "is" don't tell entries apart.
fn meaningful(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for w in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 3)
        .map(str::to_lowercase)
    {
        if !words.contains(&w) {
            words.push(w);
        }
    }
    words
}

/// Entries an agent (on `task`, if any) can read whose title says much the same.
fn similar(project: &str, task: Option<&str>, title: &str) -> Res<Vec<Entry>> {
    let words = meaningful(title);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let all = store::project(project)?;
    let found = list(
        project,
        &all,
        &Query {
            visible_to: Some(task),
            text: Some(title),
            limit: 10,
            ..Query::default()
        },
    )?;
    Ok(found
        .into_iter()
        .filter(|k| {
            let theirs = meaningful(&format!("{} {}", k.title, k.tags.join(" ")));
            let shared = words
                .iter()
                .filter(|w| {
                    theirs
                        .iter()
                        .any(|t| t.starts_with(w.as_str()) || w.starts_with(t.as_str()))
                })
                .count();
            // Most of the title's words, and more than one of them.
            shared >= 2 && shared * 3 >= words.len() * 2
        })
        .take(3)
        .collect())
}

/// A person's own entry: accepted, with them as the source unless they give one.
pub fn add(project: &str, actor: &str, person: Option<&str>, input: Input) -> Res<Entry> {
    let settings = store::settings(project)?;
    let mut input = vet(project, input, &settings)?;
    if input.sources.is_empty() {
        input.sources.push(person_source(actor));
    }
    let mut entry = blank(project, input, &settings, State::Accepted, actor);
    entry.person = person.map(str::to_owned);
    entry.reviewed_by = Some(actor.to_owned());
    entry.reviewed_at = Some(entry.created_at);
    store::add(&mut entry)?;
    changed(project);
    capture_later(&entry);
    Ok(entry)
}

/// A person changes an entry's text, category, tags or sources.
pub fn edit(entry: &Entry, actor: &str, input: Input) -> Res<Entry> {
    refused("may_edit", &json!({"project": entry.project_id, "entry": entry}))?;
    let settings = store::settings(&entry.project_id)?;
    let mut input = vet(&entry.project_id, input, &settings)?;
    if input.sources.is_empty() {
        input.sources.push(person_source(actor));
    }
    // A source named as before keeps what Stithy knows of it.
    for s in &mut input.sources {
        if let Some(old) = entry.sources.iter().find(|o| o.same_place(s)) {
            s.commit = s.commit.take().or_else(|| old.commit.clone());
            s.check = old.check;
            s.checked_at = old.checked_at;
            s.fingerprint.clone_from(&old.fingerprint);
            s.snapshot.clone_from(&old.snapshot);
            s.current.clone_from(&old.current);
            s.checked_commit.clone_from(&old.checked_commit);
            s.mcp.clone_from(&old.mcp);
            s.note.clone_from(&old.note);
        }
    }
    let updated = Entry {
        title: input.title,
        body: input.body,
        category: input.category,
        tags: input.tags,
        topic: input.topic,
        label: input.label.unwrap_or(entry.label),
        sources: input.sources,
        updated_at: now(),
        ..entry.clone()
    };
    store::update(&updated)?;
    store::set_sources(&updated)?;
    changed(&entry.project_id);
    entry_changed(&updated);
    capture_later(&updated);
    Ok(updated)
}

/// Checks the entry's sources Stithy can check that it last looked at more
/// than `max_age` seconds ago (or never: that captures them), until
/// `deadline`. Saves and tells the views what changed.
pub fn check(entry: &Entry, max_age: i64, deadline: Option<i64>) -> Res<Entry> {
    let due = |s: &Source| s.checkable() && s.checked_at.is_none_or(|at| now() - at >= max_age);
    if !entry.sources.iter().any(due) {
        return Ok(entry.clone());
    }
    let settings = store::settings(&entry.project_id)?;
    // An MCP tool is called again as the account of whose agent called it.
    let ctx = Ctx {
        project: &entry.project_id,
        safe: &settings.mcp_safe,
        author: entry.person.as_deref(),
    };
    let mut checked = entry.clone();
    let mut news = false;
    let mut overtaken = false;
    for (i, s) in checked.sources.iter_mut().enumerate() {
        if !due(s) || deadline.is_some_and(|d| now() >= d) {
            continue;
        }
        let before = s.clone();
        freshness::check(s, &ctx);
        if *s != before || s.fingerprint != before.fingerprint || s.snapshot != before.snapshot {
            // A check that started later may have saved first: its finding stands.
            if store::set_source_check(&entry.id, i, s, before.checked_at)? {
                news |= s.check != before.check || s.reference != before.reference;
            } else {
                overtaken = true;
            }
        }
    }
    if news {
        changed(&entry.project_id);
    }
    if overtaken && let Some(now) = store::get(&entry.id)? {
        return Ok(now);
    }
    Ok(checked)
}

/// Captures new sources (a page is fetched) right after the entry is saved, in a call of its own.
fn capture_later(entry: &Entry) {
    if !entry.sources.iter().any(|s| s.checkable() && s.checked_at.is_none()) {
        return;
    }
    if let Err(e) = timers::at(
        &format!("capture:{}", entry.id),
        now(),
        &json!({"entry": entry.id}).to_string(),
    ) {
        warn(&format!("capturing sources later: {e}"));
    }
}

/// Captures an entry's new sources (its timer).
pub fn capture(id: &str) -> Res<()> {
    if let Some(entry) = store::get(id)? {
        check(&entry, i64::MAX, None)?;
    }
    Ok(())
}

/// Checks sources in use that weren't checked for a day (every hour).
pub fn check_due() -> Res<()> {
    let deadline = now() + 240;
    for id in store::due_for_check(now() - CHECK_DAILY, 200)? {
        if now() >= deadline {
            break;
        }
        if let Some(entry) = store::get(&id)?
            && matches!(entry.state, State::Accepted | State::Proposed)
        {
            check(&entry, CHECK_DAILY, Some(deadline))?;
        }
    }
    Ok(())
}

/// Entries by number an agent may read, counted as read, their sources checked if that's been a while.
pub fn read(reader: &Reader<'_>, numbers: &[i64]) -> Res<Vec<Entry>> {
    let max = max_label(reader.model);
    let mut found = Vec::new();
    for &n in numbers {
        let entry = store::by_number(reader.project, n)?.filter(|k| k.visible_to(reader.task) && k.label <= max);
        match entry.map(|k| for_person(reader.project, reader.person, vec![k])) {
            Some(mut list) if !list.is_empty() => found.push(list.remove(0)),
            _ => return Err(format!("there is no K{n} you can read")),
        }
    }
    read_entries(reader, found)
}

/// A topic's entries `reader` may read, counted as read.
pub fn read_topic(reader: &Reader<'_>, topic: &str) -> Res<Vec<Entry>> {
    let all = store::project(reader.project)?;
    let found = list(
        reader.project,
        &all,
        &Query {
            topic: Some(topic.trim()),
            limit: 10,
            ..readable(reader)
        },
    )?;
    let found = for_person(reader.project, reader.person, found);
    if found.is_empty() {
        return Err(format!("there is no topic “{topic}” you can read"));
    }
    read_entries(reader, found)
}

fn read_entries(reader: &Reader<'_>, mut found: Vec<Entry>) -> Res<Vec<Entry>> {
    read_by(reader, &found.iter().collect::<Vec<_>>(), "get");
    store::used(&found, now())?;
    let deadline = now() + CHECK_BUDGET;
    for k in &mut found {
        match check(k, CHECK_ON_USE, Some(deadline)) {
            Ok(c) => *k = c,
            Err(e) => warn(&format!("checking sources failed: {e}")),
        }
    }
    Ok(found)
}

/// A person says the entry still holds although a source changed: the
/// sources are taken as they are now; one that is gone is dropped when others remain.
pub fn confirm(entry: &Entry, actor: &str) -> Res<Entry> {
    if !entry.is_stale() {
        return Err(format!("K{}'s sources say what they said", entry.number));
    }
    let mut sources: Vec<Source> = entry
        .sources
        .iter()
        .filter(|s| s.check != Check::Gone)
        .cloned()
        .collect();
    if sources.is_empty() {
        return Err("its sources are gone: edit it and name where it holds now".into());
    }
    for s in sources.iter_mut().filter(|s| s.check == Check::Changed) {
        freshness::forget(s);
        // Code is read again on the base branch.
        s.commit = None;
    }
    let updated = Entry {
        sources,
        reviewed_by: Some(actor.to_owned()),
        reviewed_at: Some(now()),
        updated_at: now(),
        ..entry.clone()
    };
    store::update(&updated)?;
    store::set_sources(&updated)?;
    let checked = check(&updated, i64::MAX, None)?;
    changed(&entry.project_id);
    Ok(checked)
}

/// Accepts a proposal (the entry it replaces is kept as replaced), or rejects it.
pub fn review(entry: &Entry, actor: &str, accept: bool) -> Res<Entry> {
    if entry.state != State::Proposed {
        return Err(format!("K{} was reviewed already", entry.number));
    }
    let now = now();
    let reviewed = Entry {
        state: if accept { State::Accepted } else { State::Rejected },
        // Rejected, it has ended: retention counts from now.
        ended_at: if accept { entry.ended_at } else { Some(now) },
        reviewed_by: Some(actor.to_owned()),
        reviewed_at: Some(now),
        updated_at: now,
        ..entry.clone()
    };
    store::update(&reviewed)?;
    if accept
        && let Some(old) = &entry.replaces
        && let Some(old) = store::get(old)?
        && old.state == State::Accepted
    {
        end(&old, Some(entry), actor, now)?;
    }
    changed(&entry.project_id);
    entry_changed(&reviewed);
    Ok(reviewed)
}

/// The entry no longer holds: kept, with when it stopped, replaced by `by`
/// if given; disputes about it are settled with that.
fn end(old: &Entry, by: Option<&Entry>, actor: &str, now: i64) -> Res<()> {
    let ended = Entry {
        state: State::Superseded,
        superseded_by: by.map(|b| b.id.clone()),
        ended_at: Some(now),
        updated_at: now,
        ..old.clone()
    };
    store::update(&ended)?;
    let why = match by {
        Some(b) => format!("K{} was replaced by K{}", old.number, b.number),
        None => format!("K{} no longer holds", old.number),
    };
    store::resolve_disputes_of(&old.id, &why, actor, now)?;
    entry_changed(&ended);
    Ok(())
}

/// Someone (`user:…` or `agent:#…`) says the entry is wrong: another entry or a source says otherwise.
pub fn dispute(
    entry: &Entry,
    against: Option<&Entry>,
    source: Option<Source>,
    reason: &str,
    actor: &str,
) -> Res<Dispute> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err("say why in `reason`: what says otherwise".into());
    }
    if reason.chars().count() > MAX_REASON {
        return Err(format!("a reason is at most {MAX_REASON} characters"));
    }
    if against.is_none() && source.is_none() {
        return Err("name what says otherwise: another entry (`against`) or a source (`source`)".into());
    }
    if let Some(a) = against
        && (a.id == entry.id || a.project_id != entry.project_id)
    {
        return Err("an entry is disputed by another entry of the project".into());
    }
    for k in std::iter::once(entry).chain(against) {
        if !matches!(k.state, State::Accepted | State::Proposed) {
            return Err(format!("K{} isn't in use any more", k.number));
        }
    }
    let source = match source {
        Some(s) => {
            let settings = store::settings(&entry.project_id)?;
            let category = settings.categories.first().cloned().unwrap_or_default();
            let checked = clean(
                Input {
                    title: "-".into(),
                    body: "-".into(),
                    category,
                    tags: Vec::new(),
                    topic: None,
                    label: None,
                    sources: vec![s],
                },
                &settings,
            )?;
            checked.sources.into_iter().next()
        }
        None => None,
    };
    let mut d = Dispute {
        id: String::new(),
        knowledge_id: entry.id.clone(),
        number: entry.number,
        against_id: against.map(|a| a.id.clone()),
        against_number: against.map(|a| a.number),
        source,
        reason: reason.to_owned(),
        raised_by: actor.to_owned(),
        created_at: now(),
        resolved: false,
        resolution: None,
        resolved_by: None,
        resolved_at: None,
    };
    d.id = store::add_dispute(&entry.project_id, &d)?;
    changed(&entry.project_id);
    Ok(d)
}

/// A person settles a dispute: which entry holds (the other is replaced by
/// it), both (the note says where each holds), or neither.
pub fn settle(project: &str, d: &Dispute, how: Settle, note: Option<&str>, actor: &str) -> Res<()> {
    if d.resolved {
        return Err("that was settled already".into());
    }
    let get = |id: &str| -> Res<Entry> {
        store::get(id)?
            .filter(|k| k.project_id == project)
            .ok_or_else(|| "that entry isn't there".to_owned())
    };
    let disputed = get(&d.knowledge_id)?;
    let other = match &d.against_id {
        Some(a) => Some(get(a)?),
        None => None,
    };
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    let now = now();
    let (ends, by, mut resolution): (Option<&Entry>, Option<&Entry>, String) = match (how, &other) {
        (Settle::KeepDisputed, Some(o)) => (
            Some(o),
            Some(&disputed),
            format!("K{} holds; it replaces K{}", disputed.number, o.number),
        ),
        (Settle::KeepDisputed, None) => (None, None, format!("K{} holds", disputed.number)),
        (Settle::KeepOther, Some(o)) => (
            Some(&disputed),
            Some(o),
            format!("K{} holds; it replaces K{}", o.number, disputed.number),
        ),
        (Settle::KeepOther, None) => return Err("a source disputes it, not another entry".into()),
        (Settle::KeepBoth, _) => {
            let note = note.ok_or("say where each holds, so agents can tell them apart")?;
            (None, None, format!("Both hold: {note}"))
        }
        (Settle::EndDisputed, _) => (Some(&disputed), None, format!("K{} no longer holds", disputed.number)),
    };
    if let Some(n) = note
        && how != Settle::KeepBoth
    {
        resolution = format!("{resolution}: {n}");
    }
    if !store::resolve_dispute(&d.id, &resolution, actor, now)? {
        return Err("that was settled already".into());
    }
    if let Some(e) = ends {
        end(e, by, actor, now)?;
    }
    changed(project);
    Ok(())
}

pub fn delete(entry: &Entry) -> Res<()> {
    store::delete(entry)?;
    changed(&entry.project_id);
    Ok(())
}

/// What a person answered an agent: an accepted entry in Decisions.
pub fn record_answer(
    project: &str,
    task: &str,
    task_number: Option<i64>,
    question: &str,
    answer: &str,
    context: Option<&str>,
    actor: &str,
) -> Res<Entry> {
    let settings = store::settings(project)?;
    let mut source = Source::new(
        Kind::Answer,
        match task_number {
            Some(n) => format!("Answered on #{n}"),
            None => "Answered on a task".to_owned(),
        },
    );
    source.quote = context
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| excerpt(c, MAX_QUOTE));
    let input = Input {
        title: excerpt(question.trim(), MAX_TITLE),
        body: answer.trim().to_owned(),
        category: DECISION.into(),
        tags: Vec::new(),
        topic: None,
        label: Some(settings.default_label.max(label_floor())),
        sources: vec![source],
    };
    let mut entry = blank(project, input, &settings, State::Accepted, actor);
    entry.task_id = Some(task.to_owned());
    entry.reviewed_by = Some(actor.to_owned());
    entry.reviewed_at = Some(entry.created_at);
    store::add(&mut entry)?;
    changed(project);
    Ok(entry)
}

/// A task an agent works on, as the start of its prompt names it.
pub struct TaskWords<'a> {
    pub id: &'a str,
    pub words: String,
}

/// What an agent starts with: the entries most likely to matter, one line
/// each within the project's budget, and how to read, find and propose more.
pub fn index(reader: &Reader<'_>, task: Option<&TaskWords<'_>>) -> Res<String> {
    let project = reader.project;
    let settings = store::settings(project)?;
    let all = store::project(project)?;
    let max = Some(max_label(reader.model));
    let readable = |text: Option<&str>| -> Res<Vec<Entry>> {
        list(
            project,
            &all,
            &Query {
                visible_to: Some(reader.task),
                text,
                max_label: max,
                limit: 60,
                ..Query::default()
            },
        )
    };
    // The task's own proposals, what its words find, then the rest by recent change.
    let mut found = Vec::new();
    if let Some(task) = task {
        found.extend(list(
            project,
            &all,
            &Query {
                task: Some(task.id),
                states: &[State::Proposed, State::Accepted],
                max_label: max,
                limit: 30,
                ..Query::default()
            },
        )?);
        let words = meaningful(&task.words).join(" ");
        if !words.is_empty() {
            found.extend(readable(Some(&words))?);
        }
    }
    found.extend(readable(None)?);
    let mut entries: Vec<Entry> = Vec::new();
    for k in found {
        if !entries.iter().any(|e| e.id == k.id) {
            entries.push(k);
        }
    }
    let entries = for_person(project, reader.person, entries);
    let budget = settings.index_tokens as usize * 4;
    let mut lines = Vec::new();
    let mut used = 0;
    for k in &entries {
        let line = index_line(k);
        if used + line.len() > budget {
            break;
        }
        used += line.len() + 1;
        lines.push(line);
    }
    let more = entries.len() - lines.len();
    read_by(reader, &entries.iter().take(lines.len()).collect::<Vec<_>>(), "list");
    let topics = topics(&all);
    let topics = if topics.is_empty() {
        String::new()
    } else {
        format!(" Its topics so far: {}.", topics.join(", "))
    };
    let how = format!(
        "When you learn something a later task should know (from the code, an issue, a page, a file or the user), \
         propose it with `knowledge_propose`, naming where it came from; a person reviews it. Write it so: {} At \
         most {} characters. Its category is one of: {}.{topics} When something you find says an entry is wrong, \
         say so with `knowledge_dispute`.",
        settings.guidelines,
        settings.max_chars,
        settings.categories.join(", ")
    );
    Ok(if entries.is_empty() {
        format!("The project keeps knowledge: facts earlier tasks learned, with their sources. It has none yet. {how}")
    } else {
        let find = if more > 0 {
            format!("`knowledge_search` finds {more} more")
        } else {
            "`knowledge_search` searches them".to_owned()
        };
        let list = if lines.is_empty() {
            String::new()
        } else {
            format!(" Those most likely to matter here:\n{}\n", lines.join("\n"))
        };
        format!(
            "The project's knowledge: facts earlier tasks learned, with their sources. Read an entry with \
             `knowledge_get` before relying on it; {find}.{list} {how}"
        )
    })
}

/// "- K3 Session tokens expire after 30 minutes (Architecture; auth, api)", marked when not reviewed.
pub fn index_line(k: &Entry) -> String {
    let tags = if k.tags.is_empty() {
        String::new()
    } else {
        format!("; {}", k.tags.join(", "))
    };
    let topic = k.topic.as_deref().map(|t| format!(", {t}")).unwrap_or_default();
    let unreviewed = if k.state == State::Proposed {
        " [not reviewed yet]"
    } else {
        ""
    };
    let stale = if k.is_stale() {
        " [⚠ a source changed: may be out of date]"
    } else {
        ""
    };
    let disputed = if k.is_disputed() { " [⚠ disputed]" } else { "" };
    format!(
        "- K{} {} ({}{topic}{tags}){unreviewed}{stale}{disputed}",
        k.number, k.title, k.category
    )
}

/// An entry in a search's result: its line and the start of its text.
pub fn search_line(k: &Entry) -> String {
    format!("{}\n  {}", index_line(k), excerpt(&k.body.replace('\n', " "), EXCERPT))
}

/// An entry in full, for an agent.
pub fn full_text(k: &Entry, own_task: Option<i64>) -> String {
    let mut out = format!(
        "K{} {}\nCategory: {}{}{}\nState: {}\n\n{}\n\nSources:",
        k.number,
        k.title,
        k.category,
        k.topic.as_deref().map(|t| format!(" · Topic: {t}")).unwrap_or_default(),
        if k.tags.is_empty() {
            String::new()
        } else {
            format!(" · Tags: {}", k.tags.join(", "))
        },
        match k.state {
            State::Proposed => "not reviewed yet",
            State::Accepted => "accepted",
            State::Rejected => "rejected",
            State::Superseded => "replaced",
        },
        k.body
    );
    for s in &k.sources {
        out.push_str(&format!("\n- {}: {}", s.kind.as_str(), s.reference));
        if let Some(url) = &s.url {
            out.push_str(&format!(" <{url}>"));
        }
        if let Some(commit) = &s.commit {
            out.push_str(&format!(" at {}", &commit[..commit.len().min(10)]));
        }
        if let Some(quote) = &s.quote {
            out.push_str(&format!("\n  “{quote}”"));
        }
        match s.check {
            Check::Changed => {
                out.push_str("\n  ⚠ Changed since the entry was written");
                if let (Some(then), Some(now)) = (&s.snapshot, &s.current) {
                    out.push_str(&format!(
                        ":\n{}",
                        freshness::diff_text(&freshness::diff(then, now), 1500)
                    ));
                }
            }
            Check::Gone => out.push_str("\n  ⚠ Gone: it isn't there any more"),
            Check::Fresh | Check::Unchecked => {}
        }
    }
    if k.is_stale() {
        out.push_str(
            "\nA source changed: check whether this still holds before relying on it. If it doesn't, propose the \
             corrected entry with `replaces`.",
        );
    }
    for d in k.disputes.iter().filter(|d| !d.resolved) {
        let what = match (d.knowledge_id == k.id, d.against_number) {
            (true, Some(n)) => format!("⚠ Disputed: K{n} says otherwise"),
            (true, None) => "⚠ Disputed".to_owned(),
            (false, _) => format!("⚠ Cited against K{}", d.number),
        };
        out.push_str(&format!("\n{what} ({}): {}", authored(&d.raised_by), d.reason));
        if let Some(s) = &d.source {
            out.push_str(&format!("\n  per {}: {}", s.kind.as_str(), s.reference));
            if let Some(url) = &s.url {
                out.push_str(&format!(" <{url}>"));
            }
        }
    }
    if k.is_disputed() {
        out.push_str("\nA person hasn't settled this yet: check before relying on either side.");
    }
    if let Some(n) = own_task {
        out.push_str(&format!("\nLearned on #{n}."));
    }
    out
}

/// "agent:#3" → "agent #3", "user:ana" → "ana".
fn authored(actor: &str) -> String {
    actor.replace("agent:#", "agent #").replace("user:", "")
}

fn person_source(actor: &str) -> Source {
    Source::new(Kind::Person, actor.strip_prefix("user:").unwrap_or(actor))
}

pub fn excerpt(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// Trimmed and checked against the settings: a title, a text, one of the
/// categories (as the settings spell it), tags and sources in bounds.
fn clean(input: Input, settings: &Settings) -> Res<Input> {
    let title = input.title.trim().to_owned();
    if title.is_empty() {
        return Err("give it a title: the fact in a line".into());
    }
    if title.chars().count() > MAX_TITLE {
        return Err(format!("the title is longer than {MAX_TITLE} characters"));
    }
    let body = input.body.trim().to_owned();
    if body.is_empty() {
        return Err("give it a text: the fact, in a few sentences".into());
    }
    let category = settings
        .categories
        .iter()
        .find(|c| c.eq_ignore_ascii_case(input.category.trim()))
        .cloned()
        .ok_or_else(|| format!("the category is one of: {}", settings.categories.join(", ")))?;
    let mut tags: Vec<String> = Vec::new();
    for t in input
        .tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
    {
        if t.chars().count() > MAX_TAG {
            return Err(format!("the tag “{t}” is longer than {MAX_TAG} characters"));
        }
        if !tags.contains(&t) {
            tags.push(t);
        }
    }
    if tags.len() > MAX_TAGS {
        return Err(format!("at most {MAX_TAGS} tags"));
    }
    let topic = input
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    if topic.as_ref().is_some_and(|t| t.chars().count() > MAX_TOPIC) {
        return Err(format!(
            "a topic is at most {MAX_TOPIC} characters: a feature or an area"
        ));
    }
    if input.sources.len() > MAX_SOURCES {
        return Err(format!("at most {MAX_SOURCES} sources"));
    }
    let mut sources = Vec::new();
    for s in input.sources {
        let reference = s.reference.trim().to_owned();
        let url = s.url.clone().map(|u| u.trim().to_owned()).filter(|u| !u.is_empty());
        // A page named by its address only.
        let url = url.or_else(|| {
            (s.kind == Kind::Url && (reference.starts_with("https://") || reference.starts_with("http://")))
                .then(|| reference.clone())
        });
        if reference.is_empty() && url.is_none() {
            return Err("a source says what it is: a path, an issue, a page".into());
        }
        if let Some(u) = &url
            && !(u.starts_with("https://") || u.starts_with("http://"))
        {
            return Err(format!("“{u}” isn't a web address (http or https)"));
        }
        let quote = s.quote.map(|q| q.trim().to_owned()).filter(|q| !q.is_empty());
        if quote.as_ref().is_some_and(|q| q.chars().count() > MAX_QUOTE) {
            return Err(format!(
                "a quote is at most {MAX_QUOTE} characters: the words the fact rests on"
            ));
        }
        let mut clean = Source::new(
            s.kind,
            if reference.is_empty() {
                url.clone().unwrap_or_default()
            } else {
                reference
            },
        );
        clean.url = url;
        clean.quote = quote;
        // What a check found is Stithy's to say (an edit keeps it for the same source).
        sources.push(clean);
    }
    Ok(Input {
        title,
        body,
        category,
        tags,
        topic,
        label: input.label,
        sources,
    })
}

/// Code is a file in the agent's working copy (`path` or `path:40-58`), read at its commit.
fn code_source(s: &mut Source, project: &str, worktree: Option<&str>) -> Res<()> {
    let (path, lines) = match s.reference.rsplit_once(':') {
        Some((p, l)) if !l.is_empty() && l.chars().all(|c| c.is_ascii_digit() || c == '-') => {
            (p.to_owned(), Some(l.to_owned()))
        }
        _ => (s.reference.clone(), None),
    };
    if path.starts_with('/') || path.split(['/', '\\']).any(|part| part == "..") {
        return Err(format!(
            "“{path}”: give the file's path relative to your working directory"
        ));
    }
    let Some(worktree) = worktree else { return Ok(()) };
    use crate::bindings::stithy::plugin::repository;
    if repository::worktree_file(project, worktree, &path)?.is_none() {
        return Err(format!("there is no file {path} in your working directory"));
    }
    s.reference = match lines {
        Some(l) => format!("{path}:{l}"),
        None => path,
    };
    if s.commit.is_none() {
        s.commit = repository::worktree(project, worktree)
            .ok()
            .and_then(|w| serde_json::from_str::<Value>(&w).ok())
            .and_then(|w| w.get("head").and_then(Value::as_str).map(str::to_owned));
    }
    freshness::capture_code(s, project, worktree);
    Ok(())
}

/// An MCP source names the tool the agent called; Stithy finds the call in
/// its transcript and takes the address it leads to from what it returned.
fn mcp_source(s: &mut Source, seen: &[Value]) -> Res<()> {
    let calls: Vec<(&str, &Value, &str)> = seen
        .iter()
        .filter(|item| item.get("kind").and_then(Value::as_str) == Some("tool"))
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?;
            (name.starts_with("mcp__") && !name.starts_with("mcp__stithy__")).then(|| {
                (
                    name,
                    item.get("input").unwrap_or(&Value::Null),
                    item.get("output").and_then(Value::as_str).unwrap_or(""),
                )
            })
        })
        .collect();
    let squashed = |name: &str| -> String {
        name.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let wanted = squashed(&s.reference);
    let call = (!wanted.is_empty())
        .then(|| calls.iter().rev().find(|(name, ..)| squashed(name).ends_with(&wanted)))
        .flatten();
    let Some((name, input, output)) = call else {
        if s.url.is_some() || calls.is_empty() {
            return Ok(());
        }
        let mut names: Vec<String> = calls.iter().map(|(n, ..)| tool_name(n)).collect();
        names.dedup();
        return Err(format!(
            "You didn't call an MCP tool “{}” in this session. Name the one you read it with (you called: {}), or \
             give the page's `url`.",
            s.reference,
            names.join(", ")
        ));
    };
    s.reference = tool_name(name);
    if let Some((server, tool)) = name.trim_start_matches("mcp__").split_once("__") {
        s.mcp = Some(crate::model::McpCall {
            server: server.to_owned(),
            tool: tool.to_owned(),
            args: input.to_string(),
        });
    }
    if s.url.is_none() {
        s.url = input_url(input).or_else(|| page_url(output));
    }
    Ok(())
}

/// What a transcript's tools read: pages fetched, files read in `root`
/// (relative to it), MCP calls; in the order first read.
pub fn seen(items: &[Value], root: Option<&str>, into: &mut Vec<crate::model::Seen>) {
    for item in items {
        if item.get("kind").and_then(Value::as_str) != Some("tool")
            || item.get("is_error").and_then(Value::as_bool).unwrap_or(false)
        {
            continue;
        }
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let input = item.get("input").unwrap_or(&Value::Null);
        let arg = |key: &str| input.get(key).and_then(Value::as_str);
        let found = match name {
            "WebFetch" | "web_fetch" | "fetch" => arg("url").map(|u| (Kind::Url, u.to_owned(), Some(u.to_owned()))),
            "Read" | "read" => arg("file_path").or_else(|| arg("path")).map(|f| {
                let shown = root
                    .and_then(|r| f.strip_prefix(r))
                    .map(|p| p.trim_start_matches('/').to_owned())
                    .unwrap_or_else(|| f.to_owned());
                (Kind::Code, shown, None)
            }),
            n if n.starts_with("mcp__") && !n.starts_with("mcp__stithy__") => Some((
                Kind::Mcp,
                tool_name(n),
                input_url(input).or_else(|| page_url(item.get("output").and_then(Value::as_str).unwrap_or(""))),
            )),
            _ => None,
        };
        let Some((kind, reference, url)) = found else { continue };
        // An MCP tool called for several pages is one line per page.
        match into
            .iter_mut()
            .find(|s| s.kind == kind && s.reference == reference && s.url == url)
        {
            Some(s) => s.times += 1,
            None => into.push(crate::model::Seen {
                kind,
                reference,
                url,
                times: 1,
            }),
        }
    }
}

/// `mcp__atlassian__getConfluencePage` → "atlassian getConfluencePage".
fn tool_name(name: &str) -> String {
    name.trim_start_matches("mcp__").replacen("__", " ", 1)
}

/// A web address the call was given.
fn input_url(input: &Value) -> Option<String> {
    input.as_object()?.values().find_map(|v| {
        v.as_str()
            .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
            .map(str::to_owned)
    })
}

/// The address a tool's result leads to: the first web address that isn't an API's.
fn page_url(output: &str) -> Option<String> {
    let mut found = Vec::new();
    let mut rest = output;
    while let Some(at) = rest.find("http") {
        let tail = &rest[at..];
        if tail.starts_with("https://") || tail.starts_with("http://") {
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | '`'))
                .unwrap_or(tail.len());
            let url = tail[..end].trim_end_matches(['.', ',', ';', ':']);
            found.push(url.to_owned());
            rest = &tail[end..];
        } else {
            rest = &tail[4..];
        }
    }
    let api = |u: &str| u.contains("/rest/") || u.contains("/api/") || u.contains("/_apis/");
    found.iter().find(|u| !api(u)).or_else(|| found.first()).cloned()
}
