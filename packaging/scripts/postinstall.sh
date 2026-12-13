#!/bin/sh
# After installing the RPM ($1: 1 on install, 2 on upgrade) or the Debian
# package ($1: configure, $2: the version before, empty on install).
if command -v systemd-sysusers >/dev/null 2>&1; then
  systemd-sysusers /usr/lib/sysusers.d/stithy.conf || true
fi
if ! id stithy >/dev/null 2>&1; then
  useradd --system --user-group --home-dir /var/lib/stithy --shell /bin/bash --comment "Stithy daemon" stithy
fi
if ! id stithy-runner >/dev/null 2>&1; then
  useradd --system --user-group --home-dir /var/lib/stithy-runner --shell /bin/bash --comment "Stithy runner" stithy-runner
fi
chown stithy:stithy /var/lib/stithy
chgrp stithy /etc/stithy/config.toml
if command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload 2>/dev/null || true
  if [ "$1" -gt 1 ] 2>/dev/null || { [ "$1" = configure ] && [ -n "${2:-}" ]; }; then
    systemctl try-restart stithy.service stithy-runner.service 2>/dev/null || true
  fi
fi
