# Changelog

What changes for the people using Stithy, one line per change, written with
the change ([Keep a Changelog](https://keepachangelog.com/en/1.1.0/)). A
release copies its section into its notes on GitHub.

## [Unreleased]

### Added

- Projects that use Jira Data Center can add their Confluence Data Center
  under Project settings → Connections, so knowledge checks the pages it
  cites there. Any tracker plugin can read pages of sites this way
  (`[tracker.pages]`); Confluence is no longer tied to the Jira Cloud plugin.
- Any plugin whose items a catalog carries can share its things through
  the team library (`catalog-export`), as Automations does; the library's
  page for them is `/library/items`.
- A second example board view, Pulse (`examples/plugins/pulse`): the board
  as charts, with where work piles up, how long each task has waited, what
  the agents do and two weeks of tasks made and done.
- The website's board section switches between Whose turn, Table and a
  view of one's own, by its buttons or, on a desktop, by scrolling.
- The docs have an Architecture page: how Stithy's code is built, from the
  whole picture down to its crates and modules (the daemon, agents,
  workflows, runners, plugins and the plugins that come with Stithy, the
  marketplace, data), with diagrams.

### Changed

- A new server is ready sooner on its first start: it loads the plugins it
  comes with once, after installing them all, instead of all of them again
  after each one (a third of the time when their compiled forms are
  cached). How long each step of a start took is logged at debug level.
- Agents, workflow commands and task terminals run only on runners, never
  as the server's own account, and Stithy never starts a runner itself.
  The packages and the NixOS module bring a runner service with an account
  of its own (`stithy-runner`; `services.stithy-runner.system`), paired once
  with a code from `stithyd runner code --user <name>` on the server
  (`runner connect --code-file` for services); `stithyd service install`
  sets up your runner beside Stithy on your own machine. Without a runner,
  Stithy says to connect one. `agents_on_server`, `shell` and `[tmux]` left
  the server's config (`shell` is the runner's now), the NixOS options
  `tmuxPackage`, `tmuxSocket`, `harnesses`, `extraPackages` and
  `agentsOnServer` left `services.stithy`, Settings → System no longer
  checks the server's tmux and git identity, and `stithyd attach` attaches
  to the agents of this machine's runner.
- An ACP agent an admin adds (Settings → Agents → Agents without a
  terminal) no longer has an Environment on the server: its keys and other
  variables are set on each runner, under `[env.<command>]` in
  `runner.toml`, and never pass through the server. Variables entered
  before are dropped; set them on the runners again.
- Touch scrolling a terminal on a phone scrolls a line per line moved on
  runners too, as it did on the server.
- The harness plugin interface is a fixed core (`describe`, `assets`,
  `launch`, `interpret`, `models`, `sandbox-paths`) and capabilities its
  descriptor lists (`screen`, `transcripts`, `subagents`, `hooks`,
  `waits`), whose operations Stithy asks through one `call(op, request)`.
  Harness plugins built for the earlier interface need rebuilding; Stithy's
  own are 1.2.0 (the demo agent 1.3.0).
- A harness answers its own hooks (`hooks.reply`), read-only refusals
  included: what Claude Code's read-only agents may not do moved out of
  `stithyd hook` into its plugin.
- A person's runner starts and reads by default what Stithy's own harness
  plugins ask for in their manifests, built in; the server still can't
  change it. Steps that name no harness run in the one the server prefers,
  not Claude Code, and harnesses are listed by their descriptor's `order`.
- Tracker plugins declare what a connection may filter its issues by
  (`[[tracker.filters]]`, kept in the connection's `options.filters`)
  instead of `filters = true`, which meant a forge's assignee, labels and
  state.
- The config's `[knowledge_policy]` is now `[label_policy]` (`min_label`,
  `cloud_reads_up_to`, `on_prem_reads_up_to`); how long knowledge is kept
  and whether it is scanned (`keep_ended_days`, `keep_reads_days`, `scan`)
  go in `[plugin.knowledge]`, the plugin's own configuration.
- Notifications about an agent say "Agent #3 asks…" instead of "#3 asks…",
  which read like task #3, and no longer add a model of "default".
- The demo agent without a terminal is no longer installed on a new server;
  it is in the marketplace.
- The assistant acts only when you write to it: the workflow's Assistant
  setting (Off, Ask me, Answer for me) is gone, and agents' questions come
  straight to you.

### Fixed

- A plugin removed while the plugins were being loaded stays removed: it
  could come back as stopped.
- In the automation editor on a phone, the first step no longer lands under
  the Add a trigger and Add a step buttons, where it couldn't be tapped.
- Two sessions without a terminal that start at the same moment on a fresh
  machine both start: one failed with "File exists".
- On a phone, renaming a runner whose host name is long (Settings →
  Account → Runners): the line saying it is online no longer lies over the
  Save button.
- A notification about a task or session that was deleted stays in the
  bell, saying "Deleted since", and no longer leads to a page that is gone.
- A chat with the tutorial's demo agent shows its model as Demo, not Default.

## [0.1.0]

The first release. Stithy runs your coding agents on your own machine or
server and puts their work on a board of tasks you drive from the browser,
on a desktop or a phone. One program under the Apache License 2.0, for one
person or a team; what is about other people shows once a second person
signs in. Everything it has is in [docs/features.md](https://github.com/topp-technologies/stithy/blob/v0.1.0/docs/features.md).

### Agents

- Claude Code, pi, Oh My Pi and GitHub Copilot CLI, and any agent that
  speaks the Agent Client Protocol (Gemini CLI, Goose…), added by its
  command in Settings → Agents.
- A session is a chat by default: the agent's permission requests and
  questions answered on the page or the phone, Interrupt, the same four
  modes for every agent, its models and thinking levels. Or the agent's own
  terminal UI in tmux, with a web terminal and `stithyd attach` over SSH.
- Agents keep working while the browser is closed and while the server
  restarts; fork, resume and sub-agents. Stop can be undone right after, and
  the meters beside the prompt (context, plan limits, cost) say what they
  mean.
- A worktree per task, the project's `.envrc` (direnv, devenv) loaded for
  its agents and terminals, and a bubblewrap sandbox on Linux by default.
- Runners: each person's agents on a machine of their own, as them,
  connected with `stithyd runner connect` and a one-time code.

### Tasks and workflows

- A board per project that shows whose turn it is, a table of every task,
  the backlog as a page of its own, and one waiting task at a time on a
  phone.
- Workflows on a canvas, from blocks (Plan, Your review, AI review, Pull
  request) and steps (agents, your commands, git, gates, branches); a
  library of workflows and blocks to reuse and share.
- The task page: its timeline, review rounds, outputs, terminals in its
  worktree; when the next step is yours, it says so first, with what to read
  and which buttons decide.
- The assistant beside every page of a project: it answers about the
  board, makes and moves tasks, and proposes workflow changes and
  automations for you to apply.
- Automations: schedules, tracker events, pushes, CI, webhooks and runs by
  hand, built on a canvas.

### Code and trackers

- The Code tab: each worktree's changes, commits and files, with line
  comments that follow the code and become review threads.
- Pull requests on GitHub, GitLab and Bitbucket Data Center: opened,
  watched, merged.
- Issues from Jira (Cloud, Server and Data Center), GitHub and GitLab come
  in as tasks and stay in sync.
- Knowledge: what tasks learn, as short facts with their sources, reviewed
  by a person and given to later tasks' agents.

### Usage and teams

- Notifications by web push, email and plugins' channels, and a bell in
  the app that lists everything you were told, also with push and email
  off; what nobody acted on in time reaches the project's owners.
- Tokens and cost per session, task, project and person; spending caps per
  project, task and person, optionally pausing the agents.
- Several users, project members, assignees, groups and service accounts;
  a team library, team automations and knowledge shared with chosen people.

### Plugins (a preview)

- Plugins add coding agents, trackers, notification channels, steps,
  gates, tools for agents and views, as sandboxed WebAssembly that reaches
  only what an admin allows. The agents, trackers, board views, automations,
  knowledge, usage and budgets that come with Stithy are plugins too, and
  can be replaced.
- A marketplace of signed catalogs; plugin collections in git where people
  build their own plugins, and an assistant that has one built for you.
- The plugin interface (`stithy:plugin@0.1.0`) and the SDK may still change
  before 1.0.

### Install

- A binary for Linux (x86_64, aarch64) and macOS, packages for Debian and
  Ubuntu, Fedora and RHEL 9, Arch and NixOS; Windows in WSL2. SQLite or
  PostgreSQL. See [Install and run](https://github.com/topp-technologies/stithy/blob/v0.1.0/docs/deploy.md).
- macOS runs agents without a sandbox.
- `stithyd secret-key rotate` seals the stored tokens and secrets under a
  new key.

[Unreleased]: https://github.com/topp-technologies/stithy/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/topp-technologies/stithy/releases/tag/v0.1.0
