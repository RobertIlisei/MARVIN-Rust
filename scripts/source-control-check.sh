#!/usr/bin/env bash
# The Source Control pane in the real main window, outside of every screen,
# against a real engine and a repository made up for it, while plain git changes
# that repository from outside.
#
#   scripts/source-control-check.sh [folder for the pictures]
#     MARVIN_LIVE_WORLD=<project>  instead: what the pane costs in that large
#                               project, which has worktrees and is written in
#     MARVIN_LIVE_SECONDS=<n>   how long nothing happens there (600)
#
# See macos/MARVIN/LiveCheckSourceControl.swift.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ $# = 0 ] || { mkdir -p "$1"; export MARVIN_LIVE_PICTURES="$(cd "$1" && pwd)"; }
MARVIN_LIVE_PART=source-control exec "$repo/scripts/live-check.sh"
