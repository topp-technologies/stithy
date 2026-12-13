//! Tools agents get from Stithy (over MCP for Claude Code, as pi extension
//! tools for pi): read and document their task, run agent-enabled workflow
//! buttons, and delegate work to separate sessions they can coordinate.

mod assistant;

use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use stithy_core::{
    AgentSession, DiffSide, HarnessId, LinkKind, Relation, ReplyKind, ReviewComment, SessionState, Task, Worktree,
};

use super::plugins::{PluginService, PluginTool};
use super::workflow::Origin;
use super::{
    AgentComment, AssistantService, ImportService, LibraryService, NewSession, ProjectService, ReviewService,
    ServiceError, ServiceResult, SessionManager, TaskService, ThreadActor, WorkflowEngine,
};

/// The tools of an agent a Decide step started.
const DECIDER_TOOLS: &[&str] = &["get_task", "get_task_document", "choose", "report_failure"];

/// How deep spawned sessions may nest (a helper's helper is the limit).
const MAX_SPAWN_DEPTH: usize = 2;
/// Spawned sessions one agent runs at the same time.
const MAX_SPAWNED_RUNNING: usize = 3;
/// The longest `wait_for_session` waits.
const MAX_WAIT_SECS: u64 = 900;
/// The tool a library agent hands work to its sub-agents with.
const SUBAGENT_TOOL: &str = "run_subagent";

#[derive(Debug, Serialize)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

/// A tool as a session is offered it: Stithy's own, or a plugin's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolView {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

