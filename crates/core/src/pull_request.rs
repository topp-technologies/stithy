//! Pull requests a task opens on its forge, and what reviewers say on them:
//! Stithy keeps each comment once, an agent assesses the new ones, the user
//! decides what to change and what to reply, and the replies are posted
//! after the next push.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ExternalLink, PrCommentId, TaskId};

/// A reviewer's verdict on the whole pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReviewVerdict {
    Approved,
    ChangesRequested,
}

impl ReviewVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::ChangesRequested => "changes_requested",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "approved" => Some(Self::Approved),
            "changes_requested" => Some(Self::ChangesRequested),
            _ => None,
        }
    }
}

/// Something said on a pull request, as the forge reports it: a line comment,
/// a conversation comment or a review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeComment {
    /// Unique within the pull request; the forge's kind of comment and its
    /// id, e.g. `review-comment:123` or `note:45`.
    pub external_id: String,
    /// What a reply attaches to: the thread (GitLab's discussion, the first
    /// comment of a GitHub line thread or a Bitbucket comment).
    pub thread: Option<String>,
    /// The comment this one answers.
    pub in_reply_to: Option<String>,
    pub author: String,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub url: Option<String>,
    pub verdict: Option<ReviewVerdict>,
    /// The forge marks its thread resolved.
    pub resolved: bool,
    pub created_at: i64,
}

/// A pull request as the watcher sees it: its state, head commit and everything said on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PullRequestActivity {
    pub link: ExternalLink,
    /// The head commit, to notice commits others pushed.
    pub head: Option<String>,
    pub comments: Vec<ForgeComment>,
    /// How the head commit's checks (CI) went; `None` when it has none.
    pub checks: Option<Checks>,
}

/// The checks (CI runs, commit statuses) on a commit, taken together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Checks {
    /// Some still run, and none failed yet.
    Pending,
    Passed,
    /// The ones that failed, by name, with a link each where the forge gives one.
    Failed(Vec<FailedCheck>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedCheck {
    pub name: String,
    pub url: Option<String>,
}

impl Checks {
    /// One outcome from each check's: any failure fails, anything still
    /// running keeps it pending, and nothing at all is no checks.
    pub fn combine(each: impl IntoIterator<Item = (String, Option<String>, CheckState)>) -> Option<Self> {
        let mut any = false;
        let mut pending = false;
        let mut failed = Vec::new();
        for (name, url, state) in each {
            any = true;
            match state {
                CheckState::Failed => failed.push(FailedCheck { name, url }),
                CheckState::Pending => pending = true,
                CheckState::Passed => {}
            }
        }
        if !failed.is_empty() {
            Some(Self::Failed(failed))
        } else if pending {
            Some(Self::Pending)
        } else {
            any.then_some(Self::Passed)
        }
    }

    /// The CI badge of a pull request link: `success`, `failure` or `pending`.
    pub fn badge(&self) -> String {
        match self {
            Self::Pending => "pending",
            Self::Passed => "success",
            Self::Failed(_) => "failure",
        }
        .into()
    }

    /// `failed`, `passed` or `pending`, as stored.
    pub fn outcome(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Passed => "passed",
            Self::Failed(_) => "failed",
        }
    }

    /// What a chain the outcome starts gets as its input.
    pub fn describe(&self) -> String {
        match self {
            Self::Pending => "The checks are still running.".into(),
            Self::Passed => "All checks passed.".into(),
            Self::Failed(failed) => {
                let mut text = String::from("These checks failed:");
                for f in failed {
                    text.push_str("\n- ");
                    text.push_str(&f.name);
                    if let Some(url) = &f.url {
                        text.push_str(&format!(" ({url})"));
                    }
                }
                text
            }
        }
    }
}

/// One check's state, as the forges' many words for it come down to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckState {
    Pending,
    Passed,
    Failed,
}

/// A pull request to open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPullRequest {
    pub branch: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

/// The comment a reply answers.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ReplyTo<'a> {
    pub external_id: &'a str,
    pub thread: Option<&'a str>,
    pub author: &'a str,
    pub body: &'a str,
}

/// [`ReplyTo`] as a tracker plugin gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedReplyTo {
    pub external_id: String,
    pub thread: Option<String>,
    pub author: String,
    pub body: String,
}

impl OwnedReplyTo {
    pub fn borrow(&self) -> ReplyTo<'_> {
        ReplyTo {
            external_id: &self.external_id,
            thread: self.thread.as_deref(),
            author: &self.author,
            body: &self.body,
        }
    }
}

