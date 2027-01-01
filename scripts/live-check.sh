#!/usr/bin/env bash
# Calls a real engine with the app's own services, without a window.
#
#   scripts/live-check.sh
#
# Builds the engine and the stand-in for claude (rust/) and the app (macos/),
# then lets the app check itself against that engine: a new temporary folder, a
# free port, invented data, no login, no network. The app starts and ends the
# engine. The folder stays, with the engine's log and its data; macOS clears it.
# See macos/MARVIN/LiveCheck.swift and docs/development/testing.md.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
jobs="${LIVE_CHECK_JOBS:-6}"
(cd "$repo/rust" && cargo build --locked -j "$jobs" --bin marvin-engine --bin fake-claude)
"$repo/scripts/app-for-checks.sh" -j "$jobs"

folder="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/marvin-live-check.XXXXXX")" && pwd -P)"
mkdir -p "$folder"/{home,data,work,log}
port="$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
echo "live check in $folder on port $port"

# The last word: scroll bars that take room, as with a mouse. Some faults of the
# layout exist only then.
exec env -i PATH="$PATH" TMPDIR="$folder" USER="${USER:-}" \
  HOME="$folder/home" CFFIXED_USER_HOME="$folder/home" \
  MARVIN_DATA_DIR="$folder/data" MARVIN_PORT="$port" MARVIN_LIVE_CHECK="$folder" \
  ${MARVIN_LIVE_PART:+MARVIN_LIVE_PART="$MARVIN_LIVE_PART"} ${MARVIN_LIVE_SECONDS:+MARVIN_LIVE_SECONDS="$MARVIN_LIVE_SECONDS"} \
  ${MARVIN_LIVE_WORLD:+MARVIN_LIVE_WORLD="$MARVIN_LIVE_WORLD"} \
  ${MARVIN_LIVE_PICTURES:+MARVIN_LIVE_PICTURES="$MARVIN_LIVE_PICTURES"} \
  MARVIN_LIVE_ENGINE="$repo/rust/target/debug/marvin-engine" \
  MARVIN_LIVE_CLAUDE="$repo/rust/target/debug/fake-claude" \
  "$repo/macos/.build/debug/MARVIN" -AppleShowScrollBars Always
