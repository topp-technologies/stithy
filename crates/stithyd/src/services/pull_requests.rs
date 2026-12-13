//! A task's pull request: pushing its branch and opening the pull request,
//! watching it for comments, approvals, merges and other people's commits,
//! and posting the replies the user approved (see `docs/workflows.md`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use stithy_core::{
    BranchEvent, Checks, CommentAction, Event, GitOp, ImportSource, LinkKind, NewPullRequest, PrComment, PrCommentId,
    PrEvent, Project, ProjectId, ReplyTo, ReviewVerdict, Task, TaskEventKind, TaskId, TaskLink, UserId, Worktree,
    now_unix, pull_request_number,
};
use stithy_store::Store;
use ts_rs::TS;

use super::{EventBus, ImportService, ProjectService, ServiceError, ServiceResult, SessionManager, TaskService};

/// How many comments the triage agent assesses in one call.
const MAX_ASSESSMENTS: usize = 100;
/// The longest assessment or reply.
const MAX_TEXT: usize = 10_000;
/// Reviewers write several comments in a row: new ones are handed on once
/// the newest is this old, so one agent assesses them all.
const COMMENTS_SETTLE_SECS: i64 = 30;

#[derive(Clone)]
pub struct PullRequestService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    bus: EventBus,
    tasks: TaskService,
    sessions: SessionManager,
    projects: ProjectService,
    imports: ImportService,
    /// The last head commit reported as someone else's, per task: once.
    heads: Mutex<HashMap<TaskId, String>>,
    /// When each project's default branch was last fetched, for "Branch activity".
    fetched: Mutex<HashMap<ProjectId, std::time::Instant>>,
}

/// How often a project's default branch is fetched for "Branch activity".
const FETCH_EVERY: std::time::Duration = std::time::Duration::from_secs(120);
/// The most commits a "behind" chain gets listed.
const BEHIND_LIST: usize = 20;

/// What the triage agent says about one comment.
#[derive(Debug, Clone, Deserialize)]
pub struct Assessment {
    pub id: PrCommentId,
    pub assessment: String,
    pub recommendation: CommentAction,
    #[serde(default)]
    pub reply: Option<String>,
}

/// What the user decides about a comment.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct CommentDecision {
    /// None: undecided again (the agent's recommendation applies).
    #[serde(default)]
    #[ts(optional)]
    pub action: Option<CommentAction>,
    #[serde(default)]
    #[ts(optional)]
    pub reply: Option<String>,
}

/// What one look at a pull request found.
#[derive(Debug, Default)]
pub struct PrCheck {
    pub events: Vec<PrEvent>,
    /// Comments the workflow hasn't been told about.
    pub announce: Vec<PrCommentId>,
    /// What the checks said, for the chain: which failed.
    pub input: Option<String>,
}

/// What a look at a task's branch found ("Branch activity").
#[derive(Debug, Default)]
pub struct BranchCheck {
    pub events: Vec<BranchEvent>,
    /// What the chain gets: the commits it lacks, or which checks failed.
    pub input: Option<String>,
}

/// How to open a pull request (the "Open a pull request" step, rendered).
pub struct OpenRequest {
    pub title: String,
    pub body: String,
    pub base: Option<String>,
    pub draft: bool,
    pub command: Option<String>,
    /// Who wrote the command; it runs as their account.
    pub author: Option<UserId>,
}

