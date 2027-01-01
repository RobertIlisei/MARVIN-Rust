#!/usr/bin/env bash
# Opens the editor outside of every screen and uses it as a person would: types,
# undoes, pastes, finds, switches files, scrolls, jumps to lines. Then it reads
# back the text, the places of lines and marks, and the pictures.
#
#   scripts/editor-check.sh [folder for the pictures]
#   MARVIN_EDITOR_PART=speed scripts/editor-check.sh
#
# With `speed` it builds for release and says how long files of 200, 5,000 and
# 50,000 lines and one line of 1 MB take to open, to type in and to scroll.
# Builds the app, then runs it with a home, a data folder and a port of its own
# and invented data. See macos/MARVIN/EditorCheck.swift.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
build=debug
[ "${MARVIN_EDITOR_PART:-}" = speed ] && build=release
"$repo/scripts/app-for-checks.sh" -c "$build" -j "${LIVE_CHECK_JOBS:-6}"
# The colours of the languages, which the app has in its bundle.
ln -sfn "$repo/macos/MARVIN/Resources/Queries" "$repo/macos/.build/$build/Queries"

folder="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/marvin-editor-check.XXXXXX")" && pwd)"
mkdir -p "$folder"/{home,data} "${1:-$folder/pictures}"
port="$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
exec env -i PATH="$PATH" TMPDIR="$folder" USER="${USER:-}" \
  HOME="$folder/home" CFFIXED_USER_HOME="$folder/home" \
  MARVIN_DATA_DIR="$folder/data" MARVIN_PORT="$port" \
  MARVIN_EDITOR_CHECK="$folder" MARVIN_EDITOR_OUT="${1:-$folder/pictures}" \
  ${MARVIN_EDITOR_PART:+MARVIN_EDITOR_PART="$MARVIN_EDITOR_PART"} ${MARVIN_EDITOR_FILE:+MARVIN_EDITOR_FILE="$MARVIN_EDITOR_FILE"} \
  "$repo/macos/.build/$build/MARVIN" -AppleShowScrollBars Always
