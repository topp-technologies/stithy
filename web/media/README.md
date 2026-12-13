# The website's pictures

The screenshots and the recording on the home page (`site/src/pages/index.astro`)
are made from the real app by `scenes.spec.ts`, so they can be made again when
the UI changes:

```sh
pnpm -C web build && cargo build -p stithyd
pnpm -C web media                 # every scene, about 10 minutes
pnpm -C web media -g "phone"      # one scene
```

Each scene starts its own daemon (owner `demo`), makes the tutorial's example
project and drives its tasks with the demo agent, so no model or account is
needed. The files land in `site/public/media`: stills as lossless WebP, the recording as MP4; commit them with the change that
made them necessary. Recordings need `ffmpeg` (in the devenv shell).

| File | Scene | What it shows |
| --- | --- | --- |
| `workflow.{mp4,jpg}` | workflow (recording) | Two seconds on a busy board (two builders at work, a plan stuck for three days), then "Fix the item counter" from the backlog to done: planning with a permission question, the plan approved, building in its chat (the session panel dragged as wide as it goes), the changes accepted |
| `board.webp` | desktop stills | The board in full swing (`busyBoard` adds a dozen tasks): whose turn, with plans and work waiting for review, an agent asking, a plan stuck for three days, a builder at work, up next and done |
| `table.webp` | desktop stills | The same board as the Table, grouped by whose turn, at the board's size: the site switches between them in one frame |
| `pulse.webp` | desktop stills | The example view Pulse (`examples/plugins/pulse`), installed as a person would, over two weeks of history (`twoWeeks`, put back after) |
| `workflow.webp` | desktop stills | Plan → Build → Review on the canvas, with Building's settings open: its agents and buttons in words |
| `task.webp` | desktop stills | A task in code review: its timeline and overview |
| `changes.webp` | desktop stills | The same task's changes with a draft comment on a line |
| `session.webp`, `terminal.webp` | desktop stills | An agent asking before it runs the tests: the planner's chat, and a session started as Terminal |
| `health-app.webp`, `health.webp` | desktop stills | The workflow's Health: two tasks sent back, one moved by hand (the scene does these for it); in the app for a desktop, the panel alone for a phone |
| `automations.webp` | desktop stills | The Automations page: a webhook to an agent to a task, and two on a schedule |
| `phone-*.webp` | phone stills | Board, one waiting task at a time (`phone-focus`), an agent's question, its terminal, a plan to approve, the notifications under More (`phone-inbox`), at 390 × 844 |
| `readme.webp`, `og.jpg` | readme picture | The top of the README: the logo and headline over `board.webp` in a browser window and `phone-board.webp` in a phone (`readme.html`); lossy WebP, since it loads on every visit to the repository. `og.jpg` is the same at 1280 × 640 (`readme.html#og`), for links shared elsewhere: the website's preview and the repository's social preview (uploaded by hand under Settings → General). Run it after the stills |

Helpers: `stage.ts` (a browser on the scenes' daemon, recording, the pointer
that recordings otherwise lack, trimming with `mark()`, stills) and `walk.ts`
(the workflow's steps as a person does them). The recording is trimmed to the
first and second `mark()`; the poster is the frame at `poster()` (the builder's
chat once it is done: the code it read, its diff, the tests passing), else
the first. The raw recording is encoded in a temporary folder and only the
finished files are copied to `site/public/media`: a running preview of the
site lost the video when files appeared and vanished there.

No scene uses a model: every agent is the demo agent, which follows a script
for the example's tasks. `atWork` and `slowTests` keep builders "at work" for the pictures
with a slow test in their own worktrees; `waitedLong` ages a task's wait
in the daemon's database (`dataDir`), the one thing the API can't do.

`twoWeeks` backdates when the example's tasks were made and how long they sat
in their columns, for Pulse's charts, and returns what puts them back.

`busyBoard` only puts tasks in columns where nothing starts by itself (the demo agent
knows only the example's tasks), and runs after the Health pictures, which
would count its moves by hand as friction.
