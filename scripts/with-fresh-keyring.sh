#!/usr/bin/env bash
# Runs a command with an empty keychain of its own, on a message bus of its own.
# Linux runners have no unlocked keychain, and nothing that a test stores may end
# up in one that somebody uses.
#
# The runtime folder has to be its own too. The daemon finds a running one through
# it, not through the bus, and with `--replace` it would end the one of the person
# who is logged in.
#
#     scripts/with-fresh-keyring.sh node scripts/attack-release.mjs …
#
# Needs dbus-x11, gnome-keyring and systemd's busctl.
set -euo pipefail

own="$(mktemp -d "${RUNNER_TEMP:-/tmp}/lm-keyring.XXXXXXXX")"
trap 'rm -rf "$own"' EXIT
mkdir -m 700 "$own/data" "$own/run"
export XDG_DATA_HOME="$own/data" XDG_RUNTIME_DIR="$own/run"
unset GNOME_KEYRING_CONTROL DBUS_SESSION_BUS_ADDRESS

dbus-run-session -- bash -c '
  set -euo pipefail
  eval "$(printf "\n" | gnome-keyring-daemon --unlock --components=secrets)"
  # The daemon returns once it has forked, not once it answers.
  for _ in $(seq 1 40); do
    if busctl --user --no-pager list --acquired | grep -q org.freedesktop.secrets; then
      status=0
      "$@" || status=$?
      if [ -n "${GNOME_KEYRING_PID:-}" ]; then kill "$GNOME_KEYRING_PID" 2>/dev/null || true; fi
      exit "$status"
    fi
    sleep 0.25
  done
  echo "The keychain did not start." >&2
  exit 1
' _ "$@"
