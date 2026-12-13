//! Jira's wiki markup (REST API v2 descriptions and comments) as Markdown:
//! headings, emphasis, monospace, code and quote blocks, lists, tables,
//! links, mentions and images. What it doesn't know stays as written.

/// The Markdown for a text in Jira's wiki markup.
pub fn to_markdown(wiki: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    // Inside {code} or {noformat}: lines go out as they are until the closing tag.
    let mut code: Option<&'static str> = None;
    let mut quote = false;
    let mut in_table = false;
    for raw in wiki.replace("\r\n", "\n").split('\n') {
        if let Some(tag) = code {
            match find_tag(raw, tag) {
                Some((before, after)) => {
                    if !before.is_empty() {
                        out.push(before.to_owned());
                    }
                    out.push(fence(quote, "```"));
                    code = None;
                    if !after.trim().is_empty() {
                        push_line(&mut out, after, quote, &mut in_table);
                    }
                }
                None => out.push(prefix(quote, raw)),
            }
            continue;
        }
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if let Some((tag, lang, rest)) = open_code(trimmed) {
            close_table(&mut in_table);
            // The block may close on the same line: {code}x = 1{code}.
            match find_tag(rest, tag) {
                Some((body, after)) => {
                    out.push(fence(quote, &format!("```{lang}")));
                    out.push(prefix(quote, body));
                    out.push(fence(quote, "```"));
                    if !after.trim().is_empty() {
                        push_line(&mut out, after, quote, &mut in_table);
                    }
                }
                None => {
                    out.push(fence(quote, &format!("```{lang}")));
                    if !rest.is_empty() {
                        out.push(prefix(quote, rest));
                    }
                    code = Some(tag);
                }
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("{quote}") {
            close_table(&mut in_table);
            quote = !quote;
            // {quote}text{quote} on one line.
            if let Some((body, after)) = find_tag(rest, "{quote}") {
                quote = !quote;
                push_line(&mut out, body, true, &mut in_table);
                if !after.trim().is_empty() {
                    push_line(&mut out, after, quote, &mut in_table);
                }
            } else if !rest.trim().is_empty() {
                push_line(&mut out, rest, quote, &mut in_table);
            }
            continue;
        }
        if quote && let Some((body, after)) = find_tag(line, "{quote}") {
            if !body.trim().is_empty() {
                push_line(&mut out, body, true, &mut in_table);
            }
            quote = false;
            if !after.trim().is_empty() {
                push_line(&mut out, after, false, &mut in_table);
            }
            continue;
        }
        if is_panel(trimmed) {
            continue;
        }
        push_line(&mut out, line, quote, &mut in_table);
    }
    if code.is_some() {
        out.push(fence(quote, "```"));
    }
    let mut text = out.join("\n");
    while text.ends_with('\n') {
        text.pop();
    }
    text
}

fn close_table(in_table: &mut bool) {
    *in_table = false;
}

fn prefix(quote: bool, line: &str) -> String {
    if quote { format!("> {line}") } else { line.to_owned() }
}

fn fence(quote: bool, fence: &str) -> String {
    prefix(quote, fence)
}

/// `{code}`, `{code:java}`, `{code:title=A.java|borderStyle=solid}` or
/// `{noformat}` at the start: the closing tag, the language and the rest.
fn open_code(line: &str) -> Option<(&'static str, String, &str)> {
    if let Some(rest) = line.strip_prefix("{noformat") {
        let end = rest.find('}')?;
        return Some(("{noformat}", String::new(), &rest[end + 1..]));
    }
    let rest = line.strip_prefix("{code")?;
    let end = rest.find('}')?;
    let params = &rest[..end];
    if !(params.is_empty() || params.starts_with(':')) {
        return None;
    }
    let lang = params
        .trim_start_matches(':')
        .split('|')
        .find(|p| !p.contains('='))
        .unwrap_or("")
        .trim()
        .to_owned();
    Some(("{code}", lang, &rest[end + 1..]))
}

/// The text before and after the first `tag`.
fn find_tag<'a>(line: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    let at = line.find(tag)?;
    Some((&line[..at], &line[at + tag.len()..]))
}

fn is_panel(line: &str) -> bool {
    ["{panel", "{info", "{note", "{tip", "{warning"]
        .iter()
        .any(|t| line.starts_with(t) && line.ends_with('}') && line.matches('}').count() == 1)
}

fn push_line(out: &mut Vec<String>, line: &str, quote: bool, in_table: &mut bool) {
    let trimmed = line.trim();
    if trimmed.starts_with('|') {
        let header = trimmed.starts_with("||");
        let cells: Vec<String> = cells(trimmed).iter().map(|c| inline(c.trim())).collect();
        let row = format!("| {} |", cells.join(" | "));
        if !*in_table {
            out.push(prefix(quote, &row));
            // Markdown needs a header row: the first row is it.
            out.push(prefix(quote, &format!("|{}|", vec![" --- "; cells.len()].join("|"))));
            *in_table = true;
        } else {
            let _ = header;
            out.push(prefix(quote, &row));
        }
        return;
    }
    if *in_table {
        *in_table = false;
        if !trimmed.is_empty() {
            out.push(prefix(quote, ""));
        }
    }
    out.push(prefix(quote, &block(line)));
}

/// A table row's cells: split at `|` (and `||`), not inside links.
fn cells(row: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut chars = row.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '[' => {
                depth += 1;
                cur.push(c);
            }
            ']' => {
                depth = depth.saturating_sub(1);
                cur.push(c);
            }
            '|' if depth == 0 => {
                while chars.peek() == Some(&'|') {
                    chars.next();
                }
                cells.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    cells.push(cur);
    // The empty pieces before the first bar and after the last.
    if cells.first().is_some_and(|c| c.trim().is_empty()) {
        cells.remove(0);
    }
    if cells.last().is_some_and(|c| c.trim().is_empty()) {
        cells.pop();
    }
    cells
}

/// One line outside code: headings, quotes, rules and lists, then its inline markup.
fn block(line: &str) -> String {
    let trimmed = line.trim_start();
    for level in 1..=6 {
        if let Some(rest) = trimmed.strip_prefix(&format!("h{level}.")) {
            return format!("{} {}", "#".repeat(level), inline(rest.trim()));
        }
    }
    if let Some(rest) = trimmed.strip_prefix("bq.") {
        return format!("> {}", inline(rest.trim()));
    }
    if trimmed.trim_end() == "----" {
        return "---".into();
    }
    let marks: String = trimmed.chars().take_while(|c| matches!(c, '*' | '#' | '-')).collect();
    if !marks.is_empty() && trimmed[marks.len()..].starts_with(' ') && (marks.len() == 1 || !marks.contains('-')) {
        let depth = marks.len();
        let numbered = marks.ends_with('#');
        let indent = "   ".repeat(depth - 1);
        let bullet = if numbered { "1." } else { "-" };
        return format!("{indent}{bullet} {}", inline(trimmed[marks.len()..].trim()));
    }
    inline(line)
}

/// Inline markup: monospace, links, images, emphasis, colors and breaks.
fn inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // {{monospace}} is left alone inside.
    while let Some(start) = rest.find("{{") {
        let Some(len) = rest[start + 2..].find("}}") else { break };
        out.push_str(&spans(&rest[..start]));
        out.push('`');
        out.push_str(&rest[start + 2..start + 2 + len]);
        out.push('`');
        rest = &rest[start + 2 + len + 2..];
    }
    out.push_str(&spans(rest));
    out
}

/// Inline markup of text without monospace.
fn spans(text: &str) -> String {
    let text = strip_macros(text);
    let text = links(&text);
    let text = images(&text);
    let text = emphasis(&text, '*', "**");
    let text = emphasis(&text, '-', "~~");
    let text = emphasis(&text, '+', "");
    text.replace("\\\\", "  \n")
}

/// `{color:red}`, `{color}` and `{anchor:x}` go; their text stays.
fn strip_macros(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        let tail = &rest[at..];
        let macro_end = ["{color", "{anchor"]
            .iter()
            .find(|m| tail.starts_with(**m))
            .and_then(|_| tail.find('}'));
        match macro_end {
            Some(end) => {
                out.push_str(&rest[..at]);
                rest = &rest[at + end + 1..];
            }
            None => {
                out.push_str(&rest[..=at]);
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `[text|url]`, `[url]`, `[~user]` and `[~accountid:…]`.
fn links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let Some(len) = rest[start + 1..].find(']') else { break };
        let inner = &rest[start + 1..start + 1 + len];
        out.push_str(&rest[..start]);
        let parts: Vec<&str> = inner.split('|').collect();
        let link = match parts.as_slice() {
            [user] if user.starts_with('~') => {
                let name = user.trim_start_matches('~');
                Some(format!("@{}", name.strip_prefix("accountid:").unwrap_or(name)))
            }
            [url] if is_url(url) => Some(format!("<{}>", url.trim())),
            [label, url, ..] if is_url(url) => Some(format!("[{}]({})", label.trim(), url.trim())),
            _ => None,
        };
        match link {
            Some(l) => out.push_str(&l),
            None => {
                out.push('[');
                out.push_str(inner);
                out.push(']');
            }
        }
        rest = &rest[start + 1 + len + 1..];
    }
    out.push_str(rest);
    out
}

fn is_url(s: &str) -> bool {
    let s = s.trim();
    ["http://", "https://", "mailto:", "ftp://"]
        .iter()
        .any(|p| s.starts_with(p))
}

const IMAGE_TYPES: [&str; 7] = [".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".bmp"];

/// `!picture.png!` and `!https://…/a.png|thumbnail!`: a web image shows,
/// an attachment (which needs signing in to Jira) is named.
fn images(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('!') {
        let after = &rest[start + 1..];
        let image = after.find('!').and_then(|len| {
            let inner = &after[..len];
            let target = inner.split('|').next().unwrap_or("").trim();
            let lower = target.to_ascii_lowercase();
            let fits = !target.is_empty()
                && !target.contains(char::is_whitespace)
                && (is_url(target) || IMAGE_TYPES.iter().any(|t| lower.ends_with(t)));
            fits.then(|| (len, target.to_owned()))
        });
        match image {
            Some((len, target)) => {
                out.push_str(&rest[..start]);
                if is_url(&target) {
                    out.push_str(&format!("![]({target})"));
                } else {
                    out.push_str(&format!("(attached image: {target})"));
                }
                rest = &after[len + 1..];
            }
            None => {
                out.push_str(&rest[..=start]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `*text*` (and the other one-character marks) when it opens after a space
/// or punctuation and closes before one, around text that doesn't start or
/// end with a space.
fn emphasis(text: &str, mark: char, md: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let edge = |c: Option<&char>| c.is_none_or(|c| c.is_whitespace() || (c.is_ascii_punctuation() && *c != mark));
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    // Markdown links and autolinks pass through untouched.
    let mut in_url = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '(' && i > 0 && chars[i - 1] == ']' || c == '<' {
            in_url = true;
        } else if (c == ')' || c == '>') && in_url {
            in_url = false;
        }
        let opens = !in_url
            && c == mark
            && edge(if i == 0 { None } else { chars.get(i - 1) })
            && chars.get(i + 1).is_some_and(|n| !n.is_whitespace() && *n != mark);
        if opens {
            let close = (i + 2..chars.len())
                .find(|&j| chars[j] == mark && !chars[j - 1].is_whitespace() && edge(chars.get(j + 1)));
            if let Some(j) = close {
                let inner: String = chars[i + 1..j].iter().collect();
                out.push_str(md);
                out.push_str(&inner);
                out.push_str(md);
                i = j + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::to_markdown;

    #[test]
    fn headings_emphasis_and_monospace() {
        assert_eq!(to_markdown("h2. Steps"), "## Steps");
        assert_eq!(
            to_markdown("It is *really* -gone- now, see {{config.yml}} and +this+."),
            "It is **really** ~~gone~~ now, see `config.yml` and this."
        );
        // Marks inside words and lone ones stay.
        assert_eq!(to_markdown("well-known a - b 2*3*4"), "well-known a - b 2*3*4");
        assert_eq!(to_markdown("{{*not bold*}}"), "`*not bold*`");
        assert_eq!(to_markdown("{color:red}Red{color} text"), "Red text");
        assert_eq!(to_markdown("one\\\\two"), "one  \ntwo");
    }

    #[test]
    fn lists_quotes_and_rules() {
        assert_eq!(
            to_markdown("* one\n** nested\n# first\n## sub\n- dash\n----\nbq. quoted"),
            "- one\n   - nested\n1. first\n   1. sub\n- dash\n---\n> quoted"
        );
        assert_eq!(
            to_markdown("{quote}\nSaid this\nand that\n{quote}\nafter"),
            "> Said this\n> and that\nafter"
        );
        assert_eq!(to_markdown("{quote}short{quote}"), "> short");
    }

    #[test]
    fn code_blocks_keep_their_text() {
        assert_eq!(
            to_markdown("Run:\n{code:bash}\necho *hi* {{x}}\n{code}\ndone"),
            "Run:\n```bash\necho *hi* {{x}}\n```\ndone"
        );
        assert_eq!(
            to_markdown("{code:title=A.java|borderStyle=solid}\nint a;\n{code}"),
            "```\nint a;\n```"
        );
        assert_eq!(
            to_markdown("{noformat}\nraw *text*\n{noformat}"),
            "```\nraw *text*\n```"
        );
        assert_eq!(to_markdown("{code}x = 1{code}"), "```\nx = 1\n```");
        // Never closed: closed at the end.
        assert_eq!(to_markdown("{code}\nx"), "```\nx\n```");
    }

    #[test]
    fn links_mentions_and_images() {
        assert_eq!(
            to_markdown("See [the docs|https://acme.test/docs] or [https://acme.test]."),
            "See [the docs](https://acme.test/docs) or <https://acme.test>."
        );
        assert_eq!(
            to_markdown("Thanks [~ann] and [~accountid:5b10a2]"),
            "Thanks @ann and @5b10a2"
        );
        assert_eq!(to_markdown("[not a link]"), "[not a link]");
        assert_eq!(
            to_markdown("!screen.png|thumbnail! and !https://acme.test/a.png!"),
            "(attached image: screen.png) and ![](https://acme.test/a.png)"
        );
        assert_eq!(to_markdown("Wow! Really!"), "Wow! Really!");
        // A link's address keeps its marks.
        assert_eq!(
            to_markdown("[a|https://acme.test/x-y-z+q]"),
            "[a](https://acme.test/x-y-z+q)"
        );
    }

    #[test]
    fn tables() {
        assert_eq!(
            to_markdown("||Name||Link||\n|Ann|[site|https://a.test]|\n|*Bob*|x|\nafter"),
            "| Name | Link |\n| --- | --- |\n| Ann | [site](https://a.test) |\n| **Bob** | x |\n\nafter"
        );
    }

    #[test]
    fn panels_drop_their_tags() {
        assert_eq!(to_markdown("{panel:title=Note}\nInside\n{panel}"), "Inside");
    }

    #[test]
    fn plain_text_stays() {
        let text = "Steps to reproduce:\n\n1. Open the app\n2. Click save";
        assert_eq!(to_markdown(text), text);
    }
}
