//! How the demo agent draws its terminal: colours, boxes, diffs, and lines
//! that fit the window instead of wrapping mid-word. Only what it shows; the
//! transcript gets the plain text.

use std::process::{Command, Stdio};

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
/// Stithy's ember.
pub const EMBER: &str = "\x1b[38;2;255;122;47m";
const TEXT: &str = "\x1b[38;2;236;230;220m";
const DIM: &str = "\x1b[38;2;150;142;132m";
const FAINT: &str = "\x1b[38;2;102;96;88m";
const GREEN: &str = "\x1b[38;2;130;204;120m";
const RED: &str = "\x1b[38;2;236;112;100m";
const ADDED: &str = "\x1b[48;2;26;52;30m";
const REMOVED: &str = "\x1b[48;2;64;28;26m";
const CODE: &str = "\x1b[38;2;255;170;120m";
/// Code as read: keywords, strings and comments, in an editor's colours.
const KEYWORD: &str = "\x1b[38;2;190;150;240m";
const STRING: &str = "\x1b[38;2;168;204;120m";
const NUMBER: &str = "\x1b[38;2;240;180;100m";
const COMMENT: &str = "\x1b[3;38;2;120;112;102m";

/// The most a rule takes. The agent draws once, at the window's width then; a
/// phone that attaches later narrows the window to about 45 columns, and a
/// wider rule would wrap.
const BOX: usize = 40;

/// The terminal's width in columns.
pub fn width() -> usize {
    if cfg!(test) {
        return 100;
    }
    Command::new("stty")
        .arg("size")
        .stdin(Stdio::inherit())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .split_whitespace()
                .nth(1)?
                .parse()
                .ok()
        })
        .filter(|&w| w >= 20)
        .unwrap_or(100)
}

/// `text` cut to `max` characters, with an ellipsis when it was longer.
pub fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