impl From<ToolSpec> for ToolView {
    fn from(s: ToolSpec) -> Self {
        Self {
            name: s.name.to_owned(),
            description: s.description.to_owned(),
            input_schema: s.input_schema,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ToolOutput {
    pub text: String,
    pub is_error: bool,
}

#[derive(Clone)]
pub struct AgentTools {
    tasks: TaskService,
    sessions: SessionManager,
    projects: ProjectService,
    engine: WorkflowEngine,
    imports: ImportService,
    reviews: ReviewService,
    assistant: AssistantService,
    library: LibraryService,
    /// The tool plugins; none in tests that don't need them.
    plugins: Option<PluginService>,
    /// The plugin collections, for the assistant's plugin work.
    collections: Option<crate::services::collections::Collections>,
}

impl AgentTools {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tasks: TaskService,
        sessions: SessionManager,
        projects: ProjectService,
        engine: WorkflowEngine,
        imports: ImportService,
        reviews: ReviewService,
        assistant: AssistantService,
        library: LibraryService,
    ) -> Self {
        Self {
            tasks,
            sessions,
            projects,
            engine,
            imports,
            reviews,
            assistant,
            library,
            plugins: None,
            collections: None,
        }
    }

    /// Lets the assistant develop plugins in the person's collections.
    pub fn with_collections(mut self, collections: crate::services::collections::Collections) -> Self {
        self.collections = Some(collections);
        self
    }

    /// Offers the tools of the plugins used in a session's project too.
    pub fn with_plugins(mut self, plugins: PluginService) -> Self {
        self.plugins = Some(plugins);
        self
    }

    /// The plugin tools an ordinary agent of `session` gets: those of the
    /// plugins used in its project, but what its library agent and step leave
    /// out; none for the assistants and a decider, whose tools are Stithy's alone.
    async fn plugin_tools(&self, session: &AgentSession) -> ServiceResult<Vec<PluginTool>> {
        let Some(plugins) = &self.plugins else {
            return Ok(Vec::new());
        };
        // The assistant has them too; a decider only decides.
        if session.is_decider() {
            return Ok(Vec::new());
        }
        let off = self.sessions.tools_off(session.id).await?;
        let who = plugins.who(session.user_id).await?;
        Ok(plugins
            .tools_for(session.project_id, &who)
            .into_iter()
            .filter(|t| !off.iter().any(|o| *o == t.name || *o == t.plugin))
            .collect())
    }

    /// The tools of a session: the assistant's (on a board or on a task), or
    /// a task agent's.
    pub async fn specs_for(&self, session: &AgentSession) -> ServiceResult<Vec<ToolView>> {
        let own = self.own_specs(session);
        let subagents = self.subagent_tool(session).await?;
        let plugins = self.plugin_tools(session).await?.into_iter().map(|t| ToolView {
            name: t.name,
            description: t.description,
            input_schema: t.input,
        });
        Ok(own
            .into_iter()
            .map(ToolView::from)
            .chain(subagents)
            .chain(plugins)
            .collect())
    }

    /// `run_subagent`, for a library agent with sub-agents, whatever its harness.
    async fn subagent_tool(&self, session: &AgentSession) -> ServiceResult<Option<ToolView>> {
        if session.agent.is_none() || session.is_decider() {
            return Ok(None);
        }
        let kit = self.sessions.kit(session).await?;
        if kit.subagents.is_empty() {
            return Ok(None);
        }
        let list: Vec<String> = kit
            .subagents
            .iter()
            .map(|s| format!("- {}: {}", s.name, s.description))
            .collect();
        let names: Vec<&str> = kit.subagents.iter().map(|s| s.name.as_str()).collect();
        Ok(Some(ToolView {
            name: SUBAGENT_TOOL.into(),
            description: format!(
                "Hand a piece of work to one of your sub-agents and wait for its answer. It runs as a \
                 session of its own in your worktree, which the user can watch, and starts without your \
                 context: give it complete instructions. Your sub-agents:\n{}",
                list.join("\n")
            ),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "agent": { "type": "string", "enum": names },
                    "prompt": { "type": "string", "description": "Complete instructions" },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": MAX_WAIT_SECS }
                },
                "required": ["agent", "prompt"]
            }),
        }))
    }

    /// Starts one of the caller's sub-agents and waits for its answer.
    async fn run_subagent(&self, caller: &AgentSession, args: &Value) -> ServiceResult<String> {
        let name = str_arg(args, "agent")?;
        let kit = self.sessions.kit(caller).await?;
        if !kit.subagents.iter().any(|s| s.name == name) {
            let names: Vec<&str> = kit.subagents.iter().map(|s| s.name.as_str()).collect();
            return Err(ServiceError::Invalid(if names.is_empty() {
                "you have no sub-agents".into()
            } else {
                format!("{name} isn't one of your sub-agents ({})", names.join(", "))
            }));
        }
        let spawn = json!({ "prompt": str_arg(args, "prompt")?, "agent": name, "title": name });
        let (child, _) = self.spawn_child(caller, &spawn).await?;
        let timeout = args
            .get("timeout_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(MAX_WAIT_SECS)
            .clamp(1, MAX_WAIT_SECS);
        self.wait_for(child, timeout).await
    }

    /// Waits until a spawned session finishes its turn or needs attention: its
    /// state and final message.
    async fn wait_for(&self, child: AgentSession, timeout: u64) -> ServiceResult<String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
        let mut session = child;
        // A just-prompted session may still show its previous idle state.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        loop {
            session = self.sessions.get(session.id).await?;
            let busy = matches!(session.state, SessionState::Working | SessionState::Starting);
            if !busy || tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let last = self.sessions.last_message(session.id).await?.unwrap_or_default();
        let status = match session.state {
            SessionState::Working | SessionState::Starting => {
                "still working (timed out waiting; wait_for_session waits on)"
            }
            SessionState::Waiting => "waiting for the user (permission or question)",
            SessionState::Idle => "finished its turn",
            SessionState::Exited => "exited",
        };
        Ok(format!(
            "Session #{} {status}.\n\nLast message:\n{last}",
            session.number
        ))
    }

    /// Stithy's own tools for a session.
    fn own_specs(&self, session: &AgentSession) -> Vec<ToolSpec> {
        if session.is_board_assistant() || session.is_task_assistant() {
            assistant::specs(session, self.sessions.asks_natively(&session.harness))
        } else if session.is_decider() {
            // It looks and chooses; the work is the other agents'.
            Self::specs()
                .into_iter()
                .filter(|s| DECIDER_TOOLS.contains(&s.name))
                .collect()
        } else {
            // Agents with their own question tool use it; Stithy takes it over.
            Self::specs()
                .into_iter()
                .filter(|s| s.name != "choose")
                .filter(|s| s.name != "ask_user" || !self.sessions.asks_natively(&session.harness))
                .collect()
        }
    }

    /// The task's worktree, where its review comments are.
    async fn review_worktree(&self, caller: &AgentSession) -> ServiceResult<(Task, Worktree)> {
        let task = self.task(caller).await?;
        let project = self.projects.project(task.project_id).await?;
        let worktree = match task.worktree_id {
            Some(id) => self.projects.get_worktree(&project, id).await?,
            None => self.projects.get_worktree(&project, caller.worktree_id).await?,
        };
        Ok((task, worktree))
    }

    /// The comment `args.id` names, on the task's worktree.
    async fn thread(&self, worktree: &Worktree, args: &Value) -> ServiceResult<ReviewComment> {
        let id = str_arg(args, "id")?
            .trim()
            .parse()
            .map_err(|_| ServiceError::Invalid("`id` is a review comment's id".into()))?;
        self.reviews
            .get_comment(worktree, id)
            .await
            .map_err(|_| ServiceError::Invalid("no review comment on this task has that id".into()))
    }

    pub fn specs() -> Vec<ToolSpec> {
        let obj =
            |props: Value, required: &[&str]| json!({ "type": "object", "properties": props, "required": required });
        vec![
            ToolSpec {
                name: "get_task",
                description: "Get the Stithy task this session works on: title, description, workflow state, \
                              documents and the workflow buttons you may press.",
                input_schema: obj(json!({}), &[]),
            },
            ToolSpec {
                name: "get_task_document",
                description: "Read a task document (e.g. \"plan\"). Returns the latest version unless `version` is given.",
                input_schema: obj(
                    json!({
                        "name": { "type": "string", "description": "Document name, e.g. plan" },
                        "version": { "type": "integer", "minimum": 1 }
                    }),
                    &["name"],
                ),
            },
            ToolSpec {
                name: "set_task_document",
                description: "Save a new version of a task document (Markdown), e.g. the implementation plan \
                              under the name \"plan\". The user reviews documents in Stithy.",
                input_schema: obj(
                    json!({
                        "name": { "type": "string", "description": "a-z, 0-9, _ or -; e.g. plan, summary" },
                        "content": { "type": "string", "description": "Markdown" }
                    }),
                    &["name", "content"],
                ),
            },
            ToolSpec {
                name: "add_task_output",
                description: "Attach something you produced to the task, so the user sees it in its timeline: a \
                              test run's output, a screenshot, a file. Give `path` (a file in your working \
                              directory: png/jpg/gif/webp show as pictures, text as a log) or `content` (text, \
                              saved as a log). The same name again adds a new version. At most 5 MB.",
                input_schema: obj(
                    json!({
                        "name": { "type": "string", "description": "a-z, 0-9, _ or -; e.g. test-log, screenshot" },
                        "path": { "type": "string", "description": "A file in your working directory" },
                        "content": { "type": "string", "description": "Text, e.g. a test run's output" },
                        "kind": { "type": "string", "enum": ["log", "image", "file"] }
                    }),
                    &["name"],
                ),
            },
            ToolSpec {
                name: "add_task_note",
                description: "Add a note to the task's activity log: progress, decisions, findings worth keeping.",
                input_schema: obj(json!({ "text": { "type": "string" } }), &["text"]),
            },
            ToolSpec {
                name: "report_failure",
                description: "Say that you couldn't do what you were asked (e.g. the tests still fail, the cause \
                              isn't found, something you need is missing), with why. Your turn then ends as \
                              failed rather than done: the workflow takes its \"Agent failed\" way instead of \
                              moving the task on, an automation its \"If it fails\" branch. Call it once, \
                              explain in your answer too, then end your turn. A new turn starts without it.",
                input_schema: obj(
                    json!({ "reason": { "type": "string", "description": "Why, in a sentence or two; it is passed on to what follows." } }),
                    &["reason"],
                ),
            },
            ToolSpec {
                name: "choose",
                description: "Take one of the ways the workflow asked you to decide between (the names in your \
                              prompt), with why in a sentence. Call it once, then end your turn: the workflow \
                              goes on that way.",
                input_schema: obj(
                    json!({
                        "choice": { "type": "string", "description": "The way's name, as your prompt lists it" },
                        "reason": { "type": "string", "description": "Why, in a sentence; the task's activity shows it." }
                    }),
                    &["choice", "reason"],
                ),
            },
            ToolSpec {
                name: "add_task_link",
                description: "Link the task to a pull/merge request or an issue tracker ticket, e.g. the pull \
                              request you opened for it. GitHub, GitLab and Jira URLs are recognised; for other \
                              URLs pass `kind`. Links show as badges on the task's card.",
                input_schema: obj(
                    json!({
                        "url": { "type": "string" },
                        "title": { "type": "string" },
                        "kind": { "type": "string", "enum": ["pull_request", "ticket"] }
                    }),
                    &["url"],
                ),
            },
            ask_user_spec(),
            ToolSpec {
                name: "press_task_button",
                description: "Press a workflow button of the task that allows agents (see get_task), \
                              e.g. to move it on to the next state.",
                input_schema: obj(
                    json!({
                        "button": { "type": "string", "description": "Button id" },
                        "input": { "type": "string", "description": "Text for buttons that ask for input" }
                    }),
                    &["button"],
                ),
            },
            ToolSpec {
                name: "add_review_comment",
                description: "Comment on lines of the task's code, as a reviewer: the comment shows next to those \
                              lines in the task's changes and goes to the builder when you request changes; you \
                              can't approve while it is open, so comment only on what the builder should answer. \
                              Line numbers \
                              are the file's as it is now (side \"new\"), or the base's for removed lines (\"old\").",
                input_schema: obj(
                    json!({
                        "path": { "type": "string", "description": "Path relative to the worktree" },
                        "line": { "type": "integer", "description": "First line, from 1" },
                        "end_line": { "type": "integer", "description": "Last line, for a range" },
                        "side": { "type": "string", "enum": ["new", "old"], "description": "Default: new" },
                        "body": { "type": "string", "description": "What is wrong and what to do instead (Markdown)" }
                    }),
                    &["path", "line", "body"],
                ),
            },
            ToolSpec {
                name: "get_review_threads",
                description: "The review comments on the task's code as threads: each with its id, where it is, what \
                              it says, the replies so far and whether it is open or resolved. Open ones only unless \
                              `all` is true.",
                input_schema: obj(json!({ "all": { "type": "boolean" } }), &[]),
            },
            ToolSpec {
                name: "reply_to_review_comment",
                description: "Answer a review comment's thread (its id from your prompt or get_review_threads). After \
                              working on a comment, reply once with `kind`: \"fixed\" (say what you changed), \
                              \"wont_fix\" (say why) or \"question\" (ask back). A reviewer replies without a kind. \
                              Replying doesn't close the thread: whoever wrote the comment does.",
                input_schema: obj(
                    json!({
                        "id": { "type": "string", "description": "The comment's id" },
                        "body": { "type": "string", "description": "Your answer (Markdown)" },
                        "kind": { "type": "string", "enum": ["fixed", "wont_fix", "question"] }
                    }),
                    &["id", "body"],
                ),
            },
            ToolSpec {
                name: "resolve_review_comment",
                description: "As the task's reviewer: close a thread you opened once the builder dealt with it (it \
                              fixed it, or its reason not to convinced you). `body` adds a last reply first. Only \
                              the reviewer can, and only after the comment went to the builder; you can approve \
                              once all your threads are resolved.",
                input_schema: obj(
                    json!({
                        "id": { "type": "string", "description": "The comment's id" },
                        "body": { "type": "string", "description": "A closing remark (optional)" }
                    }),
                    &["id"],
                ),
            },
            ToolSpec {
                name: "get_pr_comments",
                description: "The comments on the task's pull request still to be dealt with: who said what, where, \
                              your assessment and what the user decided (change the code, only reply, or skip).",
                input_schema: obj(json!({}), &[]),
            },
            ToolSpec {
                name: "assess_pr_comments",
                description: "Give your reading of pull request comments (by the ids in your prompt or from \
                              get_pr_comments): what each asks, whether the code should change (\"change\"), only an \
                              answer is needed (\"reply\") or nothing (\"skip\"), and a draft reply in the user's \
                              voice. The user decides on the task; replies are posted after the next push.",
                input_schema: obj(
                    json!({
                        "assessments": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "id": { "type": "string" },
                                    "assessment": { "type": "string", "description": "What it asks and whether it's right, in a sentence or two" },
                                    "recommendation": { "type": "string", "enum": ["change", "reply", "skip"] },
                                    "reply": { "type": "string", "description": "Draft reply to post; for a change, posted once it's pushed" }
                                },
                                "required": ["id", "assessment", "recommendation"]
                            }
                        }
                    }),
                    &["assessments"],
                ),
            },
            ToolSpec {
                name: "spawn_session",
                description: "Start a separate agent session to delegate work (e.g. a review or an independent \
                              subtask). It runs in its own terminal the user can watch. Returns its session \
                              number; use wait_for_session to get its result.",
                input_schema: obj(
                    json!({
                        "prompt": { "type": "string", "description": "Complete instructions; the new agent starts without your context" },
                        "harness": { "type": "string", "description": "The id of a harness that runs here; defaults to your own" },
                        "worktree": { "type": "string", "description": "\"same\" (default), \"new\" for a fresh worktree branched from yours (merge its branch into yours when it is done), or the name of an existing worktree" },
                        "title": { "type": "string" },
                        "model": { "type": "string" },
                        "profile": { "type": "string", "description": "Name of a launch profile the user set up in Stithy (model, permission mode, ...). Sets the harness unless you give one" },
                        "agent": { "type": "string", "description": "A library agent to run as (get_task lists them), e.g. code-reviewer: it brings its own instructions, model and permissions" }
                    }),
                    &["prompt"],
                ),
            },
            ToolSpec {
                name: "list_spawned_sessions",
                description: "List the sessions you spawned with their state.",
                input_schema: obj(json!({}), &[]),
            },
            ToolSpec {
                name: "wait_for_session",
                description: "Wait until a session you spawned finishes its turn (or needs attention), then \
                              return its state and final message.",
                input_schema: obj(
                    json!({
                        "session": { "type": "integer", "description": "Session number" },
                        "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": MAX_WAIT_SECS }
                    }),
                    &["session"],
                ),
            },
            ToolSpec {
                name: "send_to_session",
                description: "Send a follow-up prompt to a session you spawned.",
                input_schema: obj(
                    json!({ "session": { "type": "integer" }, "text": { "type": "string" } }),
                    &["session", "text"],
                ),
            },
            ToolSpec {
                name: "stop_session",
                description: "Stop a session you spawned.",
                input_schema: obj(json!({ "session": { "type": "integer" } }), &["session"]),
            },
            ToolSpec {
                name: "plugin_guide",
                description: "How to build a plugin for this Stithy (views, a manifest, what it may ask): read it \
                              before building one. `file` gives one of the SDK's files instead: stithy.d.ts (the \
                              views' bridge), api.d.ts (Stithy's API), components.js or plugin.wit.",
                input_schema: obj(
                    json!({ "file": { "type": "string", "enum": ["guide", "stithy.d.ts", "api.d.ts", "components.js", "plugin.wit"] } }),
                    &[],
                ),
            },
        ]
    }

    pub async fn call(&self, caller: &AgentSession, name: &str, args: &Value) -> ToolOutput {
        match self.dispatch(caller, name, args).await {
            Ok(text) => ToolOutput { text, is_error: false },
            Err(e) => ToolOutput {
                text: match e {
                    ServiceError::Internal(e) => {
                        tracing::error!(error = ?e, tool = name, "agent tool failed");
                        "internal error in Stithy".into()
                    }
                    ServiceError::Forbidden => "not allowed".into(),
                    ServiceError::NotFound => "not found".into(),
                    other => other.to_string(),
                },
                is_error: true,
            },
        }
    }

    async fn dispatch(&self, caller: &AgentSession, name: &str, args: &Value) -> ServiceResult<String> {
        if let Some(tool) = self.plugin_tools(caller).await?.into_iter().find(|t| t.name == name)
            && let Some(plugins) = &self.plugins
        {
            let project = self.projects.project(caller.project_id).await?;
            let task = match caller.task_id {
                Some(id) => self.tasks.get(id).await.ok(),
                None => None,
            };
            // Who calls: the project, the task, the agent and the most sensitive label its model may read.
            let max_label = self.engine.labels().max_label(caller.model.as_deref());
            let context = json!({
                "project": project.name,
                "project_id": project.id,
                "task": task.map(|t| json!({ "id": t.id, "number": t.number, "title": t.title })),
                "session": caller.number,
                "session_id": caller.id,
                "worktree": caller.worktree_id,
                "person": caller.user_id,
                "model": caller.model,
                "max_label": max_label,
                "assistant": caller.is_board_assistant() || caller.is_task_assistant(),
            });
            return plugins
                .call_tool(caller.project_id, caller.user_id, &tool, args, &context)
                .await
                .map_err(ServiceError::Invalid);
        }
        if caller.is_board_assistant() || caller.is_task_assistant() {
            return self.assistant_tool(caller, name, args).await;
        }
        self.task_tool(caller, name, args).await
    }

    /// The tools of an agent working on a task.
    async fn task_tool(&self, caller: &AgentSession, name: &str, args: &Value) -> ServiceResult<String> {
        let actor = format!("agent:#{}", caller.number);
        match name {
            "get_task" => {
                let task = self.task(caller).await?;
                let workflow = self.tasks.workflow_for(&task).await?;
                let docs = self.tasks.documents(task.id).await?;
                let buttons: Vec<_> = workflow
                    .buttons(&task.state, task.stage.as_deref())
                    .into_iter()
                    .filter(|b| b.by.agents())
                    .map(|b| json!({ "id": b.id, "label": b.label, "moves_to": b.to, "input": b.input.as_ref().map(|i| &i.label) }))
                    .collect();
                Ok(pretty(&json!({
                    "number": task.number,
                    "title": task.title,
                    "description": task.description,
                    "labels": task.labels,
                    "state": workflow.state(&task.state).map_or(task.state.as_str(), |s| s.name.as_str()),
                    "branch": task.branch,
                    "links": task.links.iter().map(|l| json!({ "kind": l.kind, "id": l.external_id, "url": l.url, "title": l.title, "state": l.state })).collect::<Vec<_>>(),
                    "documents": docs.iter().map(|d| json!({ "name": d.name, "version": d.version, "author": d.author })).collect::<Vec<_>>(),
                    "buttons_you_may_press": buttons,
                    "agents_you_may_spawn": self
                        .sessions
                        .library_agents(task.project_id)
                        .await?
                        .into_iter()
                        .map(|(name, a)| json!({ "name": name, "description": a.description, "harness": a.harness, "read_only": a.access == stithy_core::Access::ReadOnly }))
                        .collect::<Vec<_>>(),
                })))
            }
            "get_task_document" => {
                let task = self.task(caller).await?;
                let doc_name = str_arg(args, "name")?;
                let version = args.get("version").and_then(Value::as_i64);
                match self.tasks.document(task.id, doc_name, version).await? {
                    Some(doc) => Ok(format!(
                        "{} v{} (by {})\n\n{}",
                        doc.name, doc.version, doc.author, doc.content
                    )),
                    None => Err(ServiceError::Invalid(format!("no document named {doc_name:?}"))),
                }
            }
            "set_task_document" => {
                let task = self.task(caller).await?;
                let doc = self
                    .tasks
                    .set_document(
                        &task,
                        str_arg(args, "name")?,
                        str_arg(args, "content")?,
                        &actor,
                        Some(caller.id),
                    )
                    .await?;
                Ok(format!("Saved {} version {}.", doc.name, doc.version))
            }
            "add_task_output" => {
                let task = self.task(caller).await?;
                let name = str_arg(args, "name")?;
                let kind = match args.get("kind").and_then(Value::as_str) {
                    None => None,
                    Some(k) => Some(
                        stithy_core::OutputKind::parse(k)
                            .ok_or_else(|| ServiceError::Invalid("`kind` is log, image or file".into()))?,
                    ),
                };
                let (file_name, bytes) = match (args.get("path").and_then(Value::as_str), args.get("content")) {
                    (Some(path), _) => {
                        let project = self.projects.project(task.project_id).await?;
                        let worktree = self.projects.get_worktree(&project, caller.worktree_id).await?;
                        read_confined(&worktree.path, path).await?
                    }
                    (None, Some(Value::String(text))) => (format!("{name}.txt"), text.clone().into_bytes()),
                    _ => return Err(ServiceError::Invalid("give `path` or `content`".into())),
                };
                let output = self
                    .tasks
                    .add_output(&task, name, kind, &file_name, bytes, &actor, Some(caller.id))
                    .await?;
                Ok(format!(
                    "Added {} version {} ({}).",
                    output.name,
                    output.version,
                    output.kind.as_str()
                ))
            }
            "report_failure" => {
                let reason = str_arg(args, "reason")?.trim();
                if reason.is_empty() {
                    return Err(ServiceError::Invalid("say why in `reason`".into()));
                }
                // On a task, its timeline says why when the turn ends (with
                // the workflow's "Agent failed", or as a note of its own).
                self.sessions.report_failure(caller.id, reason).await?;
                Ok("Noted: this turn ends as failed. Say why in your answer, then end your turn.".into())
            }
            "add_task_note" => {
                let task = self.task(caller).await?;
                self.tasks
                    .add_note(&task, str_arg(args, "text")?, &actor, Some(caller.id))
                    .await?;
                Ok("Noted.".into())
            }
            "add_review_comment" => {
                let (_, worktree) = self.review_worktree(caller).await?;
                let int = |key: &str| args.get(key).and_then(Value::as_i64);
                let side = match args.get("side").and_then(Value::as_str) {
                    None | Some("new") => DiffSide::New,
                    Some("old") => DiffSide::Old,
                    Some(_) => return Err(ServiceError::Invalid("side is new or old".into())),
                };
                let comment = self
                    .reviews
                    .add_agent_comment(
                        caller,
                        &worktree,
                        AgentComment {
                            path: str_arg(args, "path")?.to_owned(),
                            side,
                            line: int("line")
                                .ok_or_else(|| ServiceError::Invalid("`line` (integer) is required".into()))?,
                            end_line: int("end_line"),
                            body: str_arg(args, "body")?.to_owned(),
                        },
                    )
                    .await?;
                Ok(format!("Commented on {}:{}.", comment.path, comment.line))
            }
            "get_review_threads" => {
                let (_, worktree) = self.review_worktree(caller).await?;
                let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
                let threads: Vec<ReviewComment> = self
                    .reviews
                    .comments(&worktree)
                    .await?
                    .into_iter()
                    .filter(|c| (all || c.is_open()) && (c.sent_at.is_some() || c.author_session_id.is_some()))
                    .collect();
                if threads.is_empty() {
                    return Ok(if all {
                        "No review comments."
                    } else {
                        "No open review threads."
                    }
                    .into());
                }
                Ok(threads.iter().map(thread_text).collect::<Vec<_>>().join("\n"))
            }
            "reply_to_review_comment" => {
                let (_, worktree) = self.review_worktree(caller).await?;
                let comment = self.thread(&worktree, args).await?;
                let kind = match args.get("kind").and_then(Value::as_str) {
                    Some(k) => Some(
                        ReplyKind::parse(k)
                            .ok_or_else(|| ServiceError::Invalid("kind is fixed, wont_fix or question".into()))?,
                    ),
                    None => None,
                };
                self.reviews
                    .reply(
                        &worktree,
                        &comment,
                        ThreadActor::Agent(caller),
                        str_arg(args, "body")?,
                        kind,
                    )
                    .await?;
                Ok(format!("Replied on {}:{}.", comment.path, comment.line))
            }
            "resolve_review_comment" => {
                let (_, worktree) = self.review_worktree(caller).await?;
                let comment = self.thread(&worktree, args).await?;
                // Allowed at all? Before the closing remark goes in.
                super::review::agent_may_resolve(caller, &comment)?;
                if let Some(body) = args
                    .get("body")
                    .and_then(Value::as_str)
                    .filter(|b| !b.trim().is_empty())
                {
                    self.reviews
                        .reply(&worktree, &comment, ThreadActor::Agent(caller), body, None)
                        .await?;
                }
                self.reviews
                    .resolve(&worktree, &comment, ThreadActor::Agent(caller))
                    .await?;
                Ok(format!("Resolved {}:{}.", comment.path, comment.line))
            }
            "add_task_link" => {
                let task = self.task(caller).await?;
                let kind = match args.get("kind").and_then(Value::as_str) {
                    Some(k) => Some(
                        LinkKind::parse(k)
                            .ok_or_else(|| ServiceError::Invalid("kind is pull_request or ticket".into()))?,
                    ),
                    None => None,
                };
                let title = args.get("title").and_then(Value::as_str);
                let task = self.imports.add_link(&task, str_arg(args, "url")?, title, kind).await?;
                self.tasks
                    .add_note(
                        &task,
                        &format!("Linked {}", str_arg(args, "url")?),
                        &actor,
                        Some(caller.id),
                    )
                    .await?;
                Ok(format!("Linked. The task has {} link(s).", task.links.len()))
            }
            "get_pr_comments" => {
                let task = self.task(caller).await?;
                let open: Vec<_> = self
                    .engine
                    .pull_requests()
                    .comments(task.id)
                    .await?
                    .into_iter()
                    .filter(stithy_core::PrComment::is_open)
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "author": c.author,
                            "body": c.body,
                            "path": c.path,
                            "line": c.line,
                            "verdict": c.verdict,
                            "url": c.url,
                            "assessment": c.assessment,
                            "recommendation": c.recommendation,
                            "decision": c.action,
                            "reply": c.reply,
                            "handed_to_builder": c.sent_at.is_some(),
                        })
                    })
                    .collect();
                if open.is_empty() {
                    return Ok("No open comments on the task's pull request.".into());
                }
                Ok(pretty(&Value::Array(open)))
            }
            "assess_pr_comments" => {
                let task = self.task(caller).await?;
                let list: Vec<super::Assessment> =
                    serde_json::from_value(args.get("assessments").cloned().unwrap_or(Value::Null))
                        .map_err(|e| ServiceError::Invalid(format!("`assessments`: {e}")))?;
                let n = self.engine.pull_requests().assess(&task, &list).await?;
                Ok(format!(
                    "Saved {n} assessment(s). The user decides on the task; end your turn when you're done."
                ))
            }
            "choose" => {
                if !caller.is_decider() {
                    return Err(ServiceError::Invalid("only an agent asked to decide chooses".into()));
                }
                let choice = str_arg(args, "choice")?.trim().to_owned();
                let reason = str_arg(args, "reason")?.trim().to_owned();
                let task = self.task(caller).await?;
                let workflow = self.tasks.workflow_for(&task).await?;
                let node = match self.sessions.awaited(caller.id).await? {
                    Some(id) => workflow.node(&id).cloned(),
                    None => None,
                };
                let Some(node) = node else {
                    return Err(ServiceError::Conflict(
                        "the workflow no longer waits for your decision".into(),
                    ));
                };
                let ways = node.step.choices();
                if !ways.iter().any(|c| c.name == choice) {
                    return Err(ServiceError::Invalid(format!(
                        "“{choice}” isn't one of the ways: {}",
                        ways.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
                    )));
                }
                self.sessions.record_choice(caller.id, &choice, &reason).await?;
                Ok(format!("Chose “{choice}”. End your turn now."))
            }
            "press_task_button" => {
                let task = self.task(caller).await?;
                let input = args.get("input").and_then(Value::as_str).map(str::to_owned);
                let button = str_arg(args, "button")?.to_owned();
                // The chain may stop the very agent pressing (a reviewer that just
                // decided), whose tool call then goes away; the chain still runs to the end.
                let engine = self.engine.clone();
                let actor = actor.clone();
                let task =
                    tokio::spawn(
                        async move { engine.press(task.id, &button, input, None, &actor, Origin::Agent).await },
                    )
                    .await
                    .map_err(|e| ServiceError::Internal(e.into()))?
                    .map_err(|e| match e {
                        ServiceError::Forbidden => {
                            ServiceError::Invalid("that button is not enabled for agents".into())
                        }
                        other => other,
                    })?;
                Ok(format!("The task is now in state {}.", task.state))
            }
            "ask_user" => self.ask_user(caller, args).await,
            "spawn_session" => Ok(self.spawn_child(caller, args).await?.1),
            "list_spawned_sessions" => {
                let children = self.sessions.spawned_children(caller.id).await?;
                if children.is_empty() {
                    return Ok("You have not spawned any sessions.".into());
                }
                Ok(children
                    .iter()
                    .map(|s| format!("#{} [{}] {} — {}", s.number, s.harness, s.title, s.state))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "wait_for_session" => {
                let child = self.child(caller, args).await?;
                let timeout = args
                    .get("timeout_seconds")
                    .and_then(Value::as_u64)
                    .unwrap_or(300)
                    .clamp(1, MAX_WAIT_SECS);
                self.wait_for(child, timeout).await
            }
            SUBAGENT_TOOL => self.run_subagent(caller, args).await,
            "send_to_session" => {
                let child = self.child(caller, args).await?;
                self.sessions.send_prompt(&child, str_arg(args, "text")?, true).await?;
                Ok(format!("Sent to #{}.", child.number))
            }
            "stop_session" => {
                let child = self.child(caller, args).await?;
                self.sessions.stop(&child).await?;
                Ok(format!("Stopped #{}.", child.number))
            }
            "plugin_guide" => Ok(plugin_guide_file(args.get("file").and_then(Value::as_str))?.to_owned()),
            other => Err(ServiceError::Invalid(format!("unknown tool {other:?}"))),
        }
    }

    async fn task(&self, caller: &AgentSession) -> ServiceResult<Task> {
        let id = caller
            .task_id
            .ok_or_else(|| ServiceError::Invalid("this session is not attached to a Stithy task".into()))?;
        self.tasks.get(id).await
    }

    /// A session the caller spawned, by number.
    async fn child(&self, caller: &AgentSession, args: &Value) -> ServiceResult<AgentSession> {
        let number = args
            .get("session")
            .and_then(Value::as_i64)
            .ok_or_else(|| ServiceError::Invalid("`session` (number) is required".into()))?;
        let session = self
            .sessions
            .find_by_number(caller.project_id, number)
            .await?
            .filter(|s| s.parent_id == Some(caller.id) && s.relation == Relation::Spawned)
            .ok_or_else(|| ServiceError::Invalid(format!("#{number} is not a session you spawned")))?;
        Ok(session)
    }

    /// Starts a session on the caller's behalf: it, and what to tell the caller.
    async fn spawn_child(&self, caller: &AgentSession, args: &Value) -> ServiceResult<(AgentSession, String)> {
        let prompt = str_arg(args, "prompt")?.to_owned();
        // Depth: how many spawns led to the caller.
        let mut depth = 0;
        let mut cursor = caller.clone();
        while cursor.relation == Relation::Spawned {
            depth += 1;
            match cursor.parent_id {
                Some(parent) => cursor = self.sessions.get(parent).await?,
                None => break,
            }
        }
        if depth >= MAX_SPAWN_DEPTH {
            return Err(ServiceError::Invalid(format!(
                "spawned sessions can nest at most {MAX_SPAWN_DEPTH} levels deep"
            )));
        }
        let running = self
            .sessions
            .spawned_children(caller.id)
            .await?
            .iter()
            .filter(|s| s.state.is_running())
            .count();
        if running >= MAX_SPAWNED_RUNNING {
            return Err(ServiceError::Invalid(format!(
                "you already have {running} running spawned sessions; wait for or stop some first"
            )));
        }

        let project = self.projects.project(caller.project_id).await?;
        let profile = match args.get("profile").and_then(Value::as_str) {
            Some(name) => Some(self.sessions.profile(project.owner_id, name).await?),
            None => None,
        };
        let agent = args.get("agent").and_then(Value::as_str).map(str::to_owned);
        let harness = match (args.get("harness").and_then(Value::as_str), &agent) {
            (Some(h), _) => h.parse::<HarnessId>().map_err(ServiceError::Invalid)?,
            (None, Some(name)) => self.sessions.library_agent(project.id, name).await?.harness,
            (None, None) => profile
                .as_ref()
                .map_or_else(|| caller.harness.clone(), |p| p.spec.harness.clone()),
        };
        let own = self.projects.get_worktree(&project, caller.worktree_id).await?;
        let new_worktree = args.get("worktree").and_then(Value::as_str) == Some("new");
        let worktree = match args.get("worktree").and_then(Value::as_str).unwrap_or("same") {
            "same" => own,
            "new" => {
                let n = self.sessions.spawned_children(caller.id).await?.len() + 1;
                let name = format!("{}-agent-{}-{n}", own.name, caller.number);
                self.projects
                    .create_worktree(&project, &name, None, own.branch.as_deref())
                    .await?
            }
            name => self
                .projects
                .worktree_list(&project)
                .await?
                .into_iter()
                .find(|w| w.name == name || w.branch.as_deref() == Some(name))
                .ok_or_else(|| ServiceError::Invalid(format!("no worktree named {name:?}")))?,
        };
        let model = args.get("model").and_then(Value::as_str);
        let system_prompt = self
            .engine
            .system_prompt_for(project.id, caller.task_id, model, caller.user_id)
            .await?;
        let session = self
            .sessions
            .start(NewSession {
                terminal: None,
                project: &project,
                worktree: &worktree,
                harness: harness.clone(),
                prompt: Some(prompt),
                model: args.get("model").and_then(Value::as_str).map(str::to_owned),
                title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                task_id: caller.task_id,
                spawned_by: Some(caller.id),
                system_prompt,
                profile: profile.map(|p| p.id.to_string()),
                user: None,
                attachments: Vec::new(),
                permission_mode: None,
                agent,
                role: None,
                plugin_id: None,
                leave_out: Vec::new(),
                runner: None,
            })
            .await?;
        if let Some(task_id) = caller.task_id {
            let task = self.tasks.get(task_id).await?;
            self.tasks
                .log(
                    &task,
                    stithy_core::TaskEventKind::SessionStarted,
                    format!(
                        "#{} spawned {} session #{}: {}",
                        caller.number, harness, session.number, session.title
                    ),
                    &format!("agent:#{}", caller.number),
                    Some(session.id),
                )
                .await?;
        }
        let merge = if new_worktree {
            " Its work stays on its own branch: merge that branch into yours when it is done."
        } else {
            ""
        };
        let told = format!(
            "Started session #{} ({harness}) in worktree {}. It may first need the user to trust the folder. \
             Use wait_for_session with session={} to get its result.{merge}",
            session.number,
            worktree.branch.as_deref().unwrap_or(&worktree.name),
            session.number
        );
        Ok((session, told))
    }
}