impl PullRequestService {
    pub fn new(
        store: Store,
        bus: EventBus,
        tasks: TaskService,
        sessions: SessionManager,
        projects: ProjectService,
        imports: ImportService,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                bus,
                tasks,
                sessions,
                projects,
                imports,
                heads: Mutex::new(HashMap::new()),
                fetched: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The import sources, for the steps that write to a task's tracker.
    pub(crate) fn imports(&self) -> &ImportService {
        &self.inner.imports
    }

    /// The task's worktree and its branch.
    async fn worktree(&self, project: &Project, task: &Task) -> ServiceResult<(Worktree, String)> {
        let id = task
            .worktree_id
            .ok_or_else(|| ServiceError::Conflict("the task has no worktree to push".into()))?;
        let worktree = self.inner.projects.get_worktree(project, id).await?;
        let branch = worktree
            .branch
            .clone()
            .ok_or_else(|| ServiceError::Conflict("the task's worktree has no branch".into()))?;
        Ok((worktree, branch))
    }

    /// Commits everything the task's worktree has as one commit. The new
    /// commit, or none when there was nothing to commit.
    pub async fn commit(
        &self,
        project: &Project,
        task: &Task,
        message: &str,
        actor: &str,
    ) -> ServiceResult<Option<String>> {
        let (worktree, branch) = self.worktree(project, task).await?;
        let message = match message.trim() {
            "" => task.title.as_str(),
            m => m,
        };
        let committed = stithy_git::merge::commit_all(&worktree.path, message).await?;
        if let Some(commit) = &committed {
            let short = &commit[..commit.len().min(8)];
            self.log(task, format!("Committed the changes on {branch} ({short})"), actor)
                .await?;
        }
        Ok(committed)
    }

    /// Pushes the task's branch as the task's user. Returns the pushed commit.
    pub async fn push(&self, project: &Project, task: &Task, remote: &str, actor: &str) -> ServiceResult<String> {
        let (worktree, branch) = self.worktree(project, task).await?;
        if stithy_git::review::has_uncommitted(&worktree.path).await? {
            return Err(ServiceError::Conflict(
                "the task's worktree has uncommitted changes: commit them before pushing".into(),
            ));
        }
        let runner = self.inner.sessions.task_runner(task.id, project.owner_id).await?;
        let out = runner
            .git(&GitOp::Push {
                cwd: worktree.path.clone(),
                remote: remote.to_owned(),
                branch: branch.clone(),
            })
            .await
            .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        if !out.success {
            return Err(ServiceError::Invalid(format!(
                "git push failed: {}",
                last_lines(&out.output, 8)
            )));
        }
        let head = stithy_git::merge::head(&worktree.path).await?;
        let short = &head[..head.len().min(8)];
        self.log(task, format!("Pushed {branch} to {remote} ({short})"), actor)
            .await?;
        // Our own commit isn't news on the pull request.
        self.inner.heads.lock().expect("lock").insert(task.id, head.clone());
        Ok(head)
    }

    /// The task's newest pull request link on a forge.
    fn pull_request(task: &Task) -> Option<&TaskLink> {
        task.links
            .iter()
            .filter(|l| l.kind == LinkKind::PullRequest && l.provider != "web")
            .max_by_key(|l| l.created_at)
    }

    fn is_open(link: &TaskLink) -> bool {
        matches!(link.state.as_str(), "open" | "draft")
    }

    /// Opens a pull request for the task's branch, unless it has an open one.
    pub async fn open(&self, project: &Project, task: &Task, req: OpenRequest, actor: &str) -> ServiceResult<Task> {
        if let Some(link) = Self::pull_request(task).filter(|l| Self::is_open(l)) {
            tracing::debug!(task = %task.id, pr = %link.external_id, "pull request already open");
            return Ok(task.clone());
        }
        let (worktree, branch) = self.worktree(project, task).await?;
        if let Some(command) = req.command.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            let runner = self.inner.sessions.command_runner(req.author).await?;
            let out = runner
                .run_command(&worktree.path, command)
                .await
                .map_err(|e| ServiceError::Invalid(e.to_string()))?;
            if !out.success {
                return Err(ServiceError::Invalid(format!(
                    "`{command}` failed: {}",
                    last_lines(&out.output, 8)
                )));
            }
            let Some(url) = first_url(&out.output) else {
                return Err(ServiceError::Invalid(format!(
                    "`{command}` printed no pull request URL: {}",
                    last_lines(&out.output, 4)
                )));
            };
            let task = self
                .inner
                .imports
                .add_link(task, &url, Some(&req.title), Some(LinkKind::PullRequest))
                .await?;
            self.log(&task, format!("Opened the pull request {url}"), actor).await?;
            return Ok(task);
        }
        let Some((source, creds)) = self.inner.imports.forge_for_project(project).await? else {
            return Err(ServiceError::Invalid(
                "the project has no forge connection (GitHub, GitLab, Bitbucket) to open the pull request on; add one under \
                 Project settings → Connections, or give the step a command"
                    .into(),
            ));
        };
        let base = match req.base.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            Some(base) => base.to_owned(),
            None => stithy_git::default_branch(&project.git_dir).await?,
        };
        let new = NewPullRequest {
            branch,
            base,
            title: req.title,
            body: req.body,
            draft: req.draft,
        };
        let link = self
            .inner
            .imports
            .importer(&source)
            .open_pull_request(&source, &creds, &new)
            .await
            .map_err(|e| ServiceError::Invalid(format!("{e:#}")))?;
        self.inner.store.links().upsert(task.id, &link, now_unix()).await?;
        let task = self.inner.tasks.publish(task.id).await?;
        self.log(
            &task,
            format!(
                "Opened pull request {} “{}”: {}",
                link.external_id, link.title, link.url
            ),
            actor,
        )
        .await?;
        Ok(task)
    }

    /// Looks at the task's pull request once: keeps new comments, follows its
    /// state, fetches other people's commits. Returns what happened.
    pub async fn check(&self, project: &Project, task: &Task) -> ServiceResult<PrCheck> {
        let nothing = Ok(PrCheck::default());
        let Some(link) = Self::pull_request(task).cloned() else {
            return nothing;
        };
        if !Self::is_open(&link) {
            return nothing;
        }
        let Some((repo, number)) = pull_request_number(&link.external_id) else {
            return nothing;
        };
        let Some((source, creds)) = self
            .inner
            .imports
            .forge_for_link(project.id, &link.provider, repo)
            .await?
        else {
            return nothing;
        };
        let activity = self
            .inner
            .imports
            .importer(&source)
            .pull_request_activity(&source, &creds, number)
            .await
            .map_err(|e| ServiceError::Invalid(format!("{e:#}")))?;
        let Some(activity) = activity else { return nothing };
        let now = now_unix();
        let mut events = Vec::new();
        let mut notes = Vec::new();
        let changed = self.inner.store.links().upsert(task.id, &activity.link, now).await?;
        match activity.link.state.as_str() {
            "merged" if link.state != "merged" => {
                events.push(PrEvent::Merged);
                notes.push(format!("Pull request {} was merged", link.external_id));
            }
            "closed" if link.state != "closed" => {
                events.push(PrEvent::Closed);
                notes.push(format!("Pull request {} was closed without merging", link.external_id));
            }
            _ => {}
        }
        let synced = self
            .inner
            .store
            .pr_comments()
            .sync(task.id, &link.external_id, &activity.comments, now)
            .await?;
        let added = synced.added;
        let mut said: Vec<&PrComment> = Vec::new();
        // Once it's merged or closed, nothing said on it can still change it.
        let finished = matches!(activity.link.state.as_str(), "merged" | "closed");
        // Whoever asked resolved a thread on the forge: what nobody took on yet
        // needs nothing more. One handed to the builder keeps going, and gets its reply.
        let mut closed = 0;
        for c in &synced.resolved {
            if c.is_open() && c.sent_at.is_none() {
                self.inner.store.pr_comments().mark_done(c.id, false, now).await?;
                closed += 1;
            }
        }
        if closed > 0 {
            notes.push(format!(
                "{} resolved on the pull request, nothing left to do",
                count(closed, "comment", "comments")
            ));
        }
        // Opened again: it asks for a decision again, unless it was answered or skipped.
        let mut reopened = 0;
        for c in &synced.reopened {
            let dealt_with = c.action.is_some() || c.replied_at.is_some() || c.verdict.is_some();
            if !c.ours && c.done_at.is_some() && !dealt_with && !finished {
                self.inner.store.pr_comments().reopen(c.id).await?;
                reopened += 1;
            }
        }
        if reopened > 0 {
            notes.push(format!(
                "{} reopened on the pull request",
                count(reopened, "comment", "comments")
            ));
        }
        let resolving = closed + reopened > 0;
        for c in &added {
            // An approval asks for nothing, also with a text ("Fine as it is."): who wants a change
            // asks for changes.
            let approval = c.verdict == Some(ReviewVerdict::Approved);
            // Approvals, threads already resolved on the forge and a finished pull request ask for nothing.
            if approval || c.resolved || finished {
                self.inner.store.pr_comments().mark_done(c.id, false, now).await?;
            }
            if c.verdict == Some(ReviewVerdict::Approved) {
                if !events.contains(&PrEvent::Approved) {
                    events.push(PrEvent::Approved);
                }
                notes.push(match c.body.trim() {
                    "" => format!("{} approved the pull request", c.author),
                    body => format!("{} approved the pull request: {body}", c.author),
                });
            }
            if !approval && !c.resolved && !finished {
                said.push(c);
            }
        }
        if !said.is_empty() {
            let mut who: Vec<&str> = said.iter().map(|c| c.author.as_str()).collect();
            who.dedup();
            notes.push(format!(
                "{} on the pull request from {}",
                count(said.len(), "new comment", "new comments"),
                who.join(", ")
            ));
        }
        // Each outcome of the checks once per head commit.
        let mut input = None;
        if let (Some(checks), Some(head)) = (&activity.checks, &activity.head) {
            let seen = self.inner.store.pr_checks().get(task.id).await?;
            let outcome = checks.outcome();
            if seen.as_ref().is_none_or(|(h, o)| h != head || o != outcome) {
                self.inner.store.pr_checks().set(task.id, head, outcome).await?;
                match checks {
                    Checks::Failed(failed) => {
                        events.push(PrEvent::ChecksFailed);
                        let names: Vec<&str> = failed.iter().map(|f| f.name.as_str()).collect();
                        notes.push(format!(
                            "Checks failed on pull request {}: {}",
                            link.external_id,
                            names.join(", ")
                        ));
                        input = Some(checks.describe());
                    }
                    Checks::Passed => {
                        events.push(PrEvent::ChecksPassed);
                        notes.push(format!("All checks passed on pull request {}", link.external_id));
                        input = Some(checks.describe());
                    }
                    Checks::Pending => {}
                }
            }
        }
        if let Some(head) = &activity.head
            && let Some(note) = self.others_commits(project, task, head).await?
        {
            events.push(PrEvent::Commits);
            notes.push(note);
        }
        for note in notes {
            self.log(task, note, "workflow").await?;
        }
        if changed || !added.is_empty() || resolving {
            self.inner.tasks.publish(task.id).await?;
            self.publish_comments(task);
        }
        // New to the workflow: also those that came while nothing listened.
        let new: Vec<_> = self
            .comments(task.id)
            .await?
            .into_iter()
            .filter(|c| c.is_new() && c.notified_at.is_none())
            .collect();
        let settled = new.iter().all(|c| c.created_at <= now_unix() - COMMENTS_SETTLE_SECS);
        let announce: Vec<_> = if settled {
            new.iter().map(|c| c.id).collect()
        } else {
            Vec::new()
        };
        if !announce.is_empty() {
            events.push(PrEvent::Comments);
        }
        Ok(PrCheck {
            events,
            announce,
            input,
        })
    }

    /// Looks at the task's branch once ("Branch activity"): whether the
    /// default branch got commits it lacks (`behind`), and, without an open
    /// pull request, how the checks on its pushed head went (`checks`). Each
    /// once: per head of the default branch, and per head and outcome.
    pub async fn check_branch(
        &self,
        project: &Project,
        task: &Task,
        behind: bool,
        checks: bool,
    ) -> ServiceResult<BranchCheck> {
        let mut out = BranchCheck::default();
        let Ok((worktree, branch)) = self.worktree(project, task).await else {
            return Ok(out);
        };
        let store = self.inner.store.branch_watch();
        let mut seen = store.get(task.id).await?;
        let before = seen.clone();
        let mut inputs = Vec::new();
        if behind {
            let base = stithy_git::default_branch(&project.git_dir).await?;
            let due = self
                .inner
                .fetched
                .lock()
                .expect("lock")
                .get(&project.id)
                .is_none_or(|at| at.elapsed() >= FETCH_EVERY);
            if due {
                self.inner
                    .fetched
                    .lock()
                    .expect("lock")
                    .insert(project.id, std::time::Instant::now());
                if let Err(e) = stithy_git::fetch_branch(&project.git_dir, "origin", &base).await {
                    tracing::debug!(project = %project.id, error = %e, "fetching the default branch failed");
                }
            }
            let tracking = format!("refs/remotes/origin/{base}");
            if let Some(base_head) = stithy_git::resolve(&worktree.path, &tracking).await?
                && seen.behind_head.as_deref() != Some(base_head.as_str())
            {
                let lacks = stithy_git::merge::commits_ahead(&worktree.path, "HEAD", &tracking).await?;
                if lacks > 0 {
                    seen.behind_head = Some(base_head);
                    let list =
                        stithy_git::log_oneline(&worktree.path, &format!("HEAD..{tracking}"), BEHIND_LIST).await?;
                    let what = count(lacks as usize, "new commit", "new commits");
                    out.events.push(BranchEvent::Behind);
                    self.log(task, format!("{base} has {what} that {branch} lacks"), "workflow")
                        .await?;
                    inputs.push(format!(
                        "{base} has {what} that the task's branch {branch} lacks:\n{list}"
                    ));
                }
            }
        }
        let open_pr = Self::pull_request(task).is_some_and(Self::is_open);
        if checks && !open_pr {
            let tracking = format!("refs/remotes/origin/{branch}");
            if let Some(head) = stithy_git::resolve(&worktree.path, &tracking).await?
                && let Some((source, creds)) = self.inner.imports.forge_for_project(project).await?
            {
                let found = self
                    .inner
                    .imports
                    .importer(&source)
                    .commit_checks(&source, &creds, &head)
                    .await
                    .map_err(|e| ServiceError::Invalid(format!("{e:#}")))?;
                if let Some(found) = found.filter(|c| !matches!(c, Checks::Pending)) {
                    let outcome = found.outcome();
                    if seen.checks_head.as_deref() != Some(head.as_str())
                        || seen.checks_outcome.as_deref() != Some(outcome)
                    {
                        seen.checks_head = Some(head.clone());
                        seen.checks_outcome = Some(outcome.to_owned());
                        let short = &head[..head.len().min(8)];
                        let note = match &found {
                            Checks::Failed(failed) => {
                                out.events.push(BranchEvent::ChecksFailed);
                                let names: Vec<&str> = failed.iter().map(|f| f.name.as_str()).collect();
                                format!("Checks failed on {branch} ({short}): {}", names.join(", "))
                            }
                            _ => {
                                out.events.push(BranchEvent::ChecksPassed);
                                format!("All checks passed on {branch} ({short})")
                            }
                        };
                        self.log(task, note, "workflow").await?;
                        inputs.push(found.describe());
                    }
                }
            }
        }
        if seen != before {
            store.set(task.id, &seen).await?;
        }
        if !inputs.is_empty() {
            out.input = Some(inputs.join("\n\n"));
        }
        Ok(out)
    }

    /// The comments a trigger took on as new.
    pub async fn mark_notified(&self, ids: &[PrCommentId]) -> ServiceResult<()> {
        Ok(self.inner.store.pr_comments().mark_notified(ids, now_unix()).await?)
    }

    /// Commits on the pull request's branch that aren't in the worktree:
    /// fetched and fast-forwarded where possible. Reported once per head.
    async fn others_commits(&self, project: &Project, task: &Task, head: &str) -> ServiceResult<Option<String>> {
        let Ok((worktree, branch)) = self.worktree(project, task).await else {
            return Ok(None);
        };
        if self.inner.heads.lock().expect("lock").get(&task.id).map(String::as_str) == Some(head) {
            return Ok(None);
        }
        let local = stithy_git::merge::head(&worktree.path).await?;
        // Ours (just pushed), or already here.
        if local == head
            || stithy_git::merge::is_ancestor(&worktree.path, head, "HEAD")
                .await
                .unwrap_or(false)
        {
            self.inner.heads.lock().expect("lock").insert(task.id, head.to_owned());
            return Ok(None);
        }
        self.inner.heads.lock().expect("lock").insert(task.id, head.to_owned());
        let runner = self.inner.sessions.task_runner(task.id, project.owner_id).await?;
        let out = runner
            .git(&GitOp::Pull {
                cwd: worktree.path.clone(),
                remote: "origin".into(),
                branch: branch.clone(),
            })
            .await;
        let short = &head[..head.len().min(8)];
        Ok(Some(match out {
            Ok(out) if out.success => {
                format!("New commits on {branch} ({short}): fetched them into the task's worktree")
            }
            Ok(out) => format!(
                "New commits on {branch} ({short}), but they couldn't be brought into the worktree: {}",
                last_lines(&out.output, 4)
            ),
            Err(e) => format!("New commits on {branch} ({short}), but fetching them failed: {e}"),
        }))
    }

    /// The task's comments, oldest first.
    pub async fn comments(&self, task: TaskId) -> ServiceResult<Vec<PrComment>> {
        Ok(self.inner.store.pr_comments().list(task).await?)
    }

    /// The user decides what happens with a comment.
    pub async fn decide(&self, task: &Task, id: PrCommentId, decision: CommentDecision) -> ServiceResult<PrComment> {
        let comment = self.comment_of(task, id).await?;
        if !comment.is_open() {
            return Err(ServiceError::Conflict("the comment was already dealt with".into()));
        }
        let reply = decision.reply.as_deref().map(str::trim).filter(|r| !r.is_empty());
        if reply.is_some_and(|r| r.len() > MAX_TEXT) {
            return Err(ServiceError::Invalid("the reply is too long".into()));
        }
        self.inner
            .store
            .pr_comments()
            .decide(id, decision.action, reply)
            .await?;
        self.publish_comments(task);
        self.comment_of(task, id).await
    }

    /// The triage agent's reading of comments.
    pub async fn assess(&self, task: &Task, assessments: &[Assessment]) -> ServiceResult<usize> {
        if assessments.is_empty() || assessments.len() > MAX_ASSESSMENTS {
            return Err(ServiceError::Invalid(format!(
                "assess 1 to {MAX_ASSESSMENTS} comments at a time"
            )));
        }
        for a in assessments {
            let comment = self.comment_of(task, a.id).await?;
            if !comment.is_open() {
                continue;
            }
            let text = a.assessment.trim();
            if text.is_empty() || text.len() > MAX_TEXT {
                return Err(ServiceError::Invalid(format!(
                    "the assessment of {} needs 1–{MAX_TEXT} characters",
                    a.id
                )));
            }
            let reply = a.reply.as_deref().map(str::trim).filter(|r| !r.is_empty());
            self.inner
                .store
                .pr_comments()
                .assess(
                    a.id,
                    text,
                    a.recommendation,
                    reply.map(|r| truncate(r, MAX_TEXT)).as_deref(),
                )
                .await?;
        }
        self.publish_comments(task);
        Ok(assessments.len())
    }

    async fn comment_of(&self, task: &Task, id: PrCommentId) -> ServiceResult<PrComment> {
        self.inner
            .store
            .pr_comments()
            .get(id)
            .await?
            .filter(|c| c.task_id == task.id)
            .ok_or(ServiceError::NotFound)
    }

    /// Open comments the triage agent hasn't assessed yet, for its prompt (with their ids).
    pub async fn unassessed_prompt(&self, task: TaskId) -> ServiceResult<String> {
        let all = self.comments(task).await?;
        let new: Vec<_> = all
            .iter()
            .filter(|c| c.is_open() && c.assessment.is_none() && c.action.is_none())
            .collect();
        Ok(list_prompt(&all, &new, true))
    }

    /// The comments the user chose to change the code for, for the builder's prompt.
    pub async fn changes_prompt(&self, task: TaskId) -> ServiceResult<(String, Vec<PrCommentId>)> {
        let all = self.comments(task).await?;
        let actions = by_thread(&all);
        let picked: Vec<_> = all
            .iter()
            .filter(|c| c.sent_at.is_none() && actions.get(&c.id).is_some_and(|a| a.0 == Some(CommentAction::Change)))
            .collect();
        let ids = picked.iter().map(|c| c.id).collect();
        Ok((list_prompt(&all, &picked, false), ids))
    }

    /// The pull request comments the user had the builder change the code for, once
    /// handed over: part of the task from then on (`{{task.feedback}}`), so a reviewer
    /// doesn't take the change for one nobody asked for. Empty without any.
    pub async fn handed_prompt(&self, task: TaskId) -> ServiceResult<String> {
        let all = self.comments(task).await?;
        let actions = by_thread(&all);
        let handed: Vec<_> = all
            .iter()
            .filter(|c| c.sent_at.is_some() && actions.get(&c.id).is_some_and(|a| a.0 == Some(CommentAction::Change)))
            .collect();
        if handed.is_empty() {
            return Ok(String::new());
        }
        Ok(list_prompt(&all, &handed, false))
    }

    pub async fn mark_sent(&self, task: &Task, ids: &[PrCommentId]) -> ServiceResult<()> {
        self.inner.store.pr_comments().mark_sent(ids, now_unix()).await?;
        self.publish_comments(task);
        Ok(())
    }

    /// The task's pull request for templates: `{{pr.url}}`, `{{pr.number}}`, `{{pr.title}}`.
    pub fn link_values(task: &Task) -> Vec<(String, String)> {
        let Some(link) = Self::pull_request(task) else {
            return Vec::new();
        };
        let number = pull_request_number(&link.external_id).map_or(String::new(), |(_, n)| n.to_string());
        vec![
            ("pr.url".into(), link.url.clone()),
            ("pr.number".into(), number),
            ("pr.title".into(), link.title.clone()),
            ("pr.id".into(), link.external_id.clone()),
        ]
    }

    /// Posts the replies the user approved: to comments only answered, to
    /// skipped ones nothing, to those handed to the builder once that's
    /// pushed (`{{commit}}` in a reply is the pushed commit). Returns how many.
    /// Open comments set to change the code that the builder hasn't had yet.
    pub async fn waiting_for_change(&self, task: TaskId) -> ServiceResult<usize> {
        let comments = self.comments(task).await?;
        let actions = by_thread(&comments);
        Ok(comments
            .iter()
            .filter(|c| c.sent_at.is_none() && actions.get(&c.id).is_some_and(|a| a.0 == Some(CommentAction::Change)))
            .count())
    }

    pub async fn post_replies(&self, project: &Project, task: &Task, actor: &str) -> ServiceResult<usize> {
        let Some(link) = Self::pull_request(task).cloned() else {
            return Ok(0);
        };
        let Some((repo, number)) = pull_request_number(&link.external_id) else {
            return Ok(0);
        };
        let comments = self.comments(task.id).await?;
        let actions = by_thread(&comments);
        let due: Vec<_> = comments
            .iter()
            .filter(|c| c.pull_request == link.external_id)
            .filter_map(|c| match actions.get(&c.id) {
                Some((Some(a), carries)) => Some((c, *a, *carries)),
                _ => None,
            })
            .filter(|(c, a, _)| *a != CommentAction::Change || c.sent_at.is_some())
            .collect();
        if due.is_empty() {
            return Ok(0);
        }
        let source = self
            .inner
            .imports
            .forge_for_link(project.id, &link.provider, repo)
            .await?;
        let commit = match task.worktree_id {
            Some(_) => match self.worktree(project, task).await {
                Ok((w, _)) => stithy_git::merge::head(&w.path).await.ok(),
                Err(_) => None,
            },
            None => None,
        };
        let short = commit.as_deref().map(|c| c[..c.len().min(8)].to_owned());
        let now = now_unix();
        let (mut posted, mut failed) = (0usize, Vec::new());
        for (c, action, carries) in due {
            let text = match (action, c.reply.as_deref().map(str::trim).filter(|r| !r.is_empty())) {
                // The thread's reply is posted once, to its newest comment.
                _ if !carries => None,
                (CommentAction::Skip, _) => None,
                (_, Some(reply)) => Some(reply.replace("{{commit}}", short.as_deref().unwrap_or("the latest commit"))),
                (CommentAction::Change, None) => {
                    Some(format!("Done in {}.", short.as_deref().unwrap_or("the latest commit")))
                }
                (CommentAction::Reply, None) => None,
            };
            let Some(text) = text else {
                self.inner.store.pr_comments().mark_done(c.id, false, now).await?;
                continue;
            };
            let Some((source, creds)) = &source else {
                failed.push(format!("{}: the project has no source for {repo}", c.author));
                continue;
            };
            let to = ReplyTo {
                external_id: &c.external_id,
                thread: c.thread.as_deref(),
                author: &c.author,
                body: &c.body,
            };
            match self
                .inner
                .imports
                .importer(source)
                .reply(source, creds, number, to, &text)
                .await
            {
                Ok(id) => {
                    self.record_ours(task, source, &link.external_id, &id, &text, c, now)
                        .await?;
                    self.inner.store.pr_comments().mark_done(c.id, true, now).await?;
                    posted += 1;
                }
                Err(e) => failed.push(format!("to {}: {e:#}", c.author)),
            }
        }
        if posted > 0 {
            self.log(
                task,
                format!("Posted {} on {}", count(posted, "reply", "replies"), link.external_id),
                actor,
            )
            .await?;
        }
        self.publish_comments(task);
        if !failed.is_empty() {
            return Err(ServiceError::Invalid(format!(
                "couldn't post {}: {}",
                count(failed.len(), "reply", "replies"),
                failed.join("; ")
            )));
        }
        Ok(posted)
    }

    /// Keeps a reply Stithy posted, so the watcher knows it's its own.
    #[allow(clippy::too_many_arguments)]
    async fn record_ours(
        &self,
        task: &Task,
        source: &ImportSource,
        pull_request: &str,
        external_id: &str,
        text: &str,
        to: &PrComment,
        now: i64,
    ) -> ServiceResult<()> {
        let comment = PrComment {
            id: PrCommentId::new(),
            task_id: task.id,
            pull_request: pull_request.to_owned(),
            external_id: external_id.to_owned(),
            thread: to.thread.clone(),
            in_reply_to: Some(to.external_id.clone()),
            author: if source.username.is_empty() {
                "Stithy".into()
            } else {
                source.username.clone()
            },
            body: text.to_owned(),
            path: to.path.clone(),
            line: to.line,
            url: None,
            verdict: None,
            resolved: false,
            ours: true,
            created_at: now,
            seen_at: now,
            assessment: None,
            recommendation: None,
            action: None,
            reply: None,
            sent_at: None,
            replied_at: None,
            done_at: Some(now),
            notified_at: Some(now),
        };
        self.inner.store.pr_comments().insert(&comment).await?;
        Ok(())
    }

    async fn log(&self, task: &Task, message: String, actor: &str) -> ServiceResult<()> {
        self.inner
            .tasks
            .log(task, TaskEventKind::Transition, message, actor, None)
            .await
    }

    fn publish_comments(&self, task: &Task) {
        self.inner.bus.publish(Event::TaskPrComments {
            project_id: task.project_id,
            task_id: task.id,
        });
    }
}

