{ pkgs, config, ... }:

{
  # CI's binary cache: what a GitHub run built (the checks, the packages) comes from there.
  cachix.pull = [ "topp-tech" ];

  # Dev instance state lives inside .devenv so it never touches a real install.
  env = {
    STITHY_DATA_DIR = "${config.devenv.state}/stithy";
    # The dev runner's agents run on a tmux socket of their own.
    STITHY_RUNNER_TMUX_SOCKET = "stithy-dev";
    STITHY_LISTEN = "127.0.0.1:7420";
    DATABASE_URL = "sqlite://${config.devenv.state}/stithy/stithy.db?mode=rwc";
    RUST_LOG = "stithyd=debug,tower_http=info";
    # Browsers for `pnpm -C web e2e`; @playwright/test is pinned to this playwright-driver version.
    PLAYWRIGHT_BROWSERS_PATH = "${pkgs.playwright-driver.browsers.override {
      withFirefox = false;
      withWebkit = false;
    }}";
    PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = "true";
    PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD = "1";
  };

  packages =
    with pkgs;
    [
      tmux
      git
      sqlx-cli
      cargo-nextest
      cargo-watch
      nfpm
      just
      # The website's recordings (web/media): Playwright's WebM to MP4.
      ffmpeg-headless
      # A project's .envrc, which the daemon loads for its agents.
      direnv
      # The docs' diagrams (gen-diagrams): D2, and Python for those drawn by hand.
      d2
      python3
      # CI's runs and their logs (`gh run view --log-failed`), pull requests.
      gh
    ]
    # The agents' sandbox: the dev daemon (`devenv up`) finds it on its own PATH,
    # which doesn't have the system's.
    ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ pkgs.bubblewrap ];

  languages.rust = {
    enable = true;
    channel = "stable";
    components = [
      "rustc"
      "cargo"
      "clippy"
      "rustfmt"
      "rust-analyzer"
      "rust-src"
    ];
    targets = [
      "x86_64-unknown-linux-musl"
      "wasm32-wasip2"
    ];
  };

  languages.javascript = {
    enable = true;
    package = pkgs.nodejs_22;
    pnpm = {
      enable = true;
      install.enable = true;
    };
    directory = "web";
  };

  # Optional: `devenv up` also starts Postgres for running the daemon on it.
  services.postgres = {
    enable = false;
    initialDatabases = [ { name = "stithy"; } ];
  };

  # Rewrites web/src/gen, the API's TypeScript types, from the Rust types.
  scripts.gen-api-types.exec = ''
    STITHY_WRITE_BINDINGS=1 cargo test -q -p stithyd -- bindings plugin_templates_agents_md
  '';

  # Draws the docs' diagrams again: docs/diagrams/*.d2 into an SVG each, with a
  # light and a dark version (the reader's color scheme picks one).
  scripts.gen-diagrams.exec = ''
    set -eu
    cd "$DEVENV_ROOT/docs/diagrams"
    python3 hand.py
    for f in *.d2; do
      [ "$f" = theme.d2 ] && continue
      d2 --dark-theme 200 "$f" "''${f%.d2}.svg"
    done
  '';

  # Rewrites THIRD-PARTY-LICENSES (packaging/licenses/generate.sh), with the
  # flake's nixpkgs as CI does, so both write the same file.
  scripts.gen-third-party.exec = ''
    cd "$DEVENV_ROOT"
    nix shell --inputs-from . nixpkgs#cargo-about nixpkgs#pnpm nixpkgs#nodejs -c packaging/licenses/generate.sh
  '';

  # `check [names...]`: builds flake checks (default `tests`; `all` for every one) through
  # the nix daemon, so a machine with remote builders runs them there instead of here.
  scripts.check.exec = ''
    set -eu
    cd "$DEVENV_ROOT"
    [ $# -eq 0 ] && set -- tests
    # What CI already built comes from its cache (Cachix topp-tech) instead of being compiled again.
    cache="--option extra-substituters https://topp-tech.cachix.org --option extra-trusted-public-keys topp-tech.cachix.org-1:aR8jyaX3uxN/g9pNAFeoMBJUtoAtaGEh2kfHFk043j8="
    if [ "$1" = all ]; then exec nix flake check -L $cache; fi
    system=$(nix config show system)
    exec nix build --no-link -L $cache $(printf ".#checks.$system.%s " "$@")
  '';

  # `test-postgres [cargo test args]`: runs the store and daemon tests on a throwaway
  # Postgres (TCP port 55432, data under .devenv/state). Each test gets its own database.
  scripts.test-postgres.exec = ''
    set -eu
    pg=${pkgs.postgresql_17}/bin
    dir="$DEVENV_STATE/postgres-test"
    rm -rf "$dir"
    $pg/initdb -D "$dir" -U postgres --auth=trust >/dev/null
    $pg/pg_ctl -D "$dir" -l "$dir/log" -w \
      -o "-p 55432 -k ''' -c listen_addresses=127.0.0.1 -c max_connections=300" start >/dev/null
    trap '$pg/pg_ctl -D "$dir" -m immediate stop >/dev/null' EXIT
    STITHY_TEST_DATABASE_URL=postgres://postgres@127.0.0.1:55432/postgres \
      cargo test -p stithy-store -p stithyd "$@"
  '';

  processes = {
    daemon.exec = "mkdir -p $STITHY_DATA_DIR && cargo watch -w crates -x 'run -p stithyd -- serve --dev'";
    # Where the dev instance's agents run, as you: a runner paired with the
    # code in pairing-code (reset.sh writes it), trying again until it is.
    runner.exec = ''
      dir=${config.devenv.state}/stithy-runner
      mkdir -p "$dir"
      printf 'data_dir = "%s/data"\n' "$dir" > "$dir/runner.toml"
      cargo watch -w crates -s "while ! cargo run -q -p stithyd -- runner connect http://127.0.0.1:7420 --name 'Dev runner' --code-file $dir/pairing-code --settings $dir/runner.toml; do sleep 3; done"
    '';
    web.exec = "pnpm -C web dev";
  };

  git-hooks.hooks = {
    # No secrets in commits (.gitleaks.toml says what only looks like one).
    gitleaks.enable = true;
    rustfmt.enable = true;
    clippy = {
      enable = true;
      settings.denyWarnings = true;
    };
    nixfmt.enable = true;
    # The web code: Oxlint with the anti-slop rules (web/tools/oxlint/anti-slop).
    oxlint = {
      enable = true;
      name = "oxlint";
      entry = "sh -c 'cd web && node_modules/.bin/oxlint .'";
      files = "\\.(ts|tsx|mjs|js)$";
      pass_filenames = false;
    };
  };

  enterShell = ''
    mkdir -p "$STITHY_DATA_DIR"
  '';

  enterTest = ''
    cargo nextest run --workspace
    pnpm -C web build
  '';
}
