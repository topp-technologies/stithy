//! Whether an entry's sources still say what they said, checked without an
//! agent:
//!
//! - code: the cited lines on the project's base branch, found again when
//!   they moved; code not on the base branch yet waits until it is;
//! - an issue: through the project's connections (what an import keeps of
//!   it, else its tracker);
//! - a page (and an MCP result that leads to one): its ETag or its text; a
//!   page of a site the project signs in to, by its version;
//! - an MCP result: the tool called again, once an owner ticked it as safe.
//!
//! A source with a quote counts as changed only once the quoted words are
//! gone, so a page whose menu or date changed stays fresh.

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::bindings::stithy::plugin::{connections, http, mcp, repository};
use crate::model::{Check, DiffLine, Kind, Source};
use crate::now;

/// The most text kept of a source, in bytes.
const MAX_SNAPSHOT: usize = 32 * 1024;
/// The most a page may send.
const MAX_BODY: usize = 2 * 1024 * 1024;
/// Lines compared to show a change; longer texts only say that they changed.
const MAX_DIFF_LINES: usize = 2000;
/// Code captured in a working directory, not seen on the base branch yet.
const WORKTREE: &str = "worktree:";
/// Code seen on the base branch: from now on it can change or go.
const BASE: &str = "base:";

/// What a check needs to know of the project.
pub struct Ctx<'a> {
    pub project: &'a str,
    /// The tools an owner ticked as safe to call again (`server/tool`).
    pub safe: &'a [String],
    /// Whose agent made the call: the account it runs as.
    pub author: Option<&'a str>,
}

/// `src/auth.rs:40-58` → ("src/auth.rs", Some((40, 58))); `src/auth.rs:7` is one line.
pub fn code_ref(reference: &str) -> (&str, Option<(usize, usize)>) {
    if let Some((path, lines)) = reference.rsplit_once(':')
        && !lines.is_empty()
        && lines.chars().all(|c| c.is_ascii_digit() || c == '-')
    {
        let (a, b) = lines.split_once('-').unwrap_or((lines, lines));
        if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>())
            && a >= 1
            && b >= a
        {
            return (path, Some((a, b)));
        }
        return (path, None);
    }
    (reference, None)
}

