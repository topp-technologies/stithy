# Code review and pull requests

Line comments on a task's changes, how they follow the code and become
threads, and the pull request at the end. How to write and send comments is
in [The task page](tasks.md#changes-and-line-comments).

## Comments follow the code

A review comment, yours or a reviewer agent's, remembers the lines it is
about. Whenever the worktree changes, Stithy looks for those lines again:

| When | The comment |
| --- | --- |
| Lines are added or removed above | Moves along |
| Its lines change or disappear | Is marked. A draft as **outdated** (it still shows its old code), a sent one as **changed since it was sent**, probably addressed |
| Its lines come back | Loses the mark |

Comments on removed lines (the old side of the diff) stay as they are.

A changed line is a hint, not an answer. A fix can be somewhere else, in a
test for example.

## Review threads

Each review comment is a thread, open until someone resolves it.

- **The builder answers.** After working on its comments, an agent replies
  on each: **Fixed** (with what it changed), **Won't fix** (with the reason)
  or **Question**. It can't resolve a thread.
- **Whoever asked resolves.** A reviewer agent resolves its own threads
  once the builder dealt with them, and answers questions on them. It can
  approve only when all its threads are resolved. Its comments can be marked
  as suggestions, which the builder may answer with **Won't fix**.
- **You can always step in.** You can reply to, resolve and reopen any
  thread. Only people resolve your own comments.

After the round limit, open threads stay open in your review. The builder
gets them with the next review that asks for changes.

## Pull requests

A task's pull request lives on a **forge connection** of the project
(Project settings → Connections): GitHub (also Enterprise Server), GitLab or
Bitbucket Data Center. A Bitbucket connection only links pull requests,
because Bitbucket has no issues to import.

### Setting it up

1. Connect the forge to the project ([Connections](connections.md)) with a
   token that may write pull requests.
2. Make sure your [runner](runners.md)'s account can `git push` to the
   repository's remote, with an SSH key or a credential helper. Try it in a
   terminal on a task. Stithy never asks for a password.
3. Use a workflow with the **Pull request** block (**New workflow**, tick
   it).

Accepted work is then committed, pushed and opened. The task page's **Pull
request** panel shows it, with the reviewers' comments.

### How it works

| Part | How |
| --- | --- |
| **Pushing** | On the runner of the task's person (the one of its latest session, else the project's owner), with that account's git credentials |
| **Opening** | Through the forge's API, or a workflow's own `command`, which runs as whoever wrote it |
| **Watching** | While the task is in a state with a "Pull request activity" trigger: every `pr_poll_secs` seconds (default 60), or at once with **Check now** |
| **Deciding** | You decide each thread in the **Pull request** panel |
| **Replying** | "Post the replies" answers the threads |

**Watching** in detail:

- Every comment, line comment and review is kept once. An approval, a
  thread already resolved, and anything said after a merge or close need
  nothing.
- Comments stay new until a trigger for `comments` takes them on. So those
  that arrive while the task is elsewhere come up when it is back.
- A thread reopened on the forge asks for a decision again.
- Commits someone else pushed are fetched, and the worktree is
  fast-forwarded.
- **Checks** are the newest commit's check runs (GitHub), pipeline
  (GitLab) or build statuses (Bitbucket). Any failure fails them, anything
  still running waits. Each outcome fires once per commit.
- GitHub says which line threads are resolved only over GraphQL. When that
  fails, its threads count as open.

For example, "Checks failed" with a **Send a prompt** of
`Fix the CI: {{input}}` hands the failures to the builder.

**The branch alone.** While the task is in a state with a "Branch activity"
trigger, Stithy also fetches the default branch from `origin` (at most every
two minutes per project). "behind" fires once for each new head of the
default branch, for example with **Send a prompt** of
`Rebase onto main: {{input}}`. Without an open pull request, the checks of
the branch's pushed head are read too.

**Deciding.** The **Pull request** panel shows the comments by thread, with
what was said so far and where each stands: open, with the builder,
answered, resolved on the forge. The triage agent assesses each open
comment. You decide each thread once, at its newest open comment:

| Choice | What happens |
| --- | --- |
| **Change code** | The builder changes the code. The reply is posted once the change is pushed |
| **Only reply** | The reply is posted at once |
| **Skip** | Nothing is posted |

The agent's recommendation is preselected and marked "suggested".
`{{commit}}` in a reply becomes the pushed commit. A change without a reply
gets "Done in <commit>.". Stithy's own replies don't count as new comments.

### The Build ⇄ Review → Pull request workflow

Five columns: Backlog, Building, Review, Pull request (stages *Committing*,
*Check commits*, *Open* and *Comments*) and Done.

| In | When | Then |
| --- | --- | --- |
| Review · Your review | "Accept" | Move to Pull request |
| Pull request · Committing | Arrives from Review | Stop the reviewer, start a **committer** (see below) |
| Pull request · Committing | The committer finishes its turn | Go to Check commits |
| Pull request · Check commits | "Request changes" with feedback | Go back to Committing. The committer changes the commits not pushed yet |
| Pull request · Check commits | "Push" | Go to Open |
| Pull request · Open | Arrives from Check commits | Stop the committer, push, open the pull request (or keep the open one), post the replies. On failure, back to Check commits |
| Pull request · Open or Comments | New comments | Start a **triager**, which assesses the comments and changes nothing |
| Pull request · Open or Comments | The triager finishes its turn | Stop it, go to Comments |
| Pull request (any stage) | Merged | Move to Done |
| Pull request · Comments | "Change the code" | Move to Building. The builder gets the comments to change |
| Pull request · Comments | "Only reply" | Go to Open, which posts the replies |

After Building and Review, "Push" pushes the new commits and posts the
replies.

**The committer** starts fresh each time and works in Auto mode. It commits
the way the project does (from `git log`, contributing guidelines, or a
commit skill), with separate commits for separate changes. It never pushes
or changes pushed commits. To commit without an agent, replace it with a
"Commit everything" step.

**The builder** keeps its session while the pull request waits for
reviewers, so it changes the code knowing what it built. Done stops it.

**Commits.** The task page lists the commits on the task's branch, with
which are pushed, and each one's message, files and diff. In Check commits,
it also says what isn't committed yet, since pushing needs everything
committed.
