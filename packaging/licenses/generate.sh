#!/bin/sh
# Writes THIRD-PARTY-LICENSES, which the packages ship beside LICENSE: the
# crates of the daemon and of the plugins, the npm packages of the web UI's
# bundle. Needs cargo, cargo-about, pnpm and node (devenv: gen-third-party;
# CI checks the file is current with the flake's nixpkgs).
set -eu
cd "$(dirname "$0")/../.."
about() { cargo-about generate --locked -c packaging/licenses/about.toml packaging/licenses/about.hbs "$@"; }
{
  echo "Stithy is built from the following third-party software, under these licenses."
  echo
  echo "================================================================================"
  echo "Rust crates of stithyd"
  about --workspace
  echo "================================================================================"
  echo "Rust crates of the plugins"
  about --manifest-path plugins/Cargo.toml --workspace
  echo "================================================================================"
  echo "npm packages of the web UI"
  pnpm -s -C web licenses list --prod --json | node packaging/licenses/npm.mjs
} > THIRD-PARTY-LICENSES
