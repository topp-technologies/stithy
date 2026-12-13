//! Whether a shell command only reads, for agents that may not change files.
//!
//! The same rules as `isReadOnlyCommand` in Stithy's pi extension: each part
//! of the command starts with an allowlisted command, and nothing writes
//! through a redirect or a flag. It errs on the side of no; a blocked command
//! only means the agent tries another way.

/// Commands that only read, as the first word of each part of a shell command.
const READ_ONLY_COMMANDS: &[&str] = &[
    "cat", "head", "tail", "less", "more", "grep", "rg", "ag", "find", "fd", "ls", "tree", "pwd", "echo", "printf",
    "wc", "sort", "uniq", "cut", "tr", "diff", "cmp", "file", "stat", "du", "df", "which", "whereis", "type",
    "realpath", "dirname", "basename", "uname", "whoami", "id", "date", "printenv", "jq", "sed", "nl", "column", "bat",
    "eza", "true", "false", "test", "[", "cd",
];

const READ_ONLY_GIT: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "branch",
    "blame",
    "grep",
    "ls-files",
    "ls-tree",
    "rev-parse",
    "describe",
    "shortlog",
    "reflog",
    "remote",
    "tag",
    "cat-file",
    "merge-base",
];

/// Git flags that turn a reading subcommand into a writing one (`branch -D`, `tag -a`, ...).
const GIT_WRITE_FLAGS: &[&str] = &[
    "-d",
    "-D",
    "--delete",
    "-m",
    "-M",
    "--move",
    "-a",
    "--add",
    "--set-url",
    "--output",
];

pub fn is_read_only_command(command: &str) -> bool {
    if ["`", "$(", "<(", ">("].iter().any(|s| command.contains(s)) {
        return false;
    }
    if !redirects_only_to_streams(command) {
        return false;
    }
    command
        .replace("&&", "\n")
        .replace("||", "\n")
        .split([';', '|', '\n'])
        .map(|part| part.split_whitespace().collect::<Vec<_>>())
        .filter(|words| !words.is_empty())
        .all(|words| part_reads(words[0], &words[1..]))
}

/// Output may only go to /dev/null or another stream (`2>/dev/null`, `2>&1`).
fn redirects_only_to_streams(command: &str) -> bool {
    let bytes = command.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'>' {
            i += 1;
            continue;
        }
        let run = bytes[i..].iter().take_while(|&&b| b == b'>').count();
        let rest = &command[i + run..];
        let to_null = run <= 2 && rest.trim_start().starts_with("/dev/null");
        let to_stream = run == 1
            && rest.as_bytes().first() == Some(&b'&')
            && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
        if !to_null && !to_stream {
            return false;
        }
        i += run;
    }
    true
}

fn part_reads(cmd: &str, args: &[&str]) -> bool {
    if cmd == "git" {
        let Some(sub) = args.iter().find(|a| !a.starts_with('-')) else {
            return false;
        };
        return READ_ONLY_GIT.contains(sub) && !args.iter().any(|a| GIT_WRITE_FLAGS.iter().any(|f| a.starts_with(f)));
    }
    if !READ_ONLY_COMMANDS.contains(&cmd) {
        return false;
    }
    match cmd {
        // Printing lines only ("sed -n '1,80p' file"); other scripts can write files.
        "sed" => args.first() == Some(&"-n") && args.get(1).is_some_and(|s| prints_lines(s)),
        "sort" => !args.iter().any(|a| a.starts_with("-o") || a.starts_with("--output")),
        "find" | "fd" => !args.iter().any(|a| {
            ["-delete", "-exec", "-execdir", "-ok", "-fprint", "--exec"]
                .iter()
                .any(|f| a.starts_with(f))
        }),
        _ => true,
    }
}

/// A sed script like `'1,80p'` or `$p`: line addresses, then `p`.
fn prints_lines(script: &str) -> bool {
    let s = script.trim_matches(|c| c == '\'' || c == '"');
    s.strip_suffix('p')
        .is_some_and(|addr| addr.chars().all(|c| c.is_ascii_digit() || "$,/ ".contains(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_commands_pass() {
        for cmd in [
            "cat src/main.rs",
            "grep -rn foo src | head -20",
            "git diff --stat main...HEAD",
            "git log --oneline -5 && git status",
            "sed -n '1,80p' file.rs",
            "find . -name '*.rs' 2>/dev/null",
            "ls -la >/dev/null 2>&1",
            "cd web && ls",
            "git branch --show-current",
        ] {
            assert!(is_read_only_command(cmd), "{cmd}");
        }
    }

    #[test]
    fn writing_commands_fail() {
        for cmd in [
            "rm -rf target",
            "touch made.txt",
            "echo hi > out.txt",
            "echo hi >> out.txt",
            "cat a | tee b",
            "sed -i s/a/b/ file",
            "sed -n 'w out' file",
            "sort -o out.txt in.txt",
            "find . -delete",
            "find . -exec rm {} ;",
            "git commit -m x",
            "git branch -D old",
            "git push",
            "git",
            "ls $(pwd)",
            "ls `pwd`",
            "python3 -c 'print(1)'",
            "cargo build",
        ] {
            assert!(!is_read_only_command(cmd), "{cmd}");
        }
    }
}
