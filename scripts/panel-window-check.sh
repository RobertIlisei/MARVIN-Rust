#!/usr/bin/env bash
# Opens the Project Backlog and Plans windows outside of every screen and checks
# their sizes: the minimum holds, nothing is cut off or covered at ten widths,
# clicks, the line between list and detail, and the edges answer the mouse, and
# full screen takes and gives back the size. The scroll bars are the ones that take
# room, whatever the setting of this Mac. The pointer's shape cannot be seen here.
#
#   scripts/panel-window-check.sh [folder for the pictures]
#
# Builds the app, then runs it with a home, a data folder and a port of its own
# and invented data. See macos/MARVIN/PanelWindowCheck.swift.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
"$repo/scripts/app-for-checks.sh" -j "${LIVE_CHECK_JOBS:-6}"

folder="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/marvin-panel-check.XXXXXX")" && pwd)"
mkdir -p "$folder"/{home,data} "${1:-$folder/pictures}"
port="$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
exec env -i PATH="$PATH" TMPDIR="$folder" USER="${USER:-}" \
  HOME="$folder/home" CFFIXED_USER_HOME="$folder/home" \
  MARVIN_DATA_DIR="$folder/data" MARVIN_PORT="$port" \
  MARVIN_PANEL_CHECK="$folder" MARVIN_PANEL_OUT="${1:-$folder/pictures}" \
  "$repo/macos/.build/debug/MARVIN" -AppleShowScrollBars Always
