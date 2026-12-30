#!/usr/bin/env bash
# Builds the app for scripts/live-check.sh and for the pictures of its screens.
#
#   scripts/app-for-checks.sh [arguments of swift build]     SWIFT=<another swift>
#
# `swift build` alone marks the app as made for the oldest macOS it runs on, and
# macOS then gives it the look and the layout of that time. The app that users
# get is marked with the SDK it was built with. So is this one.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../macos"
oldest="$(sed -n 's/^ *\.macOS(\.v\([0-9]*\)).*/\1.0/p' Package.swift)"
sdk="$(xcrun --sdk macosx --show-sdk-version)"
[ -n "$oldest" ] && [ -n "$sdk" ] || { echo "app-for-checks: no macOS version in Package.swift, or no SDK" >&2; exit 1; }
exec "${SWIFT:-swift}" build --product MARVIN "$@" \
  -Xlinker -platform_version -Xlinker macos -Xlinker "$oldest" -Xlinker "$sdk"