/// A file inside `root` (no way out through `..` or links), at most 5 MB,
/// with its file name.
async fn read_confined(root: &std::path::Path, path: &str) -> ServiceResult<(String, Vec<u8>)> {
    let invalid = || ServiceError::Invalid(format!("{path} is not a file in your working directory"));
    let root = tokio::fs::canonicalize(root).await.map_err(|_| invalid())?;
    let full = tokio::fs::canonicalize(root.join(path)).await.map_err(|_| invalid())?;
    if !full.starts_with(&root) {
        return Err(invalid());
    }
    let meta = tokio::fs::metadata(&full).await.map_err(|_| invalid())?;
    if !meta.is_file() {
        return Err(invalid());
    }
    if meta.len() > 5 * 1024 * 1024 {
        return Err(ServiceError::Invalid(format!("{path} is too large (max 5 MB)")));
    }
    let bytes = tokio::fs::read(&full).await.map_err(|_| invalid())?;
    let name = full
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok((name, bytes))
}

/// The guide for building plugins, or one of the SDK's files.
fn plugin_guide_file(file: Option<&str>) -> ServiceResult<&'static str> {
    use crate::services::plugins::guide;

    Ok(match file.unwrap_or("guide") {
        "guide" | "guide.md" => guide::text(),
        "plugin.wit" => guide::WIT,
        "stithy.d.ts" => crate::http::routes::plugin_sdk_text("stithy.d.ts"),
        "api.d.ts" => crate::http::routes::plugin_sdk_text("api.d.ts"),
        "components.js" => crate::http::routes::plugin_sdk_text("components.js"),
        other => return Err(ServiceError::Invalid(format!("there is no SDK file {other:?}"))),
    })
}

