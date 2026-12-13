use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{DocumentId, ProjectId, SessionId, TaskEventId, TaskId, TaskLink, UserId, WorkflowId, WorktreeId};

/// The unit of work everything revolves around: sessions, documents (like the
/// plan) and the activity log hang off a task, and the project's workflow
/// moves it between states.
#[derive(Debug, Clone, Serialize, TS)]
pub struct Task {
    pub id: TaskId,
    pub project_id: ProjectId,
    /// Per-project number, shown as `#12`.
    pub number: i64,
    pub title: String,
    /// Markdown.
    pub description: String,
    /// Free-form tags; `scope::value` labels are shown as two-part badges.
    pub labels: Vec<String>,
    /// Its workflow; none: the project's default one.
    pub workflow_id: Option<WorkflowId>,
    /// The person it's assigned to, who is told about what waits on it.
    pub assignee_id: Option<UserId>,
    /// The task it was split off, if it is a sub-task.
    pub parent_id: Option<TaskId>,
    /// A state id of its workflow.
    pub state: String,
    /// When the task entered `state`.
    pub state_entered_at: i64,
    /// Its stage within `state`, if the state has stages.
    pub stage: Option<String>,
    /// Sort key within its column.
    pub position: f64,
    pub worktree_id: Option<WorktreeId>,
    /// The branch the task's work happens on; set when it gets a worktree,
    /// or chosen up front for the worktree created when work starts.
    pub branch: Option<String>,
    /// Where the task came from: "manual", or the tracker it was imported
    /// from ("jira", "github", "gitlab").
    pub source: String,
    /// The tracker's key of an imported task, e.g. `ENG-926`.
    pub external_ref: Option<String>,
    /// Tickets and pull requests the task is linked to.
    pub links: Vec<TaskLink>,
    /// What one of the task's agents asks the user, until they answer.
    pub question: Option<TaskQuestion>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// What an agent asks the user about a task, until they answer: one to four
/// questions at once (like Claude Code's `AskUserQuestion`), each answered by
/// its options or in the user's own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TaskQuestion {
    pub questions: Vec<Question>,
    /// The session that asked; the answer goes to it.
    #[serde(default)]
    pub session_id: Option<SessionId>,
}

/// One question: a line, optionally a short header and a description, and up
/// to four options (one maybe recommended); the user can always answer in
/// their own words instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Question {
    pub question: String,
    /// A short label for it, e.g. "Auth method".
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    /// Index of the option the agent recommends.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub recommended: Option<usize>,
    /// The user may pick several options.
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// The most questions asked at once.
pub const MAX_QUESTIONS: usize = 4;
/// The most options a question offers (besides the user's own words).
pub const MAX_QUESTION_OPTIONS: usize = 4;

impl TaskQuestion {
    pub fn new(questions: Vec<Question>) -> Self {
        Self {
            questions,
            session_id: None,
        }
    }

    /// The first question's line, to name the set by.
    pub fn title(&self) -> &str {
        self.questions.first().map_or("", |q| q.question.as_str())
    }

    /// Trims it and checks it: one to four distinct questions, each one line
    /// with at most four distinct options.
    pub fn checked(mut self) -> Result<Self, String> {
        if self.questions.is_empty() {
            return Err("ask at least one question".into());
        }
        if self.questions.len() > MAX_QUESTIONS {
            return Err(format!("at most {MAX_QUESTIONS} questions at once"));
        }
        self.questions = self
            .questions
            .into_iter()
            .map(Question::checked)
            .collect::<Result<_, _>>()?;
        let lines: std::collections::HashSet<_> = self.questions.iter().map(|q| q.question.to_lowercase()).collect();
        if lines.len() < self.questions.len() {
            return Err("two questions are the same".into());
        }
        Ok(self)
    }
}

impl Question {
    pub fn checked(mut self) -> Result<Self, String> {
        let clean = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        self.question = self.question.trim().to_owned();
        self.header = clean(self.header);
        self.description = clean(self.description);
        if self.question.is_empty() {
            return Err("a question is empty".into());
        }
        if self.question.contains('\n') || self.question.chars().count() > 200 {
            return Err("a question is one line (up to 200 characters); put details in the description".into());
        }
        if self.header.as_ref().is_some_and(|h| h.chars().count() > 30) {
            return Err("a header is a few words".into());
        }
        if self.options.len() > MAX_QUESTION_OPTIONS {
            return Err(format!(
                "at most {MAX_QUESTION_OPTIONS} options; the user can always answer in their own words"
            ));
        }
        for o in &mut self.options {
            o.label = o.label.trim().to_owned();
            o.description = clean(o.description.take());
            if o.label.is_empty() {
                return Err("an option has no label".into());
            }
        }
        let labels: std::collections::HashSet<_> = self.options.iter().map(|o| o.label.to_lowercase()).collect();
        if labels.len() < self.options.len() {
            return Err("two options have the same label".into());
        }
        if self.recommended.is_some_and(|i| i >= self.options.len()) {
            return Err("the recommended option doesn't exist".into());
        }
        if self.multi_select && self.options.is_empty() {
            self.multi_select = false;
        }
        Ok(self)
    }

