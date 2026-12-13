//! The board assistant's tools: the project's tasks, agents and workflow
//! instead of one task.

use serde_json::{Value, json};
use stithy_core::{AgentSession, Block, Composition, Placement, Task, Workflow};

use super::super::{AgentTools, ToolSpec, pretty, str_arg};
use crate::services::workflow::Origin;
use crate::services::{ServiceError, ServiceResult};

/// The comments on a task's issue that `get_task` shows, the latest.
const MAX_TRACKER_COMMENTS: usize = 20;

/// The task's latest command runs, for `get_task`; None without any.
/// The terminals open on a task: someone is working on it by hand.
pub(super) fn terminals_json(terminals: &[stithy_core::TaskTerminal]) -> Option<Value> {
    let open: Vec<Value> = terminals
        .iter()
        .filter(|t| t.ended_at.is_none())
        .map(
            |t| json!({ "name": t.title(), "opened_by": t.opened_by, "since": t.started_at, "sandboxed": t.sandboxed }),
        )
        .collect();
    (!open.is_empty()).then_some(Value::Array(open))
}

pub(super) fn commands_json(runs: &[stithy_core::CommandRun]) -> Option<Value> {
    if runs.is_empty() {
        return None;
    }
    let skip = runs.len().saturating_sub(5);
    Some(
        runs[skip..]
            .iter()
            .map(|r| {
                json!({
                    "name": r.name,
                    "state": r.state.as_str(),
                    "exit_code": r.exit_code,
                    "timed_out": r.timed_out,
                    "started_at": r.started_at,
                    "ended_at": r.ended_at,
                })
            })
            .collect(),
    )
}

/// The latest comments on a task's issue, oldest first, for `get_task`; None without any.
pub(super) fn tracker_comments_json(comments: &[stithy_core::TaskComment]) -> Option<Value> {
    if comments.is_empty() {
        return None;
    }
    let skip = comments.len().saturating_sub(MAX_TRACKER_COMMENTS);
    Some(
        comments[skip..]
            .iter()
            .map(|c| json!({ "author": c.author_name, "body": c.body, "at": c.created_at, "url": c.url }))
            .collect(),
    )
}