fn str_arg<'a>(args: &'a Value, key: &str) -> ServiceResult<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ServiceError::Invalid(format!("`{key}` (string) is required")))
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// An agent as the activity names it, e.g. "#3 (builder)".
fn agent_label(session: &AgentSession) -> String {
    match session.role.as_deref() {
        Some(role) => format!("#{} ({role})", session.number),
        None => format!("#{}", session.number),
    }
}

/// The schema of a set of questions to the user, like Claude Code's
/// `AskUserQuestion` (with descriptions and an explicit recommendation).
pub(super) fn questions_schema() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "maxItems": stithy_core::MAX_QUESTIONS,
        "items": {
            "type": "object",
            "properties": {
                "question": { "type": "string", "description": "One line, e.g. \"Which login should come first?\"" },
                "header": { "type": "string", "description": "A short label, e.g. \"Auth method\"" },
                "description": { "type": "string", "description": "Context for the decision (Markdown)" },
                "options": {
                    "type": "array",
                    "maxItems": stithy_core::MAX_QUESTION_OPTIONS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "label": { "type": "string", "description": "A few words" },
                            "description": { "type": "string", "description": "What it means, trade-offs" }
                        },
                        "required": ["label"]
                    }
                },
                "recommended": { "type": "string", "description": "The label of the option you recommend" },
                "multi_select": { "type": "boolean", "description": "They may pick several options" }
            },
            "required": ["question"]
        }
    })
}

