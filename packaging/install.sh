#!/bin/sh
# Installs Stithy as a system service on any systemd distribution (the binary
# is static). The packages (RPM, Debian, Arch) do the same; this is for the
# rest, and for a build of your own.
#
#   curl -fsSL https://raw.githubusercontent.com/topp-technologies/stithy/main/packaging/install.sh | sudo sh
#   sudo sh install.sh --binary ./stithyd          # install a local build
#   sudo sh install.sh --version 0.1.0             # pin a release
set -eu

REPO="topp-technologies/stithy"
VERSION="latest"
BINARY=""

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) BINARY="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
done

[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
missing=""
for tool in tmux git bwrap systemd-sysusers; do
  command -v "$tool" >/dev/null || missing="$missing $tool"
done
if [ -n "$missing" ]; then
  echo "missing:$missing. Install tmux, git and bubblewrap with the distribution's package manager" >&2
  echo "(apt install / dnf install / pacman -S tmux git bubblewrap); systemd-sysusers comes with systemd." >&2
  exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

if [ -z "$BINARY" ]; then
  case "$(uname -m)" in
    x86_64) arch=x86_64 ;;
    aarch64) arch=aarch64 ;;
    *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
  esac
  if [ "$VERSION" = latest ]; then
    url="https://github.com/$REPO/releases/latest/download/stithyd-$arch-linux.tar.gz"
  else
    url="https://github.com/$REPO/releases/download/v$VERSION/stithyd-$arch-linux.tar.gz"
  fi
  echo "downloading $url"
  curl -fsSL "$url" -o "$tmp/stithyd.tar.gz"
  tar -xzf "$tmp/stithyd.tar.gz" -C "$tmp"
  BINARY="$tmp/stithyd"
  base="$tmp"
else
  base="$(cd "$(dirname "$0")" && pwd)"
fi

install -Dm0755 "$BINARY" /usr/bin/stithyd
# The local copy of the catalog, beside the binary: a new server installs the default set from it.
if [ -d "$(dirname "$BINARY")/catalog" ]; then
  rm -rf /usr/share/stithy/catalog
  mkdir -p /usr/share/stithy
  cp -r "$(dirname "$BINARY")/catalog" /usr/share/stithy/catalog
fi

fetch_asset() { # path-in-repo destination
  if [ -f "$base/$1" ]; then cp "$base/$1" "$2"
  elif [ -f "$base/../$1" ]; then cp "$base/../$1" "$2"
  else curl -fsSL "https://raw.githubusercontent.com/$REPO/main/$1" -o "$2"; fi
}

fetch_asset packaging/systemd/stithy.service /usr/lib/systemd/system/stithy.service
fetch_asset packaging/systemd/stithy-runner.service /usr/lib/systemd/system/stithy-runner.service
install -d /usr/lib/systemd/user
fetch_asset packaging/systemd/user/stithy-runner.service /usr/lib/systemd/user/stithy-runner.service
fetch_asset packaging/sysusers.conf /usr/lib/sysusers.d/stithy.conf
if [ ! -f /etc/stithy/config.toml ]; then
  install -d -m0755 /etc/stithy
  fetch_asset packaging/config.toml /etc/stithy/config.toml
fi

systemd-sysusers /usr/lib/sysusers.d/stithy.conf
chgrp stithy /etc/stithy/config.toml && chmod 0640 /etc/stithy/config.toml
install -d -o stithy -g stithy -m0750 /var/lib/stithy
# Not where systemd doesn't run (a container): the service is there for when it does.
systemctl daemon-reload 2>/dev/null || true

cat <<MSG
Stithy installed. Next steps:
  1. Edit /etc/stithy/config.toml (public_url, allowed_project_roots).
  2. Create an admin:  echo 'a long password' | sudo -u stithy stithyd user add admin --admin --config /etc/stithy/config.toml
  3. Start it:         systemctl enable --now stithy
  4. Agents run on runners. For one on this server, as stithy-runner, for admin:
       sudo -u stithy stithyd runner code --config /etc/stithy/config.toml --user admin | tee /etc/stithy/runner.code
       systemctl enable --now stithy-runner
     then sign the agents in as stithy-runner (sudo -u stithy-runner -i claude).
  5. Put a TLS reverse proxy in front of 127.0.0.1:7420 (see docs/deploy.md).
MSG