pub(super) fn specs() -> Vec<ToolSpec> {
    let obj = |props: Value, required: &[&str]| json!({ "type": "object", "properties": props, "required": required });
    let number = json!({ "type": "integer", "description": "Task number, e.g. 12 for #12" });
    vec![
        ToolSpec {
            name: "list_tasks",
            description: "List the project's tasks: number, title, workflow, state, labels, links, the agents \
                          working on them and what they cost so far (at API prices). Filter by workflow (`board`), \
                          state (id or name), label or text in the title and description.",
            input_schema: obj(
                json!({
                    "board": { "type": "string", "description": "Only this workflow's tasks (its name)" },
                    "state": { "type": "string" },
                    "label": { "type": "string" },
                    "text": { "type": "string" }
                }),
                &[],
            ),
        },
        ToolSpec {
            name: "get_task",
            description: "A task in full: description, state, documents, the buttons of its state, its agents, \
                          its recent activity, the latest comments on its tracker's issue, its workflow's latest commands, and the tokens and cost its agents used, per workflow step (at API \
                          prices; with a subscription, what they would have cost).",
            input_schema: obj(json!({ "number": number }), &["number"]),
        },
        ToolSpec {
            name: "create_task",
            description: "Create a task in one of the project's workflows (`board`, default the default one). \
                          It starts in that workflow's first state unless `state` is given.",
            input_schema: obj(
                json!({
                    "board": { "type": "string", "description": "A workflow's name; default the project's default" },
                    "title": { "type": "string" },
                    "description": { "type": "string", "description": "Markdown" },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "state": { "type": "string", "description": "State id or name" }
                }),
                &["title"],
            ),
        },
        ToolSpec {
            name: "update_task",
            description: "Change a task's title, description or labels (labels replace the old ones).",
            input_schema: obj(
                json!({
                    "number": number,
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "labels": { "type": "array", "items": { "type": "string" } }
                }),
                &["number"],
            ),
        },
        ToolSpec {
            name: "move_task",
            description: "Move a task to another state, as a person moving it by hand does: when a button of its state \
                          leads there, that button is pressed (and runs what it runs, e.g. starts an agent); \
                          otherwise the task just moves, if the workflow allows free moves.",
            input_schema: obj(
                json!({
                    "number": number,
                    "state": { "type": "string", "description": "State id or name" },
                    "input": { "type": "string", "description": "For a button that asks for input" }
                }),
                &["number", "state"],
            ),
        },
        ToolSpec {
            name: "press_task_button",
            description: "Press one of a task's workflow buttons (get_task lists them), e.g. to start work on it \
                          or approve its plan.",
            input_schema: obj(
                json!({
                    "number": number,
                    "button": { "type": "string", "description": "Button id" },
                    "input": { "type": "string", "description": "Text for buttons that ask for input" }
                }),
                &["number", "button"],
            ),
        },
        ToolSpec {
            name: "add_task_note",
            description: "Add a note to a task's activity log.",
            input_schema: obj(
                json!({ "number": number, "text": { "type": "string" } }),
                &["number", "text"],
            ),
        },
        ToolSpec {
            name: "list_sessions",
            description: "The project's running agent sessions: number, title, harness, state (working, waiting \
                          for the user, idle), what they are doing and the task they work on.",
            input_schema: obj(json!({}), &[]),
        },
        ToolSpec {
            name: "get_workflow",
            description: "One of the project's workflows as JSON (`board`, default the default one), with a \
                          guide to its format and the names of the project's other workflows.",
            input_schema: obj(
                json!({ "board": { "type": "string", "description": "A workflow's name; default the project's default" } }),
                &[],
            ),
        },
        ToolSpec {
            name: "compose_workflow",
            description: "Build a new workflow from blocks and return it (nothing is saved): Backlog, then the \
                          planning (`plan`: none, plan = an agent plans and you approve), Building, the review \
                          (`review`: none, yours, ai = an AI reviewer's rounds, then yours), the finish (`finish`: done, pull_request = commit, check, push, open a pull \
                          request, handle comments, done on merge). Adjust it if needed, then propose_workflow.",
            input_schema: obj(
                json!({
                    "plan": { "type": "string", "enum": ["none", "plan"] },
                    "review": { "type": "string", "enum": ["none", "yours", "ai"] },
                    "finish": { "type": "string", "enum": ["done", "pull_request"] }
                }),
                &[],
            ),
        },
        ToolSpec {
            name: "add_workflow_block",
            description: "Add a block to a workflow and return the result with the parts it couldn't wire \
                          (`issues`, each with its state and node; nothing is saved). Blocks: plan (Planning and \
                          Plan review, `after` the column before the builder's), review (a review column, \
                          `after`), ai_review (an AI reviewer's rounds as the first stage of a review column, \
                          `into`), pull_request (`after` the last review). `back_to`: where Request changes \
                          goes; default the builder's column. `workflow`: the one to change (default `board`'s). \
                          Fix the issues, then propose_workflow.",
            input_schema: obj(
                json!({
                    "block": { "type": "string", "enum": ["plan", "review", "ai_review", "pull_request"] },
                    "after": { "type": "string", "description": "State id" },
                    "into": { "type": "string", "description": "State id" },
                    "back_to": { "type": "string", "description": "State id" },
                    "workflow": { "type": "object" },
                    "board": { "type": "string", "description": "A workflow's name; default the project's default" }
                }),
                &["block"],
            ),
        },
        ToolSpec {
            name: "skip_workflow_block",
            description: "Give a block of a workflow a skip button (or take it away) and return the result \
                          (nothing is saved): where people press a button to move tasks into the block, a second \
                          button with `skip` as its text goes around it, to where the work would go without it \
                          (Skip planning: straight to the builder). `block`: its name as `origins` has it (Plan, \
                          Pull request, …); without `skip` the skip button goes. A block tasks go into on their \
                          own (a review after the builder) can't have one: put a `decide` or `decide_by_script` \
                          before it instead. Then propose_workflow.",
            input_schema: obj(
                json!({
                    "block": { "type": "string", "description": "The block's name in `origins`" },
                    "skip": { "type": "string", "description": "The button's text, e.g. Skip planning" },
                    "workflow": { "type": "object" },
                    "board": { "type": "string", "description": "A workflow's name; default the project's default" }
                }),
                &["block"],
            ),
        },
        ToolSpec {
            name: "list_agents",
            description: "The library agents the project's sessions and workflow steps can run as (a step's `agent`): \
                          each one's name, description, harness, model and access.",
            input_schema: obj(json!({}), &[]),
        },
        ToolSpec {
            name: "create_agent",
            description: "Add an agent to the project's library, for a workflow step's `agent` (e.g. a reviewer, \
                          a tester). `name`: lowercase letters, digits, - and _. `access`: read_only (reviews, \
                          checks) or edit (changes code). `instructions`: what it does and how, in Markdown. It \
                          runs in the project's sandbox. A name the project has already is refused: pick another or \
                          use that one.",
            input_schema: obj(
                json!({
                    "name": { "type": "string", "description": "e.g. code-reviewer" },
                    "description": { "type": "string", "description": "One line: what it is for" },
                    "instructions": { "type": "string" },
                    "access": { "type": "string", "enum": ["read_only", "edit"] },
                    "harness": { "type": "string", "description": "The id of a harness that runs here; defaults to the server's preferred one" },
                    "model": { "type": "string" }
                }),
                &["name", "description", "instructions", "access"],
            ),
        },
        ToolSpec {
            name: "propose_workflow",
            description: "Propose a new version of one of the project's workflows (`board`, default the default \
                          one), or with `new: true` a workflow to add to the project, with its own board (named \
                          by its `name`). The whole JSON, as get_workflow returns it. The user sees it with your \
                          summary and applies or discards it; you are told which. Replaces an earlier proposal. \
                          Write the summary and the changes for people: name columns, steps and buttons by \
                          the names they see on the board, never by ids (\"review_1\", \"approve_2\").",
            input_schema: obj(
                json!({
                    "board": { "type": "string", "description": "A workflow's name; default the project's default" },
                    "new": { "type": "boolean", "description": "Add it as a new workflow instead of changing one" },
                    "workflow": { "type": "object" },
                    "summary": { "type": "string", "description": "What changes and why, for the user, by the names they see (no ids)" },
                    "changes": {
                        "type": "array",
                        "description": "After a review: the changes one by one, each with why and the task numbers behind it",
                        "items": {
                            "type": "object",
                            "properties": {
                                "what": { "type": "string" },
                                "why": { "type": "string" },
                                "tasks": { "type": "array", "items": { "type": "integer" } }
                            },
                            "required": ["what", "why"]
                        }
                    }
                }),
                &["workflow", "summary"],
            ),
        },
        ToolSpec {
            name: "marketplace_search",
            description: "Search Stithy's marketplace: plugins (coding agents, trackers, steps & gates, board \
                          views, task tabs, pages, tools for agents, notifications), workflows and blocks for \
                          the library, and items of categories plugins add (ready-made automations). Use it \
                          before develop_plugin: what exists is quicker than what is built. Each result says \
                          whether it is installed here.",
            input_schema: obj(
                json!({
                    "query": { "type": "string", "description": "Words to look for in names and descriptions; empty: everything" },
                    "kind": { "type": "string", "enum": ["plugin", "workflow", "block", "item"] }
                }),
                &[],
            ),
        },
        ToolSpec {
            name: "marketplace_propose",
            description: "Propose something of the marketplace (from marketplace_search) to the person: it \
                          shows as a card beside this conversation, from which they open it in the marketplace \
                          and install or add it themselves (seeing what it may do). You never install anything. \
                          `why`: in a sentence, what it does for what they asked.",
            input_schema: obj(
                json!({
                    "catalog": { "type": "string" },
                    "kind": { "type": "string", "enum": ["plugin", "workflow", "block", "item"] },
                    "id": { "type": "string" },
                    "why": { "type": "string" }
                }),
                &["catalog", "kind", "id", "why"],
            ),
        },
    ]
}

impl AgentTools {
    /// The names of the project's people, for "assigned_to".
    async fn people(
        &self,
        project: &stithy_core::Project,
    ) -> ServiceResult<std::collections::HashMap<stithy_core::UserId, String>> {
        Ok(self
            .projects
            .people(project)
            .await?
            .into_iter()
            .map(|u| (u.id, u.display_name.unwrap_or_else(|| u.username.to_string())))
            .collect())
    }

