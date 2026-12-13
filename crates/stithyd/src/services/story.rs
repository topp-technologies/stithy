//! A task's story: its activity log, document versions, review rounds, line
//! comments sent to agents and commits, merged into one list in time order,
//! each entry with the state the task was in then.

use std::collections::{BTreeMap, HashMap};

use stithy_core::{
    AgentSession, CommandRun, CommandRunState, OutputKind, Project, ReviewComment, SessionId, Story, StoryEntry,
    StoryKind, StoryRefs, Task, TaskComment, TaskDocument, TaskEvent, TaskEventKind, TaskOutput, TaskRound, Verdict,
    Worktree,
};
use stithy_git::review::{self as git, Commit};
use stithy_store::{PlaceEntry, Store};

use super::ServiceResult;

/// Everything the story is made of, read from the store and git.
#[derive(Default)]
pub struct Sources {
    pub events: Vec<TaskEvent>,
    pub documents: Vec<TaskDocument>,
    pub outputs: Vec<TaskOutput>,
    pub rounds: Vec<TaskRound>,
    pub comments: Vec<ReviewComment>,
    pub commits: Vec<Commit>,
    /// What the branch's history adds to a commit (by id): when it really
    /// came, for an amend, and what it amended or was replaced by.
    pub commit_notes: HashMap<String, CommitNote>,
    pub sessions: Vec<AgentSession>,
    pub places: Vec<PlaceEntry>,
    /// Comments on the issue it was imported from.
    pub tracker_comments: Vec<TaskComment>,
    /// Runs of the workflow's own commands.
    pub commands: Vec<CommandRun>,
}

/// A commit as the branch's history tells it.
#[derive(Debug, Clone)]
pub struct CommitNote {
    pub at: i64,
    pub detail: String,
}

/// The commits the branch has, and the ones it had that an amend replaced or
/// a reset dropped (while the repository keeps them), each with a note.
async fn branch_commits(wt: &Worktree, base: &str) -> (Vec<Commit>, HashMap<String, CommitNote>) {
    let mut commits = git::commits(&wt.path, base).await.unwrap_or_default();
    let mut notes = HashMap::new();
    let Some(branch) = wt.branch.as_deref() else {
        return (commits, notes);
    };
    let made = git::made_on(&wt.path, branch).await.unwrap_or_default();
    let short = |id: &str| id.chars().take(7).collect::<String>();
    for (i, m) in made.iter().enumerate() {
        let before = i.checked_sub(1).map(|b| &made[b]);
        let after = made.get(i + 1);
        if commits.iter().any(|c| c.id == m.id) {
            if let (true, Some(before)) = (m.amend, before) {
                notes.insert(
                    m.id.clone(),
                    CommitNote {
                        at: m.time,
                        detail: format!("Amends {}", short(&before.id)),
                    },
                );
            }
            continue;
        }
        // Made here, gone since: amended, or dropped (a reset, a rebase).
        if notes.contains_key(&m.id) || git::in_head(&wt.path, &m.id).await {
            continue;
        }
        let Ok(Some(mut c)) = git::commit_info(&wt.path, &m.id).await else {
            continue;
        };
        c.time = m.time;
        let detail = match after {
            Some(next) if next.amend => format!("Replaced by its amend {}", short(&next.id)),
            _ => "No longer on the branch".to_owned(),
        };
        notes.insert(m.id.clone(), CommitNote { at: m.time, detail });
        commits.push(c);
    }
    (commits, notes)
}

/// The task's story for `user`; `last_seen` is when they looked before now.
pub async fn story(
    store: &Store,
    project: &Project,
    task: &Task,
    worktree: Option<&Worktree>,
    last_seen: Option<i64>,
) -> ServiceResult<Story> {
    let (commits, commit_notes) = match worktree {
        Some(wt) => {
            let base = wt.base_ref.clone().unwrap_or_else(|| project.default_branch.clone());
            match git::base_commit(&wt.path, Some(&base)).await {
                Ok(base) => branch_commits(wt, &base).await,
                // A worktree that's gone, or a base that no longer exists: no commits then.
                Err(_) => Default::default(),
            }
        }
        None => Default::default(),
    };
    let comments = match task.worktree_id {
        Some(wt) => store.reviews().list_for_worktree(wt).await?,
        None => Vec::new(),
    };
    let sources = Sources {
        // The whole log: a task's story is its full history.
        events: store.tasks().events(task.id, 10_000).await?,
        documents: store.tasks().document_versions(task.id).await?,
        outputs: store.outputs().list(task.id).await?,
        rounds: store.rounds().list_for_task(task.id).await?,
        comments,
        commits,
        commit_notes,
        sessions: store.sessions().list_for_task(task.id).await?,
        places: store.places().for_task(task.id).await?,
        tracker_comments: store.imports().comments(task.id).await?,
        commands: store.command_runs().list_for_task(task.id).await?,
    };
    Ok(Story {
        entries: assemble(sources),
        last_seen,
    })
}