/// Words wrapped to lines of at most `max` characters.
fn wrap(text: &str, max: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > max {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    lines
}

/// `code` spans in the agent's colour for code, without the backticks.
fn spans(line: &str, base: &str) -> String {
    let mut out = String::new();
    for (i, part) in line.split('`').enumerate() {
        if i % 2 == 1 {
            out.push_str(&format!("{CODE}{part}{base}"));
        } else {
            out.push_str(part);
        }
    }
    out
}

/// The lines at the start: who this is and where it works. No box: side lines
/// drawn with the font show gaps between rows (the DOM renderer, on phones),
/// and current Claude Code draws none either.
pub fn header(cwd: &str) -> String {
    let cols = width();
    let room = cols.saturating_sub(4);
    [
        format!("{EMBER}{BOLD}◆{RESET} {BOLD}{TEXT}Stithy demo agent{RESET}"),
        format!(
            "  {DIM}{}{RESET}",
            fit(
                "Scripted for the tutorial's tasks: no model, no account, no tokens.",
                room
            )
        ),
        format!("  {FAINT}{}{RESET}", fit(&format!("cwd: {cwd}"), room)),
    ]
    .join("\n")
}

/// What the user asked: the first line, and how much more there is.
pub fn prompt(text: &str) -> String {
    format!("{EMBER}❯{RESET} {}", shortened(text))
}

/// A prompt on one line: its first line, and how many more there are.
fn shortened(text: &str) -> String {
    let cols = width();
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let first = lines.next().unwrap_or_default().trim();
    let more = lines.count();
    let more = if more > 0 {
        format!(" (+{more} lines)")
    } else {
        String::new()
    };
    let room = cols.saturating_sub(4 + more.chars().count());
    format!("{TEXT}{}{FAINT}{more}{RESET}", fit(first, room))
}

/// The input line while the user types; a pasted prompt of several lines
/// shows as one.
pub fn input(line: &str) -> String {
    let shown = if line.contains('\n') {
        shortened(line)
    } else {
        line.to_owned()
    };
    format!("\r\x1b[K{EMBER}❯{RESET} {shown}")
}

/// What the agent says, wrapped below its marker.
pub fn say(text: &str) -> String {
    let cols = width();
    wrap(text, cols.saturating_sub(3).max(20))
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let mark = if i == 0 {
                format!("{TEXT}●{RESET} ")
            } else {
                "  ".into()
            };
            format!("{mark}{TEXT}{}{RESET}", spans(line, TEXT))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A tool call: `Name(argument)`, the name in bold.
pub fn tool(label: &str) -> String {
    let cols = width();
    let label = fit(label, cols.saturating_sub(3));
    let (name, rest) = label.split_at(label.find('(').unwrap_or(label.len()));
    format!("{GREEN}●{RESET} {BOLD}{TEXT}{name}{RESET}{DIM}{rest}{RESET}")
}

/// Lines below a tool call, hung from its marker.
fn hang(lines: &[String]) -> String {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let hook = if i == 0 {
                format!("  {FAINT}└{RESET} ")
            } else {
                "    ".into()
            };
            format!("{hook}{line}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A tool's result as text: its first lines, red when it failed.
pub fn result(text: &str, failed: bool) -> String {
    let cols = width();
    let colour = if failed { RED } else { DIM };
    let all: Vec<&str> = text.lines().collect();
    let mut lines: Vec<String> = all
        .iter()
        .take(4)
        .map(|l| format!("{colour}{}{RESET}", fit(l, cols.saturating_sub(5))))
        .collect();
    if all.len() > 4 {
        lines.push(format!("{FAINT}… {} more lines{RESET}", all.len() - 4));
    }
    if lines.is_empty() {
        lines.push(format!("{DIM}(no output){RESET}"));
    }
    hang(&lines)
}

/// A file's first lines as read: line numbers, then the code, cut to the window.
pub fn read(text: &str) -> String {
    let cols = width();
    let all: Vec<&str> = text.lines().collect();
    let mut lines: Vec<String> = all
        .iter()
        .take(6)
        .enumerate()
        .map(|(i, l)| {
            format!(
                "{FAINT}{:>3}{RESET}  {}{RESET}",
                i + 1,
                highlight(&fit(l, cols.saturating_sub(10)))
            )
        })
        .collect();
    if all.len() > 6 {
        lines.push(format!("{FAINT}… {} more lines{RESET}", all.len() - 6));
    }
    hang(&lines)
}

/// A line of code in colour: keywords, strings, numbers and `//` comments.
/// Enough for the example's JavaScript, HTML and CSS; not a parser.
fn highlight(line: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "export",
        "import",
        "from",
        "function",
        "const",
        "let",
        "var",
        "return",
        "if",
        "else",
        "for",
        "of",
        "in",
        "new",
        "class",
        "test",
        "true",
        "false",
        "null",
        "undefined",
    ];
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            let rest: String = chars[i..].iter().collect();
            out.push_str(&format!("{COMMENT}{rest}{RESET}"));
            break;
        }
        if c == '"' || c == '\'' || c == '`' {
            let end = chars[i + 1..]
                .iter()
                .position(|&d| d == c)
                .map_or(chars.len(), |p| i + 2 + p);
            let text: String = chars[i..end].iter().collect();
            out.push_str(&format!("{STRING}{text}{RESET}"));
            i = end;
            continue;
        }
        if c.is_ascii_digit() {
            let end = chars[i..]
                .iter()
                .position(|d| !d.is_ascii_alphanumeric() && *d != '.')
                .map_or(chars.len(), |p| i + p);
            let text: String = chars[i..end].iter().collect();
            out.push_str(&format!("{NUMBER}{text}{RESET}"));
            i = end;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let end = chars[i..]
                .iter()
                .position(|d| !d.is_alphanumeric() && *d != '_')
                .map_or(chars.len(), |p| i + p);
            let word: String = chars[i..end].iter().collect();
            if KEYWORDS.contains(&word.as_str()) {
                out.push_str(&format!("{KEYWORD}{word}{RESET}"));
            } else {
                out.push_str(&format!("{TEXT}{word}"));
            }
            i = end;
            continue;
        }
        out.push_str(&format!("{TEXT}{c}"));
        i += 1;
    }
    out
}

/// An edit as a diff: the lines it removes and adds, numbered as in the file
/// (`at`, the first changed line's number), on red and green.
pub fn diff(file: &str, at: usize, old: &str, new: &str) -> String {
    let cols = width();
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    // Only the lines that differ.
    let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let same_end = old[same_start..]
        .iter()
        .rev()
        .zip(new[same_start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[same_start..old.len() - same_end];
    let added = &new[same_start..new.len() - same_end];
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let summary = match (removed.len(), added.len()) {
        (0, a) => count(a, "line added"),
        (r, 0) => count(r, "line removed"),
        (r, a) => format!("{}, {}", count(a, "line added"), count(r, "line removed")),
    };
    let room = cols.saturating_sub(13);
    // Coloured as far as the text goes: padding to the width would wrap
    // into blocks of colour once the window is narrower than when drawn.
    let row = |n: usize, sign: char, line: &str, bg: &str, fg: &str| {
        let text = fit(&format!("{sign} {line}"), room);
        format!("{FAINT}{n:>4}{RESET} {bg}{fg}{text}{RESET}")
    };
    let first = at + same_start;
    let mut lines = vec![format!("{DIM}Updated {TEXT}{file}{DIM}: {summary}{RESET}")];
    let shown = 8;
    for (i, line) in removed.iter().take(shown).enumerate() {
        lines.push(row(first + i, '-', line, REMOVED, RED));
    }
    for (i, line) in added.iter().take(shown).enumerate() {
        lines.push(row(first + i, '+', line, ADDED, GREEN));
    }
    let hidden = removed.len().saturating_sub(shown) + added.len().saturating_sub(shown);
    if hidden > 0 {
        lines.push(format!("{FAINT}     … {hidden} more lines{RESET}"));
    }
    hang(&lines)
}

/// The question before a command runs: a rule above it, as Claude Code draws
/// it, rather than a box whose side lines showed gaps and a ragged edge.
pub fn permission(command: &str, description: &str) -> String {
    let cols = width();
    let room = cols.saturating_sub(4);
    [
        format!("{EMBER}{}{RESET}", "─".repeat(cols.saturating_sub(1).min(BOX))),
        format!(" {EMBER}{BOLD}Bash command{RESET}"),
        String::new(),
        format!("   {CODE}{}{RESET}", fit(command, room)),
        format!("   {DIM}{}{RESET}", fit(description, room)),
        String::new(),
        format!(" {TEXT}Do you want to proceed?{RESET}"),
        format!(" {EMBER}❯ 1. Yes{RESET}"),
        format!("   {DIM}2. No (esc){RESET}"),
    ]
    .join("\n")
}

/// The line below the conversation that names the mode; it must keep its
/// text, which the daemon reads off the screen.
pub fn footer(text: &str) -> String {
    let colour = if text.contains("plan mode") {
        "\x1b[38;2;120;190;200m"
    } else if text.starts_with('⏵') {
        "\x1b[38;2;190;150;240m"
    } else {
        FAINT
    };
    format!("{colour}{text}{RESET}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the terminal shows, without the colours.
    fn plain(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn a_diff_shows_only_the_lines_that_change() {
        let shown = plain(&diff(
            "todo.js",
            10,
            "export function remaining(items) {\n  return items.length;\n}",
            "export function remaining(items) {\n  return items.filter((item) => !item.done).length;\n}",
        ));
        let lines: Vec<&str> = shown.lines().map(str::trim_end).collect();
        assert_eq!(lines[0], "  └ Updated todo.js: 1 line added, 1 line removed");
        assert_eq!(lines[1], "      11 -   return items.length;");
        assert_eq!(plain(&input("one\ntwo\nthree")), "\r❯ one (+2 lines)");
        assert_eq!(
            lines[2],
            "      11 +   return items.filter((item) => !item.done).length;"
        );
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn long_lines_are_cut_and_text_is_wrapped() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 4), "abc");
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(plain(&say("Run `node --test` now")), "● Run node --test now");
    }

    #[test]
    fn the_mode_line_keeps_its_text() {
        assert_eq!(
            plain(&footer("⏸ plan mode on (shift+tab to cycle)")),
            "⏸ plan mode on (shift+tab to cycle)"
        );
    }

    #[test]
    fn the_permission_question_has_a_rule_and_no_side_lines() {
        let shown = plain(&permission("node --test", "Run the tests"));
        let lines: Vec<&str> = shown.lines().collect();
        assert!(lines[0].chars().all(|c| c == '─'), "{shown}");
        assert!(!shown.contains('│'), "{shown}");
        assert!(
            shown.contains("   node --test") && shown.contains(" ❯ 1. Yes"),
            "{shown}"
        );
    }

    #[test]
    fn code_keeps_its_text_when_coloured() {
        let line = r#"export const n = 42; // "the" answer, 'quoted'"#;
        assert_eq!(plain(&highlight(line)), line);
        assert!(highlight(line).contains(&format!("{KEYWORD}export")));
        assert!(highlight(line).contains(&format!("{COMMENT}// ")));
        assert_eq!(plain(&highlight("a = \"open")), "a = \"open");
    }
}