    pub(super) async fn board(&self, caller: &AgentSession, name: &str, args: &Value) -> ServiceResult<String> {
        let actor = format!("assistant:#{}", caller.number);
        let project = self.projects.project(caller.project_id).await?;
        match name {
            "list_tasks" => {
                let all = self.tasks.workflows(project.id).await?;
                let board = match args.get("board").and_then(Value::as_str) {
                    Some(name) => Some(self.tasks.workflow_named(project.id, Some(name)).await?.id),
                    None => None,
                };
                let default = all.iter().find(|w| w.is_default).unwrap_or(&all[0]);
                let of = |t: &Task| {
                    t.workflow_id
                        .and_then(|id| all.iter().find(|w| w.id == id))
                        .unwrap_or(default)
                };
                let state = args.get("state").and_then(Value::as_str);
                let label = args.get("label").and_then(Value::as_str).map(str::to_lowercase);
                let text = args.get("text").and_then(Value::as_str).map(str::to_lowercase);
                let (sessions, _) = self.sessions.list(&project).await?;
                let costs = self.tasks.usage_by_task(project.id).await?;
                let mut tasks = self.tasks.list(project.id).await?;
                tasks.retain(|t| {
                    let workflow = &of(t).workflow;
                    board.is_none_or(|b| of(t).id == b)
                        && state.is_none_or(|s| state_id(workflow, s).is_ok_and(|s| t.state == s))
                        && label
                            .as_ref()
                            .is_none_or(|l| t.labels.iter().any(|tl| tl.to_lowercase() == *l))
                        && text.as_ref().is_none_or(|q| {
                            t.title.to_lowercase().contains(q) || t.description.to_lowercase().contains(q)
                        })
                });
                // Board order: workflow by workflow, column by column, top to bottom.
                let place = |t: &Task| {
                    let w = of(t);
                    let board = all.iter().position(|x| x.id == w.id);
                    (board, w.workflow.states.iter().position(|s| s.id == t.state))
                };
                tasks.sort_by(|a, b| place(a).cmp(&place(b)).then(a.position.total_cmp(&b.position)));
                let people = self.people(&project).await?;
                let list: Vec<_> = tasks
                    .iter()
                    .map(|t| {
                        let agents: Vec<_> = sessions
                            .iter()
                            .filter(|s| s.task_id == Some(t.id) && s.state.is_running())
                            .map(|s| format!("#{} {}", s.number, s.state.as_str()))
                            .collect();
                        let w = of(t);
                        let mut row = json!({
                            "number": t.number,
                            "title": t.title,
                            "workflow": w.workflow.name,
                            "state": state_name(&w.workflow, &t.state),
                            "labels": t.labels,
                            "links": t.links.iter().map(|l| &l.url).collect::<Vec<_>>(),
                            "running_agents": agents,
                        });
                        if let Some(u) = costs.get(&t.id).filter(|u| u.tokens() > 0) {
                            row["usage"] = usage_json(u);
                        }
                        if let Some(name) = t.assignee_id.and_then(|a| people.get(&a)) {
                            row["assigned_to"] = json!(name);
                        }
                        row
                    })
                    .collect();
                Ok(pretty(&json!({ "tasks": list })))
            }
            "get_task" => {
                let task = self.task_by_number(&project, args).await?;
                let workflow = self.tasks.workflow_for(&task).await?;
                let docs = self.tasks.documents(task.id).await?;
                let sessions = self.sessions.list_for_task(task.id).await?;
                let mut events = self.tasks.events(task.id).await?;
                events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
                events.truncate(15);
                let usage = self.tasks.usage(&task).await?;
                let people_of = self.people(&project).await?;
                let mut detail = json!({
                    "number": task.number,
                    "title": task.title,
                    "description": task.description,
                    "labels": task.labels,
                    "workflow": workflow.name,
                    "state": state_name(&workflow, &task.state),
                    "branch": task.branch,
                    "links": task.links.iter().map(|l| json!({ "kind": l.kind, "url": l.url, "title": l.title, "state": l.state })).collect::<Vec<_>>(),
                    "documents": docs.iter().map(|d| json!({ "name": d.name, "version": d.version, "author": d.author })).collect::<Vec<_>>(),
                    // The user's buttons: the agents' are theirs to press.
                    "buttons": workflow.buttons(&task.state, task.stage.as_deref()).into_iter().filter(|b| b.by.people()).map(|b| json!({
                        "id": b.id,
                        "label": b.label,
                        "moves_to": b.to.as_deref().map(|s| state_name(&workflow, s)),
                        "input": b.input.as_ref().map(|i| json!({ "label": i.label, "required": i.required })),
                    })).collect::<Vec<_>>(),
                    "agents": sessions.iter().map(|s| json!({
                        "number": s.number,
                        "title": s.title,
                        "harness": s.harness,
                        "role": s.role,
                        "state": s.state.as_str(),
                    })).collect::<Vec<_>>(),
                    "recent_activity": events.iter().map(|e| json!({ "message": e.message, "by": e.actor, "at": e.created_at })).collect::<Vec<_>>(),
                });
                if let Some(name) = task.assignee_id.and_then(|a| people_of.get(&a)) {
                    detail["assigned_to"] = json!(name);
                }
                if let Some(comments) = tracker_comments_json(&self.tasks.tracker_comments(task.id).await?) {
                    detail["tracker_comments"] = comments;
                }
                if let Some(commands) = commands_json(&self.tasks.command_runs(task.id).await?) {
                    detail["commands"] = commands;
                }
                if let Some(terminals) = terminals_json(&self.tasks.terminals(task.id).await?) {
                    detail["open_terminals"] = terminals;
                }
                if usage.total.tokens() > 0 {
                    let mut total = usage_json(&usage.total);
                    total["by_step"] = usage
                        .by_place
                        .iter()
                        .map(|p| {
                            let mut step = usage_json(&p.usage);
                            step["step"] = json!(if p.name.is_empty() {
                                "outside the workflow"
                            } else {
                                &p.name
                            });
                            step
                        })
                        .collect();
                    detail["usage"] = total;
                }
                Ok(pretty(&detail))
            }
            "create_task" => {
                let labels = string_list(args, "labels")?;
                let description = args.get("description").and_then(Value::as_str).unwrap_or_default();
                let board = self
                    .tasks
                    .workflow_named(project.id, args.get("board").and_then(Value::as_str))
                    .await?;
                let mut task = self
                    .tasks
                    .create(
                        &project,
                        str_arg(args, "title")?,
                        description,
                        &labels,
                        Some(board.id),
                        &actor,
                    )
                    .await?;
                if let Some(state) = args.get("state").and_then(Value::as_str) {
                    let workflow = board.workflow;
                    let state = state_id(&workflow, state)?;
                    if state != task.state {
                        task = self.engine.move_task(task.id, &state, None, &actor).await?;
                    }
                }
                Ok(format!("Created task #{} “{}”.", task.number, task.title))
            }
            "update_task" => {
                let task = self.task_by_number(&project, args).await?;
                let labels = match args.get("labels") {
                    Some(_) => Some(string_list(args, "labels")?),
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
            "move_task" => {
                let task = self.task_by_number(&project, args).await?;
                let workflow = self.tasks.workflow_for(&task).await?;
                let state = state_id(&workflow, str_arg(args, "state")?)?;
                if state == task.state {
                    return Ok(format!(
                        "#{} is in {} already.",
                        task.number,
                        state_name(&workflow, &state)
                    ));
                }
                let input = args.get("input").and_then(Value::as_str).map(str::to_owned);
                let moved = match workflow
                    .buttons(&task.state, task.stage.as_deref())
                    .into_iter()
                    .find(|b| b.by.people() && b.to.as_deref() == Some(&state))
                {
                    Some(button) => {
                        let task = self
                            .engine
                            .press(task.id, &button.id, input, None, &actor, Origin::User)
                            .await?;
                        format!("Pressed “{}” on #{}", button.label, task.number)
                    }
                    None => {
                        let task = self.engine.move_task(task.id, &state, None, &actor).await?;
                        format!("Moved #{}", task.number)
                    }
                };
                let task = self.tasks.get(task.id).await?;
                Ok(format!("{moved}; it is now in {}.", state_name(&workflow, &task.state)))
            }
            "press_task_button" => {
                let task = self.task_by_number(&project, args).await?;
                let input = args.get("input").and_then(Value::as_str).map(str::to_owned);
                let task = self
                    .engine
                    .press(task.id, str_arg(args, "button")?, input, None, &actor, Origin::User)
                    .await?;
                let workflow = self.tasks.workflow_for(&task).await?;
                Ok(format!(
                    "Done; #{} is now in {}.",
                    task.number,
                    state_name(&workflow, &task.state)
                ))
            }
            "add_task_note" => {
                let task = self.task_by_number(&project, args).await?;
                self.tasks
                    .add_note(&task, str_arg(args, "text")?, &actor, Some(caller.id))
                    .await?;
                Ok("Noted.".into())
            }
            "list_sessions" => {
                let (sessions, _) = self.sessions.list(&project).await?;
                let tasks = self.tasks.list(project.id).await?;
                let list: Vec<_> = sessions
                    .iter()
                    .filter(|s| s.state.is_running() && s.id != caller.id)
                    .map(|s| {
                        json!({
                            "number": s.number,
                            "title": s.title,
                            "harness": s.harness,
                            "model": s.model,
                            "role": s.role,
                            "state": s.state.as_str(),
                            "doing": s.activity,
                            "task": s.task_id.and_then(|id| tasks.iter().find(|t| t.id == id)).map(|t| t.number),
                        })
                    })
                    .collect();
                Ok(pretty(&json!({ "sessions": list })))
            }
            "get_workflow" => {
                let shown = self
                    .tasks
                    .workflow_named(project.id, args.get("board").and_then(Value::as_str))
                    .await?;
                let others: Vec<_> = self
                    .tasks
                    .workflows(project.id)
                    .await?
                    .into_iter()
                    .filter(|w| w.id != shown.id)
                    .map(|w| w.workflow.name)
                    .collect();
                let waiting = self.assistant.proposal(&project).await?.is_some();
                Ok(format!(
                    "{}\n\n{}{}{}",
                    pretty(&serde_json::to_value(&shown.workflow).map_err(anyhow::Error::from)?),
                    stithy_core::workflow::WORKFLOW_GUIDE,
                    if others.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "\n\nThe project's other workflows (each its own board; `board` picks one): {}.",
                            others.join(", ")
                        )
                    },
                    if waiting {
                        "\n\nAn earlier proposal of yours still waits for the user; a new one replaces it."
                    } else {
                        ""
                    }
                ))
            }
            "compose_workflow" => {
                let c: Composition = serde_json::from_value(args.clone())
                    .map_err(|e| ServiceError::Invalid(format!("not a composition: {e}")))?;
                let mut workflow = Workflow::compose(&c);
                workflow.fit_harnesses(self.sessions.catalog());
                Ok(pretty(&serde_json::to_value(workflow).map_err(anyhow::Error::from)?))
            }
            "add_workflow_block" => {
                let block: Block = serde_json::from_value(args.get("block").cloned().unwrap_or_default())
                    .map_err(|e| ServiceError::Invalid(format!("`block`: {e}")))?;
                let at = match (
                    args.get("after").and_then(Value::as_str),
                    args.get("into").and_then(Value::as_str),
                ) {
                    (Some(a), None) => Placement::After(a.into()),
                    (None, Some(i)) => Placement::Into(i.into()),
                    _ => {
                        return Err(ServiceError::Invalid(
                            "give either `after` or `into` (a state id)".into(),
                        ));
                    }
                };
                let workflow = match args.get("workflow") {
                    Some(w) => serde_json::from_value(w.clone())
                        .map_err(|e| ServiceError::Invalid(format!("the workflow is not valid: {e}")))?,
                    None => {
                        self.tasks
                            .workflow_named(project.id, args.get("board").and_then(Value::as_str))
                            .await?
                            .workflow
                    }
                };
                let mut result = workflow
                    .add_block(block, &at, args.get("back_to").and_then(Value::as_str))
                    .map_err(|e| ServiceError::Invalid(e.0))?;
                result.workflow.fit_harnesses(self.sessions.catalog());
                Ok(pretty(&serde_json::to_value(result).map_err(anyhow::Error::from)?))
            }
            "skip_workflow_block" => {
                let workflow: Workflow = match args.get("workflow") {
                    Some(w) => serde_json::from_value(w.clone())
                        .map_err(|e| ServiceError::Invalid(format!("the workflow is not valid: {e}")))?,
                    None => {
                        self.tasks
                            .workflow_named(project.id, args.get("board").and_then(Value::as_str))
                            .await?
                            .workflow
                    }
                };
                let name = str_arg(args, "block")?.trim();
                let Some(at) = workflow
                    .origins
                    .iter()
                    .position(|o| o.place().is_some() && o.name().eq_ignore_ascii_case(name))
                else {
                    let blocks: Vec<&str> = workflow
                        .origins
                        .iter()
                        .filter(|o| o.place().is_some())
                        .map(|o| o.name())
                        .collect();
                    return Err(ServiceError::Invalid(format!(
                        "the workflow has no block “{name}”; it has: {}",
                        if blocks.is_empty() {
                            "none".to_owned()
                        } else {
                            blocks.join(", ")
                        }
                    )));
                };
                let result = workflow
                    .set_skip(at, args.get("skip").and_then(Value::as_str))
                    .map_err(|e| ServiceError::Invalid(e.0))?;
                Ok(pretty(&serde_json::to_value(result).map_err(anyhow::Error::from)?))
            }
            "list_agents" => {
                let agents: Vec<Value> = self
                    .sessions
                    .library_agents(project.id)
                    .await?
                    .into_iter()
                    .map(|(name, a)| {
                        json!({
                            "name": name,
                            "description": a.description,
                            "harness": a.harness,
                            "model": a.model,
                            "access": a.access,
                        })
                    })
                    .collect();
                if agents.is_empty() {
                    return Ok("The library has no agents yet; create_agent adds one.".into());
                }
                Ok(pretty(&json!({ "agents": agents })))
            }
            "create_agent" => {
                let user = caller.user_id.ok_or_else(|| {
                    ServiceError::Denied("this conversation belongs to nobody who could add agents".into())
                })?;
                let mut spec = json!({
                    "description": str_arg(args, "description")?,
                    "instructions": str_arg(args, "instructions")?,
                    "access": str_arg(args, "access")?,
                    "harness": args.get("harness").and_then(Value::as_str).map_or_else(|| self.sessions.catalog().preferred().unwrap_or(stithy_core::HarnessId::DEFAULT).to_string(), str::to_owned),
                });
                if let Some(model) = args.get("model").and_then(Value::as_str) {
                    spec["model"] = json!(model);
                }
                let spec =
                    serde_json::from_value(spec).map_err(|e| ServiceError::Invalid(format!("not an agent: {e}")))?;
                let name = str_arg(args, "name")?.trim().to_owned();
                self.library
                    .create_for(
                        user,
                        project.id,
                        crate::services::LibraryInput {
                            name: name.clone(),
                            spec,
                        },
                    )
                    .await?;
                Ok(format!(
                    "Added {name} to the project's agents (Settings → Agents). A workflow step runs as it with \"agent\": \"{name}\"."
                ))
            }
            "propose_workflow" => {
                let workflow: Workflow = serde_json::from_value(
                    args.get("workflow")
                        .cloned()
                        .ok_or_else(|| ServiceError::Invalid("`workflow` (object) is required".into()))?,
                )
                .map_err(|e| ServiceError::Invalid(format!("the workflow is not valid: {e}")))?;
                let changes: Vec<stithy_core::ProposedChange> = match args.get("changes") {
                    Some(c) => serde_json::from_value(c.clone())
                        .map_err(|e| ServiceError::Invalid(format!("`changes` is not valid: {e}")))?,
                    None => Vec::new(),
                };
                let named = args.get("board").and_then(Value::as_str).map(str::trim);
                let mut new = args.get("new").and_then(Value::as_bool).unwrap_or(false);
                let board = if new {
                    None
                } else {
                    match self.tasks.workflow_named(project.id, named).await {
                        Ok(board) => Some(board.id),
                        // A board named like the workflow that isn't there yet: it's meant to be added.
                        Err(_) if named.is_some_and(|n| n.eq_ignore_ascii_case(workflow.name.trim())) => {
                            new = true;
                            None
                        }
                        Err(e) => {
                            return Err(match e {
                                ServiceError::Invalid(m) => ServiceError::Invalid(format!(
                                    "{m}. To add a new workflow, pass `new: true` (it is named by the workflow's `name`)."
                                )),
                                e => e,
                            });
                        }
                    }
                };
                self.assistant
                    .propose(caller, board, new, workflow, str_arg(args, "summary")?, changes)
                    .await?;
                Ok(if new {
                    "Proposed as a new workflow. The user sees it beside this conversation and adds it (which \
                     saves it) or discards it; you'll be told which."
                } else {
                    "Proposed. The user sees the change beside this conversation and in the workflow editor, and \
                     applies it (which saves the workflow) or discards it; you'll be told which."
                }
                .into())
            }
            "marketplace_search" => {
                let plugins = self
                    .plugins
                    .as_ref()
                    .ok_or_else(|| ServiceError::Invalid("there is no marketplace here".into()))?;
                let query = args.get("query").and_then(Value::as_str).unwrap_or("").to_lowercase();
                let words: Vec<&str> = query.split_whitespace().collect();
                let kind = args.get("kind").and_then(Value::as_str);
                let found: Vec<Value> = plugins
                    .offers()
                    .await?
                    .into_iter()
                    .filter(|o| kind.is_none_or(|k| serde_json::to_value(o.entry.kind).is_ok_and(|v| v == k)))
                    .filter(|o| {
                        let text = format!("{} {} {}", o.entry.id, o.entry.name, o.entry.description).to_lowercase();
                        words.iter().all(|w| text.contains(w))
                    })
                    .take(30)
                    .map(|o| {
                        let newest = o.entry.newest();
                        json!({
                            "catalog": o.catalog,
                            "kind": o.entry.kind,
                            "id": o.entry.id,
                            "name": o.entry.name,
                            "description": o.entry.description,
                            "category": o.entry.category,
                            "version": newest.map(|v| v.version.clone()),
                            "installed": o.installed,
                            "needs": newest.map(|v| v.needs.clone()).unwrap_or_default(),
                        })
                    })
                    .collect();
                Ok(if found.is_empty() {
                    "Nothing in the marketplace matches. develop_plugin has an agent build it, in one of the person's \
                     plugin collections."
                        .into()
                } else {
                    pretty(&json!(found))
                })
            }
            "marketplace_propose" => {
                let plugins = self
                    .plugins
                    .as_ref()
                    .ok_or_else(|| ServiceError::Invalid("there is no marketplace here".into()))?;
                let kind: stithy_core::catalog::EntryKind = serde_json::from_value(json!(str_arg(args, "kind")?))
                    .map_err(|_| ServiceError::Invalid("`kind` is plugin, workflow, block or item".into()))?;
                let catalog = str_arg(args, "catalog")?;
                let id = str_arg(args, "id")?;
                let why = str_arg(args, "why")?.trim();
                if why.is_empty() {
                    return Err(ServiceError::Invalid(
                        "`why` says what it does for what they asked".into(),
                    ));
                }
                let offer = plugins
                    .offers()
                    .await?
                    .into_iter()
                    .find(|o| o.catalog == catalog && o.entry.kind == kind && o.entry.id == id)
                    .ok_or_else(|| {
                        ServiceError::Invalid(format!(
                            "the marketplace has no {} “{id}” in “{catalog}”: marketplace_search lists what it has",
                            str_arg(args, "kind").unwrap_or("entry")
                        ))
                    })?;
                if offer.installed.is_some() {
                    return Err(ServiceError::Invalid(format!(
                        "{} is installed here already",
                        offer.entry.name
                    )));
                }
                self.assistant
                    .propose_from_market(
                        &project,
                        stithy_core::MarketplaceProposal {
                            catalog: catalog.to_owned(),
                            kind,
                            id: id.to_owned(),
                            name: offer.entry.name.clone(),
                            category: offer.entry.category.clone(),
                            why: why.to_owned(),
                            session_id: Some(caller.id),
                            created_at: stithy_core::now_unix(),
                        },
                    )
                    .await?;
                Ok(format!(
                    "Proposed {}. The person sees it beside this conversation, opens it in the marketplace and \
                     installs or adds it there themselves; you'll be told when they do or dismiss it.",
                    offer.entry.name
                ))
            }
            other => Err(ServiceError::Invalid(format!("unknown tool {other:?}"))),
        }
    }