/// What happens with a comment: the user's decision, else the agent's recommendation.
pub fn effective(c: &PrComment) -> Option<CommentAction> {
    c.action.or(c.recommendation)
}

/// What happens with each open comment, decided by thread: the newest open
/// comment of a thread decides for the others, and only it carries the reply
/// (`true`); those already with the builder apart. `all` is oldest first.
fn by_thread(all: &[PrComment]) -> HashMap<PrCommentId, (Option<CommentAction>, bool)> {
    // The forge's thread, else that of the comment it answers.
    let key = |c: &PrComment| {
        let mut at = c;
        for _ in 0..50 {
            if at.thread.is_some() {
                break;
            }
            match at
                .in_reply_to
                .as_ref()
                .and_then(|p| all.iter().find(|o| &o.external_id == p))
            {
                Some(parent) => at = parent,
                None => break,
            }
        }
        at.thread.clone().unwrap_or_else(|| at.external_id.clone())
    };
    // Those with the builder were decided together, apart from newer ones.
    let open: Vec<_> = all
        .iter()
        .filter(|c| c.is_open())
        .map(|c| ((key(c), c.sent_at.is_some()), c))
        .collect();
    let mut decider: HashMap<&(String, bool), &PrComment> = HashMap::new();
    for (k, c) in &open {
        decider.insert(k, c);
    }
    open.iter()
        .map(|(k, c)| {
            let d = decider[k];
            (c.id, (effective(d), d.id == c.id))
        })
        .collect()
}