    /// Marks the option whose label ends in "(Recommended)" (how Claude Code
    /// marks its pick) as recommended, without the suffix.
    pub fn with_marked_recommendation(mut self) -> Self {
        for (i, o) in self.options.iter_mut().enumerate() {
            let label = o.label.trim_end();
            if let Some(at) = label.to_lowercase().rfind("(recommended)")
                && at + "(recommended)".len() == label.len()
            {
                o.label = label[..at].trim_end().to_owned();
                self.recommended.get_or_insert(i);
            }
        }
        self
    }
}

/// One version of a named task document, e.g. the plan.
#[derive(Debug, Clone, Serialize, TS)]
pub struct TaskDocument {
    pub id: DocumentId,
    pub task_id: TaskId,
    pub name: String,
    pub version: i64,
    pub content: String,
    /// "user:<name>" or "agent:#<session number>".
    pub author: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskEventKind {
    Created,
    Moved,
    Transition,
    ActionFailed,
    Document,
    SessionStarted,
    Note,
    Edited,
    /// The assistant asked the user something, or the user answered.
    Question,
    /// A state's gates refused a move, or an owner moved the task past them.
    Gate,
}

/// An entry in a task's activity log ("documentation of progress").
#[derive(Debug, Clone, Serialize, TS)]
pub struct TaskEvent {
    pub id: TaskEventId,
    pub task_id: TaskId,
    pub kind: TaskEventKind,
    pub message: String,
    pub actor: String,
    pub session_id: Option<SessionId>,
    pub created_at: i64,
}

impl TaskEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Moved => "moved",
            Self::Transition => "transition",
            Self::ActionFailed => "action_failed",
            Self::Document => "document",
            Self::SessionStarted => "session_started",
            Self::Note => "note",
            Self::Edited => "edited",
            Self::Question => "question",
            Self::Gate => "gate",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "created" => Self::Created,
            "moved" => Self::Moved,
            "transition" => Self::Transition,
            "action_failed" => Self::ActionFailed,
            "document" => Self::Document,
            "session_started" => Self::SessionStarted,
            "note" => Self::Note,
            "edited" => Self::Edited,
            "question" => Self::Question,
            "gate" => Self::Gate,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod question_tests {
    use super::*;

    fn q(options: &[&str], recommended: Option<usize>) -> Question {
        Question {
            question: " OAuth or passwords? ".into(),
            header: Some(" ".into()),
            description: Some("  ".into()),
            options: options
                .iter()
                .map(|l| QuestionOption {
                    label: (*l).into(),
                    description: None,
                })
                .collect(),
            recommended,
            multi_select: false,
        }
    }

    #[test]
    fn questions_are_one_line_with_up_to_four_options() {
        let ok = q(&["OAuth", "Passwords"], Some(1)).checked().unwrap();
        assert_eq!(ok.question, "OAuth or passwords?");
        assert_eq!((ok.header, ok.description), (None, None));
        assert!(q(&[], None).checked().is_ok());
        assert!(q(&["a", "b"], None).checked().is_ok());
        assert!(q(&["a", "b", "c", "d"], Some(0)).checked().is_ok());
        assert!(q(&["a", "b", "c", "d", "e"], Some(0)).checked().is_err());
        assert!(q(&["a", "b"], Some(2)).checked().is_err());
        assert!(q(&["a", "A"], Some(0)).checked().is_err());
        let mut two_lines = q(&[], None);
        two_lines.question = "a\nb".into();
        assert!(two_lines.checked().is_err());
    }

    #[test]
    fn up_to_four_distinct_questions_at_once() {
        let set = |n: usize| {
            TaskQuestion::new(
                (0..n)
                    .map(|i| Question {
                        question: format!("Q{i}?"),
                        ..q(&[], None)
                    })
                    .collect(),
            )
        };
        assert!(set(0).checked().is_err());
        assert!(set(4).checked().is_ok());
        assert!(set(5).checked().is_err());
        assert!(TaskQuestion::new(vec![q(&[], None), q(&[], None)]).checked().is_err());
    }

    #[test]
    fn claude_codes_recommended_suffix_marks_the_option() {
        let marked = q(&["Every month (Recommended)", "Only some"], None).with_marked_recommendation();
        assert_eq!(marked.recommended, Some(0));
        assert_eq!(marked.options[0].label, "Every month");
        assert_eq!(q(&["a", "b"], None).with_marked_recommendation().recommended, None);
    }
}
