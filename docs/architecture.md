# Architecture

How Stithy's code is built, from the whole picture down to the modules. The
first section needs no knowledge of the code. Each section after it takes
one part and names the files that do the work.
[The parts of the code](#the-parts-of-the-code), at the end, maps the
repository.

<!-- not on the site -->
The pictures are drawn from text. Most are drawn by hand in
`docs/diagrams/hand.py`, the rest (`docs/diagrams/*.d2`) with
[D2](https://d2lang.com). `gen-diagrams` in the devenv shell writes the SVGs
again.
<!-- /not on the site -->

## Stithy at a glance

[![Stithy at a glance: stithyd in the middle. People use it from a browser or phone. It starts and watches coding agents on runners, which edit, run and commit in a worktree per task. It reads issues and pull requests from forges and trackers, and tells people what happened by push, email or Slack.](diagrams/overview.svg)](diagrams/overview.svg)

Stithy is **one program, `stithyd`**, and the **web UI** it serves.

- It keeps **projects** (git repositories) and their **tasks**.
- It starts **coding agents** (programs such as Claude Code or pi that change
  code by themselves), each in a **worktree** of its task, and follows what
  they do.
- Agents run only on **runners**: `stithyd runner connect` on some machine,
  as a person's or a service's account. People and services start runners.
  The server never does.
- It talks to **forges and trackers**, and notifies people.
- What it knows of the world outside (each kind of agent, each tracker)
  comes from **plugins**.

## Inside stithyd

[![Inside stithyd: browsers and forges talk to its HTTP and WebSocket layer. Behind it the services (projects and tasks, the workflow engine, sessions, connections, notifications and more) publish every change on an event bus, which goes out to every open page. Underneath are the store, the plugin host, git and the runner hub. The hub holds one WebSocket to each runner, where every agent runs: jobs go out, hooks and tool calls come back.](diagrams/server.svg)](diagrams/server.svg)

One process holds it all, in three layers.

**`http/`** is the HTTP and WebSocket server
([axum](https://github.com/tokio-rs/axum)).

- `http/routes/` has a module per area of the API (`tasks.rs`,
  `sessions.rs`, `hooks.rs`, `runners.rs`, `ws.rs`…). Each checks who asks
  and calls a service.
- `http/session.rs` is sign-in: a session cookie (passwords are Argon2
  hashes, `auth.rs`), plus a CSRF header and a matching `Origin` for
  requests that change something. Agents use a token per session instead.
- `http/web.rs` serves the web UI, which is built into the binary.

**`services/`** is the logic, one service per area:

| Module | What it does |
| --- | --- |
| `tasks.rs`, `projects.rs` | Tasks and projects |
| `workflow.rs`, `flows/` | The workflow engine: runs a workflow's steps when something happens to a task, and asks the gates before a task moves |
| `steps.rs` | Runs steps for plugins (the Automations plugin's flows) |
| `sessions.rs`, `sessions/conversation.rs` | Agents: starting, following, stopping, and agents spoken to over ACP |
| `harnesses.rs`, `transcripts.rs` | The harnesses this server has, and reading an agent's conversation |
| `agent_tools.rs` | The tools agents get from Stithy |
| `imports.rs` | Connections to trackers: issues into tasks, pull requests |
| `review.rs`, `story.rs`, `snapshots.rs` | Code review, a task's timeline, the code at a moment of it |
| `notify.rs`, `push.rs`, `email.rs`, `channels.rs` | Telling people: the bell, web push, email, channel plugins |
| `plugins/`, `catalogs.rs` | Installing plugins, their grants, calling them |
| `holds/` | What pauses agents, such as a budget's limit |
| `watcher.rs` | Watches worktrees' files and reports changes |

**`services/events.rs`** is the **event bus** (a Tokio broadcast channel).

- Every change is published once as an `Event` (`crates/core/src/event.rs`).
- `http/routes/ws.rs` sends each open page the events of the projects its
  person may see (`/api/events`).
- The web UI folds them into its cached queries (`web/src/live.ts`), so
  pages update without polling.
- A service that must react to a change, like the workflow engine, is
  called by the service that made it.

Underneath are the **store**, the **plugin host**, the **runner hub** and
**git**, described below.

A few loops run on their own:

| What | Where | How often |
| --- | --- | --- |
| Check that each running agent's terminal is still there, and read the exit of those that ended | `sessions.rs`, `reconcile` | Every 3 seconds |
| Report changes to worktrees' files | `watcher.rs` (inotify) | 300 ms after the last change |
| Sync connections (besides their webhooks) | `imports.rs` | Every 30 seconds |
| Look at pull requests of tasks that wait for them | `workflow.rs`, `spawn_pr_watcher` | Regularly, and at once on a webhook |
| Fire timed triggers and plugins' timers | `workflow.rs`, `steps.rs`, `plugins/` | When due |
| Clear expired sign-ins and unused uploads | `http/mod.rs`, `uploads.rs` | Hourly |

## Plugins

[![Plugins: Stithy asks a plugin wherever it needs something it doesn't know itself. Four kinds plug into it, each with the plugins of Stithy's catalog: harnesses (Claude Code, pi, Oh My Pi, Copilot CLI, the demo agents), trackers (GitHub, GitLab, Jira Cloud, Jira Server and Data Center, Bitbucket Data Center), apps (Automations, Budgets, Knowledge, Workflow health) and views (Backlog, Table, Usage, Whose turn).](diagrams/plugins.svg)](diagrams/plugins.svg)

| Part | Where | What it does |
| --- | --- | --- |
| **The interface** | `crates/plugin-host/wit/plugin.wit` | WIT, the [component model](https://component-model.bytecodealliance.org)'s interface language. One *world* per kind of plugin (`harness`, `tracker`, `channel`, `tool`, `block`, `view`, `app`), each with what the plugin exports and the host interfaces it may import |
| **The host** | `crates/plugin-host` | Runs a component in [wasmtime](https://wasmtime.dev): a module per world, and `limits.rs` (a fresh store per call, at most 64 MB and 5 seconds). A failure ends that call, never the daemon. Only the host interfaces the plugin's **grants** allow are linked |
| **In the daemon** | `services/plugins/` | Installs packages (`package.rs`), keeps grants and health, and does what a call asks of the host (`calls.rs` for storage and HTTP to granted hosts, `app.rs` for tables, timers, events and the API of long-lived plugins) |

What the kinds of plugin add:

- **Harnesses** have a fixed core (`describe`, `assets`, `launch`,
  `interpret`, `models`, `sandbox-paths`) and `call` for the rest, by
  capability (`screen`, `transcripts`, `subagents`, `hooks`, `waits`). The
  operations are in `crates/core/src/harness.rs` (`ops`).
- **Workflow nodes.** A manifest's `[[kinds]]` lists steps (`action`) and
  gates, each with its settings as a JSON Schema and where it may be used.
  In a workflow, such a node's type is `<plugin>/<kind>`. When the engine
  reaches one, `PluginService::run_step` (or `judge_gate`) calls the plugin,
  and the outcome picks the next step, as for Stithy's own. If its plugin
  isn't running, the step fails and the gate says no. A workflow from a
  catalog lists the plugins it needs, and adding it installs them.
- **Tools for agents** are functions an agent can call while it works. A
  plugin's tools are named `<plugin>_<tool>` (`plugins::tool_name`), and the
  plugin answers the call. Knowledge, for example, gives agents
  `knowledge_search`, `knowledge_get` and `knowledge_propose`.
- **Views** are web pages, served from `/plugins/<id>/view/` into a frame
  without an origin of its own. They reach Stithy's API through the page
  around them, as the person looking (`web/src/plugins/`).

What a plugin may do and how to write one: [Plugins](plugins.md).

The plugins Stithy comes with are in `plugins/`, one crate each:

| Kind | Plugins | Crates |
| --- | --- | --- |
| Harnesses | Claude Code, pi, Oh My Pi, GitHub Copilot CLI, the demo agent and the demo agent without a terminal | `harness-*`, built on `harness-sdk`. What Stithy knows of each agent is in `harness-adapters` |
| Trackers | GitHub, GitLab, Jira Cloud, Jira Server and Data Center, Bitbucket Data Center | `tracker-*`, built on `tracker-sdk`, with the code in `trackers` and `company-trackers` |
| Apps | Automations, Budgets, Knowledge, Workflow health. Long-lived, with tables, pages and tools for agents | `automations`, `budgets`, `knowledge`, `workflow-health`. Their pages are in `web/src/plugins/` |
| Views | Backlog, Table, Usage, Whose turn. Pages only, no WebAssembly | `views/*` (the manifests). The pages are in `web/src/plugins/` |

## The marketplace

[![The marketplace: catalogs are an index.json and the packages it lists: Stithy's own beside the program, one at an address (signed), an organisation's, and a plugin collection's in git. Stithy reads them at start, every six hours and on request. The marketplace shows what they offer: a person picks a plugin to install, which is checked and kept per version, or adds workflows and blocks to the library. Updates come from the same reading: small ones install by themselves, big ones wait for an admin.](diagrams/marketplace.svg)](diagrams/marketplace.svg)

Every plugin, ready-made workflow and block comes from a **catalog**: a
folder or an address holding `index.json` (format in
`crates/core/src/catalog.rs`) and the files it lists. Each entry is a
`plugin`, a `workflow`, a `block`, or an `item` of a category a plugin
adds. A plugin's version carries its manifest, so the marketplace shows
what it brings before anything is fetched.

**Where catalogs come from** (`services/catalogs.rs`):

| Catalog | Notes |
| --- | --- |
| Stithy's own | A folder beside the program (`share/stithy/catalog`, or `target/catalog` in development). `stithy-catalog` (`crates/catalog-tool`) writes it from `plugins/`, `web/dist`, `catalog/library` and `catalog/items` |
| The config's `catalogs` | Folders and `https://` addresses. One at an address must be signed (`index.json.sig`, Ed25519) by Stithy's key or one of `catalog_keys`. Kept in `cache/catalogs` for when it can't be reached |
| An organisation's | Added by its plugin rules (`plugins/rules.rs`) |
| A plugin collection's | The `stithy-catalog` branch of its git repository, written by a release (`collections/release.rs`). Only the collection's people see it |

**What happens with them:**

- **Reading**: at start, every six hours and on **Check for updates**. An
  entry two catalogs offer comes from the first.
- **Offers** (`PluginService::offers`): every entry, with the installed and
  any newer version. `http/routes/marketplace.rs` serves them to
  `web/src/pages/Marketplace.tsx`.
- **Installing** (`install_entry`): the newest version this Stithy can run
  is fetched, checked against its SHA-256, unpacked (`plugins/package.rs`)
  and handed to the plugin rules. The package is kept with the version
  before it, for **Go back**. The grants go into the store, and the plugin
  is loaded.
- **The default set**: on a server's first start, `install_defaults`
  installs each entry marked `default`. One an admin removes isn't
  installed again.
- **Updates** (`update_all`, after each reading): a new minor or patch
  version installs by itself. A new major version, or one that asks for
  more, waits for an admin.
- **Workflows and blocks** go into the library (`services/templates.rs`),
  with the plugins their steps need. **Items** are handed to their plugin
  (`services/catalog_items.rs`), which makes one in the chosen project.

How to use it, and how to make a catalog of your own:
[Plugins → The marketplace](plugins.md#the-marketplace) and
[Catalogs](writing-plugins.md#catalogs).

## Workflows

A workflow (`crates/core/src/workflow.rs`) is data, stored as JSON: the
states a task goes through, and a graph of nodes. Each **trigger** is wired
to **steps**. `crates/core/src/flow.rs` is the model that workflows and the
Automations plugin share: which kinds of node exist, and how a step ended
(its outcome), which decides the next step.

The engine is `services/workflow.rs`, with `services/flows/` for what the
steps do (start an agent, run a command, decide). `Trigger` lists what
starts a chain: a button, a task entering a state, a session's transition,
a tracker's or forge's event, a time.

[![A workflow run on a track: a trigger (a state, a button, an event, a time) starts it. Its steps follow one another, each outcome picking the next (done: run a command, failed: tell someone). Gates stand before the next state, into which the task then moves.](diagrams/workflow.svg)](diagrams/workflow.svg)

Before a task enters a state, the engine asks that state's **gates**. A
refusal stops the move and gives its reason. Runs and their steps are kept
in the store (`crates/store/src/flow_runs.rs`), and `story.rs` puts them on
the task's timeline.

## Runners

Every agent, workflow command and task terminal runs on a runner, never as
the server's own account. The server never starts a runner. People and
services do (the packages' `stithy-runner` unit, the NixOS module's
`services.stithy-runner`).

`crates/stithyd/src/runner/` holds everything about where agents run,
behind the `Runner` trait:

| Module | What it does |
| --- | --- |
| `serve.rs` | `stithyd runner connect`: the program on the runner's machine. It starts the agents in tmux there |
| `local.rs` | `LocalRunner`: what `serve.rs` runs things with, as its own account |
| `wire.rs`, `protocol.rs` | The connection: JSON messages over one WebSocket, either side calling the other. Terminals and git bundles share it |
| `hub.rs` | The server's side: paired runners, connected ones, and what they ask for (hooks, tool calls, worktrees' files) |
| `connected.rs` | A runner as the server sees it: every `Runner` call goes over its connection |
| `checkout.rs` | The runner's own checkouts of the server's worktrees |

How it fits together:

1. A runner pairs once with a one-time code and then keeps a key of its own.
2. It opens one WebSocket out to `/api/runners/connect`, so its machine needs
   no open port.
3. The server keeps every task's worktree. Before anything runs, the
   runner's checkout is brought up to date with git bundles.
4. Agents' hooks and tool calls go to a small proxy on the runner, which
   sends the worktree's changes up first, so the server sees what the agent
   did.

Both sides must speak the same protocol version. Setting one up:
[Runners](runners.md).

## Agents

[![How an agent runs, nested: a runner (stithyd runner connect, as its account) holds a tmux session on its own socket, which outlives restarts. Inside it the sandbox (bubblewrap) runs the coding agent, which edits, runs and commits in the runner's checkout of its worktree. Its hooks (stithyd hook) and Stithy's tools (stithyd mcp) go to the runner's proxy and over the WebSocket to stithyd.](diagrams/agents.svg)](diagrams/agents.svg)

An agent's run is a **session** (`AgentSession`,
`crates/core/src/session.rs`), managed by `services/sessions.rs`. Two
interfaces in `crates/core` keep it apart from the kind of agent and from
the machine:

- **`HarnessAdapter`** (`harness.rs`): what Stithy needs to know about one
  kind of agent. `services/harnesses.rs` makes one for each harness plugin.
- **`Runner`** (`runner.rs`): where agents run and as whom. It starts
  terminals, runs git and commands, and reads files as the agent's account.

**Starting.**

1. `sessions.rs` asks the adapter to `launch`: the command line, its
   environment, the files it needs (Claude Code's hook settings, for
   example) and the folders it must write besides its worktree.
2. The command is wrapped in the [sandbox](sandbox.md)
   (`crates/core/src/sandbox.rs`) and sent to the session's runner.
3. The runner starts it in a tmux session on its own socket
   (`crates/term-tmux`). tmux keeps agents running when `stithyd` or the
   runner restarts, and `reconcile` finds them again.

**The terminal in the browser** is a real one. `crates/term-tmux` runs
`tmux attach` in a pseudo-terminal, and `http/routes/ws.rs` passes its
bytes over the runner's connection to [xterm.js](https://xtermjs.org) in the
page. `stithyd attach` (`cli.rs`) does the same over SSH on the runner's
machine.

**Following the agent.** The adapter turns three sources into Stithy's
`AgentSignal`s (state, usage, last message, questions):

1. **Hooks.** The agent runs `stithyd hook` (`hook.rs`) on each of its
   events. It posts the event to `/api/hooks/{session}` with the session's
   token, through the runner. The adapter's `interpret` returns the
   signals, and `sessions.rs` applies them (`apply_signals`). The new state
   goes out on the event bus and, as a `SessionTransition`, to the workflow
   engine.
2. **The conversation.** The adapter finds and parses the agent's
   conversation (`transcripts.rs`). The runner reads the file.
3. **The screen.** For harnesses with the `screen` capability, the adapter
   reads what the hooks don't show, such as a question asked before they
   run. `reconcile` reads an ended agent's exit code from it.

[![One hook event through the modules: (1) stithyd hook, in hook.rs, posts the agent's event to /api/hooks/{session} with the session's token. (2) http/routes/hooks.rs checks the token and hands it to the session. (3) The harness plugin's interpret turns it into AgentSignals. (4) services/sessions.rs applies them: the new state goes to the store, the event bus and the workflow engine. (5) If the event waits for an answer, the harness plugin's hook_reply writes it, and it goes back to the agent as the hook's output.](diagrams/hook.svg)](diagrams/hook.svg)

A session's states (`SessionState`):

[![A session's states: Starting goes to Working at the first signal. Working goes to Waiting when it asks the person and back when answered, and to Idle when its turn ends and back on a new prompt. Any state goes to Exited when the process ends, and Exited goes back to Starting when resumed.](diagrams/states.svg)](diagrams/states.svg)

**Agents over ACP.** An agent that speaks the
[Agent Client Protocol](https://agentclientprotocol.com) needs no harness
plugin. `sessions/conversation.rs` is its client and turns what it says into
the same signals. The agent runs under `stithyd acp-hold` (`acp_hold.rs`),
which keeps it alive in its tmux session across restarts. The daemon reaches
it over a socket, through the runner.

**Stithy's tools for agents** are in `services/agent_tools.rs`, served at
`/api/agent/{session}/tools` (`http/routes/agent.rs`). Claude Code reaches
them through an MCP server, `stithyd mcp` (`mcp.rs`). pi reaches them
through extension tools. Plugins add their own ([Plugins](#plugins)).

## Data

| What | Where |
| --- | --- |
| **The database** | `crates/store`. Queries in SQL that both SQLite and PostgreSQL understand, through sqlx's `Any` driver, so the database URL picks the backend. Its schema changes only by numbered migrations, one chain per backend, kept to the same tables by a test |
| **Secrets** in the database (a tracker's token, for example) | Sealed with `secret.key` from the data folder (`services/secrets.rs`), so a database backup alone doesn't reveal them |
| **The data folder** (`/var/lib/stithy` on a server) | The SQLite database, `vapid.key` (web push), task files, avatars, installed plugins and the catalogs' cache |
| **Code** | The project's repository: worktrees under `.stithy/worktrees/` (`crates/git`), and the snapshots of a task's moments as git objects under `refs/stithy/` (`crates/git/src/snapshot.rs`) |

## The parts of the code

[![The parts of the code: web/ talks to crates/stithyd over /api and WebSockets, with types generated from Rust. crates/catalog-tool packs the plugins and builds plugins/. stithyd uses crates/store, crates/plugin-host, crates/term-tmux and crates/git, which build on crates/core. The plugin host runs the WebAssembly plugins of plugins/, which use the SDK crates and crates/core.](diagrams/crates.svg)](diagrams/crates.svg)

| Path | What it is |
| --- | --- |
| `crates/core` | The types everything shares: tasks, workflows and flows, sessions, events, and the interfaces the others implement (`HarnessAdapter`, `Runner`, `TerminalHost`, `Importer`). No I/O of its own |
| `crates/store` | The database: a module per group of tables, and the migrations for SQLite and PostgreSQL |
| `crates/stithyd` | The program: `http/` (the API), `services/` (the logic), `runner/` (where agents run), and the helper commands agents run (`hook.rs`, `mcp.rs`) |
| `crates/term-tmux` | Terminals: agents' tmux sessions, and attaching to them |
| `crates/git` | git: repositories, worktrees, diffs, snapshots |
| `crates/plugin-host` | The plugin host (wasmtime) and the plugins' interface, `wit/plugin.wit` |
| `crates/plugin-dist`, `crates/catalog-tool` | Build `plugins/` for WebAssembly and pack them, with the web UI's views, into the catalog |
| `plugins/` | The plugins that come with Stithy, a Cargo workspace of its own |
| `web/` | The web UI: React, TanStack Router and Query, Tailwind. `src/gen` holds the API's types, generated from Rust (`ts-rs`) |

`crates/core` is the shared vocabulary. Where two parts must agree (what a
hook means, what a runner can do), the type or trait lives there, and both
depend on core rather than on each other.

More: [Backups and upgrades](configuration.md#backups-and-upgrades) says what to
save, [Developing Stithy](development.md) how to build and test, and
`AGENTS.md` in the repository the rules for changing the code.
