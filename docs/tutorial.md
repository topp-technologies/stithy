# The tutorial

A ten-minute tour of Stithy. It makes an **example project**, and a **tour**
walks you through one task in it, from start to done.

You need:

- a running Stithy ([Install and run](deploy.md)),
- a runner for your agents (Settings → Account → Runners).

You don't need a model or an API key. A demo agent built into Stithy plays
the part.

**To start it**, click **Start the tutorial** on the empty Projects page
after your first sign-in. Later, **Tutorial** in the account menu starts or
resumes it. Where several people sign in, only admins are offered it,
because it adds a project.

## The example project

A small to-do web app (HTML and JavaScript, tested with `node --test`) with
a planted bug. Its board has four tasks:

| Task | |
| --- | --- |
| **Fix the item counter** | The one the tour does, with the *Plan → Build → Review* workflow |
| **Add filters: All, Active, Done** | Yours to try things on |
| **Add a Clear done button** | Yours to try things on |
| **Dark mode and print styles** | Yours to try things on |

The project lives in `stithy-tutorial-<username>` under
`~/.local/share/stithy/tutorial` of the server's account (`tutorial_dir` in
the config picks another folder). Its owner can delete it from the
tutorial's overview. That stops its agents and removes the folder.

## The demo agent

The example project's agents are the **demo agent**, built into `stithyd`.
It is free and answers at once. It only knows the tutorial's tasks, but for
those it does what a real agent does:

- makes the real changes and runs the tests (asking first, like Claude Code),
- writes plans, reviews and comments,
- proposes what it learned for the project's [knowledge](knowledge.md),
- uses the same Stithy tools a real agent uses.

It speaks Claude Code's command line, hooks and transcripts, so every part
of Stithy works with it, as a chat or in a terminal. It is only offered in
example projects. Asked about anything else, it says to use Claude Code or pi.

## The tour

Eleven steps take one task from the backlog to done: the board, the task,
the planner, the agent's chat, answering its question, approving the plan,
the build, the changes, a line comment sent back to the agent, accepting,
and the agent pill in the top bar.

- Each step lights up what to use. A step that asks you to do something
  moves on by itself once you have done it.
- Pause it any time with the pause button or Esc. The top bar shows how far
  you got and resumes it.
- The overview lists every step. You can skip steps, jump to one, restart,
  end the tutorial or delete the example project.
- **Read on** in the overview links to the docs for what the tour leaves
  out.

## Then your own repository

1. **Add project** on the Projects page: a git repository on the server, in
   a folder the config allows (`allowed_project_roots`, see
   [Install and run](deploy.md)). Its board starts with *Simple kanban*,
   where nothing runs by itself.
2. On its Workflow page, click **New workflow** and pick the blocks you
   want, for example Plan and Your review ([Workflows](workflows.md#blocks)).
3. Add tasks with **New task** on the board, or import issues from GitHub,
   GitLab or Jira ([Connections](connections.md)).

<!-- not on the site -->
## Keeping it in step with the UI

`web/e2e/tutorial.spec.ts` walks every step on a phone and a desktop, as a
person would. Each step has to find what it points at and finish by doing
what it says. When a UI change breaks a step, the test fails and names it.
A new step needs its `actions` in the test.
<!-- /not on the site -->
