//! The assistant's tools on a task: read the task, its agents and its
//! reviews, note and ask the user, and steer the agents. It acts only when
//! the user writes to it, so on their word.

use serde_json::{Value, json};
use stithy_core::{AgentSession, Relation, Step};

use super::super::{AgentTools, ToolSpec, agent_label, pretty, str_arg};
use super::board;
use crate::services::{Origin, ServiceError, ServiceResult};

/// How much of an agent's last message `read_agent` returns.
const MESSAGE_CHARS: usize = 8000;
/// Sub-tasks one `split_task` creates.
const MAX_SUB_TASKS: usize = 10;

pub(super) fn specs() -> Vec<ToolSpec> {
    let obj = |props: Value, required: &[&str]| json!({ "type": "object", "properties": props, "required": required });
    let session = || json!({ "type": "integer", "description": "The agent's session number (see list_agents)" });
    let mut tools = vec![
        ToolSpec {
            name: "get_task",
            description: "Get the task: title, description, state, documents, links, the latest comments on its \
                          tracker's issue, its workflow's latest commands, its question to the user if one is open, and the buttons of its state (with who may press them).",
            input_schema: obj(json!({}), &[]),
        },
        ToolSpec {
            name: "get_task_document",
            description: "Read a task document (e.g. \"plan\", \"summary\"). The latest version unless `version` is given.",
            input_schema: obj(
                json!({ "name": { "type": "string" }, "version": { "type": "integer", "minimum": 1 } }),
                &["name"],
            ),
        },
        ToolSpec {
            name: "list_agents",
            description: "The task's agent sessions (not you): number, role, state, what they're doing, and \
                          the start of their last message.",
            input_schema: obj(json!({}), &[]),
        },
        ToolSpec {
            name: "read_agent",
            description: "An agent's state, what it's doing or asking, and its whole last message.",
            input_schema: obj(json!({ "session": session() }), &["session"]),
        },
        ToolSpec {
            name: "add_task_note",
            description: "Add a note to the task's activity log: a decision, a finding, why you intervened.",
            input_schema: obj(json!({ "text": { "type": "string" } }), &["text"]),
        },
        ToolSpec {
            name: "get_activity",
            description: "The task's activity, newest last: moves, failures, notes, documents, questions and \
                          answers, sessions started. With `since_last`, only what's new since you last read it.",
            input_schema: obj(
                json!({
                    "last": { "type": "integer", "minimum": 1, "description": "How many entries at most (default 30)" },
                    "since_last": { "type": "boolean" }
                }),
                &[],
            ),
        },
        ToolSpec {
            name: "note_friction",
            description: "Note that the user is unhappy with how the work went (a step that's in the way, a \
                          review that keeps missing things): such notes count in the workflow's health and in its \
                          reviews. One sentence, in the user's sense.",
            input_schema: obj(json!({ "text": { "type": "string" } }), &["text"]),
        },
        ToolSpec {
            name: "get_review",
            description: "The task's review rounds, oldest first: who reviewed, the verdict, the review's start \
                          and its line comments (file, line, comment).",
            input_schema: obj(json!({}), &[]),
        },
        ToolSpec {
            name: "update_task",
            description: "On the user's word: change the task's title, description or labels (labels replace \
                          the old ones).",
            input_schema: obj(
                json!({
                    "title": { "type": "string" },
                    "description": { "type": "string", "description": "Markdown" },
                    "labels": { "type": "array", "items": { "type": "string" } }
                }),
                &[],
            ),
        },
        ToolSpec {
            name: "write_task_document",
            description: "On the user's word: save a new version of a task document (Markdown), e.g. the \
                          \"plan\" before the work starts.",
            input_schema: obj(
                json!({ "name": { "type": "string" }, "content": { "type": "string" } }),
                &["name", "content"],
            ),
        },
        ToolSpec {
            name: "create_task",
            description: "On the user's word: create a new task in the project's first state, e.g. a follow-up \
                          the user wants noted. Mention this task (#number) in its description.",
            input_schema: obj(
                json!({
                    "title": { "type": "string" },
                    "description": { "type": "string", "description": "Markdown" },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "parent": { "type": "boolean", "description": "true: a sub-task of this task" }
                }),
                &["title"],
            ),
        },
        ToolSpec {
            name: "split_task",
            description: "On the user's word: split the task into sub-tasks, tasks of their own in this task's \
                          workflow, in its first column. Each is worked on like any task; its worktree branches \
                          off this task's branch when this task has one. Nothing is merged back on its own. Say \
                          in each description what to do and which files; at most 10 at once.",
            input_schema: obj(
                json!({
                    "parts": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "description": { "type": "string", "description": "What to do, and which files" }
                            },
                            "required": ["title", "description"]
                        }
                    }
                }),
                &["parts"],
            ),
        },
    ];
    tools.extend([
        ToolSpec {
            name: "send_to_agent",
            description: "Send a message to one of the task's agents, as if the user typed it: steer it, \
                              answer its question, point out a problem. Best when it has finished its turn or waits.",
            input_schema: obj(
                json!({ "session": session(), "text": { "type": "string" } }),
                &["session", "text"],
            ),
        },
        ToolSpec {
            name: "stop_agent",
            description: "Stop one of the task's agents, e.g. one going in circles.",
            input_schema: obj(json!({ "session": session() }), &["session"]),
        },
        ToolSpec {
            name: "resume_agent",
            description: "Resume a stopped agent's conversation; send_to_agent then gives it its next prompt.",
            input_schema: obj(json!({ "session": session() }), &["session"]),
        },
        ToolSpec {
            name: "press_task_button",
            description: "Press one of the task's workflow buttons (see get_task) the user asked for.",
            input_schema: obj(
                json!({
                    "button": { "type": "string", "description": "Button id" },
                    "input": { "type": "string", "description": "Text for buttons that ask for input" }
                }),
                &["button"],
            ),
        },
    ]);
    tools
}

