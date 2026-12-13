# Working on Stithy (for coding agents and new contributors)

Stithy is a web control plane for coding agents. `README.md` says what it
does, `docs/development.md` how to set up the project; this page says what
to know before changing it.

## Layout

| Path | What |
| --- | --- |
| `crates/core` | Types shared by everything: tasks, workflows, imports, the `Importer` trait. Types the web uses derive `ts_rs::TS` |
| `crates/store` | The database (sqlx): SQLite and Postgres, one migration chain each |
| `crates/term-tmux`, `crates/git` | tmux, git |
| `crates/stithyd` | The daemon: `services/` (logic), `http/routes/` (the API), `runner/` (where agents run: the server's account, or a person's runner that connects over a WebSocket) |
| `crates/plugin-host` | Runs WebAssembly plugins (wasmtime): limits, deadlines, failures; `wit/` is the plugins' interface (`stithy:plugin`) |
| `crates/plugin-dist` | Builds `plugins/` for `wasm32-wasip2` and embeds the components (`STITHY_PLUGINS_DIST` hands in a finished build, as Nix does), for the catalog tool and the tests |
| `crates/catalog-tool` | `stithy-catalog`: packs Stithy's plugins (with the web UI's built views) into a catalog, `target/catalog`, where a daemon in `target/<profile>` finds it; the daemon embeds no plugins |
| `plugins/` | The WebAssembly plugins, a Cargo workspace of its own, built for `wasm32-wasip2`: the ones that come with Stithy (the harnesses Claude Code, pi, Oh My Pi and the demo: `harness-adapters` is what Stithy knows of them, `harness-sdk` makes a plugin of one; the trackers Jira Cloud, GitHub, GitLab: `trackers` and `tracker-sdk`; the company trackers Jira Server and Data Center, Bitbucket Data Center: `company-trackers`) and the host's test fixtures (`fixtures/`) |
| `web/` | The web UI: React, TanStack Router and Query, Tailwind. `src/gen` is generated; `src/team/` has the pages about other people. `e2e/` are the browser tests (`e2e/team/`: on a server where several people sign in) |
| `examples/plugins/` | Example plugins built with the public docs and SDK only (`task-map` and `pulse`, board views); a browser test installs each |
| `plugin-template/` | What a new plugin collection starts with (Stithy embeds it; also a template repository): its `AGENTS.md` is generated from the guide for agents |
| `docs/` | User docs (they become the website's docs), `features.md` (everything Stithy has), `architecture.md` (how it's built; its pictures are `diagrams/hand.py` and `diagrams/*.d2`, drawn by `gen-diagrams`) |
| `site/` | The website (Astro + Starlight, on GitHub Pages by `.github/workflows/pages.yml`): the home page and `docs/` as `/docs` (`site/pages.mjs` lists the pages). Its pictures are made by `web/media` (`pnpm -C web media`) |
| `nix/`, `packaging/` | Packages, NixOS modules, VM tests, RPM and tarball |

## One Stithy, with or without a team

Read [docs/features.md](docs/features.md) before adding a feature. Stithy
is one program under the Apache License 2.0; there are no editions.

