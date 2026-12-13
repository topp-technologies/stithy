# Contributing to Stithy

Bug reports, ideas and pull requests are welcome. This page says how to send
them and what to expect.

## Questions, bugs and ideas

Questions, and ideas you'd like to talk through first, go to
[Discussions](https://github.com/topp-technologies/stithy/discussions).
For a bug, or a feature you can describe, open an issue.

- **A bug**: what you did, what happened and what you expected. Add your
  Stithy version (Settings → System), whether several people sign in, and
  the agent involved (Claude Code, pi, Oh My Pi, Copilot CLI, another ACP
  agent).
- **A feature**: the problem you have, before the solution you have in mind.

Security problems: please don't open a public issue. Use GitHub's "Report a
vulnerability" on the repository's Security tab.

## Before you write code

For anything larger than a small fix, open an issue first and say what you
plan. It is easier to settle before it is written.
[docs/features.md](docs/features.md) lists what Stithy has.

Two rules follow for code:

- What is about other people (members, assignees, sharing) shows only once
  a second person signs in (`useMultiUser()` in the web UI, `multi_user` in
  `/api/system`). On a server of one it stays out of the way.
- A schema change is a new numbered file in **both**
  `crates/store/migrations/sqlite` and `crates/store/migrations/postgres`.

## Working on it

[Developing Stithy](docs/development.md) has the setup (Nix and devenv) and the
commands. Before you open a pull request:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
pnpm -C web lint
pnpm -C web build && cargo build -p stithyd
pnpm -C web exec playwright test <spec>   # the browser specs your change touches
```

- A change in behaviour comes with a test: a Rust test next to the code, a
  browser test in `web/e2e` (they run on a desktop and a phone viewport) for
  what people see.
- After changing a Rust type the web uses, regenerate the API types
  (`gen-api-types`).
- The web UI has to work on a phone.
- Docs change with the code: `docs/features.md` when a feature appears,
  moves or goes, and the page that describes it.
- One topic per pull request. The commit message says what changes for the
  person using Stithy, then why.

## Signing off your commits

Every commit in a pull request carries a sign-off line, which `git commit -s`
adds:

```
Signed-off-by: Your Name <you@example.com>
```

With it you certify the [Developer Certificate of Origin](https://developercertificate.org/):
that you wrote the change, or otherwise have the right to submit it under
Stithy's license. You keep your copyright, and there is nothing else to
sign. A CI check (`sign-off`) tells you when a commit lacks the line.
`git rebase --signoff main` adds it to every commit of your branch.

## Licenses

Stithy is under the [Apache License 2.0](LICENSE), except what plugins are
built from: the SDK for plugins under MIT or Apache 2.0, the plugin template
and the example plugins under MIT No Attribution ([NOTICE](NOTICE) lists
the files). A contribution is under the license of the files it changes.