/// The entries of `sources`, oldest first.
pub fn assemble(mut s: Sources) -> Vec<StoryEntry> {
    let agent = |id: Option<SessionId>, sessions: &[AgentSession]| -> String {
        match id.and_then(|id| sessions.iter().find(|x| x.id == id)) {
            Some(x) => format!("agent:#{}", x.number),
            None => "agent".into(),
        }
    };
    let by_person = |actor: &str| actor.starts_with("user:");
    let mut out: Vec<StoryEntry> = Vec::new();
    let mut push = |id: String,
                    at: i64,
                    kind: StoryKind,
                    actor: String,
                    title: String,
                    detail: Option<String>,
                    refs: StoryRefs| {
        let decision = by_person(&actor);
        out.push(StoryEntry {
            id,
            at,
            kind,
            actor,
            title,
            detail,
            state: None,
            stage: None,
            decision,
            refs,
        });
    };

    // The log comes newest first.
    s.events.reverse();
    let labels = |e: &TaskEvent| {
        e.kind == TaskEventKind::Edited && (e.message.starts_with("Labels: ") || e.message == "Removed the labels")
    };
    for (i, e) in s.events.iter().enumerate() {
        // Labels changed one after another are one change: the last says them all.
        if labels(e)
            && s.events[i + 1..]
                .iter()
                .take_while(|n| n.created_at - e.created_at <= 120)
                .any(|n| labels(n) && n.actor == e.actor)
        {
            continue;
        }
        let kind = match e.kind {
            TaskEventKind::Created => StoryKind::Created,
            TaskEventKind::Moved => StoryKind::Moved,
            TaskEventKind::Transition => StoryKind::Workflow,
            TaskEventKind::ActionFailed => StoryKind::Failed,
            TaskEventKind::Note => StoryKind::Note,
            TaskEventKind::Edited => StoryKind::Edited,
            TaskEventKind::Question => StoryKind::Question,
            TaskEventKind::SessionStarted => StoryKind::SessionStarted,
            TaskEventKind::Gate => StoryKind::Gate,
            // Documents come from their versions, with more to say.
            TaskEventKind::Document => continue,
        };
        // A round's own line in the log: the round's entry says it, with more.
        if kind == StoryKind::Workflow
            && s.rounds.iter().any(|r| {
                (e.created_at - r.ended_at).abs() <= 2
                    && e.message
                        .starts_with(&format!("{} round {}", capitalize(&r.loop_name), r.number))
            })
        {
            continue;
        }
        let (title, detail) = match kind {
            // A sync's word on an edit it kept: a line of its own.
            StoryKind::Note if e.actor.starts_with("import:") => (e.message.trim().to_owned(), None),
            // Its first line as the title, cut short; all of it when opened.
            StoryKind::Note => (format!("Note: {}", first_line(&e.message)), Some(e.message.clone())),
            // A step's message may carry what was typed with it, after a blank
            // line: the step is the title, the text its detail.
            _ => match e.message.split_once("\n\n") {
                Some((first, rest)) if !rest.trim().is_empty() => {
                    (first.trim().to_owned(), Some(rest.trim().to_owned()))
                }
                _ => (e.message.trim().replace("**", ""), None),
            },
        };
        // A reviewer's verdict as a button's text: its round's entry says it, with the comments.
        let detail = detail.filter(|text| {
            kind != StoryKind::Workflow
                || !s
                    .rounds
                    .iter()
                    .any(|r| (e.created_at - r.ended_at).abs() <= 2 && r.review.trim() == text.trim())
        });
        let refs = StoryRefs {
            session: e.session_id,
            ..StoryRefs::default()
        };
        push(
            format!("e:{}", e.id),
            e.created_at,
            kind,
            e.actor.clone(),
            title,
            detail,
            refs,
        );
    }

    for c in &s.tracker_comments {
        let refs = StoryRefs {
            url: c.url.clone(),
            user: c.user_id,
            edited: c.updated_at > c.created_at,
            ..StoryRefs::default()
        };
        push(
            format!("c:{}:{}", c.source_id, c.external_id),
            c.created_at,
            StoryKind::TrackerComment,
            format!("tracker:{}", c.author_name),
            first_line(&c.body),
            Some(c.body.clone()),
            refs,
        );
    }

    for d in &s.documents {
        let refs = StoryRefs {
            document: Some(d.name.clone()),
            version: Some(d.version),
            ..StoryRefs::default()
        };
        let title = if d.version == 1 {
            format!("Wrote the {}", d.name)
        } else {
            format!("Revised the {} (v{})", d.name, d.version)
        };
        push(
            format!("d:{}", d.id),
            d.created_at,
            StoryKind::Document,
            d.author.clone(),
            title,
            None,
            refs,
        );
    }

    for r in &s.commands {
        let ended = r.ended_at.unwrap_or(r.started_at);
        let took = super::workflow::took(ended - r.started_at);
        let title = match r.state {
            CommandRunState::Running => format!("Running “{}”", r.name),
            CommandRunState::Succeeded => format!("“{}” succeeded in {took}", r.name),
            CommandRunState::Failed if r.timed_out => format!("“{}” timed out after {took}", r.name),
            CommandRunState::Failed => match r.exit_code {
                Some(code) => format!("“{}” failed (exit {code}) after {took}", r.name),
                None => format!("“{}” failed", r.name),
            },
            // Their own log lines tell, with who stopped it.
            CommandRunState::Stopped | CommandRunState::Interrupted => continue,
        };
        let refs = StoryRefs {
            output: r.output_id,
            output_kind: r.output_id.map(|_| OutputKind::Log),
            command: Some(r.state),
            ..StoryRefs::default()
        };
        push(
            format!("r:{}", r.id),
            ended,
            StoryKind::Command,
            "workflow".into(),
            title,
            Some(r.command.clone()),
            refs,
        );
    }

    for o in s
        .outputs
        .iter()
        .filter(|o| !s.commands.iter().any(|r| r.output_id == Some(o.id)))
    {
        let what = match o.kind {
            OutputKind::Log => "log",
            OutputKind::Image => "picture",
            OutputKind::File => "file",
        };
        let title = if let Some(n) = o.name.strip_prefix("terminal-").filter(|n| n.parse::<u32>().is_ok()) {
            format!("What Terminal {n} showed")
        } else if o.version == 1 {
            format!("Added the {} ({what})", o.name)
        } else {
            format!("Updated the {} ({what}, v{})", o.name, o.version)
        };
        let refs = StoryRefs {
            output: Some(o.id),
            output_kind: Some(o.kind),
            version: Some(o.version),
            ..StoryRefs::default()
        };
        push(
            format!("o:{}", o.id),
            o.created_at,
            StoryKind::Output,
            o.author.clone(),
            title,
            None,
            refs,
        );
    }

    // A reviewer's replies in a round (e.g. "Verified" on an earlier comment) are that round's.
    let in_round = |r: &TaskRound, at: i64, by: Option<SessionId>| {
        by.is_some() && by == r.reviewer_session_id && at >= r.started_at && at <= r.ended_at
    };
    for r in &s.rounds {
        let mut comments: Vec<_> = s
            .comments
            .iter()
            .filter(|c| c.round_id == Some(r.id))
            .map(|c| c.id)
            .collect();
        let opened = comments.len();
        for c in &s.comments {
            if !comments.contains(&c.id) && c.replies.iter().any(|x| in_round(r, x.created_at, x.author_session_id)) {
                comments.push(c.id);
            }
        }
        let replied = comments.len() - opened;
        // With several series (each approval or handover starts one), which.
        let several = s
            .rounds
            .iter()
            .any(|o| o.loop_name == r.loop_name && o.series != r.series);
        // The limit is the series': its first round may be the one that says it.
        // Else the loop's, from another series: every round names it the same way.
        let limit = r
            .limit
            .or_else(|| {
                s.rounds
                    .iter()
                    .filter(|o| o.loop_name == r.loop_name && o.series == r.series)
                    .find_map(|o| o.limit)
            })
            .or_else(|| {
                s.rounds
                    .iter()
                    .filter(|o| o.loop_name == r.loop_name)
                    .find_map(|o| o.limit)
            });
        // "Second AI review, round 1", not "AI review 2, round 1": that reads as round 2.
        let review = ordinal(r.series);
        let round = match (several, limit) {
            (true, Some(limit)) => format!("{review} AI review, round {} of {limit}", r.number),
            (true, None) => format!("{review} AI review, round {}", r.number),
            (false, Some(limit)) => format!("AI review round {} of {limit}", r.number),
            (false, None) => format!("AI review round {}", r.number),
        };
        let title = match r.verdict {
            Verdict::Approved => format!("{round}: approved"),
            Verdict::Changes if r.handed_over => format!("{round}: changes asked, handed to you"),
            Verdict::Changes => format!("{round}: changes asked"),
        };
        let detail = [
            match opened {
                0 => None,
                1 => Some("1 comment on a line".to_owned()),
                n => Some(format!("{n} comments on lines")),
            },
            match replied {
                0 => None,
                1 => Some("replied on 1 earlier comment".to_owned()),
                n => Some(format!("replied on {n} earlier comments")),
            },
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let detail = (!detail.is_empty()).then(|| capitalize(&detail));
        let refs = StoryRefs {
            round: Some(r.id),
            verdict: Some(r.verdict),
            session: r.reviewer_session_id,
            comments,
            ..StoryRefs::default()
        };
        push(
            format!("r:{}", r.id),
            r.ended_at,
            StoryKind::Round,
            agent(r.reviewer_session_id, &s.sessions),
            title,
            detail,
            refs,
        );
    }

    // An agent's replies on line comments (a builder's "Fixed"), outside a
    // round of its own: one entry per agent and stretch between rounds.
    // When the last reply came, the threads, what the replies said.
    type Answers<'a> = (i64, Vec<&'a ReviewComment>, Vec<stithy_core::ReplyKind>);
    let mut answered: BTreeMap<(usize, SessionId), Answers> = BTreeMap::new();
    for c in &s.comments {
        for x in &c.replies {
            let Some(by) = x.author_session_id else { continue };
            if s.rounds.iter().any(|r| in_round(r, x.created_at, Some(by))) {
                continue;
            }
            let stretch = s.rounds.iter().filter(|r| r.ended_at < x.created_at).count();
            let (at, threads, kinds) = answered.entry((stretch, by)).or_default();
            *at = (*at).max(x.created_at);
            if !threads.iter().any(|t| t.id == c.id) {
                threads.push(c);
            }
            kinds.extend(x.kind);
        }
    }
    for ((_, by), (at, threads, kinds)) in answered {
        let n = threads.len();
        let title = format!("Answered {n} {}", if n == 1 { "comment" } else { "comments" });
        let count = |k: stithy_core::ReplyKind| kinds.iter().filter(|x| **x == k).count();
        let detail = [
            (stithy_core::ReplyKind::Fixed, "fixed"),
            (stithy_core::ReplyKind::WontFix, "left as it is"),
            (stithy_core::ReplyKind::Question, "asked back"),
        ]
        .into_iter()
        .filter_map(|(k, word)| match count(k) {
            0 => None,
            n => Some(format!("{n} {word}")),
        })
        .collect::<Vec<_>>()
        .join(" · ");
        let refs = StoryRefs {
            comments: threads.iter().map(|c| c.id).collect(),
            ..StoryRefs::default()
        };
        push(
            format!("a:{}", threads[0].id),
            at,
            StoryKind::Comments,
            agent(Some(by), &s.sessions),
            title,
            (!detail.is_empty()).then(|| capitalize(&detail)),
            refs,
        );
    }

    // A person's line comments, by the batch they were sent in.
    let mut batches: BTreeMap<(i64, Option<SessionId>), Vec<&ReviewComment>> = BTreeMap::new();
    for c in s.comments.iter().filter(|c| c.author_session_id.is_none()) {
        if let Some(at) = c.sent_at {
            batches.entry((at, c.sent_to)).or_default().push(c);
        }
    }
    for ((at, to), batch) in batches {
        let to = match to.and_then(|id| s.sessions.iter().find(|x| x.id == id)) {
            Some(x) => format!(
                " to #{}{}",
                x.number,
                x.role.as_ref().map(|r| format!(" {r}")).unwrap_or_default()
            ),
            None => String::new(),
        };
        let n = batch.len();
        let title = format!("Sent {n} {}{to}", if n == 1 { "comment" } else { "comments" });
        let refs = StoryRefs {
            session: batch[0].sent_to,
            comments: batch.iter().map(|c| c.id).collect(),
            ..StoryRefs::default()
        };
        push(
            format!("c:{}", batch[0].id),
            at,
            StoryKind::Comments,
            "user:".into(),
            title,
            None,
            refs,
        );
    }

    for c in &s.commits {
        let refs = StoryRefs {
            commit: Some(c.id.clone()),
            ..StoryRefs::default()
        };
        let note = s.commit_notes.get(&c.id);
        push(
            format!("g:{}", c.id),
            note.map_or(c.time, |n| n.at),
            StoryKind::Commit,
            c.author.clone(),
            c.summary.clone(),
            note.map(|n| n.detail.clone()),
            refs,
        );
    }

    // Commits are made by agents and people but aren't decisions.
    for e in out
        .iter_mut()
        .filter(|e| e.kind == StoryKind::Commit || e.kind == StoryKind::Comments)
    {
        // A person's comments are their decision; an agent's answers aren't.
        e.decision = e.kind == StoryKind::Comments && by_person(&e.actor);
    }
    // Within a second, in the order things happened, as far as the ids (time
    // ordered) tell: a command's end (its log's id) before what it started.
    let order = |e: &StoryEntry| -> i64 {
        let id = match (e.kind, e.refs.output) {
            (StoryKind::Command, Some(output)) => Some(output.0),
            _ => e.id.split_once(':').and_then(|(_, id)| uuid::Uuid::parse_str(id).ok()),
        };
        id.and_then(|id| id.get_timestamp())
            .map(|t| t.to_unix())
            .filter(|(secs, _)| *secs as i64 == e.at)
            .map_or(0, |(_, nanos)| i64::from(nanos))
    };
    out.sort_by_cached_key(|e| (e.at, order(e)));

    // The state each entry happened in.
    let place_at = |at: i64| s.places.iter().take_while(|p| p.entered_at <= at).last();
    let numbers: HashMap<SessionId, i64> = s.sessions.iter().map(|x| (x.id, x.number)).collect();
    for e in &mut out {
        // A move starts the state it went to: that place is written in the
        // same moment, which may be a second either side of the event.
        // With several moves in that time (back and forth), the one whose
        // state the message names ("Moved to Backlog", "Backlog → Building").
        let moved_to = matches!(e.kind, StoryKind::Moved | StoryKind::Workflow)
            .then(|| {
                let near = || s.places.iter().filter(|p| (p.entered_at - e.at).abs() <= 2);
                let target = e.title.rsplit('→').next().unwrap_or("");
                let target = target.rsplit(" to ").next().unwrap_or(target).trim().to_lowercase();
                near()
                    .rfind(|p| {
                        let state = p.place.split(':').next().unwrap_or("").replace(['_', '-'], " ");
                        !state.is_empty() && target.starts_with(&state)
                    })
                    .or_else(|| near().next_back())
            })
            .flatten();
        if let Some(p) = moved_to.or_else(|| place_at(e.at)) {
            let (state, stage) = match p.place.split_once(':') {
                Some((state, stage)) => (state.to_owned(), Some(stage.to_owned())),
                None => (p.place.clone(), None),
            };
            e.state = Some(state);
            e.stage = stage;
        }
        // Started sessions say which agent they were.
        if e.kind == StoryKind::SessionStarted
            && let Some(n) = e.refs.session.and_then(|id| numbers.get(&id))
        {
            e.actor = format!("agent:#{n}");
        }
    }
    out
}

