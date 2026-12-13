#!/bin/sh
# Only on uninstall, not on upgrade: the RPM passes 0, the Debian package "remove".
if [ "$1" = "0" ] || [ "$1" = remove ]; then
  systemctl disable --now stithy.service stithy-runner.service 2>/dev/null || true
fi