    async fn task_by_number(&self, project: &stithy_core::Project, args: &Value) -> ServiceResult<Task> {
        let number = args
            .get("number")
            .and_then(Value::as_i64)
            .ok_or_else(|| ServiceError::Invalid("`number` (task number) is required".into()))?;
        self.tasks
            .list(project.id)
            .await?
            .into_iter()
            .find(|t| t.number == number)
            .ok_or_else(|| ServiceError::Invalid(format!("there is no task #{number}")))
    }
}

/// A state by id or (case-insensitive) name.
fn state_id(workflow: &Workflow, state: &str) -> ServiceResult<String> {
    let state = state.trim();
    workflow
        .states
        .iter()
        .find(|s| s.id == state)
        .or_else(|| workflow.states.iter().find(|s| s.name.eq_ignore_ascii_case(state)))
        .map(|s| s.id.clone())
        .ok_or_else(|| {
            let known: Vec<_> = workflow.states.iter().map(|s| s.name.as_str()).collect();
            ServiceError::Invalid(format!("no state {state:?}; the states are {}", known.join(", ")))
        })
}

/// Tokens and cost for an agent to read: the cost at API prices, when known.
fn usage_json(u: &stithy_core::TokenUsage) -> Value {
    let mut out = json!({ "tokens": u.tokens() });
    if u.cost_usd > 0.0 {
        out["cost_usd"] = json!((u.cost_usd * 10_000.0).round() / 10_000.0);
    }
    if u.unpriced_tokens > 0 {
        out["tokens_without_a_known_price"] = json!(u.unpriced_tokens);
    }
    out
}

