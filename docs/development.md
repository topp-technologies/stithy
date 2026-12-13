# Developing Stithy

Stithy is developed with [Nix](https://nixos.org) and
[devenv](https://devenv.sh), on any Linux or macOS. devenv brings everything
else at the versions the project uses:

- Rust, with the WebAssembly target the plugins are built for,
- Node and pnpm,
- tmux, bubblewrap, sqlx and cargo-nextest,
- PostgreSQL for its tests, and the browsers for the browser tests.

Nothing is installed outside the project but Nix and devenv.

Before changing the code, read [AGENTS.md](../AGENTS.md): the layout of the
repository, and the rules that are easy to miss. How to contribute (and sign
off commits) is in [CONTRIBUTING.md](../CONTRIBUTING.md).

## Nix and devenv

**On NixOS**, turn on flakes
(`nix.settings.experimental-features = [ "nix-command" "flakes" ];`) and add
`pkgs.devenv` to your packages.

**On another Linux or macOS**, install Nix, turn on flakes and install
devenv:

```sh
sh <(curl -L https://nixos.org/nix/install) --daemon
echo 'experimental-features = nix-command flakes' | sudo tee -a /etc/nix/nix.conf
sudo systemctl restart nix-daemon        # on macOS: open a new terminal instead
nix profile install nixpkgs#devenv
```

Then open a new shell, so that `nix` and `devenv` are on your PATH.

**On RHEL 9, Fedora, Rocky and Alma**, SELinux is enforcing, and the
installer's `--daemon` mode refuses to install. Install Nix for your own
account instead, without a daemon:

```sh
sh <(curl -L https://nixos.org/nix/install) --no-daemon
. ~/.nix-profile/etc/profile.d/nix.sh   # the installer adds this to ~/.bash_profile too
mkdir -p ~/.config/nix
echo 'experimental-features = nix-command flakes' >> ~/.config/nix/nix.conf
nix profile install nixpkgs#devenv
```

The [Determinate Systems installer](https://github.com/DeterminateSystems/nix-installer)
also works there, with a daemon.

## The development instance

```sh
devenv shell          # the project's tools, in this shell
echo 'a long password' | cargo run -p stithyd -- user add admin --admin
mkdir -p .devenv/state/stithy-runner
cargo run -q -p stithyd -- runner code --user admin > .devenv/state/stithy-runner/pairing-code
devenv up             # the daemon on :7420 (rebuilt on every change), its runner, and Vite on :5173
```

Open <http://localhost:5173> and sign in.

- The first `devenv shell` downloads the toolchains (about 7 GB in `/nix`)
  and takes a few minutes. After that it starts at once.
- The daemon keeps its state in `.devenv/state/stithy`.
- Its agents run on the development runner, as you. The runner pairs with
  the code in `.devenv/state/stithy-runner/pairing-code` the first time.
- Both use a tmux socket of their own (`stithy-dev`), so they don't touch
  another Stithy you run.
- `devenv up -d` runs them in the background. `devenv processes down` stops
  them, and their state stays.

The agents' [sandbox](sandbox.md) needs unprivileged user namespaces, which
most distributions allow. On Ubuntu 23.10 and later, AppArmor restricts
them ([Debian and Ubuntu](deploy.md#debian-and-ubuntu)).

## Checking a change

In the devenv shell:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace        # on SQLite
test-postgres                        # the store's and daemon's tests on PostgreSQL
pnpm -C web lint
check                                # the Nix check `tests`; `check clippy web-lint` names others, `check all` runs every one
```

**API types.** The web UI's types in `web/src/gen` are generated from the
Rust types with [ts-rs](https://github.com/Aleph-Alpha/ts-rs). After
changing a Rust type the web uses, write them again (the `bindings` test
fails until then):

```sh
gen-api-types
```

**Plugins.** The plugins that come with Stithy (`plugins/`) are a Cargo
workspace of their own, built for `wasm32-wasip2` when the daemon is built.
After changing one, or a plugin's view, build the catalog the daemon
installs them from: `cargo run -p stithy-catalog-tool`.

## Browser tests

The browser tests (Playwright, on a desktop and a phone viewport) start
their own daemon from `target/debug/stithyd` with a fake Claude Code. Build
first:

```sh
pnpm -C web build && cargo build -p stithyd && cargo run -p stithy-catalog-tool
pnpm -C web e2e                      # all of them, or name spec files
pnpm -C web e2e:team                 # what only a team sees, with a second person signed in
```

The browsers come from the devenv shell. Reports, screenshots and the
daemon's log land in `web/e2e-results/`.

## Building on a small machine

Building everything at once takes a lot of memory. With less than 16 GB,
pass `-j2` to cargo and run one build at a time.
