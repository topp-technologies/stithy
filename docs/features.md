# Features

Everything Stithy has. It is one program, under the Apache License 2.0, with
no editions and no limits. What is about other people (members, assignees,
sharing, budgets per person) shows once a second person signs in. On a
server of one person it stays out of the way.

## Agents and sessions

| Feature | What | Docs |
| --- | --- | --- |
| **Chats** | Claude Code, pi, Oh My Pi, GitHub Copilot CLI and any ACP agent run as chats by default: the agent's own permission choices, its questions answered on the session, **Interrupt**, the same four modes everywhere, its models and thinking levels. They keep working while the server restarts | [Chats](tasks.md#chats-and-terminals) |
| **Any ACP agent** | An admin adds one by its command (Gemini CLI, Goose…). Its keys are set on each runner, never on the server. The marketplace has a demo agent of this kind | [Adding an agent](tasks.md#adding-an-agent) |
| **Real terminal UIs** | **Runs as: A terminal** runs Claude Code, pi or Oh My Pi in tmux on its runner, with a web terminal, a prompt box and `stithyd attach` over SSH | [In a terminal](tasks.md#in-a-terminal) |
| **Fork, resume, sub-agents** | Sub-agents are tracked under their parent. A library agent of any harness hands work to the agents it names | [Agents](library.md) |
| **A worktree per task** | So agents work in parallel | |
| **The project's environment** | From its `.envrc` (direnv, devenv), loaded once when an agent starts | [Runners](runners.md#a-projects-environment-direnv-devenv) |
| **Questions from agents** | Answered in the browser or on the phone | [Questions](assistant.md#questions-to-the-user) |
| **Usage limits waited out** | An agent stopped by its plan's limit goes on when it resets | [Sessions](library.md#sessions) |
| **Sandbox** | bubblewrap, on by default on Linux, set per project. macOS has none | [Sandbox](sandbox.md) |
| **Runners** | Where every agent runs: a machine of one's own, or a service beside the server, connected with a one-time code. They work in their own checkouts, synced with the server by git, and wait while offline. A default machine, and a pick per session. The packages and the NixOS module bring services for them | [Runners](runners.md) |
| **Ready-made agents** | Picked when a session starts, read-only or not | [Agents](library.md) |
| **Agent tools** | Over MCP: read and document the task, delegate, ask | [Agent tools](assistant.md#agent-tools-the-stithy-mcp-server) |

## Board, tasks and workflows

| Feature | What | Docs |
| --- | --- | --- |
| **The board** | Several workflows per project. **Whose turn** across all of them, what is stuck, what agents do, what comes next. A **table** with bulk actions. One waiting task at a time on a phone. Both are board views, plugins that can be removed or replaced | [The board](tasks.md#the-board) |
| **The backlog** | Your order, what was imported to sort, facets and search. A plugin | [The backlog](tasks.md#the-backlog) |
| **The task page** | Its timeline, any moment as it was, review rounds, outputs | [The task page](tasks.md#the-task-page) |
| **Terminals on a task** | Your own shell in its worktree, kept across reloads | [A terminal of your own](tasks.md#a-terminal-of-your-own) |
| **Blocks and the canvas** | Plan, Your review, AI review, Pull request. A column's settings say in words what runs there. Any change can be undone | [Blocks](workflows.md#blocks) |
| **Your own commands** | As workflow steps, with **Waiting longer than** and **branch activity** triggers | [Workflow nodes](workflow-nodes.md) |
| **Branches** | Each step goes on by Then, If it fails, or an **If**'s Yes and No | [Actions](workflow-nodes.md#actions) |
| **Gates** | A state lets a task in only when CI passed or a test on a document holds. Owners may move it anyway | [Gates](workflow-nodes.md#gates) |
| **Skipping a step** | A skip button around a block, or a decision by an agent or a script | [Skipping a step](workflows.md#skipping-a-step) |
| **Review loop** | Build ⇄ review rounds with a limit, AI review then yours | [Build ⇄ Review](workflows.md#build--review) |
| **Sub-tasks** | A task split into tasks of their own | [On a task](assistant.md#on-a-task) |
| **Your library** | Workflows and blocks saved from the editor, kept in the marketplace (rename, remove, export, import) | [The library](workflows.md#the-library) |
| **Automations** | Schedules, tracker events, pushes, tags, CI going red or green, other automations, webhooks, runs by hand. Built on a canvas, with branches. A plugin | [Automations](automations.md) |
| **The assistant** | One per project, beside every page and on each task. It proposes workflow changes and automations, and adds the agents a workflow needs | [The assistant](assistant.md#the-assistant) |
| **The workflow learns** | Friction, time per column, Health in the editor, and a review by an agent with proposals. A plugin | [The workflow learns](workflows.md#the-workflow-learns) |

## Plugins (preview)

| Feature | What | Docs |
| --- | --- | --- |
| **Kinds** | Harnesses, trackers, notification channels, tools for agents, steps and gates, views, and long-lived plugins with tables, events, timers, webhooks and hooks | [Plugins](plugins.md) |
| **A sandbox each** | WebAssembly that reaches only what an admin allows. Stopped and reported when it keeps failing | [What it may do](plugins.md#what-it-may-do) |
| **The marketplace** | What the catalogs offer, by category, with one page per plugin. Also workflows, blocks and ready-made automations | [The marketplace](plugins.md#the-marketplace) |
| **Catalogs** | Stithy's own beside the program installs the default set, offline too. Catalogs at an address are signed. Plugins update by themselves, unless a version asks for more or is a new major one | [Catalogs](writing-plugins.md#catalogs) |
| **Plugin collections** | Git repositories of the plugins people make, connected to a remote with a deploy key. Development sessions, a working copy only you see, git handled by itself, and **Release…** | [Plugin collections](plugins.md#plugin-collections) |
| **Built by the assistant** | Asked for what Stithy doesn't do, it starts a development session of a plugin | [Plugins the assistant has built](plugins.md#plugins-the-assistant-has-built) |
| **The view SDK** | Views written as plain web pages, with Stithy's look and API | [Views](writing-plugins.md#views) |

## Code

| Feature | What | Docs |
| --- | --- | --- |
| **The Code tab** | Each worktree's changes, commits and files | |
| **Line comments** | They follow the code and become review threads | [Code review](review.md) |
| **Pull requests** | On GitHub, GitLab and Bitbucket Data Center: opened, watched, answered, merged | [Pull requests](review.md#pull-requests) |
| **Connections** | GitHub, GitLab, Jira Cloud and Jira Server and Data Center issues as tasks, kept in sync. Webhooks bring changes at once. Admins hear of one that keeps failing | [Connections](connections.md) |

## Knowledge

| Feature | What | Docs |
| --- | --- | --- |
| **Facts with sources** | What tasks learn, with code at a commit, pages, issues, answers or MCP tools as sources. Agents propose, a person reviews | [Knowledge](knowledge.md) |
| **Out-of-date checks** | Without an agent: code on the base branch, issues, pages, Confluence by version, MCP tools an owner ticked | [Out of date](knowledge.md#out-of-date) |
| **Disputes** | Between entries, settled by a person | [Disputed](knowledge.md#disputed) |
| **Labels** | Keep confidential entries and task files from models in the cloud | [Labels](knowledge.md#labels) |

## Usage and everyday

| Feature | What | Docs |
| --- | --- | --- |
| **Tokens and cost** | At API prices, per session, task and project, with your own prices per model. A plugin, Usage | [Usage and cost](usage.md#usage-and-cost) |
| **Budgets** | Per project and month, and per task. Told at 80%, optionally pausing the agents. A plugin | [Budgets](usage.md#budgets) |
| **Workflow health across projects** | On one page (Settings → Workflow health) | [Health](workflows.md#health) |
| **Notifications** | Web push, e-mail, channels from plugins, and **the bell** with everything one was told | [Notifications](configuration.md#notifications) |
| **Search, phone UI, tutorial** | Throughout | [Tutorial](tutorial.md) |
| **Install** | Linux (Ubuntu, Debian, Fedora, RHEL 9, Arch, NixOS), macOS, Windows in WSL2. SQLite or Postgres. `stithyd secret-key rotate` for a new key | [Install](deploy.md) |

## Teams

Shown once more than one person signs in (`multi_user` in `/api/system`:
enabled people, service accounts aside). Settings → Users is always there
for admins, to add the first teammate.

| Feature | What | Docs |
| --- | --- | --- |
| **Several users** | Accounts, admins, password resets, disabling, groups, and service accounts for automations | [People](team.md#people) |
| **Members and roles** | Owners and members per project | [Members](team.md#members-of-a-project) |
| **Assigning tasks** | An assignee, the person filter, and what waits on a task told to its assignee alone | [Assigning tasks](team.md#assigning-tasks) |
| **Each person's runner** | Their agents run as them, with their own subscription and credentials. Admins see everyone's runners and pair service accounts' | [Runners](runners.md) |
| **Typing into someone else's agent** | Its page says whose agent it is and that you act as them | [More than one machine](runners.md#more-than-one-machine) |
| **Budgets per person** | Per project or across projects, pausing agents if set | [Budgets per person](team.md#budgets-per-person) |
| **Team library** | Workflows and blocks shared with everyone, a group or a project's members. Versions, and updates by three-way merge | [Sharing](workflows.md#sharing-versions-and-updates) |
| **Team automations** | Run as a chosen person or service account, ask before each run, a monthly budget, shared in the library, all runs on one page | [Options](automations.md#options) |
| **Team knowledge** | Entries seen only by chosen people, reviewers per project, entries shared with other projects | [Team knowledge](knowledge.md#team-knowledge) |
| **Plugins for a team** | Anyone adds views and tools for themselves, and shares them. Admins name plugin managers | [Plugins of your own](plugins.md#plugins-of-your-own) |
| **Escalation** | When something still waits after the project's time (5 minutes to 7 days, off by default), its owners are told and those it waits for reminded | [Escalation](team.md#escalation) |

## For an organisation

| Feature | What | Docs |
| --- | --- | --- |
| **Company trackers** | Jira Server and Data Center issues, Confluence Data Center pages for knowledge, Bitbucket Data Center pull requests | [Connections](connections.md) |
| **Knowledge governance** | A record of what agents read, a label policy projects can't loosen, retention, and entries with secrets turned down | [Governance](knowledge.md#knowledge-governance) |
| **Plugin policy** | Only signed or listed plugins, limits on what they may be allowed, the organisation's own signed catalogs, updates approved one by one or pinned | [Plugin policy](plugins.md#plugin-policy) |
| **What plugins did** | Every change, agent started, request, tool call, grant and refusal, kept 180 days, exported as CSV | [What plugins did](plugins.md#what-plugins-did) |

## Planned

Built when an organisation asks for it:

- **Single sign-on with SAML** and **SCIM** provisioning.
- **Audit log** of everything else (knowledge reads have theirs).
- **Organisation policies**: a required sandbox, network allowlists,
  required reviews.
- **Support with response times**.

## Services

- **A hosted relay** to reach your server from outside, planned after the
  first release. Its client will be in the core and speak to any relay. A
  reverse proxy, an SSH tunnel or a VPN such as Tailscale stay the free
  ways in ([Install](deploy.md)).

<!-- not on the site -->
## Notes

- **Nothing about other people on a server of one**: assignees, the person
  filter, members, sharing, budgets per person, who a tracker's people are
  and who started an agent show only once more than one person signs in
  (`useMultiUser()` in `web/src/system.ts`, plugin views with
  `several_people = true`). Settings → Users is there for admins anyway.
<!-- /not on the site -->