/// What happens with a comment: the agent recommends it, the user decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CommentAction {
    /// Change the code (and reply once it's pushed).
    Change,
    /// Only reply.
    Reply,
    /// Nothing to do.
    Skip,
}

impl CommentAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Change => "change",
            Self::Reply => "reply",
            Self::Skip => "skip",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "change" => Some(Self::Change),
            "reply" => Some(Self::Reply),
            "skip" => Some(Self::Skip),
            _ => None,
        }
    }
}

/// A comment on one of a task's pull requests, as Stithy keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PrComment {
    pub id: PrCommentId,
    pub task_id: TaskId,
    /// The pull request's link id, e.g. `acme/app#12`.
    pub pull_request: String,
    pub external_id: String,
    pub thread: Option<String>,
    pub in_reply_to: Option<String>,
    pub author: String,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub url: Option<String>,
    pub verdict: Option<ReviewVerdict>,
    pub resolved: bool,
    /// Stithy posted it (a reply): it never asks for anything.
    pub ours: bool,
    /// When it was written, on the forge.
    pub created_at: i64,
    /// When Stithy first saw it.
    pub seen_at: i64,
    /// The triage agent's reading of it.
    pub assessment: Option<String>,
    pub recommendation: Option<CommentAction>,
    /// What the user decided.
    pub action: Option<CommentAction>,
    /// The reply to post (drafted by the agent, edited by the user); for a
    /// change, posted after the push that makes it.
    pub reply: Option<String>,
    /// Handed to the builder.
    pub sent_at: Option<i64>,
    pub replied_at: Option<i64>,
    /// Dealt with: replied to, or skipped.
    pub done_at: Option<i64>,
    /// Handed to a "Pull request activity" trigger as new.
    pub notified_at: Option<i64>,
}

impl PrComment {
    /// Still to be dealt with.
    pub fn is_open(&self) -> bool {
        !self.ours && self.done_at.is_none()
    }

    /// Open, and nobody has looked at it yet: no assessment, no decision.
    pub fn is_new(&self) -> bool {
        self.is_open() && self.assessment.is_none() && self.action.is_none()
    }
}

/// What happened on a task's pull request, for the "Pull request activity" trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PrEvent {
    /// New comments or a review asking for changes.
    Comments,
    Approved,
    Merged,
    Closed,
    /// Someone else pushed commits to the branch.
    Commits,
    /// A check (CI) on its newest commit failed.
    ChecksFailed,
    /// All checks on its newest commit passed.
    ChecksPassed,
}

impl PrEvent {
    pub const ALL: [Self; 7] = [
        Self::Comments,
        Self::Approved,
        Self::Merged,
        Self::Closed,
        Self::Commits,
        Self::ChecksFailed,
        Self::ChecksPassed,
    ];

    pub fn describe(self) -> &'static str {
        match self {
            Self::Comments => "new comments",
            Self::Approved => "approved",
            Self::Merged => "merged",
            Self::Closed => "closed",
            Self::Commits => "new commits",
            Self::ChecksFailed => "checks failed",
            Self::ChecksPassed => "checks passed",
        }
    }
}

/// The number of a pull request from its link id: `acme/app#12` → 12, `grp/app!7` → 7.
pub fn pull_request_number(external_id: &str) -> Option<(&str, u64)> {
    let (repo, n) = external_id.rsplit_once(['#', '!'])?;
    Some((repo, n.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_combine_into_one_outcome() {
        let c = |name: &str, state| (name.to_owned(), None, state);
        assert_eq!(Checks::combine([]), None);
        assert_eq!(
            Checks::combine([c("build", CheckState::Passed), c("lint", CheckState::Passed)]),
            Some(Checks::Passed)
        );
        assert_eq!(
            Checks::combine([c("build", CheckState::Passed), c("e2e", CheckState::Pending)]),
            Some(Checks::Pending)
        );
        let failed = Checks::combine([
            c("e2e", CheckState::Pending),
            ("lint".into(), Some("https://ci/1".into()), CheckState::Failed),
        ])
        .unwrap();
        assert_eq!(failed.outcome(), "failed");
        assert_eq!(failed.describe(), "These checks failed:\n- lint (https://ci/1)");
    }

    #[test]
    fn numbers() {
        assert_eq!(pull_request_number("acme/app#12"), Some(("acme/app", 12)));
        assert_eq!(pull_request_number("grp/sub/app!7"), Some(("grp/sub/app", 7)));
        assert_eq!(pull_request_number("acme/app"), None);
    }
}
