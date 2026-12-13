# Building a Stithy plugin

You develop a plugin of a plugin collection: a git repository of plugins,
one folder each, with `stithy-plugin.toml` at the folder's root. Stithy
told you which plugin. Stay inside its folder unless asked otherwise.

- **Views alone need no compiler.** A plugin that shows things or works on
  Stithy's data through its API (a graph of the tasks, a calendar, a
  report) is a manifest with `[[views]]` and a `view/` folder of HTML,
  CSS and JavaScript, with no `plugin.wasm`. Prefer that whenever views
  are enough. A WebAssembly part (steps, gates, tools, tables, timers) is a
  Rust component for `wasm32-wasip2` (`wit-bindgen`), only if the
  toolchain is there: build it with `cargo build --release --target
  wasm32-wasip2` and copy the component to `plugin.wasm` in the plugin's
  folder.
- **The person sees your work at once**: their Stithy shows the working
  copy wherever its views are, marked as the development version, and
  reloads it whenever a file changes. A new `plugin.wasm` runs for them
  as soon as it is there. Nobody else sees it before it is released.
- **Git is Stithy's**: it commits what you changed after each of your
  turns, as the person, and pushes it. It merges teammates' work in.
  Don't commit or push yourself. Releasing a version is the person's
  (Release… on the plugin's page): keep `version` in the manifest as it is.
- **The SDK's types**: the tool `plugin_guide` with `file` gives
  `stithy.d.ts` (the bridge: `stithy.api`, events, `keep`, `dialog`),
  `api.d.ts` (Stithy's API: the paths and their types), `components.js`
  and `plugin.wit` (the WebAssembly worlds). Read `stithy.d.ts` before
  writing a view, and look up the API paths you use in `api.d.ts`.
- **Ask only for what it uses** (`[permissions]`: `api` scopes such as
  `tasks.read`). A person allows each, and less is easier to allow.
- **Use the page's theme**: the SDK's stylesheet is added to every view
  (Stithy's colours as CSS variables, light and dark), and a view works
  on a phone as well as on a desk.

## Using a plugin's views

A plugin's views show in the projects it is used in, for everyone who can
open the project:

| View | Where |
| --- | --- |
| **Board view** | A button beside the board's other views |
| **Task tab** | A tab of every task, after Assistant |
| **Page** | In the project's apps, after Knowledge (on a phone under **More**) |
| **Project settings** | A section on the project's settings page |
| **Page in the menu** | Outside projects, in the account menu |

A view may ask you to let its plugin act as you when nobody is looking.
Stithy asks in its own dialog, **Let … act as you?**. Settings → Account →
**Plugins acting as you** shows and takes it back.

**Safety.** A puzzle piece beside a view says whose it is and what it may
do ("Lanes 1.2.0 · by Acme tools … It reads and changes tasks as you"). It
runs in a sealed frame:

- it can't read the page, your session or other sites,
- it can't make requests of its own,
- it does only what it was allowed, as you.

It can still open a link, and so could put what it reads into an address.
Install views only from people you trust with what they may read.

What it isn't allowed, or a move a gate refuses, is shown under the view.
A view that says nothing for 10 seconds shows that it didn't load, with
**Try again**.

## Writing a plugin

How to build a plugin: its package and manifest, each kind, views and their
SDK, catalogs, and long-lived plugins. What plugins are and how people use
them is in [Plugins](plugins.md).

Agents that develop a plugin read this page, and the part of
[Plugins](plugins.md#using-a-plugins-views) about views, as
`/plugin-sdk/guide.md` (the tool `plugin_guide`), with a few words for them
first.

### The package

A package (a `.stithy` file) is a gzipped tar with the files at its root,
not in a folder:

```sh
tar czf my-plugin.stithy stithy-plugin.toml plugin.wasm view
```

| File | What |
| --- | --- |
| `stithy-plugin.toml` | The manifest |
| `plugin.wasm` | A WebAssembly component of one of the worlds in `crates/plugin-host/wit/plugin.wit`. A plugin of views alone needs none |
| `view/` | The views' files |

**License.** A plugin is under the license you choose. What it is built
from (the files under `/plugin-sdk/`, `plugin.wit`) is under MIT or Apache
2.0, at your option, and the plugin template under MIT No Attribution.

**The manifest.** `id`, `name` and `version` are required. `description`
and `author` are shown when given. `category` is where the marketplace
lists it: `agents`, `trackers`, `automation`, `board`, `knowledge`,
`insight`, `notifications` or `other`. Left out, it follows from what the
plugin brings, in this order: a harness, a tracker, a channel, steps or
gates (or a view in the workflow editor), a board view, tools, else
`other`.

### Steps and gates

```toml
id = "slack-ping"            # lower case letters, digits and -
name = "Slack ping"
version = "0.3.0"
description = "Posts a message to a Slack channel."
author = "Mara Lind"

[[kinds]]
id = "post"                  # the node's type: slack-ping/post
group = "action"             # a step, or "gate" for a gate
label = "Post to Slack"
hint = "Sends a message to a channel."
can_fail = true              # Slack may refuse: it gets "If it fails"
schema = { type = "object", properties = { channel = { type = "string" }, message = { type = "string" } } }

[permissions]
http = ["hooks.slack.com"]
storage_kib = 64
private_network = false
```

`plugin.wasm` is a component of the `block` world. It exports `run-step`
and `judge-gate`, and imports `log`, `storage` and `http`.

- A step ends `done`, with an output for the steps after it
  (`{{output}}`), or `failed`.
- A gate answers passed or not, with a reason the refused move shows.
- A node's settings are filled in like any template before the plugin gets
  them (`{{task.title}}`, `{{doc.summary}}`, `{{input}}`).
- A setting whose schema says `"format": "password"` (or
  `"writeOnly": true`) is a **secret**. Stithy keeps it encrypted with
  `secret.key`, never shows it again (the form says "•••• set" and offers
  Replace), and opens it only for the plugin's call. A step's secret
  belongs to its project, and a channel's to its person. A workflow copied
  into another project needs its secrets filled in again.

### A harness

A harness's manifest says `harness = true`, brings no kinds, and asks for
what it needs in the agents' accounts:

```toml
id = "harness-aider"
name = "Aider"
version = "0.2.0"
harness = true

[permissions]
programs = ["aider"]                 # names, found on the account's PATH
files = ["$AIDER_HOME", "~/.aider"]  # ~/…, $VAR, $VAR/… or /…
```

`plugin.wasm` is a component of the `harness` world. It imports `log` and
`account` (the account's environment, finding and running programs,
reading files and listing folders), with Stithy's types as JSON. It runs on
the runner of the agent's person.

It exports a fixed core: `describe` (its descriptor), `assets`, `launch`,
`interpret` (each hook event, into signals), `models` and `sandbox-paths`.
Everything else is a **capability** its descriptor lists
(`capabilities`). Stithy asks each through one export, `call(op, request)`,
and only of a harness that lists it:

| Capability | Operations | What for |
| --- | --- | --- |
| `screen` | `screen.permission_mode`, `screen.startup_question`, `screen.trust_answer` | Reading its terminal |
| `transcripts` | `transcripts.default`, `.parse`, `.image`, `.model`, `.usage` | Conversations it keeps in files |
| `subagents` | `subagents.list`, `.find`, `.link` | Sub-agents' own transcripts |
| `hooks` | `hooks.reply` | Answering its own hooks. Stithy asks when the agent may only read (`read_only`: the harness refuses what changes files), or when it took over a question the agent asked with the harness's own tool (`asked`). `stithyd hook` prints the answer |
| `waits` | `waits.follow_up` | When its agent waits on something of its own (`interpret` reports `Waits` with a word for it): how a prompt or a workflow carrying on reaches it. Either as an answer its extension fetches from `GET /api/agent/<session>/answer`, or typed as usual. Oh My Pi's plan review works this way |

Each request and answer is in `ops` in `crates/core/src/harness.rs`. A new
feature is a new operation, not a change of the world. `order` in the
descriptor places it in lists. `caveat` is a line Settings shows beside
the harness. The harnesses that come with Stithy are in `plugins/harness-*`,
on `plugins/harness-sdk`, which turns a `HarnessAdapter` into the world.

**Agents without a terminal.** A harness whose `describe` says
`transport: "acp"` runs its agent without a terminal. `launch` gives the
command of an agent that speaks the Agent Client Protocol on stdin and
stdout, and Stithy is its client.

- Hooks and transcripts aren't needed. What the agent says is the
  conversation.
- Its modes are Stithy's four (manual, acceptEdits, plan, auto), carried
  out by how Stithy answers its permission requests.
- Its models and thinking levels may be left empty. Those the agent offers
  take their place, and Stithy sets them through the same options.
- Fork uses the agent's `session/fork` where it has one.
- `harness-copilot` and `harness-demo-acp` are such harnesses.

**Terminal harnesses that can chat.** A harness that says `chat: true`
runs its sessions as chats, unless a profile or New session asks for the
terminal. `launch` then gets `chat: true` and gives a command that speaks
ACP (Oh My Pi: `omp --mode acp`). The prompt, MCP servers, resuming and
forking come over the conversation. Its hooks still run, but only their
usage figures and the agent's own questions count.

**Translators.** An agent that speaks a protocol of its own gets a
translator:

- Its `LaunchSpec` says `bridge` (a string the plugin chooses).
- Stithy starts it behind `stithyd acp-bridge`, which runs the plugin's
  export `bridge`: a `translator` resource opened with that string.
- The translator gets each line Stithy sends (`client-said`, ACP) and each
  line the agent writes (`agent-said`), and answers with lines for either
  side.
- It keeps its state between lines and calls nothing of the host's, so it
  runs wherever the agent does.
- A harness without one makes `open` return an error (the SDK's default).
  The SDK builds the world `harness-with-bridge`.
- Examples: pi's (`plugins/harness-adapters/src/pi_chat.rs`) and Claude
  Code's (`claude_chat.rs`).

**An agent's own questions** (Claude Code's AskUserQuestion) reach the
person through a translator as a permission request with Stithy's questions
in its `_meta`, under `stithy/questions`. That is Stithy's `Question` shape:
`question`, `header`, `description`, `options` of `{label, description}`,
`recommended`, `multi_select`. No mode answers it. The person's answer picks
the option that allows, and brings `_meta` `stithy/answers`, one per
question in words (`null` for one skipped). Without an answer, it picks the
option that rejects.

### A tracker

A tracker's manifest has a `[tracker]` section: which tracker it is, what
it can do, and the fields of a connection's form. It brings no kinds, and
may reach `{connection}`, the address each connection names:

```toml
id = "tracker-github"
name = "GitHub"
version = "1.0.0"

[permissions]
http = ["{connection}"]
private_network = true               # self-hosted servers on the network

[tracker]
id = "github"
label = "GitHub"
issues = "optional"                  # "always" (the default), "optional" or "never"
pull_requests = true                 # it hosts code: task branches' pull requests are linked
pull_request = "pull request"        # what it calls one ("merge request")
pr_separator = "#"                   # acme/app#12, or GitLab's grp/app!3
issue_types = false                  # rules and renames can go by an issue's type
webhooks = "the repository's Settings → Webhooks → …"   # where one is added; none without

[tracker.address]
label = "API address"
hint = "Empty for github.com."
default = "https://api.github.com"   # what an empty address becomes

[tracker.username]                   # left out: the form has no user field
label = "Email"
required = true
email = true

[tracker.query]                      # which issues: a repository, a JQL query…
label = "Repository"
placeholder = "owner/name"
required = true

[tracker.token]
label = "Token"
hint = "A fine-grained token with read access to issues…"
```

A field has `label`, `hint`, `placeholder`, `default`, `required`,
`multiline`, `email` and `code` (monospaced).

**Filters.** Each `[[tracker.filters]]` is a text, or one of its
`choices`, kept under its `key` in the connection's options
(`source.options.filters`). A value it may not take becomes its `default`:

```toml
[[tracker.filters]]
key = "assignee"
label = "Assignee"
placeholder = "user name"

[[tracker.filters]]
key = "state"
label = "State"
default = "open"
choices = [{ value = "open", label = "Open" }, { value = "closed", label = "Closed" }, { value = "all", label = "All" }]
```

**Pages.** A tracker that also reads pages of sites (Jira's Confluence)
says so with `[tracker.pages]`. The sites get a section of their own under
Project settings → Connections, and plugins read their pages with
`connections.page`:

```toml
[tracker.pages]
label = "Confluence"

[tracker.pages.address]
label = "Site"
required = true

[tracker.pages.username]             # left out: no account, a token alone
label = "Account"

[tracker.pages.token]
label = "Token"
required = true
```

`plugin.wasm` is a component of the `tracker` world. It imports `log` and
`http`, and exports `call(op, request)`, an operation by name with JSON in
and out:

| Given | Operations |
| --- | --- |
| A connection and its credentials | `check`, `fetch`, `items`, `comments`, `set_status`, `issue`, `pull_requests`, `pull_request`, `open_pull_request`, `pull_request_activity`, `commit_checks`, `reply` |
| A pages site (`{site, creds}`) | `pages.check` (who it signs in as), `pages.page` (`url` → `{title, body, version}`, or `null` when gone) |
| Nothing but its input | `query`, `address`, `repository`, `link`, `webhook` |

- `issue` takes a reference (`ENG-12`, `acme/app#12` or an address) and
  answers `{"found": …}` when it is this connection's, else `null`.
- `query` checks a query as saved, or says what is wrong with it.
- `address` gives the API address for a git remote on its host, else
  `null`. `repository` gives the repository a remote names.
- `link` gives the kind and id of an issue's or pull request's address.
- `webhook` gets a delivery and the connection's secret, and answers
  whether it carries the secret and what happened. Stithy syncs afterwards.

The trackers that come with Stithy are in `plugins/tracker-*`, on
`plugins/trackers` and `plugins/tracker-sdk` (the company trackers also on
`plugins/company-trackers`).

### A notification channel

A channel's manifest has a `[channel]` section with what a person fills in
(a JSON Schema object, drawn as a form under Settings → Notifications). It
brings no kinds and reaches only the hosts it asks for:

```toml
id = "pager"
name = "Pager"
version = "1.0.0"

[channel]
schema = { type = "object", properties = { room = { type = "string", title = "Room" } } }

[permissions]
http = ["chat.example.com"]
```

`plugin.wasm` is a component of the `channel` world. It imports `log` and
`http`, and exports `send(notice, settings)`. The notice is JSON with
`title`, `body`, `url`, `tag` and `urgent`, as push shows it (never the
agent's output). The settings are the person's. An error it answers shows
under the channel. `plugins/fixtures/channel` is a small one.

### Tools for agents

A plugin with tools lists them, each with a name, what it does (the agent
reads this to know when to call it) and its arguments as a JSON Schema
object. It brings no kinds:

```toml
id = "deploy-desk"
name = "Deploy desk"
version = "1.0.0"

[[tools]]
name = "deploy_status"
description = "Where the last deploy of an environment stands."
input = { type = "object", properties = { env = { type = "string" } }, required = ["env"] }

[permissions]
http = ["deploy.example.com"]
```

An agent sees it as `deploy_desk_deploy_status` (the plugin's id with `-`
as `_`, then the tool's name).

**Who gets them.** An agent gets the tools of every plugin used in its
project, except those its [library agent](library.md) or workflow step
leaves out (**Tools from plugins**). A step can leave out more than its
agent, never give back what the agent leaves out. A plugin left out as a
whole stays out with the tools it adds later. A session keeps what was left
out from its start, also when resumed or forked.

`plugin.wasm` is a component of the `tool` world. It imports `log`, and
`storage` and `http` as it asks. It exports `call(tool, args, context)`:

- `args` are the agent's arguments as JSON.
- `context` says where it is called from: `project`, `task` (its `id` and
  `title`, when the session works on one), `session` (the session's
  number).
- What it answers is what the agent reads. An error tells the agent what
  went wrong.
- A tool that crashes three times in ten minutes stops its plugin.

`plugins/fixtures/tool` is a small one.

### Views

A plugin with views lists them, each with an `id`, a `name` and a `place`,
and asks for the parts of Stithy's API it uses. Its files are in the
package's `view/` folder. `entry` names the page (`index.html` by default).

```toml
id = "lanes"
name = "Lanes"
version = "1.2.0"

[[views]]
id = "lanes"
name = "Lanes"
place = "board"

[[views]]
id = "deploys"
name = "Deploys"
place = "task"
entry = "task.html"

[permissions]
api = ["tasks.read", "tasks.write", "agents.read", "agents.start"]
```

| `place` | Where it shows |
| --- | --- |
| `board` | Beside the board's other views |
| `task` | A tab of every task |
| `task_details` | A part of a task's details, below Stithy's own |
| `page` | In the project's apps |
| `project_settings` | A section of a project's settings |
| `home` | A page outside projects, in the account menu, Settings and the command palette |
| `assistant` | Above the project assistant's conversation, while its `badge` answers more than zero (a proposal waiting for a person) |
| `dialog` | In Stithy's own dialog, opened by a view |
| `workflow` | A panel in the workflow editor. A button in its bar (with the `badge`'s number) opens it. Its `at` is the workflow's id, and its badge call gets `{workflow}` |
| `settings` | Its own settings page, opened by admins from its page in the marketplace |

**API parts:** `tasks.read`, `tasks.write`, `agents.read`, `agents.start`,
`agents.drive`, `code.read`, `code.write`, `people.read` and
`workflows.propose` (propose a workflow change, which a person who may
change the workflow applies). A `write`, `start`, `drive` or `propose`
part also reads.

More view settings:

- `icon`: its icon in menus. One of `book`, `bot`, `calendar`, `chart`,
  `clock`, `flag`, `gauge`, `inbox`, `lightbulb`, `list`, `map`, `puzzle`,
  `rocket`, `shield`, `star` and `zap`.
- `links` (a `page` view): a regular expression of at most 100 characters.
  Words in Stithy's Markdown that match become links to the page, with the
  words as its `at`. Knowledge's `links = "\\bK\\d{1,6}\\b"` makes every K8
  a link to that entry.
- `badge` (a page or task tab): a call of its plugin (`view` op) answering
  a number, shown beside the view's name when above zero.

**What a view is.** A web page like any other: plain HTML, a framework, a
canvas or WebGL, with any library it bundles. It is served from
`/plugins/<id>/view/` into a frame without an origin of its own, under a
strict policy: scripts, styles, pictures and fonts only from its own files
and Stithy's SDK. Inline styles work, inline scripts don't. No requests
out.

Two whole ones are in Stithy's repository, each 200 to 250 lines of
JavaScript:

- `examples/plugins/task-map`: the project's tasks as a tree on the board.
- `examples/plugins/pulse`: the board as charts in SVG, with no chart
  library.

**Sizes.** A board view fills the board's place: the page's width, and the
window's height less the header (at least 480 pixels). A task's tab and a
page fill theirs, and a long view scrolls inside itself. A project settings
section and a part of a task's details are as tall as their content (the
SDK reports it, `resize`). A part of a task's details shows only while it
has content. On a phone a view is as wide as the phone, and pan and pinch
are its own to handle (`touch-action`, pointer events).

#### The SDK

Stithy's SDK talks to the page and gives a view Stithy's look. Stithy adds
both to the start of every HTML page of a view. The view's own styles come
after and win. A page that links `/plugin-sdk/stithy.css` itself is left as
it is.

```html
<!-- added by Stithy:
<link rel="stylesheet" href="/plugin-sdk/stithy.css">
<script src="/plugin-sdk/stithy.js"></script> -->
<script src="app.js"></script>
```

```js
// app.js
const stithy = await Stithy.connect(); // where it is, what it may use; applies the theme
const board = await stithy.get(`/projects/${stithy.project}/board`);
await stithy.post(`/tasks/${board.tasks[0].id}/move`, { state: "review" }); // a task of the project
stithy.on("task", (event) => redraw(event.task)); // the project's events, as far as it may read them
const forecast = await stithy.plugin("forecast", { days: 3 }); // its own WebAssembly
stithy.open(board.tasks[0]); // the task's page
```

**Where it is:**

| Property | What |
| --- | --- |
| `stithy.project`, `stithy.task`, `stithy.place` | Where the view is. `task` on a task's tab or details. `project` is null outside projects (`home`, `settings`) |
| `stithy.person` | Who looks (their id) |
| `stithy.origin` | Stithy's address, for an address to show (such as a webhook's) |
| `stithy.may("tasks.write")` | Whether it may do something |
| `stithy.at`, `stithy.setAt(at)` | Where in the view the page's address points (`?at=`). Setting it adds no history entry, so filters survive a reload and can be sent as a link |
| `stithy.filters`, `stithy.shown(task)` | On the board: the filters above it (`workflow`, `person`, `label`, `query`, and `tasks`, the ids they let through), and whether they let a task through. `on("filters", …)` hears them change |
| `stithy.links` | The words the project's plugin pages lead to (a `pattern` and the `page`), so a view's texts can link "K8" as Stithy's do |
| `stithy.theme` | The page's colours |

**What it can do:**

| Function | What it does |
| --- | --- |
| `get`, `post`, `put`, `patch`, `delete` | Requests to the API, with the path without `/api`. A task's or agent's path must be of the view's project |
| `on(type, listener)` | Hears the project's events, as far as it may read them |
| `plugin(name, args)` | Calls the plugin's own WebAssembly |
| `open(task)`, `go(path)` | Opens a task's page, or one of Stithy's pages (`/p/<project>/settings#connections`). The view can't move the page itself |
| `bar([{id, label, icon, primary, disabled, title}], onPress)` | Puts up to six buttons into the bar above a page. Each call replaces the last, `[]` removes them. Icons are named in `stithy.d.ts` |
| `startAgent(prompt)` | Opens Stithy's dialog to start an agent with that prompt |
| `keep(key, text)`, `kept(key)` | Keeps a small text in this browser for the plugin's views (at most 50 keys of 4 KB, `null` forgets) |
| `dialog({plugin, view, at, title})`, `close()` | Opens a `dialog` view in Stithy's dialog, and resolves once it closes. In the dialog, `close()` closes it |
| `delegate(["tasks.write"])` | Asks the person to let the plugin act as them when nobody looks (only what its `act_as` may ask). Resolves to what it may do as them now |

A refusal or failure rejects with an error carrying the API's `code` and
the HTTP `status`.

Knowledge's entries open other plugins' dialogs: its `panels` hook takes
buttons (`{button, open: {view, at, title}}`) beside lines, and its
`filters` hook adds filters beside its states.

**Styles.** `stithy.css` styles the page, buttons (`stithy-primary` for the
main one), fields and tables, and has `stithy-card`, `stithy-chip` and
`stithy-muted`. The colours are CSS variables `--stithy-<name>`, the same
names as `stithy.theme`'s:

| Names | What |
| --- | --- |
| `bg`, `panel`, `surface`, `surface-2` | Backgrounds, darkest first |
| `line`, `line-strong` | Borders |
| `fg`, `fg-2`, `muted`, `subtle` | Text, brightest first |
| `accent`, `accent-soft`, `on-accent` | Stithy's ember, a quiet ember background, text on the accent |
| `waiting`, `working`, `danger` | A person's turn, an agent at work, danger |

**Types** are at `/plugin-sdk/stithy.d.ts` (events typed by name:
`on("task", (e) => e.task)`). It imports the API's types (`Task`, `Board`,
`AgentSession`, `AppEvent` and the rest) from `/plugin-sdk/api.d.ts`, saved
beside it as `api.d.ts`.

**Components** are optional:
`<script src="/plugin-sdk/components.js"></script>` defines, all in the
page's theme:

| Element | What |
| --- | --- |
| `<stithy-markdown>` | Markdown as Stithy shows it, with no HTML passing |
| `<stithy-status state="working">` | A state as a pill |
| `<stithy-empty heading="…">` | An empty state |
| `<stithy-tabs>` | Buttons inside, one chosen: `value` and a `change` event |
| `<stithy-dialog heading="…">` | A dialog, with `open()` and `close()` |
| `<stithy-time at="…">` | A Unix time as "3 min ago" |

#### What a view reaches

The API is Stithy's own. These are the requests views use most, with the
part they need (`api.d.ts` has the types):

| Request | Part | Answer |
| --- | --- | --- |
| `GET /projects/<p>/board` (`?workflow=<id>` picks `workflow`) | tasks.read | `Board`: every task of the project in `tasks` (all workflows, not filtered), the project's `workflows` (one `is_default`, and a task whose `workflow_id` is null is in it), `workflow` the one asked for or the default |
| `GET /tasks/<t>` | tasks.read | `TaskDetail`: the task with its description, documents, links, agents |
| `GET /tasks/<t>/story` | tasks.read | `Story`: its timeline |
| `POST /projects/<p>/tasks` `{title, description?, labels?, workflow_id?, parent_id?, assignee_id?}` | tasks.write | `Task` (201) |
| `PATCH /tasks/<t>` `{title?, description?, labels?}` | tasks.write | `Task` |
| `POST /tasks/<t>/move` `{state, position?}` | tasks.write | `Task`. A gate's refusal is a 409 saying why |
| `POST /tasks/<t>/notes` `{text}` | tasks.write | 204 |
| `GET /projects/<p>/sessions` | agents.read | `SessionList`: its agents (`sessions`, each with `task_id` and `state`. `exited` ones have ended) |
| `GET /sessions/<s>/chat` | agents.read | `Chat`: the agent's conversation |
| `POST /tasks/<t>/sessions` `{harness, prompt?, model?}` | agents.start | `AgentSession` (201) |
| `POST /projects/<p>/sessions` `{harness, prompt?, model?, title?, agent?, worktree_id?}` | agents.start | `AgentSession` (201): an agent in the project on no task, in the default branch's worktree unless `worktree_id` says another |
| `GET /projects/<p>/usage?by=&since=&until=&workflow=&task=` | agents.read | `UsageGroup[]`: what agents used, summed `by` place (`state` or `state:stage`), task, session, person, model, workflow or day (the day's first second, UTC), since `since` (default 30 days) |
| `POST /projects/<p>/workflow-proposal` `{workflow_id?, new?, workflow, summary, changes?, session_id?}` | workflows.propose | 204: the project's waiting proposal, by the plugin. A reply goes to `session_id` (its agent). From a plugin only |
| `POST /sessions/<s>/prompt` `{text, submit}` | agents.drive | 204 |
| `GET /projects/<p>/worktrees` | code.read | `WorktreeView[]` |
| `GET /projects/<p>/people` | people.read | `Person[]` |

A task is done in its workflow's last state (`workflow.states`, in the
board's order. Each workflow of `board.workflows` has its own).

**Events** (`on`) are `AppEvent`s: `task` (`{task}`, created or changed),
`task_removed` (`{task_id}`), `workflow_changed`, `session` (`{session}`,
an agent's state, needs `agents.read`), `session_removed` (`{session_id}`),
`worktree_changed`, `plugin_changed` (its own plugin said so) and the rest.
A view hears those its parts may read.

**Under the SDK**, a view talks to the page with `postMessage` to `parent`
(with `"*"` as the target): `{stithy: 1, id, call, …}`, answered with
`{stithy: 1, id, result}` or `{stithy: 1, id, error: {code, message,
status}}`. The calls:

| Call | What |
| --- | --- |
| `hello` | Where it is (`project`, `task`, `place`, `view`, `at`, and `fit` when its height follows its content), who looks (`person`), Stithy's address (`origin`), the board's `filters`, the parts it was allowed (`api`) and `theme` |
| `api` (`method`, `path`, `body`) | A request to Stithy's API, its path without `/api`, with its query: `{call: "api", method: "POST", path: "/tasks/<task>/move", body: {state: "review"}}`. It must be of the view's project, and its part allowed |
| `subscribe` | From then on, the page passes on what happens in the project, as `{stithy: 1, event}`: `task`, `session`, a worktree's changes, its plugin's `views.changed`, and on the board `filters` |
| `open` (`task`), `go` (`path`), `at` (`at`), `start_agent` (`prompt`) | As the SDK's functions of those names |
| `resize` (`height`) | For a view whose height follows its content |
| `plugin` (`name`, `args`) | A call to the plugin's own WebAssembly. Its error comes back with the code `plugin`. On a settings page it is the only way to Stithy |

#### A view's WebAssembly

The WebAssembly that answers `plugin` calls is `plugin.wasm` exporting
`handle` (the `view` world). `handle(name, args, context)` gets:

- the call's name, and its arguments as JSON,
- where it comes from, as JSON: `project`, `task`, `view`, and `viewer`
  with the `id`, `username` and `name` of the person looking, and
  `manages` (whether they own the project, or are an admin outside
  projects).

It answers JSON or text. It has the log, storage and the sites it asks for
(`storage_kib`, `http`), and `api.request(method, path, body)`: Stithy's
API as the person looking, in the view's project, within the parts its
views were allowed (a refusal comes back as a 403). A plugin of views may
ship it alone. A plugin with kinds or tools may export `handle` as well.

### Versions and the plugin interface

A plugin is made for a version of the **plugin interface**: the WIT worlds
(`stithy:plugin@0.1.0`), the API its views and long-lived parts reach, and
the manifest.

- The manifest says which with `interface` (`"0.1"` when left out).
- `/api/system` says which a Stithy offers, as `plugin_interface`.
- A catalog offers each server the newest version of a plugin it can run.

**Before 1.0 the interface may still break.** Each minor version (`0.2`
after `0.1`) may need plugins to be built again, so a Stithy runs only
plugins made for its own `0.x`. Its release notes say what changed. From
1.0 on, the interface only grows within a major version: a plugin made for
`1.0` runs on a Stithy offering `1.3`.

**A plugin's own `version`** decides how it updates. A new minor or patch
version installs by itself (unless it asks for more). A new major one
(`2.0` after `1.x`, before 1.0 `0.5` after `0.4`) waits for an admin. So
raise the major version when an update changes what people rely on.

### Catalogs

A catalog is a folder, or an `https://` address, holding `index.json` and
the files it names:

```json
{
  "format": 1,
  "id": "acme",
  "name": "Acme's plugins",
  "entries": [
    {
      "id": "slack-ping",
      "kind": "plugin",
      "name": "Slack ping",
      "description": "Posts a message to a Slack channel.",
      "default": false,
      "versions": [
        { "version": "0.3.0", "file": "slack-ping-0.3.0.stithy", "sha256": "…", "manifest": { "…": "the manifest, as JSON" }, "notes": "Threads." }
      ]
    }
  ]
}
```

- Each version's `file` lies beside the index (never above it), with its
  SHA-256. A download that differs is refused.
- `manifest` lets the marketplace show what a plugin brings before it is
  fetched.
- `default` entries are installed on a new server.
- A workflow's or block's entry (`"kind": "workflow"` or `"block"`, its file
  the library's `.stithy.json`) lists in `needs` the plugin node kinds it
  uses (`slack-ping/post`). Adding it installs them.
- An item (`"kind": "item"`) belongs to a category a plugin adds, named in
  `category` (`automations/automation`).

**Categories of items.** A long-lived plugin adds one with `[[catalog]]`:

```toml
[[catalog]]
name = "automation"            # catalogs name it automations/automation
label = "Automations"
about = "Ready-made automations, added paused to the project you pick."
project = true                 # an item goes into a project, picked when adding it
shared = "The library keeps its triggers and steps; added, it is paused."
```

- Adding an item calls the plugin with `catalog-item`: `{category, project,
  name, item, person: {id, username, manages}}`, `item` being the item's
  file as JSON. It answers `{link}`, the page to open (`/p/…`).
- On a team, the same items go through the
  [team library](team.md#the-team-library). To save one of its things there,
  the plugin links to `/library/items?category=<plugin>/<name>&save=<id>`
  (with `&project=<id>` and `&back=<path>`). Stithy then asks it with
  `catalog-export`: `{category, id, person}`. It answers `{name, summary,
  item}`, or an error when the person doesn't see it.
- `/library/items?category=…&project=…` lists the library's items of the
  category. **Add** hands each to `catalog-item`.
- `shared` says, on both pages, what the library keeps of one and what
  adding it does.

**Building and signing.** `stithy-catalog` (`cargo run -p
stithy-catalog-tool -- --out <folder>`) builds Stithy's own. A catalog at an
address must be signed: `index.json.sig` beside the index holds an Ed25519
signature, and a server reads only a catalog signed by Stithy's key or one
of the config's `catalog_keys`:

```sh
stithyd plugin key acme-catalog.key        # prints the public key, for catalog_keys
cargo run -p stithy-catalog-tool -- --out <folder> --sign acme-catalog.key
```

```toml
catalogs = ["/usr/share/stithy/catalog", "https://plugins.acme.example/stithy"]
catalog_keys = ["<the public key>"]
```

Stithy reads the catalogs when it starts, every six hours, and on **Check
for updates**, and installs the updates that don't wait for a person. What
it read at an address is kept in `<data_dir>/cache/catalogs`, and used when
the address can't be reached. With several catalogs, the marketplace's
**From** shows one at a time.

### A long-lived plugin

Its manifest says `app = true`, and declares what it has besides kinds,
tools and views:

```toml
id = "notes"
name = "Notes"
version = "1.0.0"
app = true
sql = true                       # it also sends SQL (migrations/ below)

[[tables]]                       # its own, made and changed by Stithy
name = "entries"
columns = { title = "text", body = "text", score = "int", meta = "json" }
indexes = [["score"]]
unique = [["title"]]
search = ["title", "body"]       # full-text search over these

[[hooks]]                        # others may implement it
name = "check"
description = "Asked before an entry is kept."

[[implements]]                   # another plugin's hook it answers
plugin = "knowledge"
hook = "changed"

[[requests]]                     # a request others may send it, by name
name = "export"
description = "Every entry, as JSON."

[[sends]]                        # another plugin's request it sends
plugin = "knowledge"
request = "copy"

[permissions]
database_kib = 10240
events = ["task.created", "session.ended"]
webhooks = ["inbox"]
agent_context = true
act_as = ["tasks.read", "tasks.write"]
```

**Tables.**

- Column types are `text`, `int`, `real`, `bool`, `json` and `bytes`.
- Each table has an `id` (text) that Stithy fills in when a row has none.
- A column's name is lowercase letters, digits and `_`, and not a word SQL
  reserves (`left`, `order`, `user`…, which Postgres refuses).
- A new version may add and remove columns. A column's type can't change.

**SQL.** With `sql = true` it may also send SQL, to its declared tables and
to tables of its own made by migrations:

- The package carries `migrations/sqlite/*.sql` and
  `migrations/postgres/*.sql`, with the same names for both. Each runs once,
  in the order of the names.
- One statement at a time: `SELECT`, `INSERT`, `UPDATE`, `DELETE`, `CREATE
  TABLE`/`INDEX`, `ALTER TABLE` (columns) and `DROP`.
- The names it uses are its own tables (Stithy keeps them apart). Stithy's
  tables, the database's catalog and functions reaching outside are
  refused.

#### Events

What it may hear of (`events`), each needing an API part:

| Events | Part |
| --- | --- |
| `task.created`, `task.changed`, `task.removed`, `task.moved` | tasks.read |
| `session.ended`, `session.stuck`, `usage.recorded` | agents.read |
| `step.failed`, `gate.refused`, `rounds.used_up`, `terminal.closed`, `task.feedback` (where tasks are held up, as [Workflow health](workflows.md#the-workflow-learns) records it) | tasks.read |
| `issue.imported`, `issue.closed`, `issue.commented`, `question.answered`, `project.removed` | |

The ops table below gives their payloads. A task in them is `{id, number,
title, state, stage, workflow_id}`.

#### The app world

`plugin.wasm` is a component of the `app` world. It exports one
`call(op, request)` with JSON in and out, and Stithy calls it with these
ops:

| op | When | Request | Answer |
| --- | --- | --- | --- |
| `event` | Something it may hear of happened | `{name, project, payload}` | Anything |
| `timer` | A timer of its own is due | `{name, payload}` | Anything |
| `webhook` | A request to one of its webhooks | `{name, method, headers, body}` | `{status, headers, body}` |
| `agent-context` | An agent starts | `{project, task, person, model, max_label}` | Text |
| `event` with `project.removed` | A project was deleted: what the plugin kept of it can go | `{id}` | Anything |
| `event` with `question.answered` | A person answered an agent's question | `{task: {id, number, title}, question, answer, context, actor}` | Anything |
| `event` with `task.moved` | A task went to another state or stage | `{task, from: {state, stage, name}, to: {…}, from_since, actor, dragged, back, at}` | Anything |
| `event` with `step.failed`, `gate.refused`, `rounds.used_up`, `terminal.closed`, `task.feedback` | Something held a task up | `{task, kind, detail}` (`task.feedback`'s `kind`: `noted` or `change_request`) | Anything |
| `event` with `session.stuck` | An agent on a task showed no progress for a while (once per quiet spell) | `{session, task}` | Anything |
| `event` with `usage.recorded` | An agent's tokens were recorded, with their cost | `{project, task, number, session, person, person_name}` (`task`, `number`: the task's id and number, or null) | Anything |
| `hook` | Another plugin calls a hook it implements | `{plugin, hook, request}` | JSON, or an error to refuse |
| `request` | Another plugin sends one of its `[[requests]]` | `{from, name, request, person}` | JSON, or an error |
| `run-step`, `judge-gate` | One of its kinds runs | `{kind, config, context}` (`context`: `project`, `project_id`, `person` (whom an automation runs as, else null), `input`, `output`, `values`) | `{outcome, output}`, `{passed, unsure, reason}` |
| `tool` | An agent calls one of its tools | `{tool, args, context}` | The tool's answer |
| `view` | One of its views calls it | `{name, args, context}` | The view's answer |
| `step-ended` | A step it started ended | `{handle, outcome, output, error, task, session, log, cost_usd}` | Anything |

Each call is a fresh instance. What it keeps between calls is in its tables
or storage.

A **tool's** `context` has `project_id`, `task` (`id`, `number`, `title`),
`session_id`, `worktree`, `person` (whose agent it is), `model` and
`max_label` (the most sensitive label that model may read). The board's and
a task's assistant have plugins' tools too (`assistant` is true for them).

**What it imports:**

| Import | Needs | What |
| --- | --- | --- |
| `log` | | Its log |
| `storage`, `http` | `storage_kib`, `http` | As other plugins have them |
| `api` | `api` | Stithy's API as the person a call is for (the one looking at its view, the one whose agent called its tool). An event or a timer has nobody |
| `people.request-as(person, …)` | `act_as` | The API as someone who let it |
| `tables` | `database_kib` | `find`, `count`, `insert`, `upsert`, `update`, `delete`, `search`, with JSON filters such as `{"score": {">": 2}}` |
| `sql` | `sql` | `query`, `execute`, `backend` |
| `transaction` | | `begin`, `commit`, `rollback`. What a call leaves uncommitted is rolled back |
| `timers` | | `at` a time, `every` by a cron schedule, `cancel`, `next` (when one is due), `zone` (the server's time zone) |
| `hooks.call(name, request)` | `[[hooks]]` | Every implementer's answer |
| `hooks.send(plugin, name, request)` | `[[sends]]` | One request another plugin offers. That plugin gets the op `request` |
| `config.get()` | | `[plugin.<id>]` in the server's config, as JSON. A build may give defaults |
| `people.groups(person)`, `people.manages(person, project)` | `people.read` | The groups a person is in, and whether they own the project |
| `views.changed(project, payload)` | | Its open views hear `plugin_changed`, and a view's `badge` is asked again |
| `connections.issue`, `connections.page` | `connections` | Issues and pages through the projects' connections |
| `mcp.servers`, `mcp.tools`, `mcp.call` | `mcp` | The projects' MCP tools |
| `labels.floor`, `labels.reads-up-to(model)` | | The label no entry may be more open than, and the most sensitive one a model may read ([Labels](knowledge.md#labels)) |
| `repository` | `repository` | `file` and `commit` of a repository at a revision. A task's working directory: `worktree` (`{path, branch, base, head}`), `worktree-file`, `changes`. A remote's: `remote-head` (a branch's commit), `remote-tags`, `checks` (a branch's CI from the project's forge) |
| `steps` | `steps` | `prepare` (checks a flow's nodes and seals their secrets), `start` (a node as a person, giving a handle. The op `step-ended` says how it ended), `fill` (a text's placeholders), `stop`, `progress` (a running step's agent and what it spent) |
| `needs` | `needs` | `raise` (`{title, text, link, task, to}`) and `resolve`. `to` names people by id, or `"owners"` and `"admins"`. Without it, the task's assignee hears of it, else everyone in the project |
| `holds` | `holds` | [Holds](#holds-pausing-agents) |
| `mail.send` | `mail` | `{to, subject, text, html?}`, sent as the server sends its own e-mail. Fails where the server sends none |
| `usage.sum` | `agents.read` | What agents spent at API prices: `{project, task, person, since}` → `{cost_usd, input, output, cache_read, cache_write}`. A task's over its life, a person's in a project (or anywhere, for a plugin used in every project), a project's since a time |

Automations (`plugins/automations`) and Budgets (`plugins/budgets`) are
built on these. `plugins/fixtures/app` is a small example.

#### Holds: pausing agents

A plugin with `holds = true` pauses agents with `holds.set(key, hold)`.
`hold` is `{project, task, person, reason, action}`:

- What it holds: a project's agents, a task's, or a person's (in a
  project, or with neither anywhere, only for a plugin used in every
  project).
- `reason` is for people.
- `action`, `{label, view}`, names one of its `dialog` views that does
  something about it.

What happens:

- Running agents it holds stop, each noted on its task. New ones are
  refused with the reason.
- The task page shows the hold above the task with the action's button. The
  session page shows it beside the stopped agent.
- `holds.clear(key)` lets them go on. Those it stopped resume by themselves
  once nothing else holds them.
- `holds.mine()` lists its own holds.
- Turned off or removed, a plugin holds nothing.

Budgets (`plugins/budgets`) sets one at a limit, and clears it when the
limit is raised, a task is allowed more or the month turns.