/// Comments for a prompt: each with where it is and what it answers; `ids`
/// for the triage agent, which assesses them by id.
fn list_prompt(all: &[PrComment], picked: &[&PrComment], ids: bool) -> String {
    let mut out = String::new();
    for (n, c) in picked.iter().enumerate() {
        let place = match (&c.path, c.line) {
            (Some(p), Some(l)) => format!(" on {p}:{l}"),
            (Some(p), None) => format!(" on {p}"),
            _ => String::new(),
        };
        let verdict = match c.verdict {
            Some(ReviewVerdict::ChangesRequested) => " (requested changes)",
            Some(ReviewVerdict::Approved) => " (approved)",
            None => "",
        };
        let id = if ids { format!(" [id {}]", c.id) } else { String::new() };
        out.push_str(&format!("{}. {}{place}{verdict}{id}:\n", n + 1, c.author));
        if let Some(parent) = c
            .in_reply_to
            .as_ref()
            .and_then(|p| all.iter().find(|o| &o.external_id == p))
        {
            out.push_str(&format!(
                "   (answering {}: “{}”)\n",
                parent.author,
                truncate(parent.body.lines().next().unwrap_or_default(), 200)
            ));
        }
        for line in c.body.trim().lines() {
            out.push_str(&format!("   > {line}\n"));
        }
        if !ids {
            if let Some(a) = &c.assessment {
                out.push_str(&format!("   Assessment: {}\n", a.trim()));
            }
            if let Some(r) = c.reply.as_deref().filter(|r| !r.trim().is_empty()) {
                out.push_str(&format!("   The reply that will be posted: {}\n", r.trim()));
            }
        }
        if let Some(url) = &c.url {
            out.push_str(&format!("   {url}\n"));
        }
        out.push('\n');
    }
    out.trim_end().to_owned()
}