/// The first line with text, cut at 80 characters.
fn first_line(text: &str) -> String {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    match first.char_indices().nth(80) {
        Some((cut, _)) => format!("{}…", &first[..cut]),
        None => first.to_owned(),
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// "First", "Second"…, and "12th" past the words.
fn ordinal(n: i64) -> String {
    const WORDS: [&str; 10] = [
        "First", "Second", "Third", "Fourth", "Fifth", "Sixth", "Seventh", "Eighth", "Ninth", "Tenth",
    ];
    match usize::try_from(n).ok().and_then(|n| WORDS.get(n.wrapping_sub(1))) {
        Some(word) => (*word).to_owned(),
        None => format!("{n}th"),
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::{RoundId, TaskEventId, TaskId};

    use super::*;

    fn event(kind: TaskEventKind, message: &str, actor: &str, at: i64) -> TaskEvent {
        TaskEvent {
            id: TaskEventId::new(),
            task_id: TaskId::new(),
            kind,
            message: message.into(),
            actor: actor.into(),
            session_id: None,
            created_at: at,
        }
    }

    fn place(place: &str, at: i64) -> PlaceEntry {
        PlaceEntry {
            task_id: TaskId::new(),
            place: place.into(),
            entered_at: at,
        }
    }

    #[test]
    fn merges_in_time_order_with_the_state_of_then() {
        let task = TaskId::new();
        let round = TaskRound {
            id: RoundId::new(),
            task_id: task,
            loop_name: "review".into(),
            series: 1,
            number: 1,
            verdict: Verdict::Changes,
            review: "Fix it".into(),
            reviewer_session_id: None,
            builder_session_id: None,
            summary_version: None,
            limit: Some(3),
            handed_over: false,
            started_at: 25,
            ended_at: 30,
        };
        let sources = Sources {
            // Newest first, as the store returns them.
            events: vec![
                // A second before its place: it still opens Building.
                event(TaskEventKind::Moved, "Moved to Building", "user:ann", 19),
                event(TaskEventKind::Document, "Saved plan v1", "agent:#1", 12),
                event(TaskEventKind::Created, "Created", "user:ann", 10),
            ],
            documents: vec![TaskDocument {
                id: stithy_core::DocumentId::new(),
                task_id: task,
                name: "plan".into(),
                version: 1,
                content: String::new(),
                author: "agent:#1".into(),
                created_at: 12,
            }],
            rounds: vec![round],
            places: vec![place("backlog", 10), place("building", 20), place("building:ai", 25)],
            ..Sources::default()
        };
        let entries = assemble(sources);
        let shown: Vec<_> = entries
            .iter()
            .map(|e| {
                (
                    e.at,
                    e.title.as_str(),
                    e.state.as_deref(),
                    e.stage.as_deref(),
                    e.decision,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (10, "Created", Some("backlog"), None, true),
                (12, "Wrote the plan", Some("backlog"), None, false),
                (19, "Moved to Building", Some("building"), None, true),
                (
                    30,
                    "AI review round 1 of 3: changes asked",
                    Some("building"),
                    Some("ai"),
                    false
                ),
            ]
        );
        // The document's event is left out: its version is the entry.
        assert_eq!(entries[1].refs.document.as_deref(), Some("plan"));
    }

    #[test]
    fn a_move_and_back_in_the_same_moment_each_start_their_own_state() {
        let sources = Sources {
            events: vec![
                event(TaskEventKind::Transition, "Start: Backlog → Building", "user:ann", 41),
                event(TaskEventKind::Moved, "Moved to Backlog", "user:ann", 40),
            ],
            places: vec![place("building", 10), place("backlog", 40), place("building", 41)],
            ..Sources::default()
        };
        let states: Vec<_> = assemble(sources).iter().map(|e| e.state.clone()).collect();
        assert_eq!(states, [Some("backlog".into()), Some("building".into())]);
    }

    #[test]
    fn a_rounds_own_log_line_is_left_out_and_several_series_are_told_apart() {
        let round = |series, number, ended_at| TaskRound {
            id: RoundId::new(),
            task_id: TaskId::new(),
            loop_name: "review".into(),
            series,
            number,
            verdict: Verdict::Approved,
            review: String::new(),
            reviewer_session_id: None,
            builder_session_id: None,
            summary_version: None,
            limit: None,
            handed_over: false,
            started_at: ended_at - 5,
            ended_at,
        };
        let sources = Sources {
            events: vec![event(
                TaskEventKind::Transition,
                "Review round 1: approved",
                "workflow",
                30,
            )],
            rounds: vec![round(1, 1, 10), round(2, 1, 30)],
            ..Sources::default()
        };
        let titles: Vec<_> = assemble(sources).into_iter().map(|e| e.title).collect();
        assert_eq!(
            titles,
            [
                "First AI review, round 1: approved",
                "Second AI review, round 1: approved"
            ]
        );
    }

    #[test]
    fn a_review_pressed_as_a_buttons_text_is_left_to_its_round() {
        let review = "Division by zero isn't handled.";
        let sources = Sources {
            events: vec![
                event(
                    TaskEventKind::Transition,
                    &format!("Request changes: Review → Building\n\n{review}"),
                    "agent:#2",
                    31,
                ),
                event(
                    TaskEventKind::Transition,
                    "Request changes: Your review → Building\n\nAlso the docs.",
                    "user:ann",
                    90,
                ),
            ],
            rounds: vec![TaskRound {
                id: RoundId::new(),
                task_id: TaskId::new(),
                loop_name: "review".into(),
                series: 1,
                number: 1,
                verdict: Verdict::Changes,
                review: review.into(),
                reviewer_session_id: None,
                builder_session_id: None,
                summary_version: None,
                limit: None,
                handed_over: false,
                started_at: 20,
                ended_at: 30,
            }],
            ..Sources::default()
        };
        let moves: Vec<_> = assemble(sources)
            .into_iter()
            .filter(|e| e.kind == StoryKind::Workflow)
            .map(|e| (e.title, e.detail))
            .collect();
        // The reviewer's: only the move. A person's feedback is its own.
        assert_eq!(
            moves,
            [
                ("Request changes: Review → Building".to_owned(), None),
                (
                    "Request changes: Your review → Building".to_owned(),
                    Some("Also the docs.".to_owned())
                )
            ]
        );
    }

    #[test]
    fn labels_changed_one_after_another_are_one_entry() {
        let sources = Sources {
            events: vec![
                event(TaskEventKind::Edited, "Labels: a, b", "user:ann", 310),
                event(TaskEventKind::Edited, "Labels: a", "user:ann", 300),
                event(TaskEventKind::Edited, "Labels: x", "user:ann", 1),
            ],
            ..Sources::default()
        };
        let titles: Vec<_> = assemble(sources).into_iter().map(|e| e.title).collect();
        assert_eq!(titles, ["Labels: x", "Labels: a, b"]);
    }

    #[test]
    fn replies_show_where_they_were_written() {
        use stithy_core::{
            DiffSide, ProjectId, ReplyKind, ReviewCommentId, ReviewReply, ReviewReplyId, UserId, WorktreeId,
        };

        let task = TaskId::new();
        let (builder, reviewer) = (SessionId::new(), SessionId::new());
        let round = |number, verdict, started_at, ended_at| TaskRound {
            id: RoundId::new(),
            task_id: task,
            loop_name: "review".into(),
            series: 1,
            number,
            verdict,
            review: String::new(),
            reviewer_session_id: Some(reviewer),
            builder_session_id: Some(builder),
            summary_version: None,
            limit: Some(3),
            handed_over: false,
            started_at,
            ended_at,
        };
        let (first, second) = (round(1, Verdict::Changes, 10, 20), round(2, Verdict::Approved, 40, 50));
        let reply = |by, kind, at| ReviewReply {
            id: ReviewReplyId::new(),
            comment_id: ReviewCommentId::new(),
            body: String::new(),
            kind,
            author_id: UserId::new(),
            author_session_id: Some(by),
            created_at: at,
        };
        // The reviewer asks in round 1, the builder fixes it, the reviewer checks it in round 2.
        let comment = ReviewComment {
            id: ReviewCommentId::new(),
            project_id: ProjectId::new(),
            worktree_id: WorktreeId::new(),
            path: "a.rs".into(),
            side: DiffSide::New,
            line: 3,
            end_line: None,
            line_text: String::new(),
            body: "Commit config.json".into(),
            author_id: UserId::new(),
            created_at: 15,
            sent_at: Some(20),
            sent_to: Some(builder),
            commit: None,
            code_changed_at: None,
            author_session_id: Some(reviewer),
            round_id: Some(first.id),
            resolved_at: Some(45),
            resolved_by_user: None,
            resolved_by_session: Some(reviewer),
            replies: vec![reply(builder, Some(ReplyKind::Fixed), 30), reply(reviewer, None, 45)],
        };
        let id = comment.id;
        let sources = Sources {
            rounds: vec![first, second],
            comments: vec![comment],
            ..Sources::default()
        };
        let shown: Vec<_> = assemble(sources)
            .into_iter()
            .map(|e| (e.at, e.title, e.detail, e.refs.comments, e.decision))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    20,
                    "AI review round 1 of 3: changes asked".into(),
                    Some("1 comment on a line".into()),
                    vec![id],
                    false
                ),
                (30, "Answered 1 comment".into(), Some("1 fixed".into()), vec![id], false),
                (
                    50,
                    "AI review round 2 of 3: approved".into(),
                    Some("Replied on 1 earlier comment".into()),
                    vec![id],
                    false
                ),
            ]
        );
    }
}
