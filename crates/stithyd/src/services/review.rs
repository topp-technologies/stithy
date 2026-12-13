//! Reviewing a worktree: its changes and diffs, a read-only file browser, and
//! review comments that are sent to an agent as one prompt.
//!
//! Comments follow their code: whenever the worktree changes, each comment's
//! lines are looked up again (see [`stithy_core::anchor`]). Lines that moved
//! take the comment along; lines that were changed or removed mark it
//! `code_changed_at`: outdated for a draft, probably addressed once sent.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use stithy_core::{
    AgentSession, Anchor, DiffSide, Event, Project, ReplyKind, ReviewComment, ReviewCommentId, ReviewReply,
    ReviewReplyId, SessionState, User, Worktree, WorktreeId, anchor, now_unix,
};
use stithy_git::review::{self as git, Commit, FileChange};
use stithy_store::Store;
use ts_rs::TS;

use super::{EventBus, ServiceError, ServiceResult, SessionManager};

/// Files bigger than this are shown as "too large".
const MAX_FILE: u64 = 1024 * 1024;
const MAX_COMMENT: usize = 10_000;
/// Lines a comment can span, and how much of their text is kept.
const MAX_RANGE: i64 = 500;
const MAX_LINE_TEXT: usize = 8_000;
/// A commented file's diff is kept with the comment up to this size.
const MAX_KEPT_DIFF: usize = 512 * 1024;

/// What a worktree's changes are compared against.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "ReviewScope")]
pub enum Scope {
    /// Everything since the branch left its base: commits and uncommitted work.
    #[default]
    Branch,
    /// Only what isn't committed yet.
    Uncommitted,
}

#[derive(Debug, Serialize, TS)]
pub struct Changes {
    pub scope: Scope,
    /// The commit compared against.
    pub base: String,
    /// What the base is, for display: a branch name or "HEAD".
    pub base_label: String,
    pub files: Vec<FileChange>,
    pub commits: Vec<Commit>,
}

#[derive(Debug, Serialize, TS)]
pub struct FileDiff {
    pub diff: String,
    pub truncated: bool,
}

/// A comment's file diff as it was when the comment was written.
#[derive(Debug, Serialize, TS)]
pub struct KeptDiff {
    pub diff: String,
    /// The comment's lines then: they may have moved since.
    pub line: i64,
    pub end_line: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct PathList {
    pub paths: Vec<String>,
    /// More files exist than were listed.
    pub truncated: bool,
}

/// Paths listed for the file finder; large monorepos are cut off.
const MAX_PATHS: usize = 20_000;

#[derive(Debug, Serialize, TS)]
pub struct DirEntry {
    pub name: String,
    /// Relative to the worktree.
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// Ignored by git (build output and the like).
    pub ignored: bool,
}

#[derive(Debug, Serialize, TS)]
pub struct FileContent {
    pub path: String,
    pub size: u64,
    pub binary: bool,
    pub too_large: bool,
    pub content: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct NewComment {
    pub path: String,
    pub side: DiffSide,
    pub line: i64,
    /// The last line of a range; absent for a single line.
    #[serde(default)]
    pub end_line: Option<i64>,
    pub line_text: String,
    pub body: String,
}

/// A comment an agent writes through its Stithy tools; the commented text is read from the file.
#[derive(Debug)]
pub struct AgentComment {
    pub path: String,
    pub side: DiffSide,
    pub line: i64,
    pub end_line: Option<i64>,
    pub body: String,
}

#[derive(Clone)]
pub struct ReviewService {
    store: Store,
    bus: EventBus,
    sessions: SessionManager,
}

impl ReviewService {
    pub fn new(store: Store, bus: EventBus, sessions: SessionManager) -> Self {
        Self { store, bus, sessions }
    }

    async fn base(&self, project: &Project, wt: &Worktree, scope: Scope) -> ServiceResult<(String, String)> {
        let base_ref = match scope {
            Scope::Uncommitted => None,
            Scope::Branch => Some(wt.base_ref.clone().unwrap_or_else(|| project.default_branch.clone())),
        };
        let commit = git::base_commit(&wt.path, base_ref.as_deref()).await?;
        Ok((commit, base_ref.unwrap_or_else(|| "HEAD".into())))
    }