/// The first http(s) URL in a command's output that looks like a pull request.
fn first_url(output: &str) -> Option<String> {
    let urls: Vec<&str> = output
        .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | ')'))
        .filter(|w| w.starts_with("https://") || w.starts_with("http://"))
        .collect();
    let looks = |u: &str| {
        ["/pull/", "/merge_requests/", "/pull-requests/"]
            .iter()
            .any(|p| u.contains(p))
    };
    urls.iter()
        .copied()
        .find(|u| looks(u))
        .or(urls.last().copied())
        .map(|u| u.trim_end_matches(['.', ',']).to_owned())
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.trim().lines().collect();
    let tail = lines[lines.len().saturating_sub(n)..].join("\n");
    if tail.is_empty() { "no output".into() } else { tail }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &s[..cut])
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_threads_newest_open_comment_decides_for_it() {
        let task = TaskId::new();
        let comment = |ext: &str, thread: Option<&str>, to: Option<&str>, rec: CommentAction| PrComment {
            id: PrCommentId::new(),
            task_id: task,
            pull_request: "acme/app#5".into(),
            external_id: ext.into(),
            thread: thread.map(Into::into),
            in_reply_to: to.map(Into::into),
            author: "ann".into(),
            body: ext.into(),
            path: None,
            line: None,
            url: None,
            verdict: None,
            resolved: false,
            ours: false,
            created_at: 0,
            seen_at: 0,
            assessment: Some("…".into()),
            recommendation: Some(rec),
            action: None,
            reply: None,
            sent_at: None,
            replied_at: None,
            done_at: None,
            notified_at: None,
        };
        let first = comment("r1", Some("t1"), None, CommentAction::Change);
        let mut second = comment("r2", Some("t1"), Some("r1"), CommentAction::Reply);
        // A conversation comment has no forge thread: one answering it is in its thread.
        let talk = comment("c7", None, None, CommentAction::Skip);
        let answer = comment("c8", None, Some("c7"), CommentAction::Reply);
        second.action = Some(CommentAction::Change);
        let mut all = vec![first.clone(), second.clone(), talk.clone(), answer.clone()];
        let actions = by_thread(&all);
        assert_eq!(actions[&first.id], (Some(CommentAction::Change), false));
        assert_eq!(actions[&second.id], (Some(CommentAction::Change), true));
        assert_eq!(actions[&talk.id], (Some(CommentAction::Reply), false));
        assert_eq!(actions[&answer.id], (Some(CommentAction::Reply), true));
        // Handed to the builder, the thread still answers once; a newer comment is decided apart.
        all[0].sent_at = Some(1);
        all[1].sent_at = Some(1);
        let newer = comment("r3", Some("t1"), Some("r1"), CommentAction::Reply);
        all.insert(2, newer.clone());
        let actions = by_thread(&all);
        assert_eq!(actions[&first.id], (Some(CommentAction::Change), false));
        assert_eq!(actions[&second.id], (Some(CommentAction::Change), true));
        assert_eq!(actions[&newer.id], (Some(CommentAction::Reply), true));
    }

    #[test]
    fn urls_from_command_output() {
        assert_eq!(
            first_url("Creating pull request for task-1 into main\n\nhttps://github.com/acme/app/pull/5\n").as_deref(),
            Some("https://github.com/acme/app/pull/5")
        );
        assert_eq!(
            first_url("see https://docs.example.com and (https://gl.test/g/a/-/merge_requests/3).").as_deref(),
            Some("https://gl.test/g/a/-/merge_requests/3")
        );
        assert_eq!(first_url("nothing here"), None);
    }

    mod forge {
        //! A GitHub that keeps what Stithy sends it.

        use std::sync::{Arc, Mutex};

        use axum::Router;
        use axum::extract::{Path, State};
        use axum::routing::{get, post};
        use serde_json::{Value, json};

        #[derive(Default)]
        pub struct Forge {
            pub opened: Vec<Value>,
            pub merged: bool,
            pub line_comments: Vec<Value>,
            pub talk: Vec<Value>,
            pub reviews: Vec<Value>,
            pub replies: Vec<(String, String)>,
            pub head: String,
            pub check_runs: Vec<Value>,
            /// The line threads resolved, by their first comment's id.
            pub resolved: Vec<u64>,
        }

        pub type Shared = Arc<Mutex<Forge>>;

        fn pull(f: &Forge) -> Value {
            json!({ "number": 5, "title": "Add div", "state": if f.merged { "closed" } else { "open" },
                    "draft": false, "merged_at": if f.merged { json!("2026-11-05T12:00:00Z") } else { Value::Null },
                    "html_url": "https://github.com/acme/app/pull/5", "head": { "sha": f.head } })
        }

        pub async fn serve(forge: Shared) -> String {
            let app = Router::new()
                .route(
                    "/repos/acme/app/pulls",
                    post(|State(f): State<Shared>, axum::Json(body): axum::Json<Value>| async move {
                        let mut f = f.lock().unwrap();
                        f.opened.push(body);
                        axum::Json(pull(&f))
                    }),
                )
                .route(
                    "/repos/acme/app/pulls/5",
                    get(|State(f): State<Shared>| async move { axum::Json(pull(&f.lock().unwrap())) }),
                )
                .route(
                    "/repos/acme/app/pulls/5/comments",
                    get(|State(f): State<Shared>| async move { axum::Json(json!(f.lock().unwrap().line_comments)) }),
                )
                .route(
                    "/repos/acme/app/issues/5/comments",
                    get(|State(f): State<Shared>| async move { axum::Json(json!(f.lock().unwrap().talk)) }).post(
                        |State(f): State<Shared>, axum::Json(body): axum::Json<Value>| async move {
                            let mut f = f.lock().unwrap();
                            f.replies.push(("conversation".into(), body["body"].as_str().unwrap().to_owned()));
                            axum::Json(json!({ "id": 900 + f.replies.len() }))
                        },
                    ),
                )
                .route(
                    "/repos/acme/app/pulls/5/reviews",
                    get(|State(f): State<Shared>| async move { axum::Json(json!(f.lock().unwrap().reviews)) }),
                )
                .route(
                    "/repos/acme/app/pulls/5/comments/{root}/replies",
                    post(
                        |State(f): State<Shared>, Path(root): Path<u64>, axum::Json(body): axum::Json<Value>| async move {
                            let mut f = f.lock().unwrap();
                            f.replies.push((format!("thread {root}"), body["body"].as_str().unwrap().to_owned()));
                            axum::Json(json!({ "id": 800 + f.replies.len() }))
                        },
                    ),
                )
                .route(
                    "/repos/acme/app/commits/{sha}/check-runs",
                    get(|State(f): State<Shared>| async move {
                        axum::Json(json!({ "check_runs": f.lock().unwrap().check_runs }))
                    }),
                )
                .route(
                    "/repos/acme/app/commits/{sha}/status",
                    get(|| async { axum::Json(json!({ "state": "pending", "total_count": 0 })) }),
                )
                .route(
                    "/graphql",
                    post(|State(f): State<Shared>| async move {
                        let f = f.lock().unwrap();
                        let threads: Vec<Value> = f
                            .line_comments
                            .iter()
                            .filter(|c| c["in_reply_to_id"].is_null())
                            .map(|c| {
                                let id = c["id"].as_u64().unwrap();
                                json!({ "isResolved": f.resolved.contains(&id), "comments": { "nodes": [{ "databaseId": id }] } })
                            })
                            .collect();
                        axum::Json(json!({ "data": { "repository": { "pullRequest": { "reviewThreads": {
                            "nodes": threads, "pageInfo": { "hasNextPage": false, "endCursor": null } } } } } }))
                    }),
                )
                .with_state(forge);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            format!("http://{addr}")
        }
    }

    #[tokio::test]
    async fn a_pull_request_from_opening_to_merge() {
        use std::sync::{Arc, Mutex};

        use serde_json::json;
        use stithy_core::library::{LibraryItem, example_code_reviewer};
        use stithy_core::{ImportOptions, Workflow};

        use crate::services::SourceInput;
        use crate::services::workflow::Origin;
        use crate::services::workflow::tests::{session_with_role, setup};

        let h = setup().await;
        let forge: forge::Shared = Arc::new(Mutex::new(forge::Forge::default()));
        let base = forge::serve(forge.clone()).await;
        // The project's remote: a bare repository next to it.
        let remote = tempfile::tempdir().unwrap();
        let git = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git(remote.path(), &["init", "--bare", "-q"]);
        git(
            &h.project.path,
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        h.imports
            .create(
                &h.project,
                SourceInput {
                    tracker: "github".into(),
                    name: String::new(),
                    base_url: base,
                    username: String::new(),
                    token: Some("tok".into()),
                    query: "acme/app".into(),
                    options: ImportOptions {
                        issues: false,
                        ..ImportOptions::default()
                    },
                    target_state: None,
                    workflow_rules: Vec::new(),
                    label_map: Vec::new(),
                    import_labels: false,
                    extra_labels: Vec::new(),
                    poll_minutes: 0,
                    enabled: true,
                },
            )
            .await
            .unwrap();
        h.store
            .library()
            .create(&LibraryItem {
                id: stithy_core::LibraryItemId::new(),
                project_id: None,
                name: "code-reviewer".into(),
                spec: example_code_reviewer(),
                created_by: h.user.id,
                created_at: 0,
                updated_at: 0,
            })
            .await
            .unwrap();
        h.tasks
            .set_default_definition(&h.project, &Workflow::pull_request_flow(), "test")
            .await
            .unwrap();
        let prs = h.engine.pull_requests().clone();

        // Built, reviewed and accepted: pushed and opened.
        let task = h
            .tasks
            .create(&h.project, "Add div", "Division for calc.", &[], None, "test")
            .await
            .unwrap();
        h.engine
            .press(task.id, "start", None, None, "u", Origin::User)
            .await
            .unwrap();
        let wt = h
            .store
            .worktrees()
            .get(h.tasks.get(task.id).await.unwrap().worktree_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        std::fs::write(wt.path.join("calc.py"), "def div(a, b):\n    return a / b\n").unwrap();
        let review = |summary: &'static str| {
            let h = &h;
            let wt = &wt;
            async move {
                h.agent_turn(&session_with_role(h, task.id, "builder").await, summary)
                    .await;
                h.wait_for_state(task.id, "review:ai").await;
                let reviewer = session_with_role(h, task.id, "reviewer").await;
                h.engine
                    .press(
                        task.id,
                        "approve",
                        None,
                        None,
                        &format!("agent:#{}", reviewer.number),
                        Origin::Agent,
                    )
                    .await
                    .unwrap();
                h.wait_for_state(task.id, "review:yours").await;
                h.engine
                    .press(task.id, "accept", None, None, "u", Origin::User)
                    .await
                    .unwrap();
                // An agent commits the work; Push waits until you can check the commits.
                h.wait_for_state(task.id, "pull_request:committing").await;
                let early = h
                    .engine
                    .press(task.id, "push", None, None, "u", Origin::User)
                    .await
                    .unwrap_err();
                assert!(early.to_string().contains("does not apply"), "{early}");
                let committer = session_with_role(h, task.id, "committer").await;
                let prompt = h.host.created.lock().unwrap().last().unwrap().1.last().unwrap().clone();
                assert!(
                    prompt.contains("Commit the work") && prompt.contains("Don't push"),
                    "{prompt}"
                );
                h.agent_turn(&committer, "1 commit.").await;
                h.wait_for_state(task.id, "pull_request:commits").await;
                // Something is still uncommitted: the push fails and the task stays to be checked.
                assert!(
                    h.engine
                        .press(task.id, "push", None, None, "u", Origin::User)
                        .await
                        .is_err()
                );
                let back = h.tasks.get(task.id).await.unwrap();
                assert_eq!(back.stage.as_deref(), Some("commits"));
                git(&wt.path, &["add", "-A"]);
                git(
                    &wt.path,
                    &[
                        "-c",
                        "user.name=T",
                        "-c",
                        "user.email=t@example.com",
                        "commit",
                        "-qm",
                        summary,
                    ],
                );
                h.engine
                    .press(task.id, "push", None, None, "u", Origin::User)
                    .await
                    .unwrap();
                h.wait_for_state(task.id, "pull_request:open").await
            }
        };
        let task = review("Added div.").await;
        let branch = wt.branch.clone().unwrap();
        let pushed = git(remote.path(), &["rev-parse", &format!("refs/heads/{branch}")]);
        assert_eq!(
            pushed,
            git(&wt.path, &["rev-parse", "HEAD"]),
            "the work is committed and pushed"
        );
        let opened = forge.lock().unwrap().opened.clone();
        assert_eq!(opened.len(), 1);
        assert_eq!(
            (opened[0]["head"].as_str(), opened[0]["title"].as_str()),
            (Some(branch.as_str()), Some("Add div"))
        );
        assert_eq!(opened[0]["body"], "Added div.", "the builder's summary describes it");
        let link = task.links.iter().find(|l| l.kind == LinkKind::PullRequest).unwrap();
        assert_eq!(link.external_id, "acme/app#5");
        let project = h.project.clone();
        forge.lock().unwrap().head = pushed.clone();
        assert!(
            h.engine.check_pull_request(&project, &task).await.unwrap().is_empty(),
            "our own push"
        );

        // A colleague pushes to the branch: their commit comes into the worktree.
        let colleague = tempfile::tempdir().unwrap();
        git(
            colleague.path(),
            &["clone", "-q", "--branch", &branch, remote.path().to_str().unwrap(), "."],
        );
        std::fs::write(colleague.path().join("README"), "calc\n").unwrap();
        git(colleague.path(), &["add", "README"]);
        git(
            colleague.path(),
            &[
                "-c",
                "user.name=Ann",
                "-c",
                "user.email=ann@example.com",
                "commit",
                "-qm",
                "Readme",
            ],
        );
        git(colleague.path(), &["push", "-q", "origin", &branch]);
        forge.lock().unwrap().head = git(colleague.path(), &["rev-parse", "HEAD"]);
        assert_eq!(
            h.engine.check_pull_request(&project, &task).await.unwrap(),
            [PrEvent::Commits]
        );
        assert!(wt.path.join("README").exists(), "fast-forwarded");
        assert!(
            h.engine.check_pull_request(&project, &task).await.unwrap().is_empty(),
            "once"
        );

        // Reviewers comment: the triage agent gets them.
        {
            let mut f = forge.lock().unwrap();
            f.line_comments.push(json!({ "id": 1, "in_reply_to_id": null, "user": { "login": "ann" },
                "body": "Handle b == 0", "path": "calc.py", "line": 2, "original_line": 2,
                "html_url": "https://github.com/acme/app/pull/5#discussion_r1", "created_at": "2026-11-05T10:00:00Z" }));
            f.talk.push(json!({ "id": 7, "user": { "login": "bob" }, "body": "Why not use a library?",
                "html_url": "https://github.com/acme/app/pull/5#issuecomment-7", "created_at": "2026-11-05T10:05:00Z" }));
        }
        let events = h.engine.check_pull_request(&project, &task).await.unwrap();
        assert_eq!(events, [PrEvent::Comments]);
        let triager = session_with_role(&h, task.id, "triager").await;
        let prompt = h.host.created.lock().unwrap().last().unwrap().1.last().unwrap().clone();
        assert!(
            prompt.contains("Handle b == 0") && prompt.contains("on calc.py:2"),
            "{prompt}"
        );
        assert!(
            prompt.contains("Why not use a library?") && prompt.contains("[id "),
            "{prompt}"
        );
        // Seen and handed on: the next look finds nothing new.
        assert!(h.engine.check_pull_request(&project, &task).await.unwrap().is_empty());

        let comments = prs.comments(task.id).await.unwrap();
        let (zero, library) = (comments[0].id, comments[1].id);
        let assessed = |id, recommendation, reply: &str| Assessment {
            id,
            assessment: "Right".into(),
            recommendation,
            reply: Some(reply.into()),
        };
        prs.assess(
            &task,
            &[
                assessed(zero, CommentAction::Change, "Handled in {{commit}}."),
                assessed(library, CommentAction::Reply, "It's one line; a library is too much."),
            ],
        )
        .await
        .unwrap();
        h.agent_turn(&triager, "1 comment needs a code change.").await;
        let task = h.wait_for_state(task.id, "pull_request:comments").await;

        // "Only reply" posts the reply; the comment set to change the code keeps the task at the comments.
        h.engine
            .press(task.id, "reply_only", None, None, "u", Origin::User)
            .await
            .unwrap();
        let task = h.wait_for_state(task.id, "pull_request:comments").await;
        assert_eq!(forge.lock().unwrap().replies.len(), 1, "the reply only");
        assert!(prs.comments(task.id).await.unwrap()[0].is_open(), "the change waits");
        assert!(
            h.tasks
                .events(task.id)
                .await
                .unwrap()
                .iter()
                .any(|e| e.message.starts_with("1 comment is still set to “Change code”")),
        );

        // The user keeps the agent's picks and changes the code: the builder that did the work gets the comment.
        let builder = session_with_role(&h, task.id, "builder").await;
        assert!(builder.state.is_running(), "the builder waits through the pull request");
        let started = h.host.created.lock().unwrap().len();
        h.engine
            .press(
                task.id,
                "address",
                Some("Raise ValueError.".into()),
                None,
                "u",
                Origin::User,
            )
            .await
            .unwrap();
        h.wait_for_state(task.id, "building").await;
        assert_eq!(h.host.created.lock().unwrap().len(), started, "no new builder");
        assert_eq!(session_with_role(&h, task.id, "builder").await.id, builder.id);
        let prompt = h.host.sent.lock().unwrap().last().unwrap().clone();
        assert!(
            prompt.contains("Handle b == 0") && prompt.contains("Raise ValueError."),
            "{prompt}"
        );
        assert!(
            !prompt.contains("Why not use a library?"),
            "only the comments to change: {prompt}"
        );
        assert!(prs.comments(task.id).await.unwrap()[0].sent_at.is_some());

        // Reviewed again and accepted: pushed, and the replies posted.
        std::fs::write(
            wt.path.join("calc.py"),
            "def div(a, b):\n    if b == 0:\n        raise ValueError\n    return a / b\n",
        )
        .unwrap();
        let task = review("Raises on zero.").await;
        let head = git(&wt.path, &["rev-parse", "HEAD"]);
        assert_eq!(
            git(remote.path(), &["rev-parse", &format!("refs/heads/{branch}")]),
            head
        );
        forge.lock().unwrap().head = head.clone();
        assert_eq!(forge.lock().unwrap().opened.len(), 1, "the open pull request is kept");
        let replies = forge.lock().unwrap().replies.clone();
        assert_eq!(replies.len(), 2, "{replies:?}");
        assert_eq!(
            replies[0],
            (
                "conversation".into(),
                "> Why not use a library?\n\n@bob It's one line; a library is too much.".into()
            )
        );
        assert_eq!(replies[1], ("thread 1".into(), format!("Handled in {}.", &head[..8])));
        let all = prs.comments(task.id).await.unwrap();
        assert!(all.iter().all(|c| !c.is_open()), "{all:?}");
        // The checks: each outcome once per commit, which failed as the input.
        let run = |name: &str, status: &str, conclusion: Option<&str>| {
            json!({ "name": name, "status": status, "conclusion": conclusion,
                    "html_url": format!("https://github.com/acme/app/runs/{name}") })
        };
        forge.lock().unwrap().check_runs = vec![
            run("build", "completed", Some("success")),
            run("e2e", "in_progress", None),
        ];
        assert_eq!(h.engine.check_pull_request(&project, &task).await.unwrap(), []);
        forge.lock().unwrap().check_runs = vec![
            run("build", "completed", Some("success")),
            run("e2e", "completed", Some("failure")),
        ];
        assert_eq!(
            h.engine.check_pull_request(&project, &task).await.unwrap(),
            [PrEvent::ChecksFailed]
        );
        assert_eq!(h.engine.check_pull_request(&project, &task).await.unwrap(), []);
        assert!(
            h.tasks
                .events(task.id)
                .await
                .unwrap()
                .iter()
                .any(|e| e.message == "Checks failed on pull request acme/app#5: e2e")
        );
        let link = h.tasks.get(task.id).await.unwrap().links[0].clone();
        assert_eq!(link.ci.as_deref(), Some("failure"));
        // Run again on the same commit, it passes.
        forge.lock().unwrap().check_runs = vec![
            run("build", "completed", Some("success")),
            run("e2e", "completed", Some("success")),
        ];
        assert_eq!(
            h.engine.check_pull_request(&project, &task).await.unwrap(),
            [PrEvent::ChecksPassed]
        );

        // An approval with a text asks for nothing: no triage.
        let started = h.host.created.lock().unwrap().len();
        forge
            .lock()
            .unwrap()
            .reviews
            .push(json!({ "id": 31, "user": { "login": "ann" }, "body": "Fine as it is.",
            "state": "APPROVED", "html_url": "https://github.com/acme/app/pull/5#pullrequestreview-31",
            "submitted_at": "2026-11-05T10:58:00Z" }));
        assert_eq!(
            h.engine.check_pull_request(&project, &task).await.unwrap(),
            [PrEvent::Approved]
        );
        assert_eq!(h.host.created.lock().unwrap().len(), started, "no triager");

        // A comment just written waits for the ones that may follow it: no agent yet.
        let just_now = jiff::Timestamp::now().to_string();
        forge
            .lock()
            .unwrap()
            .line_comments
            .push(json!({ "id": 2, "in_reply_to_id": null, "user": { "login": "cy" },
            "body": "Typo in the docstring", "path": "calc.py", "line": 1, "original_line": 1,
            "html_url": "https://github.com/acme/app/pull/5#discussion_r2", "created_at": just_now }));
        let events = h.engine.check_pull_request(&project, &task).await.unwrap();
        assert!(!events.contains(&PrEvent::Comments), "{events:?}");
        assert_eq!(h.host.created.lock().unwrap().len(), started, "no triager yet");
        // A comment the reviewer resolves on the forge before anyone took it on needs nothing more;
        // reopened there, it asks again.
        forge.lock().unwrap().line_comments.last_mut().unwrap()["created_at"] = json!("2026-11-05T10:59:00Z");
        h.engine.check_pull_request(&project, &task).await.unwrap();
        let typo = |all: Vec<PrComment>| all.into_iter().find(|c| c.body == "Typo in the docstring").unwrap();
        assert!(typo(prs.comments(task.id).await.unwrap()).is_open());
        forge.lock().unwrap().resolved.push(2);
        h.engine.check_pull_request(&project, &task).await.unwrap();
        let resolved = typo(prs.comments(task.id).await.unwrap());
        assert!(resolved.resolved && !resolved.is_open(), "{resolved:?}");
        forge.lock().unwrap().resolved.clear();
        h.engine.check_pull_request(&project, &task).await.unwrap();
        let reopened = typo(prs.comments(task.id).await.unwrap());
        assert!(!reopened.resolved && reopened.is_open(), "{reopened:?}");
        // The answered thread, resolved on the forge, stays as it was: dealt with.
        forge.lock().unwrap().resolved.push(1);
        h.engine.check_pull_request(&project, &task).await.unwrap();
        let zero = prs
            .comments(task.id)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.body == "Handle b == 0")
            .unwrap();
        assert!(zero.resolved && zero.replied_at.is_some());

        // Its own replies come back on the next look, and aren't new.
        {
            let mut f = forge.lock().unwrap();
            f.line_comments.push(json!({ "id": 801, "in_reply_to_id": 1, "user": { "login": "me" },
                "body": format!("Handled in {}.", &head[..8]), "path": "calc.py", "line": 2, "original_line": 2,
                "html_url": "https://github.com/acme/app/pull/5#discussion_r801", "created_at": "2026-11-05T11:00:00Z" }));
            f.merged = true;
        }

        // Merged: done.
        let events = h.engine.check_pull_request(&project, &task).await.unwrap();
        assert_eq!(events, [PrEvent::Merged]);
        let task = h.wait_for_state(task.id, "done").await;
        assert_eq!(task.links[0].state, "merged");
        let log = h.tasks.events(task.id).await.unwrap();
        for line in [
            "Opened pull request acme/app#5",
            "2 new comments on the pull request from ann, bob",
            "Posted 1 reply on acme/app#5",
            "ann approved the pull request: Fine as it is.",
            "1 comment resolved on the pull request, nothing left to do",
            "1 comment reopened on the pull request",
        ] {
            assert!(
                log.iter().any(|e| e.message.contains(line)),
                "{line}: {:?}",
                log.iter().map(|e| &e.message).collect::<Vec<_>>()
            );
        }
    }

    #[tokio::test]
    async fn a_branch_behind_main_and_its_checks_fire_branch_activity() {
        use std::sync::{Arc, Mutex};

        use serde_json::json;
        use stithy_core::{BranchEvent, Edge, ImportOptions, Node, PressedBy, Step, Workflow};

        use crate::services::SourceInput;
        use crate::services::workflow::Origin;
        use crate::services::workflow::tests::setup;

        let h = setup().await;
        let forge: forge::Shared = Arc::new(Mutex::new(forge::Forge::default()));
        let base_url = forge::serve(forge.clone()).await;
        let remote = tempfile::tempdir().unwrap();
        let git = |dir: &std::path::Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git(remote.path(), &["init", "--bare", "-q"]);
        let main = git(&h.project.path, &["symbolic-ref", "--short", "HEAD"]);
        git(
            &h.project.path,
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        git(
            &h.project.path,
            &["push", "-q", "origin", &format!("HEAD:refs/heads/{main}")],
        );
        h.imports
            .create(
                &h.project,
                SourceInput {
                    tracker: "github".into(),
                    name: String::new(),
                    base_url,
                    username: String::new(),
                    token: Some("tok".into()),
                    query: "acme/app".into(),
                    options: ImportOptions {
                        issues: false,
                        ..ImportOptions::default()
                    },
                    target_state: None,
                    workflow_rules: Vec::new(),
                    label_map: Vec::new(),
                    import_labels: false,
                    extra_labels: Vec::new(),
                    poll_minutes: 0,
                    enabled: true,
                },
            )
            .await
            .unwrap();
        let node = |id: &str, label: Option<&str>, step: Step| Node {
            id: id.into(),
            state: stithy_core::ANY_STATE.into(),
            label: label.map(Into::into),
            x: 0.0,
            y: 0.0,
            stages: Vec::new(),
            step,
        };
        let mut wf = Workflow::simple();
        wf.nodes = vec![
            node(
                "start",
                Some("Start"),
                Step::Button {
                    input: None,
                    by: PressedBy::People,
                },
            ),
            node("wt", None, Step::EnsureWorktree { name: None, base: None }),
            node(
                "behind",
                None,
                Step::Branch {
                    on: vec![BranchEvent::Behind],
                },
            ),
            node(
                "to-review",
                None,
                Step::MoveTo {
                    to: "review".into(),
                    stage: None,
                },
            ),
            node(
                "failed",
                None,
                Step::Branch {
                    on: vec![BranchEvent::ChecksFailed],
                },
            ),
            node(
                "to-progress",
                None,
                Step::MoveTo {
                    to: "in_progress".into(),
                    stage: None,
                },
            ),
        ];
        let edge = |from: &str, to: &str| Edge::then(from, to);
        wf.edges = vec![
            edge("start", "wt"),
            edge("behind", "to-review"),
            edge("failed", "to-progress"),
        ];
        h.tasks.set_default_definition(&h.project, &wf, "test").await.unwrap();
        let task = h.tasks.create(&h.project, "Div", "", &[], None, "test").await.unwrap();
        h.engine
            .press(task.id, "start", None, None, "u", Origin::User)
            .await
            .unwrap();
        let task = h.tasks.get(task.id).await.unwrap();
        let wt = h
            .store
            .worktrees()
            .get(task.worktree_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        let project = h.project.clone();
        let both = [
            BranchEvent::Behind,
            BranchEvent::ChecksFailed,
            BranchEvent::ChecksPassed,
        ];

        // Up to date and not pushed: nothing.
        assert_eq!(h.engine.check_branch(&project, &task, &both).await.unwrap(), []);
        // Main moves on: behind, once for that commit.
        std::fs::write(h.project.path.join("new.txt"), "x").unwrap();
        git(&h.project.path, &["add", "new.txt"]);
        git(
            &h.project.path,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "New file on main",
            ],
        );
        git(
            &h.project.path,
            &["push", "-q", "origin", &format!("HEAD:refs/heads/{main}")],
        );
        // A fetch only every two minutes: this first look fetches.
        assert_eq!(
            h.engine
                .check_branch(&project, &task, &[BranchEvent::Behind])
                .await
                .unwrap(),
            [BranchEvent::Behind]
        );
        h.wait_for_state(task.id, "review").await;
        assert_eq!(
            h.engine
                .check_branch(&project, &task, &[BranchEvent::Behind])
                .await
                .unwrap(),
            []
        );
        let events = h.tasks.events(task.id).await.unwrap();
        let lacks = format!("{main} has 1 new commit that {} lacks", wt.branch.as_deref().unwrap());
        assert!(events.iter().any(|e| e.message == lacks), "{events:?}");

        // Pushed, without a pull request: its checks, once per head and outcome.
        let branch = wt.branch.clone().unwrap();
        git(
            &wt.path,
            &["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")],
        );
        git(
            &wt.path,
            &[
                "fetch",
                "-q",
                "origin",
                &format!("+refs/heads/{branch}:refs/remotes/origin/{branch}"),
            ],
        );
        let run = |name: &str, conclusion: &str| {
            json!({ "name": name, "status": "completed", "conclusion": conclusion,
                    "html_url": format!("https://github.com/acme/app/runs/{name}") })
        };
        forge.lock().unwrap().check_runs = vec![run("build", "success"), run("tests", "failure")];
        let checks = [BranchEvent::ChecksFailed, BranchEvent::ChecksPassed];
        assert_eq!(
            h.engine.check_branch(&project, &task, &checks).await.unwrap(),
            [BranchEvent::ChecksFailed]
        );
        h.wait_for_state(task.id, "in_progress").await;
        assert_eq!(h.engine.check_branch(&project, &task, &checks).await.unwrap(), []);
        forge.lock().unwrap().check_runs = vec![run("build", "success"), run("tests", "success")];
        assert_eq!(
            h.engine.check_branch(&project, &task, &checks).await.unwrap(),
            [BranchEvent::ChecksPassed]
        );
    }
}
