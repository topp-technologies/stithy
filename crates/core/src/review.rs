use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ProjectId, ReviewCommentId, ReviewReplyId, RoundId, SessionId, UserId, WorktreeId};

/// Which side of a diff a comment is on: the line as it was, or as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum DiffSide {
    Old,
    New,
}

impl DiffSide {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "old" => Some(Self::Old),
            "new" => Some(Self::New),
            _ => None,
        }
    }
}

/// A review comment on a line of a worktree's diff. Drafts until sent to an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReviewComment {
    pub id: ReviewCommentId,
    pub project_id: ProjectId,
    pub worktree_id: WorktreeId,
    pub path: String,
    pub side: DiffSide,
    pub line: i64,
    /// The last line when the comment covers a range (`line..=end_line`).
    pub end_line: Option<i64>,
    /// The commented lines' text when the comment was written.
    pub line_text: String,
    pub body: String,
    pub author_id: UserId,
    pub created_at: i64,
    pub sent_at: Option<i64>,
    pub sent_to: Option<SessionId>,
    /// The worktree's commit when the comment was written.
    pub commit: Option<String>,
    /// Since when the commented lines are no longer in the file: the code
    /// changed (for a sent comment, probably because it was addressed).
    pub code_changed_at: Option<i64>,
    /// The agent that wrote it (a reviewer); otherwise the user did.
    pub author_session_id: Option<SessionId>,
    /// The review round it belongs to.
    pub round_id: Option<RoundId>,
    /// When the thread was resolved; None while it is open.
    pub resolved_at: Option<i64>,
    /// Who resolved it: a person, or the reviewer agent that wrote it.
    pub resolved_by_user: Option<UserId>,
    pub resolved_by_session: Option<SessionId>,
    /// The thread: replies by people and agents, oldest first.
    pub replies: Vec<ReviewReply>,
}

impl ReviewComment {
    pub fn is_open(&self) -> bool {
        self.resolved_at.is_none()
    }

    /// A person's comment not sent yet: only they see it, as on a forge.
    pub fn is_draft(&self) -> bool {
        self.sent_at.is_none() && self.author_session_id.is_none()
    }

    /// What the newest agent reply that says so did with it.
    pub fn answer(&self) -> Option<ReplyKind> {
        self.replies.iter().rev().find_map(|r| r.kind)
    }
}

/// What an agent that worked on a review comment did with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReplyKind {
    /// Changed the code as asked.
    Fixed,
    /// Left it as it is, for a reason the reply gives.
    WontFix,
    /// Asks back before doing anything.
    Question,
}

impl ReplyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::WontFix => "wont_fix",
            Self::Question => "question",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "fixed" => Some(Self::Fixed),
            "wont_fix" => Some(Self::WontFix),
            "question" => Some(Self::Question),
            _ => None,
        }
    }

    /// For people: "Fixed", "Won't fix", "Question".
    pub fn label(self) -> &'static str {
        match self {
            Self::Fixed => "Fixed",
            Self::WontFix => "Won't fix",
            Self::Question => "Question",
        }
    }
}

/// A reply on a review comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReviewReply {
    pub id: ReviewReplyId,
    pub comment_id: ReviewCommentId,
    pub body: String,
    /// Set by an agent that worked on the comment.
    pub kind: Option<ReplyKind>,
    pub author_id: UserId,
    /// The agent that wrote it; otherwise the person did.
    pub author_session_id: Option<SessionId>,
    pub created_at: i64,
}

/// Where a comment's lines are in the file as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// Where they were.
    Same,
    /// Elsewhere: lines were added or removed above them.
    Moved { line: i64, end_line: Option<i64> },
    /// Not in the file any more: they were changed or removed.
    Gone,
}

/// Finds a comment's lines (`text`, once at `line..=end_line`) in `lines`.
/// Leading and trailing whitespace doesn't count, so reindenting keeps a
/// comment. Of several copies the nearest wins. A comment on blank lines only
/// can't be told apart from other blank lines and stays where it is.
pub fn anchor(lines: &[&str], line: i64, end_line: Option<i64>, text: &str) -> Anchor {
    let want: Vec<&str> = text.lines().map(str::trim).collect();
    if want.iter().all(|l| l.is_empty()) {
        return Anchor::Same;
    }
    let len = want.len();
    let at = |start: usize| {
        lines
            .get(start..start + len)
            .is_some_and(|got| got.iter().map(|l| l.trim()).eq(want.iter().copied()))
    };
    let start = usize::try_from(line - 1).unwrap_or(0);
    if at(start) {
        return Anchor::Same;
    }
    let nearest = (0..lines.len().saturating_sub(len - 1))
        .filter(|&i| at(i))
        .min_by_key(|&i| i.abs_diff(start));
    match nearest {
        Some(i) => Anchor::Moved {
            line: i as i64 + 1,
            end_line: end_line.map(|_| (i + len) as i64),
        },
        None => Anchor::Gone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "fn a() {\n    one();\n}\n\nfn b() {\n    one();\n    two();\n}\n";

    fn lines(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    #[test]
    fn comments_follow_their_lines() {
        let file = lines(FILE);
        // In place.
        assert_eq!(anchor(&file, 7, None, "    two();"), Anchor::Same);
        // Lines added above move it.
        let shifted = format!("// header\n// more\n{FILE}");
        assert_eq!(
            anchor(&lines(&shifted), 7, None, "    two();"),
            Anchor::Moved {
                line: 9,
                end_line: None
            }
        );
        // Reindented still counts as the same line.
        let reindented = FILE.replace("    two();", "\ttwo();");
        assert_eq!(anchor(&lines(&reindented), 7, None, "    two();"), Anchor::Same);
        // Edited or removed: gone.
        assert_eq!(
            anchor(&lines(&FILE.replace("two()", "three()")), 7, None, "    two();"),
            Anchor::Gone
        );
        // Of two copies, the nearer one.
        assert_eq!(
            anchor(&file, 3, None, "    one();"),
            Anchor::Moved {
                line: 2,
                end_line: None
            }
        );
        assert_eq!(
            anchor(&file, 5, None, "    one();"),
            Anchor::Moved {
                line: 6,
                end_line: None
            }
        );
        // Ranges move as a whole.
        assert_eq!(
            anchor(&lines(&shifted), 5, Some(8), "fn b() {\n    one();\n    two();\n}"),
            Anchor::Moved {
                line: 7,
                end_line: Some(10)
            }
        );
        // Blank lines can't be followed.
        assert_eq!(anchor(&file, 4, None, ""), Anchor::Same);
        // Past the end of a shorter file.
        assert_eq!(anchor(&lines("x"), 40, None, "y"), Anchor::Gone);
    }
}