    pub async fn changes(&self, project: &Project, wt: &Worktree, scope: Scope) -> ServiceResult<Changes> {
        let (base, base_label) = self.base(project, wt, scope).await?;
        let files = git::changes(&wt.path, &base).await?;
        let commits = match scope {
            Scope::Branch => git::commits(&wt.path, &base).await?,
            Scope::Uncommitted => Vec::new(),
        };
        Ok(Changes {
            scope,
            base,
            base_label,
            files,
            commits,
        })
    }

    pub async fn diff(
        &self,
        project: &Project,
        wt: &Worktree,
        scope: Scope,
        path: &str,
        old_path: Option<&str>,
    ) -> ServiceResult<FileDiff> {
        relative(path)?;
        if let Some(old) = old_path {
            relative(old)?;
        }
        let (base, _) = self.base(project, wt, scope).await?;
        let (diff, truncated) = git::file_diff(&wt.path, &base, path, old_path).await?;
        Ok(FileDiff { diff, truncated })
    }

    /// The files one commit of the worktree changed.
    pub async fn commit_changes(&self, wt: &Worktree, commit: &str) -> ServiceResult<Vec<FileChange>> {
        let commit = self.commit(wt, commit).await?;
        Ok(git::commit_changes(&wt.path, &commit).await?)
    }

    /// One file's diff in one commit of the worktree.
    pub async fn commit_diff(
        &self,
        wt: &Worktree,
        commit: &str,
        path: &str,
        old_path: Option<&str>,
    ) -> ServiceResult<FileDiff> {
        relative(path)?;
        if let Some(old) = old_path {
            relative(old)?;
        }
        let commit = self.commit(wt, commit).await?;
        let (diff, truncated) = git::commit_file_diff(&wt.path, &commit, path, old_path).await?;
        Ok(FileDiff { diff, truncated })
    }

    /// A commit id (full or abbreviated hex) the worktree's repository has.
    async fn commit(&self, wt: &Worktree, id: &str) -> ServiceResult<String> {
        if !(4..=64).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ServiceError::Invalid("not a commit id".into()));
        }
        git::resolve_commit(&wt.path, id).await?.ok_or(ServiceError::NotFound)
    }

    /// The commented file's diff as it was when the comment was written.
    pub async fn comment_diff(&self, wt: &Worktree, id: ReviewCommentId) -> ServiceResult<KeptDiff> {
        let comment = self.get_comment(wt, id).await?;
        let (diff, line, end_line) = self
            .store
            .reviews()
            .diff(comment.id)
            .await?
            .ok_or(ServiceError::NotFound)?;
        Ok(KeptDiff { diff, line, end_line })
    }

    /// Every file of the worktree git doesn't ignore, for jumping to a file by name.
    pub async fn all_paths(&self, wt: &Worktree) -> ServiceResult<PathList> {
        let (paths, truncated) = git::list_files(&wt.path, MAX_PATHS).await?;
        Ok(PathList { paths, truncated })
    }

