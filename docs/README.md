# Stithy documentation

Stithy runs coding agents such as Claude Code, pi and Oh My Pi for you and
puts their work on a board of tasks. You follow and steer them from the
browser, on a desktop or a phone.
<!-- not on the site -->
These pages are also published at <https://stithy.topp.cc/docs>.
<!-- /not on the site -->

## Start

- [The tutorial](tutorial.md): one task from start to done, with an
  example project and a demo agent.
- [Install and run](deploy.md): Linux, macOS and Windows (WSL2), on your
  own machine or on a server.
- [Runners](runners.md): the machines where agents run, and what each allows.
- [Configuration](configuration.md): the database, backups, a reverse proxy,
  notifications, prices.
- [The sandbox](sandbox.md): what agents can see and change.
- [Architecture](architecture.md): how Stithy's code is built.

## Using Stithy

| Page | What it covers |
| --- | --- |
| [Tasks](tasks.md) | The board and a task's page: timeline, changes, line comments |
| [Workflows](workflows.md) | The states a task goes through and what happens in each |
| [Workflow nodes](workflow-nodes.md) | Every trigger and step of a workflow |
| [Code review and pull requests](review.md) | Comments on the code, review threads, pull requests |
| [Connections](connections.md) | Issues from Jira, GitHub and GitLab as tasks |
| [Automations](automations.md) | Work that starts on a schedule or when something happens |
| [Plugins](plugins.md) | Adding agents, trackers, pages and more |
| [Knowledge](knowledge.md) | What tasks learn, handed to later agents |
| [Usage and budgets](usage.md) | What agents use and cost, and limits that pause them |
| [The assistant and agent tools](assistant.md) | The project's assistant, and the tools every agent gets |
| [Agents](library.md) | Ready-made agents to start a session with |

## Teams and features

- [Working as a team](team.md): what Stithy shows once a second person
  signs in.
- [Features](features.md): everything Stithy has.

## Developing Stithy

- [Developing Stithy](development.md): the tools, the development
  instance, the checks and the browser tests.
- [Writing a plugin](writing-plugins.md): packages, each kind of plugin,
  views and their SDK, catalogs.

## Words used in these pages

| Word | Meaning |
| --- | --- |
| **Harness** | The agent program Stithy starts: Claude Code, pi, Oh My Pi, Copilot CLI, or any agent that speaks the Agent Client Protocol (ACP) |
| **Runner** | A machine where agents run, as one account: a person's own computer, or a service beside the server |
| **Session** | One running agent. By default a chat. Claude Code, pi and Oh My Pi can also run in their own terminal (tmux, on the runner) |
| **Task** | One piece of work. Its agents, plan, reviews and changes belong to it |
| **Worktree** | A separate checkout of the repository on the task's own branch, so tasks don't get in each other's way |
| **Workflow** | The states a task moves through, and what happens in each |
| **State** | Where a task is in its workflow, such as *Code review*. The workflow editor calls it a column |
| **Stage** | A step inside one state, such as *Comments* in *Pull request* |
| **Block** | A ready-made piece of a workflow: Plan, Your review, AI review, Pull request |
| **Trigger** and **step** | In a workflow: what starts something (a button, an agent finishing) and what then happens |
| **Mode** | How much an agent may do without asking: Manual, Accept edits, Plan, Auto |
| **Profile** | A saved agent setup: harness, model, mode, settings |
| **Library agent** | A profile with a role and instructions |
| **Assistant** | The agent beside the board. It answers questions and changes the board for you |
| **Automation** | Work that starts by itself, on a schedule or when something happens |
| **Connection** | A tracker a project works with (GitHub, GitLab, Jira). Its issues become tasks, and pull requests are opened there |