impl AgentTools {
    pub(super) async fn on_task(&self, caller: &AgentSession, name: &str, args: &Value) -> ServiceResult<String> {
        let task_id = caller.task_id.ok_or(ServiceError::NotFound)?;
        let own_question = name == "ask_user" && !self.sessions.asks_natively(&caller.harness);
        if !own_question && !specs().iter().any(|t| t.name == name) {
            return Err(ServiceError::Invalid(format!("unknown tool {name:?}")));
        }
        let actor = format!("agent:#{}", caller.number);
        match name {
            "get_task" => {
                let task = self.task(caller).await?;
                let workflow = self.tasks.workflow_for(&task).await?;
                let docs = self.tasks.documents(task.id).await?;
                let buttons: Vec<_> = workflow
                    .buttons(&task.state, task.stage.as_deref())
                    .into_iter()
                    .map(|b| {
                        json!({ "id": b.id, "label": b.label, "moves_to": b.to, "input": b.input.as_ref().map(|i| &i.label), "people_press_it": b.by.people(), "agents_press_it": b.by.agents() })
                    })
                    .collect();
                let mut detail = json!({
                    "number": task.number,
                    "title": task.title,
                    "description": task.description,
                    "labels": task.labels,
                    "state": workflow.state(&task.state).map_or(task.state.as_str(), |s| s.name.as_str()),
                    "states": workflow.states.iter().map(|s| &s.name).collect::<Vec<_>>(),
                    "branch": task.branch,
                    "links": task.links.iter().map(|l| json!({ "kind": l.kind, "url": l.url, "title": l.title, "state": l.state })).collect::<Vec<_>>(),
                    "documents": docs.iter().map(|d| json!({ "name": d.name, "version": d.version, "author": d.author })).collect::<Vec<_>>(),
                    "open_question": task.question,
                    "buttons": buttons,
                    "stage": task.stage.as_ref().map(|_| workflow.place_name(&task.state, task.stage.as_deref())),
                });
                if let Some(comments) = board::tracker_comments_json(&self.tasks.tracker_comments(task.id).await?) {
                    detail["tracker_comments"] = comments;
                }
                if let Some(commands) = board::commands_json(&self.tasks.command_runs(task.id).await?) {
                    detail["commands"] = commands;
                }
                if let Some(terminals) = board::terminals_json(&self.tasks.terminals(task.id).await?) {
                    detail["open_terminals"] = terminals;
                }
                Ok(pretty(&detail))
            }
            "get_task_document" | "add_task_note" => self.task_tool(caller, name, args).await,
            "get_activity" => {
                let last = args.get("last").and_then(Value::as_u64).unwrap_or(30) as usize;
                let since_last = args.get("since_last").and_then(Value::as_bool).unwrap_or(false);
                let events = self.assistant.read_activity(task_id, since_last, last).await?;
                if events.is_empty() {
                    return Ok("Nothing new.".into());
                }
                Ok(events
                    .iter()
                    .map(|e| format!("[{}] {}: {}", e.kind.as_str(), e.actor, e.message))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "note_friction" => {
                let task = self.task(caller).await?;
                let text = str_arg(args, "text")?;
                self.tasks.signal(&task, "task.feedback", Some("noted"), text);
                Ok("Noted.".into())
            }
            "get_review" => {
                let rounds = self.engine.rounds(task_id).await?;
                if rounds.is_empty() {
                    return Ok("No review rounds yet.".into());
                }
                let out: Vec<_> = rounds
                    .iter()
                    .map(|r| {
                        json!({
                            "loop": r.round.loop_name,
                            "series": r.round.series,
                            "round": r.round.number,
                            "verdict": r.round.verdict,
                            "review": excerpt(&r.round.review, 1200),
                            "comments": r.comments.iter().map(|c| json!({
                                "file": c.path,
                                "line": c.line,
                                "end_line": c.end_line,
                                "comment": excerpt(&c.body, 400),
                                "code_changed_since": c.code_changed_at.is_some(),
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                Ok(pretty(&json!(out)))
            }
            "update_task" => {
                let task = self.task(caller).await?;
                let labels = match args.get("labels") {
                    Some(_) => Some(board::string_list(args, "labels")?),
                    None => None,
                };
                let task = self
                    .tasks
                    .update(
                        &task,
                        args.get("title").and_then(Value::as_str),
                        args.get("description").and_then(Value::as_str),
                        labels.as_deref(),
                        &actor,
                    )
                    .await?;
                Ok(format!("Updated task #{}.", task.number))
            }
            "write_task_document" => {
                let name = str_arg(args, "name")?.trim();
                let task = self.task(caller).await?;
                let doc = self
                    .tasks
                    .set_document(&task, name, str_arg(args, "content")?, &actor, Some(caller.id))
                    .await?;
                Ok(format!("Saved {} version {}.", doc.name, doc.version))
            }
            "create_task" => {
                let task = self.task(caller).await?;
                let project = self.projects.project(task.project_id).await?;
                let labels = board::string_list(args, "labels")?;
                let description = args.get("description").and_then(Value::as_str).unwrap_or_default();
                // In the workflow of the assistant's own task.
                let workflow = self.tasks.task_workflow(&task).await?;
                let title = str_arg(args, "title")?;
                let created = if args.get("parent").and_then(Value::as_bool) == Some(true) {
                    self.tasks
                        .create_sub(&project, &task, title, description, &labels, &actor)
                        .await?
                } else {
                    self.tasks
                        .create(&project, title, description, &labels, Some(workflow.id), &actor)
                        .await?
                };
                Ok(format!("Created task #{} “{}”.", created.number, created.title))
            }
            "split_task" => {
                let task = self.task(caller).await?;
                let parts: Vec<(String, String)> = args
                    .get("parts")
                    .and_then(Value::as_array)
                    .ok_or_else(|| ServiceError::Invalid("`parts` (array) is required".into()))?
                    .iter()
                    .map(|p| {
                        let field = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
                        (field("title"), field("description"))
                    })
                    .collect();
                if parts.is_empty() || parts.len() > MAX_SUB_TASKS {
                    return Err(ServiceError::Invalid(format!(
                        "name 1 to {MAX_SUB_TASKS} sub-tasks, each with a title"
                    )));
                }
                let project = self.projects.project(task.project_id).await?;
                let mut created = Vec::new();
                for (title, description) in &parts {
                    let sub = self
                        .tasks
                        .create_sub(&project, &task, title, description, &[], &actor)
                        .await?;
                    created.push(format!("#{} {}", sub.number, sub.title));
                }
                let list = created.join(", ");
                self.tasks
                    .log(
                        &task,
                        stithy_core::TaskEventKind::Edited,
                        format!("Split into {} sub-tasks: {list}", created.len()),
                        &actor,
                        None,
                    )
                    .await?;
                Ok(format!(
                    "Created {} sub-tasks in the first column: {list}. They start like any task.",
                    created.len()
                ))
            }
            "list_agents" => {
                let task = self.task(caller).await?;
                let mut out = Vec::new();
                for s in self.agents(task.id).await? {
                    let last = self.sessions.last_message(s.id).await?.unwrap_or_default();
                    out.push(json!({
                        "session": s.number,
                        "role": s.role,
                        "agent": s.agent,
                        "harness": s.harness,
                        "state": s.state,
                        "doing": s.activity,
                        "last_message": excerpt(&last, 300),
                    }));
                }
                if out.is_empty() {
                    return Ok("No agents have worked on the task yet.".into());
                }
                Ok(pretty(&json!(out)))
            }
            "read_agent" => {
                let agent = self.agent(caller, args).await?;
                let last = self.sessions.last_message(agent.id).await?.unwrap_or_default();
                let recent = self.sessions.recent(agent.id);
                Ok(pretty(&json!({
                    "session": agent.number,
                    "role": agent.role,
                    "state": agent.state,
                    "doing": agent.activity,
                    "recent_steps": recent,
                    "last_message": excerpt(&last, MESSAGE_CHARS),
                })))
            }
            "ask_user" => self.ask_user(caller, args).await,
            "send_to_agent" => {
                let agent = self.agent(caller, args).await?;
                if !agent.state.is_running() {
                    return Err(ServiceError::Conflict(format!(
                        "#{} isn't running; resume_agent first",
                        agent.number
                    )));
                }
                let text = str_arg(args, "text")?;
                self.sessions.send_prompt(&agent, text, true).await?;
                let task = self.task(caller).await?;
                self.tasks.signal(
                    &task,
                    "task.feedback",
                    Some("change_request"),
                    &format!("to {}: {}", agent_label(&agent), text.trim()),
                );
                self.tasks
                    .add_note(
                        &task,
                        &format!("To {}: {}", agent_label(&agent), text.trim()),
                        &actor,
                        Some(caller.id),
                    )
                    .await?;
                Ok(format!("Sent to #{}.", agent.number))
            }
            "stop_agent" => {
                let agent = self.agent(caller, args).await?;
                self.sessions.stop(&agent).await?;
                let task = self.task(caller).await?;
                self.tasks
                    .add_note(
                        &task,
                        &format!("Stopped {}", agent_label(&agent)),
                        &actor,
                        Some(caller.id),
                    )
                    .await?;
                Ok(format!("Stopped #{}.", agent.number))
            }
            "resume_agent" => {
                let agent = self.agent(caller, args).await?;
                let task = self.task(caller).await?;
                let project = self.projects.project(task.project_id).await?;
                let worktree = self.projects.get_worktree(&project, agent.worktree_id).await?;
                let prompt = self
                    .engine
                    .system_prompt_for(task.project_id, Some(task.id), agent.model.as_deref(), agent.user_id)
                    .await?;
                let agent = self.sessions.resume(&agent, &worktree, prompt).await?;
                self.tasks
                    .add_note(
                        &task,
                        &format!("Resumed {}", agent_label(&agent)),
                        &actor,
                        Some(caller.id),
                    )
                    .await?;
                Ok(format!("Resumed #{}.", agent.number))
            }
            "press_task_button" => {
                let task = self.task(caller).await?;
                let input = args.get("input").and_then(Value::as_str).map(str::to_owned);
                let button = str_arg(args, "button")?.to_owned();
                if let Some(text) = input.as_deref().filter(|t| !t.trim().is_empty()) {
                    self.tasks.signal(
                        &task,
                        "task.feedback",
                        Some("change_request"),
                        &format!("with {button}: {}", text.trim()),
                    );
                }
                // Asked by the user: as them, but an agents' button (the AI reviewer's verdict) as an agent.
                let workflow = self.tasks.workflow_for(&task).await?;
                let people = workflow
                    .node(&button)
                    .is_some_and(|n| matches!(n.step, Step::Button { by, .. } if by.people()));
                let origin = if people { Origin::User } else { Origin::Agent };
                let engine = self.engine.clone();
                // The chain may stop agents; it runs to the end either way.
                let task =
                    tokio::spawn(async move { engine.press(task.id, &button, input, None, &actor, origin).await })
                        .await
                        .map_err(|e| ServiceError::Internal(e.into()))?
                        .map_err(|e| match e {
                            ServiceError::Forbidden => ServiceError::Denied(
                                "that button is for a person's review; ask the user instead".into(),
                            ),
                            other => other,
                        })?;
                Ok(format!("The task is now in state {}.", task.state))
            }
            other => Err(ServiceError::Invalid(format!("unknown tool {other:?}"))),
        }
    }

    /// The task's agents: its sessions but the assistant's and spawned helpers.
    async fn agents(&self, task: stithy_core::TaskId) -> ServiceResult<Vec<AgentSession>> {
        let mut sessions: Vec<_> = self
            .sessions
            .list_for_task(task)
            .await?
            .into_iter()
            .filter(|s| !s.is_task_assistant() && s.relation != Relation::Spawned)
            .collect();
        sessions.sort_by_key(|s| s.number);
        Ok(sessions)
    }

    /// One of the caller's task's agents, by session number.
    async fn agent(&self, caller: &AgentSession, args: &Value) -> ServiceResult<AgentSession> {
        let number = args
            .get("session")
            .and_then(Value::as_i64)
            .ok_or_else(|| ServiceError::Invalid("`session` (integer) is required".into()))?;
        let task = self.task(caller).await?;
        self.agents(task.id)
            .await?
            .into_iter()
            .find(|s| s.number == number)
            .ok_or_else(|| ServiceError::Invalid(format!("#{number} is not one of the task's agents")))
    }
}

fn excerpt(text: &str, chars: usize) -> String {
    let text = text.trim();
    let mut out: String = text.chars().take(chars).collect();
    if out.len() < text.len() {
        out.push_str(" […]");
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use stithy_core::{ASSISTANT_ROLE, HarnessId, Workflow};

    use super::*;
    use crate::services::workflow::tests::{HarnessId as Setup, setup};
    use crate::services::{
        AssistantService, ImportService, NewSession, Origin, ProjectService, ReviewService, SecretBox,
    };

    async fn tools(h: &Setup) -> AgentTools {
        let projects = ProjectService::new(h.store.clone(), h.bus.clone(), Vec::new());
        let assistant = AssistantService::new(
            h.store.clone(),
            h.bus.clone(),
            h.sessions.clone(),
            projects.clone(),
            h.tasks.clone(),
            h.engine.clone(),
            Duration::from_millis(10),
        );
        let dir = tempfile::tempdir().unwrap().keep();
        let secrets = SecretBox::open(&dir.join("secret.key")).unwrap();
        let imports = ImportService::new(h.store.clone(), h.bus.clone(), h.tasks.clone(), secrets)
            .unwrap()
            .with_trackers(crate::testing::shipped_trackers());
        let reviews = ReviewService::new(h.store.clone(), h.bus.clone(), h.sessions.clone());
        AgentTools::new(
            h.tasks.clone(),
            h.sessions.clone(),
            projects.clone(),
            h.engine.clone(),
            imports,
            reviews,
            assistant,
            crate::services::LibraryService::new(
                h.store.clone(),
                h.bus.clone(),
                projects.clone(),
                crate::testing::shipped_harnesses().await.catalog().clone(),
            ),
        )
    }

    async fn plan_build_review(h: &Setup) {
        h.tasks
            .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
            .await
            .unwrap();
    }

    async fn call(
        tools: &AgentTools,
        caller: &AgentSession,
        name: &str,
        args: serde_json::Value,
    ) -> Result<String, String> {
        let out = tools.call(caller, name, &args).await;
        if out.is_error { Err(out.text) } else { Ok(out.text) }
    }

    #[tokio::test]
    async fn on_the_users_word_it_reads_changes_and_steers() {
        let h = setup().await;
        let mut signals = h.tasks.subscribe_signals();
        let tools = tools(&h).await;
        plan_build_review(&h).await;
        let task = h
            .tasks
            .create(&h.project, "Add login", "", &[], None, "t")
            .await
            .unwrap();
        h.engine
            .press(task.id, "start", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        let planner = h.sessions.list_for_task(task.id).await.unwrap().pop().unwrap();
        let task = h.tasks.get(task.id).await.unwrap();
        let project = h.project.clone();
        let worktree = tools
            .projects
            .get_worktree(&project, task.worktree_id.unwrap())
            .await
            .unwrap();
        let me = h
            .sessions
            .start(NewSession {
                terminal: None,
                project: &project,
                worktree: &worktree,
                harness: HarnessId::CLAUDE,
                prompt: None,
                model: None,
                title: Some("Assistant".into()),
                task_id: Some(task.id),
                spawned_by: None,
                system_prompt: None,
                profile: None,
                user: None,
                attachments: Vec::new(),
                permission_mode: None,
                agent: None,
                role: Some(ASSISTANT_ROLE.into()),
                plugin_id: None,
                leave_out: Vec::new(),
                runner: None,
            })
            .await
            .unwrap();
        let names =
            |specs: Vec<crate::services::agent_tools::ToolView>| specs.into_iter().map(|t| t.name).collect::<Vec<_>>();

        // Every tool is listed; on Claude Code it asks with its own tool.
        let listed = names(tools.specs_for(&me).await.unwrap());
        assert!(
            !listed.contains(&"ask_for_agent".to_owned())
                && !listed.contains(&"answer_agent".to_owned())
                && listed.contains(&"send_to_agent".to_owned())
                && listed.contains(&"update_task".to_owned()),
            "{listed:?}"
        );
        assert!(!listed.contains(&"ask_user".to_owned()), "{listed:?}");
        let agents = call(&tools, &me, "list_agents", json!({})).await.unwrap();
        assert!(agents.contains(&format!("\"session\": {}", planner.number)), "{agents}");
        assert!(!agents.contains(&format!("\"session\": {}", me.number)), "{agents}");
        // A complaint is noted as friction of the workflow.
        call(
            &tools,
            &me,
            "note_friction",
            json!({"text": "The plan review keeps asking the obvious"}),
        )
        .await
        .unwrap();
        assert!(
            std::iter::from_fn(|| signals.try_recv().ok())
                .any(|s| (s.event, s.kind) == ("task.feedback", Some("noted")))
        );
        call(
            &tools,
            &me,
            "update_task",
            json!({"title": "Add a login form", "labels": ["auth"]}),
        )
        .await
        .unwrap();
        let renamed = h.tasks.get(task.id).await.unwrap();
        assert_eq!(
            (renamed.title.as_str(), renamed.labels.as_slice()),
            ("Add a login form", &["auth".to_owned()][..])
        );
        call(
            &tools,
            &me,
            "write_task_document",
            json!({"name": "plan", "content": "Smaller."}),
        )
        .await
        .unwrap();
        assert_eq!(
            tools
                .tasks
                .document(task.id, "plan", None)
                .await
                .unwrap()
                .unwrap()
                .content,
            "Smaller."
        );
        let created = call(&tools, &me, "create_task", json!({"title": "Refactor the forms"}))
            .await
            .unwrap();
        assert!(created.contains("Refactor the forms"), "{created}");
        call(
            &tools,
            &me,
            "send_to_agent",
            json!({"session": planner.number, "text": "Keep it small"}),
        )
        .await
        .unwrap();
        assert!(h.host.sent.lock().unwrap().iter().any(|s| s.contains("Keep it small")));
        let notes = h.tasks.events(task.id).await.unwrap();
        assert!(
            notes
                .iter()
                .any(|e| e.message == format!("To #{} (builder): Keep it small", planner.number))
        );
        assert!(
            call(&tools, &me, "send_to_agent", json!({"session": me.number, "text": "x"}))
                .await
                .is_err()
        );
        h.engine
            .move_task(task.id, "plan_review", None, "user:u")
            .await
            .unwrap();
        // The user's review button, pressed as the user asked in the chat.
        call(&tools, &me, "press_task_button", json!({"button": "approve"}))
            .await
            .unwrap();
        assert_eq!(h.tasks.get(task.id).await.unwrap().state, "building");
        // Permission prompts are never its to answer.
        assert!(!names(tools.specs_for(&me).await.unwrap()).contains(&"answer_permission".to_owned()));
    }

    #[tokio::test]
    async fn on_the_users_word_it_splits_the_task_into_sub_tasks() {
        let h = setup().await;
        let tools = tools(&h).await;
        plan_build_review(&h).await;
        let task = h
            .tasks
            .create(&h.project, "Add login", "Form and API.", &[], None, "t")
            .await
            .unwrap();
        h.engine
            .press(task.id, "start", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        let task = h.tasks.get(task.id).await.unwrap();
        let worktree = tools
            .projects
            .get_worktree(&h.project, task.worktree_id.unwrap())
            .await
            .unwrap();
        let me = h
            .sessions
            .start(NewSession {
                terminal: None,
                project: &h.project,
                worktree: &worktree,
                harness: HarnessId::CLAUDE,
                prompt: None,
                model: None,
                title: Some("Assistant".into()),
                task_id: Some(task.id),
                spawned_by: None,
                system_prompt: None,
                profile: None,
                user: None,
                attachments: Vec::new(),
                permission_mode: None,
                agent: None,
                role: Some(ASSISTANT_ROLE.into()),
                plugin_id: None,
                leave_out: Vec::new(),
                runner: None,
            })
            .await
            .unwrap();
        let parts = json!({"parts": [
            {"title": "The form", "description": "web/login.tsx"},
            {"title": "The API", "description": "src/auth.rs"}
        ]});
        let out = call(&tools, &me, "split_task", parts).await.unwrap();
        assert!(out.starts_with("Created 2 sub-tasks"), "{out}");
        assert!(call(&tools, &me, "split_task", json!({"parts": []})).await.is_err());

        // Tasks of their own, in the parent's workflow's first column.
        let subs = h.tasks.sub_tasks(task.id).await.unwrap();
        assert_eq!(
            subs.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
            ["The form", "The API"]
        );
        assert!(
            subs.iter()
                .all(|t| t.parent_id == Some(task.id) && t.state == "backlog")
        );
        assert_eq!(subs[1].description, "src/auth.rs");
        // A sub-task's worktree branches off its parent's work.
        let started = h
            .engine
            .press(subs[0].id, "start", None, None, "user:u", Origin::User)
            .await
            .unwrap();
        assert!(started.worktree_id.is_some());
        let notes = h.tasks.events(task.id).await.unwrap();
        assert!(
            notes
                .iter()
                .any(|e| e.message.starts_with("Split into 2 sub-tasks: #")
                    && e.actor == format!("agent:#{}", me.number))
        );
    }
}