    pub async fn list_dir(&self, wt: &Worktree, dir: &str) -> ServiceResult<Vec<DirEntry>> {
        let rel = relative(dir)?;
        let abs = confined(&wt.path, &rel).await?;
        let ignored = git::ignored_in(&wt.path, &rel.to_string_lossy())
            .await
            .unwrap_or_default();
        let mut rd = tokio::fs::read_dir(&abs).await.map_err(|_| ServiceError::NotFound)?;
        let mut out = Vec::new();
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            // Follows symlinks for the type; reading checks they stay inside.
            let Ok(meta) = tokio::fs::metadata(entry.path()).await else {
                continue;
            };
            out.push(DirEntry {
                path: rel.join(&name).to_string_lossy().into_owned(),
                dir: meta.is_dir(),
                size: meta.len(),
                ignored: ignored.contains(&name),
                name,
            });
        }
        out.sort_by(|a, b| {
            b.dir
                .cmp(&a.dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    pub async fn read_file(&self, wt: &Worktree, path: &str) -> ServiceResult<FileContent> {
        let rel = relative(path)?;
        let abs = confined(&wt.path, &rel).await?;
        let meta = tokio::fs::metadata(&abs).await.map_err(|_| ServiceError::NotFound)?;
        if !meta.is_file() {
            return Err(ServiceError::Invalid("not a file".into()));
        }
        let mut file = FileContent {
            path: rel.to_string_lossy().into_owned(),
            size: meta.len(),
            binary: false,
            too_large: meta.len() > MAX_FILE,
            content: None,
        };
        if !file.too_large {
            let bytes = tokio::fs::read(&abs)
                .await
                .map_err(|e| ServiceError::Internal(e.into()))?;
            file.binary = git::is_binary(&bytes);
            if !file.binary {
                file.content = Some(String::from_utf8_lossy(&bytes).into_owned());
            }
        }
        Ok(file)
    }

    pub async fn comments(&self, wt: &Worktree) -> ServiceResult<Vec<ReviewComment>> {
        Ok(self.store.reviews().list_for_worktree(wt.id).await?)
    }

    /// The comments `user` sees: everyone's, but of the drafts only their own.
    pub async fn comments_seen_by(&self, user: &User, wt: &Worktree) -> ServiceResult<Vec<ReviewComment>> {
        let mut all = self.comments(wt).await?;
        all.retain(|c| !c.is_draft() || c.author_id == user.id);
        Ok(all)
    }

    /// `user`'s own drafts per worktree.
    pub async fn draft_counts(&self, user: &User, project: &Project) -> ServiceResult<Vec<(WorktreeId, i64)>> {
        Ok(self.store.reviews().draft_counts(project.id, user.id).await?)
    }

    pub async fn add_comment(&self, user: &User, wt: &Worktree, req: NewComment) -> ServiceResult<ReviewComment> {
        self.insert(user.id, None, wt, req).await
    }

    /// A reviewer agent's comment: on the file as it is now (or, on the old
    /// side, as the base had it), with the text of those lines read from it.
    pub async fn add_agent_comment(
        &self,
        agent: &AgentSession,
        wt: &Worktree,
        c: AgentComment,
    ) -> ServiceResult<ReviewComment> {
        let rel = relative(&c.path)?;
        let end = c.end_line.unwrap_or(c.line);
        let line_text = match c.side {
            DiffSide::New => {
                let abs = confined(&wt.path, &rel).await?;
                let text = tokio::fs::read_to_string(&abs)
                    .await
                    .map_err(|_| ServiceError::Invalid(format!("{} isn't a text file in the worktree", c.path)))?;
                let lines: Vec<&str> = text.lines().collect();
                if c.line < 1 || end as usize > lines.len() {
                    return Err(ServiceError::Invalid(format!("{} has {} lines", c.path, lines.len())));
                }
                lines[c.line as usize - 1..end as usize].join("\n")
            }
            DiffSide::Old => String::new(),
        };
        let author = self.agent_user(agent).await?;
        let req = NewComment {
            path: c.path,
            side: c.side,
            line: c.line,
            end_line: c.end_line,
            line_text,
            body: c.body,
        };
        self.insert(author, Some(agent.id), wt, req).await
    }

    /// The person an agent acts for: its account, else the project's owner.
    async fn agent_user(&self, agent: &AgentSession) -> ServiceResult<stithy_core::UserId> {
        Ok(match agent.user_id {
            Some(user) => user,
            None => {
                self.store
                    .projects()
                    .get(agent.project_id)
                    .await?
                    .ok_or(ServiceError::NotFound)?
                    .owner_id
            }
        })
    }

    /// A reply on a comment's thread. Only an agent that isn't the reviewer
    /// says what it did with the comment (`kind`): it worked on it.
    pub async fn reply(
        &self,
        wt: &Worktree,
        comment: &ReviewComment,
        by: ThreadActor<'_>,
        body: &str,
        kind: Option<ReplyKind>,
    ) -> ServiceResult<ReviewReply> {
        let body = check_body(body)?;
        let (author_id, author_session_id) = match by {
            ThreadActor::Person(user) => {
                if kind.is_some() {
                    return Err(ServiceError::Invalid(
                        "only the agent that worked on a comment says what it did".into(),
                    ));
                }
                (user.id, None)
            }
            ThreadActor::Agent(agent) => {
                if kind.is_some() && is_reviewer(agent) {
                    return Err(ServiceError::Invalid(
                        "a reviewer answers without a kind; resolve the thread with resolve_review_comment when it was dealt with".into(),
                    ));
                }
                (self.agent_user(agent).await?, Some(agent.id))
            }
        };
        let reply = ReviewReply {
            id: ReviewReplyId::new(),
            comment_id: comment.id,
            body,
            kind,
            author_id,
            author_session_id,
            created_at: now_unix(),
        };
        self.store.reviews().add_reply(&reply).await?;
        self.changed(wt);
        Ok(reply)
    }

    /// Closes a thread. A person may close any; an agent only a thread a
    /// reviewer agent of its own task wrote, and only as that task's reviewer:
    /// the one who worked on a comment answers it, the one who asked closes it.
    pub async fn resolve(&self, wt: &Worktree, comment: &ReviewComment, by: ThreadActor<'_>) -> ServiceResult<()> {
        let resolver = match by {
            ThreadActor::Person(user) => (now_unix(), Some(user.id), None),
            ThreadActor::Agent(agent) => {
                agent_may_resolve(agent, comment)?;
                let author = match comment.author_session_id {
                    Some(id) => self.store.sessions().get(id).await?,
                    None => None,
                };
                let same_task = author.is_some_and(|a| a.task_id.is_some() && a.task_id == agent.task_id);
                if !same_task {
                    return Err(ServiceError::Denied(
                        "only the reviewer resolves a thread; answer it with reply_to_review_comment".into(),
                    ));
                }
                (now_unix(), None, Some(agent.id))
            }
        };
        self.store.reviews().set_resolved(comment.id, Some(resolver)).await?;
        self.changed(wt);
        Ok(())
    }

    /// Opens a resolved thread again: for people.
    pub async fn reopen(&self, wt: &Worktree, comment: &ReviewComment) -> ServiceResult<()> {
        self.store.reviews().set_resolved(comment.id, None).await?;
        self.changed(wt);
        Ok(())
    }

    async fn insert(
        &self,
        author: stithy_core::UserId,
        agent: Option<stithy_core::SessionId>,
        wt: &Worktree,
        req: NewComment,
    ) -> ServiceResult<ReviewComment> {
        relative(&req.path)?;
        let body = check_body(&req.body)?;
        if req.line < 1 {
            return Err(ServiceError::Invalid("line must be 1 or more".into()));
        }
        let end_line = req.end_line.filter(|&end| end != req.line);
        if end_line.is_some_and(|end| end < req.line || end - req.line >= MAX_RANGE) {
            return Err(ServiceError::Invalid(format!(
                "a range must end after its first line and span at most {MAX_RANGE} lines"
            )));
        }
        let comment = ReviewComment {
            id: ReviewCommentId::new(),
            project_id: wt.project_id,
            worktree_id: wt.id,
            path: req.path,
            side: req.side,
            line: req.line,
            end_line,
            line_text: req.line_text.chars().take(MAX_LINE_TEXT).collect(),
            body,
            author_id: author,
            created_at: now_unix(),
            sent_at: None,
            sent_to: None,
            commit: git::base_commit(&wt.path, None).await.ok(),
            code_changed_at: None,
            author_session_id: agent,
            round_id: None,
            resolved_at: None,
            resolved_by_user: None,
            resolved_by_session: None,
            replies: Vec::new(),
        };
        self.store.reviews().create(&comment).await?;
        // The diff it's about, as the branch has it now: the code changes later.
        if let Some(diff) = self.diff_now(wt, &comment.path).await {
            self.store.reviews().save_diff(&comment, &diff).await?;
        }
        self.changed(wt);
        Ok(comment)
    }

    /// The file's diff against the branch's base, unless it's too long to keep.
    async fn diff_now(&self, wt: &Worktree, path: &str) -> Option<String> {
        let project = self.store.projects().get(wt.project_id).await.ok()??;
        let (base, _) = self.base(&project, wt, Scope::Branch).await.ok()?;
        let (diff, truncated) = git::file_diff(&wt.path, &base, path, None).await.ok()?;
        (!truncated && diff.len() <= MAX_KEPT_DIFF && !diff.is_empty()).then_some(diff)
    }

    /// The comment, if it belongs to the worktree.
    pub async fn get_comment(&self, wt: &Worktree, id: ReviewCommentId) -> ServiceResult<ReviewComment> {
        let c = self.store.reviews().get(id).await?.ok_or(ServiceError::NotFound)?;
        if c.worktree_id != wt.id {
            return Err(ServiceError::NotFound);
        }
        Ok(c)
    }

    pub async fn edit_comment(&self, wt: &Worktree, comment: &ReviewComment, body: &str) -> ServiceResult<()> {
        if comment.sent_at.is_some() {
            return Err(ServiceError::Conflict("the comment was already sent".into()));
        }
        self.store.reviews().update_body(comment.id, &check_body(body)?).await?;
        self.changed(wt);
        Ok(())
    }

    pub async fn delete_comment(&self, wt: &Worktree, comment: &ReviewComment) -> ServiceResult<()> {
        self.store.reviews().delete(comment.id).await?;
        self.changed(wt);
        Ok(())
    }

    /// Sends the user's draft comments to a running session as one prompt.
    /// Someone else's drafts stay theirs to send, as on a forge.
    pub async fn send(&self, user: &User, wt: &Worktree, session: &AgentSession) -> ServiceResult<usize> {
        if session.project_id != wt.project_id {
            return Err(ServiceError::Invalid("the session belongs to another project".into()));
        }
        // Text typed into a question or dialog would answer it.
        if session.state == SessionState::Waiting {
            return Err(ServiceError::Conflict(
                "the agent is waiting for an answer in its terminal; answer it first".into(),
            ));
        }
        // An agent's comments go back with its review, not with the user's.
        let drafts: Vec<_> = self
            .comments(wt)
            .await?
            .into_iter()
            .filter(|c| c.sent_at.is_none() && c.author_session_id.is_none() && c.author_id == user.id)
            .collect();
        if drafts.is_empty() {
            return Err(ServiceError::Invalid("there are no comments to send".into()));
        }
        self.sessions.send_prompt(session, &prompt(&drafts), true).await?;
        let ids: Vec<_> = drafts.iter().map(|c| c.id).collect();
        self.store.reviews().mark_sent(&ids, session.id, now_unix()).await?;
        self.changed(wt);
        Ok(ids.len())
    }

    /// Follows comments whenever a worktree changes.
    pub fn spawn(&self) {
        let this = self.clone();
        let mut events = self.bus.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::WorktreeChanged { worktree_id, .. }) => {
                        let Ok(Some(wt)) = this.store.worktrees().get(worktree_id).await else {
                            continue;
                        };
                        if let Err(e) = this.reanchor(&wt).await {
                            tracing::warn!(worktree = %wt.id, error = %e, "following review comments failed");
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    /// Looks up each comment's lines in the files as they are now: moved
    /// lines take the comment along, changed or removed ones mark it, and
    /// lines that come back (an undo) unmark it. Comments on the old side
    /// stay: their base only changes with a rebase.
    pub async fn reanchor(&self, wt: &Worktree) -> ServiceResult<()> {
        let comments = self.comments(wt).await?;
        let mut files: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
        let mut changed = false;
        let now = now_unix();
        for c in comments.iter().filter(|c| c.side == DiffSide::New) {
            if !files.contains_key(&c.path) {
                let text = match relative(&c.path) {
                    Ok(rel) => match confined(&wt.path, &rel).await {
                        Ok(abs) => tokio::fs::read(&abs)
                            .await
                            .ok()
                            .filter(|b| b.len() as u64 <= MAX_FILE && !git::is_binary(b))
                            .map(|b| String::from_utf8_lossy(&b).into_owned()),
                        Err(_) => None,
                    },
                    Err(_) => None,
                };
                files.insert(c.path.clone(), text);
            }
            let lines: Vec<&str> = files[&c.path]
                .as_deref()
                .map(|t| t.lines().collect())
                .unwrap_or_default();
            let (line, end_line, gone) = match anchor(&lines, c.line, c.end_line, &c.line_text) {
                Anchor::Same => (c.line, c.end_line, false),
                Anchor::Moved { line, end_line } => (line, end_line, false),
                Anchor::Gone => (c.line, c.end_line, true),
            };
            let changed_at = match (gone, c.code_changed_at) {
                (true, Some(at)) => Some(at),
                (true, None) => Some(now),
                (false, _) => None,
            };
            if (line, end_line, changed_at) != (c.line, c.end_line, c.code_changed_at) {
                self.store
                    .reviews()
                    .set_anchor(c.id, line, end_line, changed_at)
                    .await?;
                changed = true;
            }
        }
        if changed {
            self.changed(wt);
        }
        Ok(())
    }

    fn changed(&self, wt: &Worktree) {
        self.bus.publish(Event::ReviewCommentsChanged {
            project_id: wt.project_id,
            worktree_id: wt.id,
        });
    }
}

fn check_body(body: &str) -> ServiceResult<String> {
    let body = body.trim();
    if body.is_empty() || body.len() > MAX_COMMENT {
        return Err(ServiceError::Invalid(format!(
            "a comment needs text (at most {MAX_COMMENT} characters)"
        )));
    }
    Ok(body.to_owned())
}

/// The review as a prompt: each comment with its file, line and code.
/// Who acts on a comment's thread.
#[derive(Clone, Copy)]
pub enum ThreadActor<'a> {
    Person(&'a User),
    Agent(&'a AgentSession),
}

/// A task's reviewer agent (the workflow's `reviewer` role).
pub fn is_reviewer(agent: &AgentSession) -> bool {
    agent.role.as_deref() == Some("reviewer")
}

/// What an agent's resolving needs before looking at the comment's author: to
/// be the reviewer, and the builder to have got the comment (a thread is
/// closed once it was dealt with, not to make way for an approval).
pub fn agent_may_resolve(agent: &AgentSession, comment: &ReviewComment) -> ServiceResult<()> {
    if !is_reviewer(agent) {
        return Err(ServiceError::Denied(
            "only the reviewer resolves a thread; answer it with reply_to_review_comment".into(),
        ));
    }
    if comment.sent_at.is_none() {
        return Err(ServiceError::Denied(format!(
            "the builder hasn't got the comment on {}:{} yet. Press \"request_changes\": your comments go to the \
             builder with it, and it answers each (\"wont_fix\" for what is only a suggestion). Resolve it after that.",
            comment.path, comment.line
        )));
    }
    Ok(())
}

pub fn prompt(comments: &[ReviewComment]) -> String {
    let mut out = String::from("Review comments on your changes:\n");
    for (i, c) in comments.iter().enumerate() {
        let lines = match c.end_line {
            Some(end) => format!("{}-{end}", c.line),
            None => c.line.to_string(),
        };
        let place = match (c.side, c.end_line) {
            (DiffSide::New, _) => format!("{}:{lines}", c.path),
            (DiffSide::Old, None) => format!("{} (removed line {lines})", c.path),
            (DiffSide::Old, Some(_)) => format!("{} (lines {lines} before the change)", c.path),
        };
        out.push_str(&format!("\n{}. {place} [comment {}]\n", i + 1, c.id));
        if !c.line_text.trim().is_empty() {
            for line in c.line_text.trim_end().lines() {
                out.push_str(&format!("   > {line}\n"));
            }
        }
        if c.code_changed_at.is_some() {
            out.push_str("   (This code has changed since the comment was written.)\n");
        }
        for line in c.body.lines() {
            out.push_str(&format!("   {line}\n"));
        }
        for r in &c.replies {
            let said = r.kind.map_or(String::new(), |k| format!(" ({})", k.label()));
            let who = if r.author_session_id.is_some() {
                "An agent"
            } else {
                "The user"
            };
            out.push_str(&format!(
                "   {who} replied{said}: {}\n",
                r.body.lines().next().unwrap_or_default()
            ));
        }
    }
    out.push_str(
        "\nPlease address each comment. Then reply on each with reply_to_review_comment: \"fixed\" with what you \
         changed, \"wont_fix\" with the reason, or \"question\" to ask back. Don't resolve them: whoever wrote a \
         comment closes it.",
    );
    out
}

/// A path relative to the worktree, without `..` or absolute parts.
fn relative(path: &str) -> ServiceResult<PathBuf> {
    let p = Path::new(path.trim_start_matches("./"));
    if p.components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(ServiceError::Invalid("invalid path".into()));
    }
    Ok(p.components().collect())
}

/// `root/rel` with symlinks resolved, refused when it leads outside `root`.
async fn confined(root: &Path, rel: &Path) -> ServiceResult<PathBuf> {
    let root = tokio::fs::canonicalize(root)
        .await
        .map_err(|_| ServiceError::NotFound)?;
    let abs = tokio::fs::canonicalize(root.join(rel))
        .await
        .map_err(|_| ServiceError::NotFound)?;
    if !abs.starts_with(&root) || abs.components().any(|c| c.as_os_str() == ".git") {
        return Err(ServiceError::NotFound);
    }
    Ok(abs)
}

#[cfg(test)]
mod tests {
    use stithy_core::{ProjectId, SessionId, UserId};

    use super::*;

    #[test]
    fn relative_paths_only() {
        assert_eq!(relative("src/a.rs").unwrap(), PathBuf::from("src/a.rs"));
        assert_eq!(relative("./src/./a.rs").unwrap(), PathBuf::from("src/a.rs"));
        assert_eq!(relative("").unwrap(), PathBuf::new());
        assert!(relative("../etc/passwd").is_err());
        assert!(relative("src/../../x").is_err());
        assert!(relative("/etc/passwd").is_err());
    }

    #[tokio::test]
    async fn confined_refuses_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("wt");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("src/a.rs"), "").unwrap();
        std::fs::write(dir.path().join("secret"), "").unwrap();
        std::fs::write(root.join(".git/config"), "").unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret"), root.join("link")).unwrap();
        assert!(confined(&root, Path::new("src/a.rs")).await.is_ok());
        assert!(confined(&root, Path::new("link")).await.is_err());
        assert!(confined(&root, Path::new(".git/config")).await.is_err());
    }

    #[test]
    fn prompt_lists_comments_with_code() {
        let c = |path: &str, side, (line, end_line), text: &str, body: &str| ReviewComment {
            id: ReviewCommentId::new(),
            project_id: ProjectId::new(),
            worktree_id: WorktreeId::new(),
            path: path.into(),
            side,
            line,
            end_line,
            line_text: text.into(),
            body: body.into(),
            author_id: UserId::new(),
            created_at: 0,
            sent_at: None,
            sent_to: Some(SessionId::new()),
            commit: None,
            code_changed_at: None,
            author_session_id: None,
            round_id: None,
            resolved_at: None,
            resolved_by_user: None,
            resolved_by_session: None,
            replies: Vec::new(),
        };
        let mut comments = vec![
            c(
                "todo.py",
                DiffSide::New,
                (12, None),
                "    tasks[n - 1]",
                "Check the range.\nAnd say why.",
            ),
            c("old.py", DiffSide::Old, (3, None), "", "Why was this removed?"),
            c("app.py", DiffSide::New, (4, Some(5)), "a = 1\nb = 2\n", "Merge these."),
        ];
        // Sent again: what was said on the thread so far comes along.
        let first = comments[0].id;
        comments[0].replies.push(ReviewReply {
            id: ReviewReplyId::new(),
            comment_id: first,
            body: "It can't be 0.\nSee the caller.".into(),
            kind: Some(ReplyKind::WontFix),
            author_id: UserId::new(),
            author_session_id: Some(SessionId::new()),
            created_at: 1,
        });
        let ids: Vec<_> = comments.iter().map(|c| c.id).collect();
        assert_eq!(
            prompt(&comments),
            format!(
                "Review comments on your changes:\n\n\
                 1. todo.py:12 [comment {}]\n   >     tasks[n - 1]\n   Check the range.\n   And say why.\n   \
                 An agent replied (Won't fix): It can't be 0.\n\n\
                 2. old.py (removed line 3) [comment {}]\n   Why was this removed?\n\n\
                 3. app.py:4-5 [comment {}]\n   > a = 1\n   > b = 2\n   Merge these.\n\n\
                 Please address each comment. Then reply on each with reply_to_review_comment: \"fixed\" with what \
                 you changed, \"wont_fix\" with the reason, or \"question\" to ask back. Don't resolve them: whoever \
                 wrote a comment closes it.",
                ids[0], ids[1], ids[2]
            )
        );
    }
}