fn state_name(workflow: &Workflow, id: &str) -> String {
    workflow.state(id).map_or(id, |s| s.name.as_str()).to_owned()
}

pub(super) fn string_list(args: &Value, key: &str) -> ServiceResult<Vec<String>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| ServiceError::Invalid(format!("`{key}` is a list of strings")))
            })
            .collect(),
        Some(_) => Err(ServiceError::Invalid(format!("`{key}` is a list of strings"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_are_found_by_id_or_name() {
        let wf = Workflow::plan_build_review();
        let first = &wf.states[1];
        assert_eq!(state_id(&wf, &first.id).unwrap(), first.id);
        assert_eq!(state_id(&wf, &first.name.to_uppercase()).unwrap(), first.id);
        let err = state_id(&wf, "Nowhere").unwrap_err().to_string();
        assert!(err.contains(&wf.states[0].name), "{err}");
    }

    use std::time::Duration;

    use stithy_core::{ASSISTANT_ROLE, AssistantSettings};

    use crate::services::workflow::tests::{HarnessId, setup};
    use crate::services::{AssistantService, ImportService, ProjectService, ReviewService, SecretBox};

    async fn tools(h: &HarnessId) -> (AgentTools, AssistantService) {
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
        let tools = AgentTools::new(
            h.tasks.clone(),
            h.sessions.clone(),
            projects.clone(),
            h.engine.clone(),
            imports,
            reviews,
            assistant.clone(),
            crate::services::LibraryService::new(
                h.store.clone(),
                h.bus.clone(),
                projects.clone(),
                crate::testing::shipped_harnesses().await.catalog().clone(),
            ),
        );
        (tools, assistant)
    }

    async fn call(tools: &AgentTools, caller: &AgentSession, name: &str, args: Value) -> String {
        let out = tools.call(caller, name, &args).await;
        assert!(!out.is_error, "{name}: {}", out.text);
        out.text
    }

    #[tokio::test]
    async fn the_assistant_runs_the_board() {
        let h = setup().await;
        h.tasks
            .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
            .await
            .unwrap();
        let (tools, assistant) = tools(&h).await;
        let session = assistant
            .start(&h.user, &h.project, Some("hi".into()), Vec::new())
            .await
            .unwrap();
        assert!(session.is_board_assistant());
        assert_eq!(session.role.as_deref(), Some(ASSISTANT_ROLE));
        assert_eq!(
            tools.specs_for(&session).await.unwrap().len(),
            specs().len() + super::super::plugin_dev::specs().len()
        );
        // It runs in the main checkout, told that it is the board's assistant.
        let main = tools.projects.worktree_list(&h.project).await.unwrap();
        assert_eq!(session.worktree_id, main.iter().find(|w| w.is_main).unwrap().id);
        assert_eq!(assistant.current(&h.project).await.unwrap().unwrap().id, session.id);

        let created = call(
            &tools,
            &session,
            "create_task",
            json!({ "title": "Add login", "labels": ["auth"] }),
        )
        .await;
        assert!(created.contains("#1"), "{created}");
        let list = call(&tools, &session, "list_tasks", json!({ "label": "AUTH" })).await;
        assert!(list.contains("Add login") && list.contains("Backlog"), "{list}");
        let empty = call(&tools, &session, "list_tasks", json!({ "state": "Building" })).await;
        assert!(!empty.contains("Add login"), "{empty}");

        // Moving to Planning presses "Start planning", which starts a planner.
        let moved = call(
            &tools,
            &session,
            "move_task",
            json!({ "number": 1, "state": "planning" }),
        )
        .await;
        assert!(
            moved.contains("Start planning") && moved.contains("Planning"),
            "{moved}"
        );
        let task = h.tasks.list(h.project.id).await.unwrap().remove(0);
        let agents = h.sessions.list_for_task(task.id).await.unwrap();
        assert_eq!(agents.len(), 1);
        let events = h.tasks.events(task.id).await.unwrap();
        assert!(
            events
                .iter()
                .any(|e| e.actor == format!("assistant:#{}", session.number))
        );

        let detail = call(&tools, &session, "get_task", json!({ "number": 1 })).await;
        assert!(detail.contains("\"agents\"") && detail.contains("Planning"), "{detail}");
        assert!(!detail.contains("\"usage\""), "nothing used yet: {detail}");
        // What its agents used, per step, and in the list.
        h.store
            .usage()
            .add(&stithy_store::UsageRow {
                user_id: None,
                project_id: h.project.id,
                task_id: Some(task.id),
                session_id: agents[0].id,
                place: Some(stithy_core::place_key(&task.state, task.stage.as_deref())),
                model: "claude-haiku-5-5".into(),
                usage: stithy_core::TokenUsage {
                    input: 1000,
                    output: 200,
                    cost_usd: 0.01234567,
                    ..Default::default()
                },
                at: 1,
            })
            .await
            .unwrap();
        let detail: Value =
            serde_json::from_str(&call(&tools, &session, "get_task", json!({ "number": 1 })).await).unwrap();
        assert_eq!(detail["usage"]["tokens"], 1200);
        assert_eq!(detail["usage"]["cost_usd"], 0.0123);
        let step = detail["usage"]["by_step"][0]["step"].as_str().unwrap();
        assert!(step.starts_with("Planning"), "{detail}");
        let list: Value = serde_json::from_str(&call(&tools, &session, "list_tasks", json!({})).await).unwrap();
        assert_eq!(list["tasks"][0]["usage"]["cost_usd"], 0.0123);
        let running = call(&tools, &session, "list_sessions", json!({})).await;
        assert!(
            running.contains(&format!("\"number\": {}", agents[0].number)),
            "{running}"
        );
        let missing = tools.call(&session, "get_task", &json!({ "number": 99 })).await;
        assert!(missing.is_error && missing.text.contains("#99"));
        // Task agents' tools are not the assistant's.
        let wrong = tools.call(&session, "spawn_session", &json!({ "prompt": "x" })).await;
        assert!(wrong.is_error);
    }

    #[tokio::test]
    async fn a_library_agent_hands_work_to_its_sub_agents_whatever_the_harness() {
        let h = setup().await;
        let (tools, _) = tools(&h).await;
        let item = |name: &str, spec: stithy_core::AgentSpec| stithy_core::LibraryItem {
            id: stithy_core::LibraryItemId::new(),
            project_id: None,
            name: name.into(),
            spec,
            created_by: h.user.id,
            created_at: 0,
            updated_at: 0,
        };
        // A pi agent with a Claude Code reviewer as its sub-agent.
        let reviewer = stithy_core::library::example_code_reviewer();
        let mut lead = reviewer.clone();
        lead.harness = stithy_core::HarnessId::PI;
        lead.description = "Leads".into();
        lead.subagents = vec!["code-reviewer".into()];
        for i in [item("code-reviewer", reviewer), item("lead", lead)] {
            h.store.library().create(&i).await.unwrap();
        }
        let task = h
            .tasks
            .create(&h.project, "Build it", "", &[], None, "t")
            .await
            .unwrap();
        let choice = |agent: &str| crate::services::workflow::AgentChoice {
            harness: stithy_core::HarnessId::PI,
            model: None,
            profile: None,
            permission_mode: None,
            agent: Some(agent.into()),
            role: None,
            leave_out: Vec::new(),
        };
        let lead = h
            .engine
            .start_session(&task, choice("lead"), None, None, "t", None, Vec::new())
            .await
            .unwrap();
        let offered = tools.specs_for(&lead).await.unwrap();
        let run = offered.iter().find(|t| t.name == "run_subagent").expect("offered");
        assert!(run.description.contains("- code-reviewer: "), "{}", run.description);
        assert_eq!(
            run.input_schema["properties"]["agent"]["enum"],
            json!(["code-reviewer"])
        );
        // An agent without sub-agents isn't offered it.
        let plain = h
            .engine
            .start_session(&task, choice("code-reviewer"), None, None, "t", None, Vec::new())
            .await
            .unwrap();
        assert!(
            !tools
                .specs_for(&plain)
                .await
                .unwrap()
                .iter()
                .any(|t| t.name == "run_subagent")
        );

        let wrong = tools
            .call(&lead, "run_subagent", &json!({ "agent": "lead", "prompt": "x" }))
            .await;
        assert!(wrong.is_error && wrong.text.contains("code-reviewer"), "{}", wrong.text);
        let said = call(
            &tools,
            &lead,
            "run_subagent",
            json!({ "agent": "code-reviewer", "prompt": "Review the change", "timeout_seconds": 1 }),
        )
        .await;
        let child = h.sessions.spawned_children(lead.id).await.unwrap();
        assert_eq!(child.len(), 1);
        assert_eq!(child[0].agent.as_deref(), Some("code-reviewer"));
        assert_eq!(child[0].harness, stithy_core::HarnessId::CLAUDE);
        assert!(said.starts_with(&format!("Session #{} ", child[0].number)), "{said}");
    }

    #[tokio::test]
    async fn workflow_changes_wait_for_a_person() {
        let h = setup().await;
        let (tools, assistant) = tools(&h).await;
        let session = assistant.start(&h.user, &h.project, None, Vec::new()).await.unwrap();
        let guide = call(&tools, &session, "get_workflow", json!({})).await;
        assert!(guide.contains("move_to"), "{guide}");

        let bad = tools
            .call(
                &session,
                "propose_workflow",
                &json!({ "workflow": { "name": "x" }, "summary": "s" }),
            )
            .await;
        assert!(bad.is_error, "{}", bad.text);
        let mut wf = Workflow::simple();
        wf.name = "Renamed".into();
        call(
            &tools,
            &session,
            "propose_workflow",
            json!({ "workflow": wf, "summary": "Rename it" }),
        )
        .await;
        // Nothing changes until a person applies it.
        assert_ne!(h.tasks.workflow(h.project.id).await.unwrap().name, "Renamed");
        let proposal = assistant.proposal(&h.project).await.unwrap().unwrap();
        assert_eq!(
            (proposal.summary.as_str(), proposal.session_id),
            ("Rename it", Some(session.id))
        );
        assert!(proposal.changes.is_empty());

        // A change that comes with its evidence carries it; what Stithy recorded is one call away.
        call(
            &tools,
            &session,
            "propose_workflow",
            json!({ "workflow": wf, "summary": "Rename it", "changes": [
                { "what": "A new name", "why": "#1 was hard to find", "tasks": [1] }
            ] }),
        )
        .await;
        let proposal = assistant.proposal(&h.project).await.unwrap().unwrap();
        assert_eq!(
            (proposal.changes[0].what.as_str(), proposal.changes[0].tasks.as_slice()),
            ("A new name", &[1][..])
        );

        assistant.apply(&h.user, &h.project, None).await.unwrap();
        assert_eq!(h.tasks.workflow(h.project.id).await.unwrap().name, "Renamed");
        assert!(assistant.proposal(&h.project).await.unwrap().is_none());
        assert!(assistant.apply(&h.user, &h.project, None).await.is_err());

        // Changed in the editor before it's applied: as changed.
        call(
            &tools,
            &session,
            "propose_workflow",
            json!({ "workflow": wf, "summary": "Rename it" }),
        )
        .await;
        let mut edited = assistant.proposal(&h.project).await.unwrap().unwrap().workflow;
        edited.name = "Renamed by hand".into();
        assistant.apply(&h.user, &h.project, Some(edited)).await.unwrap();
        assert_eq!(h.tasks.workflow(h.project.id).await.unwrap().name, "Renamed by hand");
    }

    #[tokio::test]
    async fn the_assistant_builds_workflows_from_blocks() {
        let h = setup().await;
        let (tools, assistant) = tools(&h).await;
        let session = assistant.start(&h.user, &h.project, None, Vec::new()).await.unwrap();
        let wf: Workflow = serde_json::from_str(
            &call(
                &tools,
                &session,
                "compose_workflow",
                json!({ "plan": "plan", "review": "ai", "finish": "pull_request" }),
            )
            .await,
        )
        .unwrap();
        assert_eq!(wf.name, "Plan → Build ⇄ Review → Pull request");
        h.tasks
            .set_default_definition(&h.project, &Workflow::plan_build_review(), "t")
            .await
            .unwrap();
        let result: Value = serde_json::from_str(
            &call(
                &tools,
                &session,
                "add_workflow_block",
                json!({ "block": "pull_request", "after": "code_review" }),
            )
            .await,
        )
        .unwrap();
        assert_eq!(result["issues"], json!([]));
        assert_eq!(result["back_to"], "building");
        let states: Vec<&str> = result["workflow"]["states"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect();
        assert!(states.contains(&"pull_request"), "{states:?}");
        // On a workflow it's given, with what to check.
        let result: Value = serde_json::from_str(
            &call(
                &tools,
                &session,
                "add_workflow_block",
                json!({ "block": "review", "after": "in_progress", "workflow": Workflow::simple() }),
            )
            .await,
        )
        .unwrap();
        assert!(!result["issues"].as_array().unwrap().is_empty(), "{result}");
        let bad = tools
            .call(
                &session,
                "add_workflow_block",
                &json!({ "block": "review", "after": "nope" }),
            )
            .await;
        assert!(bad.is_error && bad.text.contains("no column"), "{}", bad.text);
        // A skip button around the plan; none around a review the builder hands on to.
        let result: Value = serde_json::from_str(
            &call(
                &tools,
                &session,
                "skip_workflow_block",
                json!({ "block": "plan", "skip": "Skip planning" }),
            )
            .await,
        )
        .unwrap();
        let labels: Vec<&str> = result["workflow"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["state"] == "backlog" && n["type"] == "button")
            .filter_map(|n| n["label"].as_str())
            .collect();
        assert_eq!(labels, ["Start planning", "Skip planning"]);
        let bad = tools
            .call(
                &session,
                "skip_workflow_block",
                &json!({ "block": "Your review", "skip": "Skip" }),
            )
            .await;
        assert!(bad.is_error && bad.text.contains("a decision"), "{}", bad.text);
    }

    #[tokio::test]
    async fn settings_are_checked() {
        let h = setup().await;
        let (_, assistant) = tools(&h).await;
        assert_eq!(
            assistant.settings(&h.project).await.unwrap(),
            AssistantSettings {
                harness: stithy_core::HarnessId::CLAUDE,
                ..AssistantSettings::default()
            }
        );
        let bad = AssistantSettings {
            mode: Some("sideways".into()),
            ..Default::default()
        };
        assert!(assistant.set_settings(&h.user, &h.project, bad).await.is_err());
        let good = AssistantSettings {
            model: Some(" ".into()),
            mode: Some("plan".into()),
            instructions: "  Be brief. ".into(),
            ..Default::default()
        };
        let saved = assistant.set_settings(&h.user, &h.project, good).await.unwrap();
        assert_eq!((saved.model, saved.mode.as_deref()), (None, Some("plan")));
        assert!(
            assistant
                .system_prompt(&h.project)
                .await
                .unwrap()
                .ends_with("Be brief.")
        );
    }

    #[test]
    fn tool_names_are_unique() {
        let mut names: Vec<_> = specs().iter().map(|s| s.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before);
    }

    #[tokio::test]
    async fn the_assistant_lists_and_creates_agents() {
        let h = setup().await;
        let (tools, assistant) = tools(&h).await;
        let caller = assistant
            .start(&h.user, &h.project, Some("hi".into()), Vec::new())
            .await
            .unwrap();
        assert!(
            call(&tools, &caller, "list_agents", json!({}))
                .await
                .contains("no agents yet")
        );
        let args = json!({
            "name": "tester",
            "description": "Runs the tests",
            "instructions": "Run the tests and report.",
            "access": "read_only",
        });
        assert!(
            call(&tools, &caller, "create_agent", args.clone())
                .await
                .contains("Added tester")
        );
        let listed = call(&tools, &caller, "list_agents", json!({})).await;
        assert!(
            listed.contains("\"tester\"") && listed.contains("read_only"),
            "{listed}"
        );
        let item = h.store.library().list(Some(h.project.id)).await.unwrap().remove(0);
        assert_eq!(item.project_id, Some(h.project.id));
        assert_eq!(item.spec.sandbox, stithy_core::library::AgentSandbox::Inherit);
        // The same name again is refused.
        assert!(tools.call(&caller, "create_agent", &args).await.is_error);
    }
}
