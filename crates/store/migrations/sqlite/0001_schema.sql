-- The whole schema as the first release has it. The Postgres one is the
-- same file in that dialect; `baselines_have_the_same_tables_and_columns` in
-- src/lib.rs keeps the two in step. A schema change is a new migration in
-- both directories, numbered from 0002.
--
-- Times are unix seconds (BIGINT), ids are UUIDs as text, flags are 0/1
-- BIGINTs, and TEXT columns named spec, options, settings and the like hold
-- JSON. Tables are in an order where every foreign key points backwards.

-- People and sign-ins ------------------------------------------------------

CREATE TABLE users (
    id            TEXT PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    is_admin      BIGINT NOT NULL DEFAULT 0,
    created_at    BIGINT NOT NULL,
    updated_at    BIGINT NOT NULL,
    display_name  TEXT,
    disabled      BIGINT NOT NULL DEFAULT 0,
    -- Where notification emails go (only the account itself and admins see it).
    email         TEXT,
    -- A service account never signs in; automations run as it.
    service       BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE auth_sessions (
    token_hash   TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    csrf_token   TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    last_seen_at BIGINT NOT NULL,
    expires_at   BIGINT NOT NULL,
    user_agent   TEXT,
    -- "Remember me": a remembered login keeps a cookie across browser restarts
    -- and slides for session_ttl_hours; the others end with the browser, or
    -- after 12 idle hours.
    remember     INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX auth_sessions_user_id ON auth_sessions(user_id);
CREATE INDEX auth_sessions_expires_at ON auth_sessions(expires_at);

-- Per-user UI preferences, e.g. favorite models. Values are JSON.
CREATE TABLE user_prefs (
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    value      TEXT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (user_id, name)
);

-- Web Push subscriptions: one per browser (endpoint) that turned on notifications.
CREATE TABLE push_subscriptions (
    endpoint   TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- The browser's public key and auth secret (base64url), for encrypting payloads.
    p256dh     TEXT NOT NULL,
    auth       TEXT NOT NULL,
    user_agent TEXT,
    created_at BIGINT NOT NULL,
    last_ok_at BIGINT,
    -- Failed deliveries in a row; the subscription is dropped after a few.
    failures   BIGINT NOT NULL DEFAULT 0
);
CREATE INDEX push_subscriptions_user_id ON push_subscriptions(user_id);

-- What waits to be emailed: a need of a person's, sent once it's due and
-- still open, bundled with their other due ones; the row goes when it's sent
-- or dealt with.
CREATE TABLE email_queue (
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    need_key   TEXT NOT NULL,
    need       TEXT NOT NULL,
    due_at     BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (user_id, need_key)
);
CREATE INDEX email_queue_due ON email_queue(due_at);

-- Groups of users, for what is shared with some people only.
CREATE TABLE user_groups (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
CREATE UNIQUE INDEX user_groups_name ON user_groups(name);

CREATE TABLE user_group_members (
    group_id TEXT NOT NULL REFERENCES user_groups(id) ON DELETE CASCADE,
    user_id  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, user_id)
);
CREATE INDEX user_group_members_user ON user_group_members(user_id);

-- Projects -----------------------------------------------------------------

CREATE TABLE projects (
    id             TEXT PRIMARY KEY,
    owner_id       TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name           TEXT NOT NULL,
    path           TEXT NOT NULL,
    default_branch TEXT NOT NULL,
    created_at     BIGINT NOT NULL,
    -- Bare-repository layouts (`project/.bare` + `project/ws-01`, ...) keep
    -- the git directory apart from the project folder.
    git_dir        TEXT,
    bare           BIGINT NOT NULL DEFAULT 0,
    UNIQUE (owner_id, path)
);

CREATE TABLE project_members (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 'owner' or 'member'
    role       TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (project_id, user_id)
);
CREATE INDEX project_members_user_id ON project_members(user_id);

-- A project's settings that aren't part of the project itself (JSON values).
CREATE TABLE project_settings (
    project_id        TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    sandbox           TEXT,
    -- The tutorial's example projects: Stithy made them, may delete their
    -- folder, and offers the demo agent there.
    tutorial          BIGINT NOT NULL DEFAULT 0,
    -- How the assistant starts, and a workflow change it proposed that waits
    -- for a person.
    assistant         TEXT,
    workflow_proposal TEXT,
    -- When nobody acts, the owners are told.
    escalation        TEXT,
    -- What the assistant proposed from the marketplace, for a person to look at.
    marketplace_proposal TEXT
);

CREATE TABLE worktrees (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    path       TEXT NOT NULL UNIQUE,
    branch     TEXT,
    base_ref   TEXT,
    is_main    BIGINT NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL
);
CREATE INDEX worktrees_project_id ON worktrees(project_id);

-- A project's workflows, each with its own board; one is the default.
CREATE TABLE project_workflows (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    definition TEXT NOT NULL,
    position   BIGINT NOT NULL,
    is_default BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
CREATE INDEX project_workflows_project ON project_workflows(project_id, position);

-- Tasks --------------------------------------------------------------------

CREATE TABLE tasks (
    id               TEXT PRIMARY KEY,
    project_id       TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    number           BIGINT NOT NULL,
    title            TEXT NOT NULL,
    description      TEXT NOT NULL,
    state            TEXT NOT NULL,
    state_entered_at BIGINT NOT NULL,
    position         DOUBLE PRECISION NOT NULL,
    worktree_id      TEXT REFERENCES worktrees(id) ON DELETE SET NULL,
    source           TEXT NOT NULL,
    external_ref     TEXT,
    created_at       BIGINT NOT NULL,
    updated_at       BIGINT NOT NULL,
    -- The branch the task's work happens on (created with its worktree).
    branch           TEXT,
    -- A JSON array of strings ("bug", "area::backend").
    labels           TEXT NOT NULL DEFAULT '[]',
    -- What one of the task's agents asks the user (JSON), until they answer.
    question         TEXT,
    -- The stage of its state, for states with stages.
    stage            TEXT,
    -- None: the project's default workflow.
    workflow_id      TEXT REFERENCES project_workflows(id) ON DELETE SET NULL,
    -- One of the people in the project, who is told about what waits on it.
    assignee_id      TEXT,
    -- When the task entered its stage (null: with its state).
    stage_entered_at BIGINT,
    -- The task this one is a sub-task of.
    parent_id        TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    UNIQUE (project_id, number)
);
CREATE INDEX tasks_project_id ON tasks(project_id);
CREATE INDEX tasks_assignee ON tasks(project_id, assignee_id);
CREATE INDEX tasks_parent_id ON tasks(parent_id);

-- Named launch options (model, permission mode, extra settings) a session
-- can be started with. Per user; names are unique per user.
CREATE TABLE profiles (
    id              TEXT PRIMARY KEY,
    owner_id        TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    harness         TEXT NOT NULL,
    model           TEXT,
    permission_mode TEXT,
    thinking        TEXT,
    -- JSON object layered over the harness's settings.
    settings        TEXT NOT NULL DEFAULT '{}',
    -- JSON array of extra command-line arguments.
    args            TEXT NOT NULL DEFAULT '[]',
    created_at      BIGINT NOT NULL,
    updated_at      BIGINT NOT NULL,
    -- Its sessions run in a terminal rather than as a chat.
    terminal        BIGINT NOT NULL DEFAULT 0,
    UNIQUE (owner_id, name)
);

-- Sessions -----------------------------------------------------------------

CREATE TABLE agent_sessions (
    id                 TEXT PRIMARY KEY,
    project_id         TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    worktree_id        TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
    harness            TEXT NOT NULL,
    harness_session_id TEXT,
    parent_id          TEXT REFERENCES agent_sessions(id) ON DELETE SET NULL,
    relation           TEXT NOT NULL,
    title              TEXT NOT NULL,
    state              TEXT NOT NULL,
    number             BIGINT NOT NULL,
    terminal           TEXT NOT NULL,
    activity           TEXT,
    hook_token         TEXT NOT NULL,
    created_at         BIGINT NOT NULL,
    updated_at         BIGINT NOT NULL,
    task_id            TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    last_message       TEXT,
    -- Where the harness writes the conversation; the web UI renders it as chat.
    transcript_path    TEXT,
    -- As started, then as its transcript reports.
    model              TEXT,
    profile_id         TEXT REFERENCES profiles(id) ON DELETE SET NULL,
    -- The user it runs for and the account it runs as.
    user_id            TEXT REFERENCES users(id) ON DELETE SET NULL,
    run_as             TEXT,
    -- Claude Code's permission mode (manual, acceptEdits, plan, auto, ...) as last seen.
    permission_mode    TEXT,
    -- When a running turn last showed a sign of progress, set once it has
    -- shown none for a while (the agent may be stuck); cleared by the next sign.
    quiet_since        BIGINT,
    -- The library agent it runs as, re-applied on resume.
    agent              TEXT,
    -- Its part in its task's workflow, e.g. 'builder', 'reviewer' or 'assistant'.
    role               TEXT,
    sandboxed          BIGINT NOT NULL DEFAULT 0,
    -- Why it runs without a sandbox: server, project, agent or unavailable.
    unsandboxed        TEXT,
    -- How its agent ended, when Stithy saw it end.
    exit_code          BIGINT,
    exit_output        TEXT,
    -- The tokens its transcript recorded so far, per model (JSON), as last
    -- read, and (for a fork) the parent's usage it started from.
    usage              TEXT,
    usage_base         TEXT,
    -- Who started it when it wasn't a person, e.g. `automation:Nightly`.
    started_by         TEXT,
    -- When a session that a usage limit stopped continues on its own: the
    -- limit's reset, or a later retry when that isn't known. Cleared by any
    -- change of its state.
    resume_at          BIGINT,
    -- Why the agent said it couldn't do what it was asked (its
    -- `report_failure` tool), and the way a deciding agent took (its
    -- `choose` tool) and why, for the turn it's in. Cleared when its next
    -- turn starts.
    failure            TEXT,
    choice             TEXT,
    choice_reason      TEXT,
    -- When the agent last finished a turn (went idle after working), so the
    -- idle before its first prompt is not taken for a finished turn.
    turn_ended_at      BIGINT,
    -- The plugin tools its agent doesn't get (its library agent's and its
    -- step's choice, as it started): a JSON list of tool names, or plugin
    -- ids for all of a plugin's tools.
    tools_off          TEXT NOT NULL DEFAULT '[]',
    -- A session that develops a plugin of a collection: the
    -- plugin's id (its folder); the collection is the session's project.
    plugin_id          TEXT,
    -- A chat over the Agent Client Protocol rather than a terminal.
    chat               BIGINT NOT NULL DEFAULT 0,
    UNIQUE (project_id, number)
);
CREATE INDEX agent_sessions_project_id ON agent_sessions(project_id);
CREATE INDEX agent_sessions_state ON agent_sessions(state);
CREATE INDEX agent_sessions_task_id ON agent_sessions(task_id);

CREATE TABLE agent_subruns (
    id          TEXT PRIMARY KEY,
    session_id  TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
    agent_id    TEXT NOT NULL,
    agent_type  TEXT,
    description TEXT,
    state       TEXT NOT NULL,
    started_at  BIGINT NOT NULL,
    ended_at    BIGINT,
    UNIQUE (session_id, agent_id)
);

-- What happens on a task ---------------------------------------------------

CREATE TABLE task_documents (
    id         TEXT PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    version    BIGINT NOT NULL,
    content    TEXT NOT NULL,
    author     TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    UNIQUE (task_id, name, version)
);

CREATE TABLE task_events (
    id         TEXT PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    message    TEXT NOT NULL,
    actor      TEXT NOT NULL,
    session_id TEXT,
    created_at BIGINT NOT NULL
);
CREATE INDEX task_events_task_id ON task_events(task_id, created_at);

-- Files attached to a task (screenshots, documents). The bytes live in the
-- data directory (task-files/<id>).
CREATE TABLE task_attachments (
    id         TEXT PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    media_type TEXT NOT NULL,
    size       BIGINT NOT NULL,
    -- `user:<name>` or another actor, as in task events.
    added_by   TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    -- Which models may read it: public | internal | confidential | restricted.
    label      TEXT NOT NULL DEFAULT 'internal'
);
CREATE INDEX task_attachments_task_id ON task_attachments(task_id);

-- Tickets and pull/merge requests a task is linked to (badges on the card).
CREATE TABLE task_links (
    id          TEXT PRIMARY KEY,
    task_id     TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    provider    TEXT NOT NULL,
    external_id TEXT NOT NULL,
    url         TEXT NOT NULL,
    title       TEXT NOT NULL,
    state       TEXT NOT NULL,
    phase       TEXT,
    ci          TEXT,
    created_at  BIGINT NOT NULL,
    updated_at  BIGINT NOT NULL,
    UNIQUE (task_id, kind, provider, external_id)
);

-- Review rounds: a reviewer's verdict on a task's work, with its written review.
CREATE TABLE task_rounds (
    id                  TEXT PRIMARY KEY,
    task_id             TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    loop_name           TEXT NOT NULL,
    series              BIGINT NOT NULL,
    number              BIGINT NOT NULL,
    verdict             TEXT NOT NULL,
    review              TEXT NOT NULL,
    reviewer_session_id TEXT,
    builder_session_id  TEXT,
    summary_version     BIGINT,
    round_limit         BIGINT,
    -- Handed to a person at the round limit.
    handed_over         BIGINT NOT NULL DEFAULT 0,
    started_at          BIGINT NOT NULL,
    ended_at            BIGINT NOT NULL
);
CREATE INDEX task_rounds_task_id ON task_rounds(task_id);

-- When each task entered each place (state, or state:stage), for the time
-- tasks spend where.
CREATE TABLE task_places (
    task_id     TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    place       TEXT NOT NULL,
    entered_at  BIGINT NOT NULL,
    workflow_id TEXT,
    -- The order they were entered in: two moves in the same second have the
    -- same entered_at, and must still be read back in their order.
    seq         BIGINT NOT NULL DEFAULT 0
);
CREATE INDEX task_places_task ON task_places(task_id, entered_at);
CREATE INDEX task_places_project ON task_places(project_id, entered_at);
CREATE INDEX task_places_workflow ON task_places(workflow_id, entered_at);

-- When each user last looked at a task.
CREATE TABLE task_views (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    seen_at BIGINT NOT NULL,
    PRIMARY KEY (user_id, task_id)
);

-- A task worktree's files at moments of its story (an agent's turn ended,
-- the task moved), kept as git commits under refs/stithy/snapshots/<task>/.
-- They stay when the worktree goes: the task's history shows them.
CREATE TABLE task_snapshots (
    id          TEXT PRIMARY KEY,
    task_id     TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    worktree_id TEXT NOT NULL,
    commit_id   TEXT NOT NULL,
    tree        TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    reason      TEXT NOT NULL,
    session_id  TEXT,
    created_at  BIGINT NOT NULL
);
CREATE INDEX task_snapshots_task ON task_snapshots (task_id, created_at);

-- What agents produce on a task besides documents: test logs, screenshots,
-- files. Versioned by name like documents. `data` is the text of a log, or
-- base64 for pictures and other files (a few MB at most).
CREATE TABLE task_outputs (
    id         TEXT PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    version    BIGINT NOT NULL,
    kind       TEXT NOT NULL,
    media_type TEXT NOT NULL,
    file_name  TEXT NOT NULL,
    size       BIGINT NOT NULL,
    data       TEXT NOT NULL,
    author     TEXT NOT NULL,
    session_id TEXT,
    created_at BIGINT NOT NULL,
    UNIQUE (task_id, name, version)
);

-- When a timed trigger ("Waiting longer than") last fired for a task.
CREATE TABLE timed_fires (
    task_id  TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    node_id  TEXT NOT NULL,
    fired_at BIGINT NOT NULL,
    PRIMARY KEY (task_id, node_id)
);

-- Code review --------------------------------------------------------------

-- Review comments on lines of a worktree's diff; drafts until sent to an agent.
CREATE TABLE review_comments (
    id                TEXT PRIMARY KEY,
    project_id        TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    worktree_id       TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
    path              TEXT NOT NULL,
    side              TEXT NOT NULL,
    line              BIGINT NOT NULL,
    line_text         TEXT NOT NULL,
    body              TEXT NOT NULL,
    author_id         TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at        BIGINT NOT NULL,
    sent_at           BIGINT,
    sent_to           TEXT,
    -- A comment can cover a range of lines: line .. end_line on its side.
    end_line          BIGINT,
    -- Comments follow their code: the commit they were written on, since
    -- when their lines are gone, and (for a reviewer agent's) who wrote them
    -- in which round.
    commit_id         TEXT,
    code_changed_at   BIGINT,
    author_session_id TEXT,
    round_id          TEXT,
    -- Comments are threads: who resolved one and when (a person, or the
    -- reviewer agent that wrote it; none while it is open).
    resolved_at         BIGINT,
    resolved_by_user    TEXT,
    resolved_by_session TEXT
);
CREATE INDEX review_comments_worktree_id ON review_comments(worktree_id);

-- A reply on a review comment, by a person or an agent. An agent that worked
-- on the comment says what it did with it: fixed, wont_fix or question.
CREATE TABLE review_replies (
    id                TEXT PRIMARY KEY,
    comment_id        TEXT NOT NULL REFERENCES review_comments(id) ON DELETE CASCADE,
    body              TEXT NOT NULL,
    kind              TEXT,
    author_id         TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    author_session_id TEXT,
    created_at        BIGINT NOT NULL
);
CREATE INDEX review_replies_comment_id ON review_replies(comment_id);

-- The commented file's diff when a review comment was written, and the
-- comment's lines in it, so the comment can be read later against the code
-- it was about.
CREATE TABLE review_comment_diffs (
    comment_id TEXT PRIMARY KEY REFERENCES review_comments(id) ON DELETE CASCADE,
    diff       TEXT NOT NULL,
    line       BIGINT NOT NULL,
    end_line   BIGINT
);

-- Files uploaded in the web UI to send along with a prompt. The bytes live in
-- the data directory (uploads/<id>) until they are sent or expire.
CREATE TABLE uploads (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    media_type TEXT NOT NULL,
    size       BIGINT NOT NULL,
    created_at BIGINT NOT NULL
);
CREATE INDEX uploads_created_at ON uploads(created_at);

-- Imports from trackers ----------------------------------------------------

-- Trackers a project imports tasks from (Jira, GitHub, GitLab, ...).
CREATE TABLE import_sources (
    id             TEXT PRIMARY KEY,
    project_id     TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    provider       TEXT NOT NULL,
    name           TEXT NOT NULL,
    base_url       TEXT NOT NULL,
    username       TEXT NOT NULL,
    -- The API token, encrypted with the daemon's secret key; never sent to clients.
    secret         TEXT,
    query          TEXT NOT NULL,
    -- Provider-specific filters as JSON.
    options        TEXT NOT NULL,
    target_state   TEXT,
    import_labels  BIGINT NOT NULL,
    extra_labels   TEXT NOT NULL,
    poll_minutes   BIGINT NOT NULL,
    enabled        BIGINT NOT NULL,
    last_sync_at   BIGINT,
    last_result    TEXT,
    last_error     TEXT,
    created_at     BIGINT NOT NULL,
    updated_at     BIGINT NOT NULL,
    -- Which workflow imported issues go to: [{field, value, workflow}], the
    -- first that matches; none matches, the default.
    workflow_rules TEXT NOT NULL DEFAULT '[]',
    -- Renames for imported labels (`Story` → `type::story`); an empty name
    -- drops the label.
    label_map      TEXT NOT NULL DEFAULT '[]',
    -- What its last sync that found anything found, and when: a later sync
    -- that finds nothing doesn't hide it.
    last_change    TEXT,
    last_change_at BIGINT,
    -- How it fares: the syncs that failed in a row since the last that
    -- worked, and when the first of them was. A sync that works clears both.
    failures       BIGINT NOT NULL DEFAULT 0,
    failing_since  BIGINT
);
CREATE INDEX import_sources_project_id ON import_sources(project_id);

-- Which task an imported item became, and the values the last sync wrote, so
-- a sync only overwrites what nobody edited locally. task_id is cleared when
-- the task is deleted, which keeps the item from being imported again.
CREATE TABLE task_imports (
    source_id            TEXT NOT NULL REFERENCES import_sources(id) ON DELETE CASCADE,
    external_id          TEXT NOT NULL,
    task_id              TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    external_key         TEXT NOT NULL,
    synced_title         TEXT NOT NULL,
    synced_description   TEXT NOT NULL,
    synced_labels        TEXT NOT NULL,
    synced_at            BIGINT NOT NULL,
    -- What the last sync saw of the item's assignee and when it last changed,
    -- and the fields whose upstream change a local edit held back.
    synced_assignee      TEXT,
    synced_assignee_user TEXT,
    synced_updated_at    BIGINT NOT NULL DEFAULT 0,
    held                 TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (source_id, external_id)
);
CREATE INDEX task_imports_task_id ON task_imports(task_id);

-- People a source's tracker named (assignees, comment authors) and the
-- Stithy user each is, matched automatically or set by hand.
CREATE TABLE import_people (
    source_id   TEXT NOT NULL REFERENCES import_sources(id) ON DELETE CASCADE,
    external_id TEXT NOT NULL,
    name        TEXT NOT NULL,
    login       TEXT,
    email       TEXT,
    user_id     TEXT,
    -- How user_id was found: email, login, name, or hand (kept by syncs).
    matched_by  TEXT,
    seen_at     BIGINT NOT NULL,
    PRIMARY KEY (source_id, external_id)
);

-- Comments on an imported task's issue, as its tracker has them.
CREATE TABLE task_comments (
    source_id   TEXT NOT NULL REFERENCES import_sources(id) ON DELETE CASCADE,
    external_id TEXT NOT NULL,
    task_id     TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    author_id   TEXT NOT NULL,
    author_name TEXT NOT NULL,
    body        TEXT NOT NULL,
    url         TEXT,
    created_at  BIGINT NOT NULL,
    updated_at  BIGINT NOT NULL,
    PRIMARY KEY (source_id, external_id)
);
CREATE INDEX task_comments_task ON task_comments(task_id, created_at);

-- Pull requests ------------------------------------------------------------

-- What reviewers said on a task's pull requests: each comment once, with the
-- triage agent's reading, the user's decision and the reply to post.
CREATE TABLE pr_comments (
    id             TEXT PRIMARY KEY,
    task_id        TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    pull_request   TEXT NOT NULL,
    external_id    TEXT NOT NULL,
    thread         TEXT,
    in_reply_to    TEXT,
    author         TEXT NOT NULL,
    body           TEXT NOT NULL,
    path           TEXT,
    line           BIGINT,
    url            TEXT,
    verdict        TEXT,
    resolved       BIGINT NOT NULL,
    ours           BIGINT NOT NULL,
    created_at     BIGINT NOT NULL,
    seen_at        BIGINT NOT NULL,
    assessment     TEXT,
    recommendation TEXT,
    action         TEXT,
    reply          TEXT,
    sent_at        BIGINT,
    replied_at     BIGINT,
    done_at        BIGINT,
    -- Handed to a "Pull request activity" trigger as new comments.
    notified_at    BIGINT,
    UNIQUE (task_id, pull_request, external_id)
);
CREATE INDEX pr_comments_task ON pr_comments(task_id, created_at);

-- The checks (CI) outcome last seen on a task's pull request, per head
-- commit, so "checks failed" and "checks passed" fire once each.
CREATE TABLE pr_checks (
    task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    head    TEXT NOT NULL,
    outcome TEXT NOT NULL
);

-- What the "Branch activity" trigger last saw of a task's branch: the
-- default branch's head it was behind, and the checks on its own head.
CREATE TABLE branch_watch (
    task_id        TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    behind_head    TEXT,
    checks_head    TEXT,
    checks_outcome TEXT
);

-- Confluence ---------------------------------------------------------------

-- Confluence sites whose pages knowledge cites, read with their own account.
CREATE TABLE confluence_sites (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    url        TEXT NOT NULL,
    username   TEXT NOT NULL,
    token      TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
CREATE UNIQUE INDEX confluence_sites_url ON confluence_sites(project_id, url);

-- Spending -----------------------------------------------------------------

-- Tokens used and what they cost, as they were used: each row is what a
-- session added since the last read, at the place its task was in then.
CREATE TABLE token_usage (
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    task_id     TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    session_id  TEXT NOT NULL,
    place       TEXT,
    model       TEXT NOT NULL,
    input       BIGINT NOT NULL,
    output      BIGINT NOT NULL,
    cache_read  BIGINT NOT NULL,
    cache_write BIGINT NOT NULL,
    -- At API prices, in billionths of a dollar.
    cost_nanos  BIGINT NOT NULL,
    unpriced    BIGINT NOT NULL,
    at          BIGINT NOT NULL,
    workflow_id TEXT,
    -- Whose agent used the tokens, for budgets per person.
    user_id     TEXT
);
CREATE INDEX token_usage_task ON token_usage(task_id);
CREATE INDEX token_usage_project ON token_usage(project_id, at);
CREATE INDEX token_usage_workflow ON token_usage(workflow_id, at);
CREATE INDEX token_usage_user ON token_usage(user_id, at);

-- What pauses agents: a plugin (Budgets) sets a hold on a project's, a
-- task's or a person's agents, and clears it again.
CREATE TABLE agent_holds (
    plugin     TEXT NOT NULL,
    hold_key   TEXT NOT NULL,
    -- What it holds: a project's agents, a task's, a person's (in a
    -- project, or anywhere when the project is empty).
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    task_id    TEXT REFERENCES tasks(id) ON DELETE CASCADE,
    user_id    TEXT REFERENCES users(id) ON DELETE CASCADE,
    reason     TEXT NOT NULL,
    -- What a person can do about it (JSON: `{label, view}`, a view of the plugin).
    action     TEXT,
    set_at     BIGINT NOT NULL,
    PRIMARY KEY (plugin, hold_key)
);

-- Agents a hold stopped: they go on when nothing holds them any more.
CREATE TABLE held_stops (
    session_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    at         BIGINT NOT NULL
);

-- Needs a person should act on, from when they were first told, for escalation.
CREATE TABLE waiting_needs (
    need_key   TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    need       TEXT NOT NULL,
    raised_at  BIGINT NOT NULL,
    escalated  BIGINT NOT NULL DEFAULT 0
);
CREATE INDEX waiting_needs_open ON waiting_needs(escalated, raised_at);

-- Libraries ----------------------------------------------------------------

-- The agents library, for every project (project_id NULL) or one. `spec` is
-- the item's JSON, by kind (only 'agent' is left).
CREATE TABLE library_items (
    id         TEXT PRIMARY KEY,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    name       TEXT NOT NULL,
    spec       TEXT NOT NULL,
    created_by TEXT NOT NULL REFERENCES users(id),
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
-- One name per kind and scope; '' stands for the global library.
CREATE UNIQUE INDEX library_items_scope_kind_name ON library_items(COALESCE(project_id, ''), kind, name);

-- Workflow templates and blocks. An entry with `owner_id` is that person's
-- own; without it the entry is shared with everyone, a group
-- (`group_id`) or a project's members (`project_id`). `spec` is the entry's
-- JSON, by kind; every published version is kept, for updating workflows made
-- from an older one. Names are unique per kind within the scope.
CREATE TABLE templates (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    name        TEXT NOT NULL,
    description TEXT NOT NULL,
    version     BIGINT NOT NULL,
    spec        TEXT NOT NULL,
    created_by  TEXT NOT NULL REFERENCES users(id),
    created_at  BIGINT NOT NULL,
    updated_at  BIGINT NOT NULL,
    group_id    TEXT REFERENCES user_groups(id) ON DELETE CASCADE,
    project_id  TEXT REFERENCES projects(id) ON DELETE CASCADE,
    owner_id    TEXT REFERENCES users(id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX templates_kind_name
    ON templates(kind, name, COALESCE(group_id, ''), COALESCE(project_id, ''), COALESCE(owner_id, ''));

CREATE TABLE template_versions (
    template_id TEXT NOT NULL REFERENCES templates(id) ON DELETE CASCADE,
    version     BIGINT NOT NULL,
    spec        TEXT NOT NULL,
    created_at  BIGINT NOT NULL,
    PRIMARY KEY (template_id, version)
);

-- Workflows' own commands and terminals ------------------------------------

-- Runs of workflows' own commands ("Run a command").
CREATE TABLE command_runs (
    id         TEXT PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    node_id    TEXT NOT NULL,
    name       TEXT NOT NULL,
    command    TEXT NOT NULL,
    -- running, succeeded, failed, stopped or interrupted
    state      TEXT NOT NULL,
    exit_code  BIGINT,
    timed_out  BIGINT NOT NULL DEFAULT 0,
    output_id  TEXT,
    started_at BIGINT NOT NULL,
    ended_at   BIGINT
);
CREATE INDEX command_runs_task ON command_runs(task_id, started_at);
CREATE INDEX command_runs_state ON command_runs(state);

-- Who last wrote each of a workflow's own commands ("Run a command", the
-- command that opens a pull request). With per-user accounts a command runs
-- as its author's account, and only while it is still the text they wrote.
CREATE TABLE command_authors (
    workflow_id TEXT NOT NULL REFERENCES project_workflows(id) ON DELETE CASCADE,
    node_id     TEXT NOT NULL,
    command     TEXT NOT NULL,
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (workflow_id, node_id)
);

-- Terminals people opened on tasks to run commands by hand.
CREATE TABLE task_terminals (
    id         TEXT PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    number     BIGINT NOT NULL,
    terminal   TEXT NOT NULL,
    cwd        TEXT NOT NULL,
    sandboxed  BIGINT NOT NULL DEFAULT 0,
    opened_by  TEXT NOT NULL,
    output_id  TEXT,
    started_at BIGINT NOT NULL,
    ended_at   BIGINT
);
CREATE INDEX task_terminals_task ON task_terminals(task_id, number);
CREATE INDEX task_terminals_open ON task_terminals(ended_at);

-- Workflow runs ------------------------------------------------------------

-- Runs of a task's workflow: one per chain of steps a move or a button set off.
CREATE TABLE flow_runs (
    id            TEXT PRIMARY KEY,
    flow_task_id  TEXT REFERENCES tasks(id) ON DELETE CASCADE,
    cause         TEXT NOT NULL,
    state         TEXT NOT NULL,
    started_at    BIGINT NOT NULL,
    ended_at      BIGINT,
    -- What it made or worked on.
    task_id       TEXT,
    session_id    TEXT,
    log           TEXT,
    error         TEXT,
    -- What its agents spent, at API prices, once it ended.
    cost_nanos    BIGINT,
    -- A run waiting for approval keeps its input until it starts.
    input         TEXT,
    -- The trigger node it started from, and who pressed Run now.
    trigger_node  TEXT,
    started_by    TEXT
);
CREATE INDEX flow_runs_task ON flow_runs(flow_task_id, started_at);
CREATE INDEX flow_runs_running ON flow_runs(state);

-- The steps of a run: one row each time a node of its flow ran. A step
-- waiting for an agent's turn is a running step with the agent's session.
CREATE TABLE flow_run_steps (
    id          TEXT PRIMARY KEY,
    run_id      TEXT NOT NULL REFERENCES flow_runs(id) ON DELETE CASCADE,
    node_id     TEXT NOT NULL,
    state       TEXT NOT NULL,
    started_at  BIGINT NOT NULL,
    ended_at    BIGINT,
    task_id     TEXT,
    session_id  TEXT,
    -- What it passed on to the next steps (`{{output}}`).
    output      TEXT,
    log         TEXT,
    error       TEXT,
    cost_nanos  BIGINT
);
CREATE INDEX flow_run_steps_run ON flow_run_steps(run_id, started_at);
CREATE INDEX flow_run_steps_session ON flow_run_steps(session_id);
CREATE INDEX flow_run_steps_state ON flow_run_steps(state);

-- Plugins ------------------------------------------------------------------

-- Plugins: what is installed, what it was granted, where it is
-- used, its storage and its log. The WebAssembly itself is a file in the
-- data folder, named by its SHA-256.
CREATE TABLE plugins (
    id            TEXT PRIMARY KEY,
    -- stithy-plugin.toml, as JSON.
    manifest      TEXT NOT NULL,
    sha256        TEXT NOT NULL,
    -- What an admin allowed (JSON, at most what the manifest asks); none yet: waits.
    granted       TEXT,
    -- running, disabled, stopped (failed too often).
    state         TEXT NOT NULL,
    problem       TEXT,
    -- Installed from the packages that come with Stithy (not uploaded).
    shipped       BIGINT NOT NULL DEFAULT 0,
    -- Used only in the projects of plugin_projects.
    some_projects BIGINT NOT NULL DEFAULT 0,
    -- Everyone's plugin used only by the groups of plugin_groups (none left:
    -- by nobody); 0: by everyone.
    some_groups   BIGINT NOT NULL DEFAULT 0,
    -- What its package's signature signs (hex SHA-256 of its files) and
    -- the signature (base64), if it was signed: a policy checks them again.
    digest        TEXT,
    signature     TEXT,
    installed_by  TEXT,
    -- A person's own (only views and agent tools, acting as them); none:
    -- for everyone, installed by an admin or a plugin manager.
    owner_id      TEXT REFERENCES users(id) ON DELETE CASCADE,
    installed_at  BIGINT NOT NULL,
    updated_at    BIGINT NOT NULL,
    -- The catalog it was installed from (`stithy`, the official one); none:
    -- uploaded. The version it had before its last update is kept to go
    -- back to, and a version people said "not now" to isn't offered again.
    catalog       TEXT,
    previous      TEXT,
    skipped       TEXT
);
CREATE INDEX plugins_owner ON plugins(owner_id);

-- Who turned a person's own plugin on (its owner too), what each allowed
-- (JSON, at most what the manifest asks) and where (JSON list of
-- projects; none: every project of theirs).
CREATE TABLE plugin_users (
    plugin_id    TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    granted      TEXT NOT NULL,
    -- What the plugin asked when they last allowed it: an update asking
    -- for more than this asks them again.
    asked        TEXT NOT NULL,
    projects     TEXT,
    turned_on_at BIGINT NOT NULL,
    PRIMARY KEY (plugin_id, user_id)
);
CREATE INDEX plugin_users_user ON plugin_users(user_id);

-- Who may install plugins for everyone besides the admins: `user:<id>` or
-- `group:<id>`.
CREATE TABLE plugin_managers (
    member   TEXT PRIMARY KEY,
    added_at BIGINT NOT NULL
);

-- The groups whose members use an everyone's plugin's views and tools.
CREATE TABLE plugin_groups (
    plugin_id TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
    group_id  TEXT NOT NULL REFERENCES user_groups(id) ON DELETE CASCADE,
    PRIMARY KEY (plugin_id, group_id)
);
CREATE INDEX plugin_groups_group ON plugin_groups(group_id);

CREATE TABLE plugin_projects (
    plugin_id  TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    PRIMARY KEY (plugin_id, project_id)
);

CREATE TABLE plugin_storage (
    plugin_id TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
    -- A person's own plugin keeps data per person; '' for everyone's.
    user_id   TEXT NOT NULL DEFAULT '',
    key       TEXT NOT NULL,
    -- Base64.
    value     TEXT NOT NULL,
    PRIMARY KEY (plugin_id, user_id, key)
);

-- What a plugin logged, and its calls that failed (level 'failure').
CREATE TABLE plugin_log (
    id        TEXT PRIMARY KEY,
    plugin_id TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
    at        BIGINT NOT NULL,
    level     TEXT NOT NULL,
    message   TEXT NOT NULL
);
CREATE INDEX plugin_log_plugin ON plugin_log(plugin_id, at);

-- The plugins that come with Stithy that this server has installed once:
-- one an admin removed isn't installed again.
CREATE TABLE plugin_shipped (
    id         TEXT PRIMARY KEY,
    offered_at BIGINT NOT NULL
);

-- An organisation's rules for plugins, as JSON: one row.
CREATE TABLE plugin_policy (
    id         BIGINT PRIMARY KEY,
    policy     TEXT NOT NULL,
    updated_by TEXT,
    updated_at BIGINT NOT NULL
);

-- What plugins did (recorded where several people sign in): changes made through their
-- views and WebAssembly, agents started, requests to other hosts, grants
-- and refusals. `actor` is the person it acted as ('' for none), `kind`
-- one of change, start, request, grant, refused.
CREATE TABLE plugin_audit (
    id         TEXT PRIMARY KEY,
    at         BIGINT NOT NULL,
    plugin_id  TEXT,
    actor      TEXT NOT NULL,
    kind       TEXT NOT NULL,
    what       TEXT NOT NULL,
    project_id TEXT,
    result     TEXT NOT NULL
);
CREATE INDEX plugin_audit_at ON plugin_audit(at);
CREATE INDEX plugin_audit_plugin ON plugin_audit(plugin_id, at);

-- Reads through plugins, counted per day (YYYY-MM-DD, UTC).
CREATE TABLE plugin_audit_reads (
    day        TEXT NOT NULL,
    plugin_id  TEXT NOT NULL,
    actor      TEXT NOT NULL,
    project_id TEXT NOT NULL,
    count      BIGINT NOT NULL,
    PRIMARY KEY (day, plugin_id, actor, project_id)
);

-- Long-lived plugins. Their own tables are `p_<plugin>__<name>`,
-- made by the plugin service from their manifests: these remember which,
-- as declared, and which of a plugin's SQL migrations ran.
CREATE TABLE plugin_tables (
    plugin TEXT NOT NULL,
    name   TEXT NOT NULL,
    spec   TEXT NOT NULL,
    PRIMARY KEY (plugin, name)
);

CREATE TABLE plugin_migrations (
    plugin     TEXT NOT NULL,
    name       TEXT NOT NULL,
    applied_at BIGINT NOT NULL,
    PRIMARY KEY (plugin, name)
);

-- What a plugin is to be told, when: an event (`event`) or its timer
-- (`timer`, one per name, again by `schedule` when it repeats). Kept until
-- the plugin took it, retried after a failure.
CREATE TABLE plugin_deliveries (
    id         TEXT PRIMARY KEY,
    plugin     TEXT NOT NULL,
    kind       TEXT NOT NULL,
    name       TEXT NOT NULL,
    payload    TEXT NOT NULL,
    due_at     BIGINT NOT NULL,
    schedule   TEXT,
    attempts   BIGINT NOT NULL DEFAULT 0,
    last_error TEXT
);
CREATE INDEX plugin_deliveries_due ON plugin_deliveries (due_at);
CREATE UNIQUE INDEX plugin_deliveries_timer ON plugin_deliveries (plugin, name) WHERE kind = 'timer';

-- People who let a plugin act as them with no one looking, and in what
-- parts of the API (JSON list of scopes).
CREATE TABLE plugin_delegations (
    plugin     TEXT NOT NULL,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    scopes     TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (plugin, user_id)
);

-- A step a plugin started (`steps.start`) while it runs: the agent its end
-- waits for. Its end goes to the plugin like an event.
CREATE TABLE plugin_steps (
    id          TEXT PRIMARY KEY,
    plugin      TEXT NOT NULL,
    project_id  TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    person      TEXT NOT NULL,
    session_id  TEXT,
    started_at  BIGINT NOT NULL
);
CREATE INDEX plugin_steps_session ON plugin_steps(session_id);

-- Plugin collections: git repositories of plugins that Stithy keeps
-- in step with their remote. Each is the folder of a project nobody sees as
-- one (`project_id`), for its worktrees and sessions. Who it is for: one
-- person (`owner_id`), else everyone, a group or one project's members.
-- The deploy key is its public half; the secret one is a file beside the
-- repository.
CREATE TABLE plugin_collections (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL,
    project_id       TEXT NOT NULL UNIQUE REFERENCES projects(id) ON DELETE CASCADE,
    remote           TEXT,
    owner_id         TEXT REFERENCES users(id) ON DELETE CASCADE,
    group_id         TEXT REFERENCES user_groups(id) ON DELETE CASCADE,
    scope_project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    created_by       TEXT REFERENCES users(id) ON DELETE SET NULL,
    deploy_key       TEXT NOT NULL,
    writable         BIGINT NOT NULL DEFAULT 1,
    created_at       BIGINT NOT NULL
);

-- Who develops which plugin of a collection right now: they see
-- its working copy in their worktree instead of the installed version.
-- `token` names the working copy's view files, served without a session.
CREATE TABLE plugin_dev (
    user_id       TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    plugin_id     TEXT NOT NULL,
    collection_id TEXT NOT NULL REFERENCES plugin_collections(id) ON DELETE CASCADE,
    worktree_id   TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
    token         TEXT NOT NULL UNIQUE,
    created_at    BIGINT NOT NULL,
    PRIMARY KEY (user_id, plugin_id)
);

-- A working copy installed for everyone to try a plugin only the server can
-- run: installed again whenever its worktree changes, until
-- whoever tried it stops. `problem`: why the last install failed.
CREATE TABLE plugin_trials (
    plugin_id     TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    collection_id TEXT NOT NULL REFERENCES plugin_collections(id) ON DELETE CASCADE,
    worktree_id   TEXT NOT NULL REFERENCES worktrees(id) ON DELETE CASCADE,
    problem       TEXT,
    created_at    BIGINT NOT NULL
);

-- Runners and agents ---------------------------------------------------------

-- People's runners: `stithyd runner connect` on a machine of
-- theirs, paired with a one-time code, known by its Ed25519 key. A person's
-- agents run on their default runner unless they pick another.
CREATE TABLE runners (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    -- The runner's Ed25519 public key, base64.
    public_key   TEXT NOT NULL UNIQUE,
    is_default   BIGINT NOT NULL DEFAULT 0,
    created_at   BIGINT NOT NULL,
    last_seen_at BIGINT
);
CREATE INDEX runners_user ON runners(user_id);

-- One-time codes that pair a runner with its person, by their SHA-256.
CREATE TABLE runner_codes (
    code_hash  TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at BIGINT NOT NULL
);

-- What a chat said: an agent Stithy talks to over the Agent Client
-- Protocol leaves no transcript file to read, so Stithy keeps its
-- conversation, one chat item (JSON) per row, in order.
CREATE TABLE session_items (
    session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
    seq        BIGINT NOT NULL,
    item       TEXT NOT NULL,
    PRIMARY KEY (session_id, seq)
);

-- What an agent that speaks the Agent Client Protocol said it offers:
-- its modes and models, from its answer to `session/new`. Kept per harness,
-- so the pickers offer them before its next session starts.
CREATE TABLE harness_learned (
    harness    TEXT PRIMARY KEY,
    learned    TEXT NOT NULL,
    updated_at BIGINT NOT NULL
);

-- Agents that speak the Agent Client Protocol, added by an admin in
-- Settings → Agents: each is a harness, `acp-<slug>`. The
-- environment is sealed with the server's key: it often holds an API key.
CREATE TABLE acp_agents (
    slug       TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    command    TEXT NOT NULL,
    args       TEXT NOT NULL,
    env_names  TEXT NOT NULL,
    env_sealed TEXT,
    files      TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