/// `ask_user`, for agents whose harness has no question tool of its own.
fn ask_user_spec() -> ToolSpec {
    ToolSpec {
        name: "ask_user",
        description: "Ask the user about the task when a decision is theirs: one to four questions at once. They \
                      show on the task (and its card) until answered; the answers come back to you as a message, so \
                      end your turn after asking. Each question is one line, optionally with a description, and \
                      either no options (they answer in their own words) or 2–4 options, with the one you \
                      recommend; they can always answer in their own words instead. New questions replace the \
                      task's open ones.",
        input_schema: json!({
            "type": "object",
            "properties": { "questions": questions_schema() },
            "required": ["questions"]
        }),
    }
}

/// The questions of an `ask_user` call.
pub(super) fn questions_arg(args: &Value) -> ServiceResult<stithy_core::TaskQuestion> {
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
    // One question at the top level is fine too.
    let items = match args.get("questions").and_then(Value::as_array) {
        Some(items) => items.clone(),
        None if args.get("question").is_some() => vec![args.clone()],
        None => return Err(ServiceError::Invalid("`questions` is required".into())),
    };
    let questions = items
        .iter()
        .map(|q| {
            let options: Vec<stithy_core::QuestionOption> = q
                .get("options")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|o| stithy_core::QuestionOption {
                            label: text(o.get("label")).unwrap_or_default(),
                            description: text(o.get("description")),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let recommended = match text(q.get("recommended")).map(|r| r.trim().to_lowercase()) {
                Some(label) if !label.is_empty() => Some(
                    options
                        .iter()
                        .position(|o| o.label.trim().to_lowercase() == label)
                        .ok_or_else(|| {
                            ServiceError::Invalid("`recommended` must be one of the options' labels".into())
                        })?,
                ),
                _ => None,
            };
            Ok(stithy_core::Question {
                question: text(q.get("question")).unwrap_or_default(),
                header: text(q.get("header")),
                description: text(q.get("description")),
                options,
                recommended,
                multi_select: q
                    .get("multi_select")
                    .or_else(|| q.get("multiSelect"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }
            .with_marked_recommendation())
        })
        .collect::<ServiceResult<Vec<_>>>()?;
    Ok(stithy_core::TaskQuestion::new(questions))
}

impl AgentTools {
    async fn ask_user(&self, caller: &AgentSession, args: &Value) -> ServiceResult<String> {
        self.assistant.ask(caller, questions_arg(args)?).await?;
        Ok("Asked. The user's answers come to you as a message; end your turn now.".into())
    }
}

/// A review thread for an agent: id, place, status, the comment and its replies.
fn thread_text(c: &ReviewComment) -> String {
    let lines = match c.end_line {
        Some(end) => format!("{}-{end}", c.line),
        None => c.line.to_string(),
    };
    let status = match (c.is_open(), c.answer()) {
        (false, _) => "resolved".to_owned(),
        (true, Some(kind)) => format!("open, answered: {}", kind.label()),
        (true, None) => "open".to_owned(),
    };
    let who = if c.author_session_id.is_some() {
        "the reviewer"
    } else {
        "the user"
    };
    let mut out = format!("[comment {}] {}:{lines} ({status}), by {who}:\n", c.id, c.path);
    for line in c.body.lines() {
        out.push_str(&format!("  {line}\n"));
    }
    for r in &c.replies {
        let said = r.kind.map_or(String::new(), |k| format!(" ({})", k.label()));
        let by = if r.author_session_id.is_some() { "agent" } else { "user" };
        out.push_str(&format!("  reply by {by}{said}: {}\n", r.body.replace('\n', " ")));
    }
    out
}