fn hash(text: &str) -> String {
    let digest = Sha256::digest(normal(text).as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Compared without trailing spaces and blank edges.
fn normal(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// Whitespace-insensitive, for finding a quote.
fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn cap(text: &str) -> Option<String> {
    (text.len() <= MAX_SNAPSHOT).then(|| text.to_owned())
}

/// The cited lines of `text` (1-based, inclusive), or all of it.
fn cited(text: &str, lines: Option<(usize, usize)>) -> Option<String> {
    let Some((a, b)) = lines else {
        return Some(text.to_owned());
    };
    let all: Vec<&str> = text.lines().collect();
    if a > all.len() {
        return None;
    }
    Some(all[a - 1..b.min(all.len())].join("\n"))
}

/// The lines a code source cites as they are on the base and in a task's
/// working copy, when the task changed them: moved lines that read the same are no change.
pub fn branch_change(reference: &str, base: &str, now: Option<&str>) -> Option<(String, String)> {
    let (_, lines) = code_ref(reference);
    let then = cited(base, lines)?;
    let Some(now) = now else {
        return Some((then, String::new()));
    };
    if find_block(now, &then).is_some() {
        return None;
    }
    Some((then, cited(now, lines).unwrap_or_default()))
}

/// Where the lines of `block` are in `text` now (1-based start), compared without indentation.
fn find_block(text: &str, block: &str) -> Option<usize> {
    let wanted: Vec<&str> = block.lines().map(str::trim).collect();
    if wanted.iter().all(|l| l.is_empty()) {
        return None;
    }
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    if wanted.len() > lines.len() {
        return None;
    }
    (0..=lines.len() - wanted.len())
        .find(|&i| lines[i..i + wanted.len()] == wanted[..])
        .map(|i| i + 1)
}

fn fresh(s: &mut Source, now: i64) {
    s.check = Check::Fresh;
    s.current = None;
    s.checked_at = Some(now);
}

/// Whether the text now still says what the fact rests on: the quote, else all of it.
fn still_says(s: &Source, now: &str) -> bool {
    if let Some(quote) = &s.quote
        && !squash(quote).is_empty()
    {
        return squash(now).contains(&squash(quote));
    }
    s.snapshot.as_deref().is_some_and(|then| normal(then) == normal(now))
}

/// Records the cited code as the agent read it in its working copy; the
/// first check looks for it on the base branch.
pub fn capture_code(s: &mut Source, project: &str, worktree: &str) {
    let (path, lines) = code_ref(&s.reference);
    let Ok(Some(text)) = repository::worktree_file(project, worktree, path) else {
        return;
    };
    let Some(lines_now) = cited(&text, lines) else {
        return;
    };
    s.fingerprint = Some(format!("{WORKTREE}{}", hash(&lines_now)));
    s.snapshot = cap(&lines_now);
}

/// Checks a source (or, the first time, captures it), as far as Stithy can.
pub fn check(s: &mut Source, ctx: &Ctx<'_>) {
    match s.kind {
        Kind::Code => check_code(s, ctx),
        Kind::Issue => check_issue(s, ctx),
        Kind::Url => check_url(s, ctx),
        Kind::Mcp => check_mcp(s, ctx),
        Kind::File | Kind::Answer | Kind::Person | Kind::Entry => {}
    }
}

/// Forgets what was captured, so the next check takes the source as it is now.
pub fn forget(s: &mut Source) {
    s.check = Check::Unchecked;
    s.checked_at = None;
    s.fingerprint = None;
    s.snapshot = None;
    s.current = None;
}

fn check_code(s: &mut Source, ctx: &Ctx<'_>) {
    let now = now();
    let (path, lines) = code_ref(&s.reference);
    let path = path.to_owned();
    // Until the code is on the base branch (uncommitted, a branch not merged), it waits.
    let landed = s.fingerprint.as_deref().is_some_and(|f| f.starts_with(BASE));
    let then = s
        .fingerprint
        .as_deref()
        .map(|f| f.trim_start_matches(BASE).trim_start_matches(WORKTREE).to_owned());
    let file = match repository::file(ctx.project, None, &path) {
        Ok(f) => f,
        Err(e) => {
            crate::debug(&format!("reading code failed: {e}"));
            return;
        }
    };
    // Every result names the commit it compared against.
    s.checked_commit = repository::commit(ctx.project, None).ok().flatten();
    let Some(text) = file else {
        if landed && s.fingerprint.is_some() {
            s.check = Check::Gone;
            s.current = None;
        }
        s.checked_at = Some(now);
        return;
    };
    let lines_now = cited(&text, lines);
    // The first time (a person's source, or captured nowhere yet): as it is on the base branch.
    if s.fingerprint.is_none() {
        let Some(lines_now) = lines_now else {
            s.checked_at = Some(now);
            return;
        };
        s.fingerprint = Some(format!("{BASE}{}", hash(&lines_now)));
        s.snapshot = cap(&lines_now);
        if s.commit.is_none() {
            s.commit.clone_from(&s.checked_commit);
        }
        fresh(s, now);
        return;
    }
    if let Some(h) = lines_now.as_deref().map(hash)
        && Some(&h) == then.as_ref()
    {
        s.fingerprint = Some(format!("{BASE}{h}"));
        fresh(s, now);
        return;
    }
    // The same lines elsewhere in the file: they moved, the fact didn't.
    if let (Some((a, b)), Some(snapshot)) = (lines, s.snapshot.as_deref())
        && let Some(start) = find_block(&text, snapshot)
    {
        let end = start + (b - a);
        s.reference = if start == end {
            format!("{path}:{start}")
        } else {
            format!("{path}:{start}-{end}")
        };
        if !landed {
            s.fingerprint = then.map(|h| format!("{BASE}{h}"));
        }
        fresh(s, now);
        return;
    }
    let lines_now = lines_now.unwrap_or_default();
    if !landed {
        s.checked_at = Some(now);
        return;
    }
    if s.quote.is_some() && still_says(s, &lines_now) {
        fresh(s, now);
        return;
    }
    s.check = Check::Changed;
    s.current = cap(&lines_now);
    s.checked_at = Some(now);
}

fn check_issue(s: &mut Source, ctx: &Ctx<'_>) {
    let now = now();
    let found = match connections::issue(ctx.project, &s.reference, s.url.as_deref()) {
        Ok(found) => found,
        // No connection serves it: Stithy can't tell.
        Err(e) => {
            crate::debug(&format!("reading an issue failed: {e}"));
            s.checked_at = Some(now);
            return;
        }
    };
    let Some(item) = found.and_then(|f| serde_json::from_str::<Value>(&f).ok()) else {
        // The tracker says it is gone.
        if s.snapshot.is_some() {
            s.check = Check::Gone;
            s.current = None;
        }
        s.checked_at = Some(now);
        return;
    };
    let field = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let text = format!("{}\n\n{}", field("title"), field("description"));
    let changed_at = item.get("updated").map(Value::to_string).unwrap_or_default();
    if s.fingerprint.is_none() || s.snapshot.is_none() {
        s.fingerprint = Some(changed_at);
        s.snapshot = cap(&text);
        fresh(s, now);
        return;
    }
    if s.fingerprint.as_deref() == Some(changed_at.as_str()) || still_says(s, &text) {
        // A new comment changes the issue, not what it says.
        s.fingerprint = Some(changed_at);
        fresh(s, now);
        return;
    }
    s.check = Check::Changed;
    s.current = cap(&text);
    s.checked_at = Some(now);
}

/// An MCP result: the tool is called again (when an owner ticked it as safe
/// and its server is in the project's `.mcp.json`), else the page it led to
/// is read; the note says why it couldn't be.
fn check_mcp(s: &mut Source, ctx: &Ctx<'_>) {
    let now = now();
    let Some(call) = s.mcp.clone() else {
        return check_url(s, ctx);
    };
    let why_not = |why: String| -> String { format!("Not called again: {why}") };
    let key = format!("{}/{}", call.server, call.tool);
    let reply = if ctx.safe.contains(&key) {
        mcp::call(ctx.project, ctx.author, &call.server, &call.tool, &call.args).map_err(why_not)
    } else {
        Err(why_not(format!(
            "{} isn't ticked as safe to call in Project settings → Knowledge",
            call.tool
        )))
    };
    let text = match reply {
        Ok(t) => t,
        Err(why) => {
            // The page it led to, if any; else it waits, saying why.
            if s.url.is_some() {
                s.note = None;
                check_url(s, ctx);
            } else {
                s.note = Some(why);
                s.checked_at = Some(now);
            }
            return;
        }
    };
    s.note = None;
    let fingerprint = format!("mcp:{}", hash(&text));
    // The first call captures what it says; later ones compare.
    if !s.fingerprint.as_deref().is_some_and(|f| f.starts_with("mcp:"))
        || s.fingerprint.as_deref() == Some(fingerprint.as_str())
        || still_says(s, &text)
    {
        s.fingerprint = Some(fingerprint);
        s.snapshot = cap(&text);
        fresh(s, now);
        return;
    }
    s.check = Check::Changed;
    s.current = cap(&text);
    s.checked_at = Some(now);
}

fn check_url(s: &mut Source, ctx: &Ctx<'_>) {
    let now = now();
    let Some(url) = s
        .url
        .clone()
        .or_else(|| s.reference.starts_with("http").then(|| s.reference.clone()))
    else {
        return;
    };
    // A page of a site the project signs in to: by its version.
    match connections::page(ctx.project, &url) {
        Ok(Some(page)) => {
            let page: Value = serde_json::from_str(&page).unwrap_or_default();
            let field = |k: &str| page.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
            let text = format!("{}\n\n{}", field("title"), page_text(&field("body")));
            let version = format!(
                "version:{}",
                page.get("version").map(Value::to_string).unwrap_or_default()
            );
            if s.snapshot.is_none() || s.fingerprint.as_deref() == Some(version.as_str()) || still_says(s, &text) {
                s.fingerprint = Some(version);
                s.snapshot = cap(&text);
                fresh(s, now);
            } else {
                s.check = Check::Changed;
                s.current = cap(&text);
                s.checked_at = Some(now);
            }
            return;
        }
        Ok(None) => {
            if s.fingerprint.is_some() {
                s.check = Check::Gone;
                s.current = None;
            }
            s.checked_at = Some(now);
            return;
        }
        // No site of the project serves it: a page on the web.
        Err(_) => {}
    }
    let etag = s.fingerprint.as_deref().and_then(|f| f.strip_prefix("etag:"));
    // Only once there is something to compare with.
    let etag = etag.filter(|_| s.snapshot.is_some());
    let page = match fetch(&url, etag) {
        Ok(page) => page,
        Err(Fetch::Gone) => {
            if s.fingerprint.is_some() {
                s.check = Check::Gone;
                s.current = None;
            }
            s.checked_at = Some(now);
            return;
        }
        Err(Fetch::Unreadable(why)) => {
            crate::debug(&format!("a source page couldn't be read: {url}: {why}"));
            s.checked_at = Some(now);
            return;
        }
    };
    let Some((text, etag)) = page else {
        // Not modified.
        fresh(s, now);
        return;
    };
    let fingerprint = match &etag {
        Some(e) => format!("etag:{e}"),
        None => format!("sha:{}", hash(&text)),
    };
    if s.snapshot.is_none() || still_says(s, &text) {
        s.fingerprint = Some(fingerprint);
        s.snapshot = cap(&text);
        fresh(s, now);
        return;
    }
    s.check = Check::Changed;
    s.current = cap(&text);
    s.checked_at = Some(now);
}

enum Fetch {
    /// 404 or 410.
    Gone,
    /// Not reachable, not allowed, needs signing in, too big, not text.
    Unreadable(String),
}

/// The page's text and ETag (None: not modified since `etag`). Stithy
/// follows redirects and keeps to the hosts and networks it was allowed.
fn fetch(url: &str, etag: Option<&str>) -> Result<Option<(String, Option<String>)>, Fetch> {
    let mut headers = vec![(
        "user-agent".to_owned(),
        "Stithy (checking a knowledge source)".to_owned(),
    )];
    if let Some(e) = etag {
        headers.push(("if-none-match".to_owned(), e.to_owned()));
    }
    let res = http::fetch(&http::Request {
        method: "GET".into(),
        url: url.to_owned(),
        headers,
        body: None,
    })
    .map_err(Fetch::Unreadable)?;
    match res.status {
        304 => return Ok(None),
        404 | 410 => return Err(Fetch::Gone),
        200..=299 => {}
        other => return Err(Fetch::Unreadable(format!("HTTP {other}"))),
    }
    if res.body.len() > MAX_BODY {
        return Err(Fetch::Unreadable("too big".into()));
    }
    let header = |name: &str| {
        res.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };
    if res.body.iter().take(8000).any(|b| *b == 0) {
        return Err(Fetch::Unreadable("not text".into()));
    }
    let kind = header("content-type").unwrap_or_default().to_lowercase();
    let raw = String::from_utf8_lossy(&res.body);
    let text = if kind.contains("html") || (kind.is_empty() && raw.trim_start().starts_with('<')) {
        page_text(&raw)
    } else {
        raw.into_owned()
    };
    Ok(Some((text, header("etag"))))
}

/// What a page says: its text without markup, scripts and styles, a line per block.
pub fn page_text(html: &str) -> String {
    let mut out = String::new();
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    while i < html.len() {
        let Some(open) = html[i..].find('<').map(|o| i + o) else {
            out.push_str(&html[i..]);
            break;
        };
        out.push_str(&html[i..open]);
        let Some(close) = html[open..].find('>').map(|c| open + c) else {
            break;
        };
        let tag = lower[open + 1..close]
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_owned();
        i = close + 1;
        if matches!(tag.as_str(), "script" | "style" | "noscript" | "svg" | "template")
            && !lower[open + 1..].starts_with('/')
        {
            let end = format!("</{tag}");
            i = lower[i..].find(&end).map_or(html.len(), |e| i + e);
            continue;
        }
        let block = matches!(
            tag.as_str(),
            "p" | "div"
                | "br"
                | "li"
                | "tr"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "pre"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "table"
                | "ul"
                | "ol"
                | "blockquote"
        );
        out.push(if block { '\n' } else { ' ' });
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&");
    decoded
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// What changed from `old` to `new`, line by line, with two lines around each change.
pub fn diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a.len() > MAX_DIFF_LINES || b.len() > MAX_DIFF_LINES {
        return vec![DiffLine::Gap("Too long to compare line by line.".into())];
    }
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[at(i, j)] = if a[i].trim_end() == b[j].trim_end() {
                lcs[at(i + 1, j + 1)] + 1
            } else {
                lcs[at(i + 1, j)].max(lcs[at(i, j + 1)])
            };
        }
    }
    let mut all = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i].trim_end() == b[j].trim_end() {
            all.push(DiffLine::Same(a[i].to_owned()));
            i += 1;
            j += 1;
        } else if i < n && (j == m || lcs[at(i + 1, j)] >= lcs[at(i, j + 1)]) {
            all.push(DiffLine::Removed(a[i].to_owned()));
            i += 1;
        } else {
            all.push(DiffLine::Added(b[j].to_owned()));
            j += 1;
        }
    }
    let near: Vec<bool> = (0..all.len())
        .map(|k| {
            let lo = k.saturating_sub(2);
            let hi = (k + 2).min(all.len() - 1);
            (lo..=hi).any(|x| !matches!(all[x], DiffLine::Same(_)))
        })
        .collect();
    let mut out = Vec::new();
    let mut skipped = 0;
    for (line, keep) in all.into_iter().zip(near) {
        if keep {
            if skipped > 0 {
                out.push(unchanged(skipped));
                skipped = 0;
            }
            out.push(line);
        } else {
            skipped += 1;
        }
    }
    if skipped > 0 {
        out.push(unchanged(skipped));
    }
    out
}

fn unchanged(n: usize) -> DiffLine {
    DiffLine::Gap(if n == 1 {
        "1 unchanged line".into()
    } else {
        format!("{n} unchanged lines")
    })
}

/// A change as text for an agent, at most `max` characters.
pub fn diff_text(lines: &[DiffLine], max: usize) -> String {
    let mut out = String::new();
    for l in lines {
        let line = match l {
            DiffLine::Same(t) => format!("  {t}"),
            DiffLine::Removed(t) => format!("- {t}"),
            DiffLine::Added(t) => format!("+ {t}"),
            DiffLine::Gap(t) => format!("  … {t}"),
        };
        if out.len() + line.len() > max {
            out.push_str("  … (more)");
            break;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_owned()
}