- What is about other people (members, assignees, sharing, budgets per
  person, people's own plugins) shows only where more than one person signs
  in (`multi_user` in `/api/system`, `useMultiUser()` in
  `web/src/system.ts`; a plugin's view with `several_people = true`).
  Settings → Users is there for admins anyway, to add the first teammate.
- Nothing about other people shows on a server where one person signs in.

## Rules that are easy to miss

- **Schema changes**: a new numbered file with the same name in both
  `crates/store/migrations/sqlite` and `crates/store/migrations/postgres`
  (numbered after the newest file there). Never edit a migration that was released. A test keeps
  the two chains to the same tables, columns and indexes.
- **API types**: after changing a Rust type the web uses, regenerate
  `web/src/gen` (`gen-api-types`, i.e. `STITHY_WRITE_BINDINGS=1 cargo test
  -p stithyd -- bindings plugin_templates_agents_md`, which also writes the plugin SDK's `api.d.ts`
  and `plugin-template/AGENTS.md`, the guide for agents from `docs/writing-plugins.md` and
  the views part of `docs/plugins.md`) and remove generated files that are no longer
  produced. Changing either page needs it too.
- **Web code has no formatter.** Don't run prettier: it rewrites whole
  files. Keep the surrounding style (long lines are normal). `pnpm -C web
  lint` (oxlint with strict rules, then `tsc`) must pass: a blank line before a statement that follows a different kind
  of statement, no `unknown` parameters, no conditional empty-object
  spreads.
- **Rust**: `cargo fmt`, and clippy without warnings.
- **Licenses**: Stithy is Apache 2.0; what plugins are built from is
  freer (`NOTICE` lists it): the files under `plugin_sdk/`, `plugin.wit`
  and the SDK crates are `MIT OR Apache-2.0` and start with an SPDX line,
  `plugin-template/` and `examples/plugins/` are MIT-0. A new file of the SDK
  gets the SPDX line too.
- **Dependencies**: a new or updated one must pass `cargo deny check`
  (`deny.toml`: licenses, advisories, sources), and `THIRD-PARTY-LICENSES`,
  which the packages ship, is written again with `gen-third-party` (CI
  fails while it is stale).
- **Plugins** (`plugins/`) are their own workspace, built for
  `wasm32-wasip2` (devenv has the target) by `crates/plugin-dist/build.rs`
  into `target/plugins`. Lint and format them there: `cd plugins && cargo
  clippy --target wasm32-wasip2 --target-dir ../target/plugins -- -D warnings`
  and `cargo fmt`; their tests run natively (the `plugin-tests` check).
  `unsafe` is denied (not forbidden) in `plugins/` and
  `crates/plugin-host`, and allowed only on the modules wasmtime's and
  wit-bindgen's generated bindings live in.
- **The web UI works on a phone.** Browser tests run on a desktop and a
  phone viewport; a change people see gets a spec in `web/e2e` (what only
  a team sees: `web/e2e/team`, run against a daemon of its own where a
  second person signs in, `playwright.team.config.ts`).
- **Docs change with the code**: `docs/features.md` when a feature appears,
  moves or goes, and the page that describes it. A change people notice
  gets a line under `[Unreleased]` in `CHANGELOG.md`, in the same commit. Texts in the UI and in
  server messages that say where something is ("Settings → Agents →
  Models") have to match the UI.
- **tmux**: the daemon uses its own tmux socket. When working inside a tmux
  session yourself, never run a bare `tmux kill-server`; use `tmux -S
  <socket>` or `-L <name>` for anything you start.
- **The architecture page** (`docs/architecture.md`) describes how the
  parts work together: when that changes, change the page, and its
  diagrams (`docs/diagrams/hand.py` or `*.d2`, then `gen-diagrams`).
- **The website's pictures** come from the real app (`web/media/README.md`).
  When a change alters what one shows, make them again with `pnpm -C web
  media` and commit them with it.

## Checking a change

In the devenv shell (`devenv shell`):

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace        # SQLite
cargo test --manifest-path plugins/Cargo.toml --target-dir target/plugins-native   # the plugins' own tests
test-postgres                        # the store and daemon tests on Postgres
pnpm -C web lint
cargo deny check                     # dependencies (deny.toml); in plugins/: --config ../deny.toml
check                                # the nix check `tests`; `check all` for every one
```

The nix checks are `clippy`, `tests`, `plugin-tests`, `web-lint`, `stithyd`,
`nixos`, `nixos-postgres`, `nixos-runner` (two machines: a person's runner; `check <names>`). Nix
flakes see only files git knows: `git add` new files first.

Browser tests start their own daemon from `target/debug`, and build
`target/catalog` from the built web UI first (`cargo run -p
stithy-catalog-tool`).
A development daemon needs it too: run the tool after changing a plugin
or a plugin's view. So build first:

```sh
pnpm -C web build && cargo build -p stithyd && pnpm -C web exec playwright test <spec>
pnpm -C web e2e:team <spec>          # a team's specs (web/e2e/team)
```

After a run the
daemon's log is `web/e2e-results/stithyd.log`, screenshots are in
`web/e2e-results/screenshots`.

Building everything at once takes a lot of memory: on a small machine pass
`-j2` to cargo and run one build at a time.

## Commits

One topic per commit. The subject says what changes for the person using
Stithy; the body says why, and what was checked if that isn't obvious.
