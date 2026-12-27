#!/usr/bin/env bash
# Build "MARVIN Rust": the Swift app with the MARVIN_RUST build setting and the
# Rust engine inside. It has no Node and no Next.js, and nothing is installed:
# the bundle stays in macos/build-rust/.
#
#   scripts/build-rust-app.sh
#
# MARVIN_BUILD_LOCK=<file> runs the two compilers one at a time under `lockf`.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MACOS="$REPO_ROOT/macos"
DERIVED="$MACOS/build-rust"
APP="$DERIVED/MARVIN Rust.app"
export PATH="$HOME/.cargo/bin:$PATH"

heavy() {
  if [ -n "${MARVIN_BUILD_LOCK:-}" ]; then
    lockf -k "$MARVIN_BUILD_LOCK" nice -n 19 "$@"
  else
    nice -n 19 "$@"
  fi
}

# The claude program: the pinned SDK's own, never an installed one. Checked
# first, so that a missing one fails before the compilers run.
fail() { echo "build-rust-app: $*" >&2; exit 1; }
sdk="$(sed -n 's/^pub const SDK_VERSION: &str = "\(.*\)";$/\1/p' "$REPO_ROOT/rust/claude-cli/src/lib.rs")"
[ -n "$sdk" ] || fail "no SDK_VERSION in rust/claude-cli/src/lib.rs"
arch="$(uname -m)"; [ "$arch" = x86_64 ] && arch=x64
name="claude-agent-sdk-darwin-$arch"
modules="$REPO_ROOT/node_modules" # the pnpm workspace is at the root
CLAUDE_PACKAGE="${MARVIN_CLAUDE_PACKAGE:-}"
if [ -z "$CLAUDE_PACKAGE" ]; then
  for dir in "$modules/.pnpm/@anthropic-ai+$name@$sdk/node_modules/@anthropic-ai/$name" \
             "$modules/@anthropic-ai/$name"; do
    if [ -x "$dir/claude" ]; then CLAUDE_PACKAGE="$dir"; break; fi
  done
fi
[ -n "$CLAUDE_PACKAGE" ] && [ -x "$CLAUDE_PACKAGE/claude" ] ||
  fail "the claude program of SDK $sdk is not there: run 'pnpm install', or set MARVIN_CLAUDE_PACKAGE to the $name package folder"
have="$(plutil -extract version raw -o - "$CLAUDE_PACKAGE/package.json" 2>/dev/null || true)"
[ "$have" = "$sdk" ] || fail "$CLAUDE_PACKAGE is version '$have', the engine needs $sdk"
# SDK 0.3.N ships Claude Code 2.1.N.
probe="$(mktemp -d -t marvin-rust-claude)"
says="$(HOME="$probe" "$CLAUDE_PACKAGE/claude" --version 2>/dev/null || true)"
rm -rf "$probe"
case "$says" in
  "2.1.${sdk##*.} "*) ;;
  *) fail "the claude program says '$says', expected 2.1.${sdk##*.}" ;;
esac

( cd "$REPO_ROOT/rust" && heavy cargo build --release -j 2 -p marvin-engine )
ENGINE="${CARGO_TARGET_DIR:-$REPO_ROOT/rust/target}/release/marvin-engine"

( cd "$MACOS" && xcodegen generate --quiet )
( cd "$MACOS" && heavy xcodebuild -project MARVIN.xcodeproj -scheme MARVIN \
    -configuration Release -derivedDataPath "$DERIVED" -jobs 2 -quiet \
    SWIFT_ACTIVE_COMPILATION_CONDITIONS='$(inherited) MARVIN_RUST' build )

rm -rf "$APP"
cp -R "$DERIVED/Build/Products/Release/MARVIN.app" "$APP"
PLIST="$APP/Contents/Info.plist"
mv "$APP/Contents/MacOS/MARVIN" "$APP/Contents/MacOS/MARVIN Rust"

version="$(plutil -extract CFBundleShortVersionString raw "$MACOS/MARVIN/Info.plist")+rust.$(git -C "$REPO_ROOT" rev-parse --short HEAD)"
set_key() { plutil -replace "$1" -string "$2" "$PLIST"; }
set_key CFBundleName "MARVIN Rust"
set_key CFBundleDisplayName "MARVIN Rust"
set_key CFBundleExecutable "MARVIN Rust"
set_key CFBundleIdentifier net.marvin.macos.rust
set_key CFBundleShortVersionString "$version"
set_key CFBundleVersion "$version"

RESOURCES="$APP/Contents/Resources"
icons="$(mktemp -d -t marvin-rust-icon)"
trap 'rm -rf "$icons"' EXIT
swift "$REPO_ROOT/scripts/rust-app-icon.swift" "$MACOS/MARVIN/Resources/AppIcon.icns" "$icons/AppIcon.iconset"
iconutil -c icns -o "$RESOURCES/AppIcon.icns" "$icons/AppIcon.iconset"
# The icon file, not a catalog entry of the same name, is what is shown.
plutil -remove CFBundleIconName "$PLIST" 2>/dev/null || true

# The engine, and what it looks for beside it (bundle-sidecar.sh ships the same).
cp "$ENGINE" "$RESOURCES/marvin-engine"
mkdir -p "$RESOURCES/scripts" "$RESOURCES/skills"
cp "$REPO_ROOT/scripts/build-knowledge-graph.py" "$RESOURCES/scripts/"
skills=$(sed -n 's/^for skill in \(.*\); do$/\1/p' "$REPO_ROOT/scripts/bundle-sidecar.sh")
for skill in $skills; do
  cp -R "$REPO_ROOT/.claude/skills/$skill" "$RESOURCES/skills/$skill"
done

strip -S "$APP/Contents/MacOS/MARVIN Rust" "$RESOURCES/marvin-engine"
# Signed on its own, and its size recorded: the app runs no other one.
cp "$CLAUDE_PACKAGE/claude" "$RESOURCES/claude"
codesign --force --sign - --preserve-metadata=entitlements "$RESOURCES/claude"
claude_bytes="$(stat -f %z "$RESOURCES/claude")"
set_key MarvinClaudeBytes "$claude_bytes"
codesign --force --deep --sign - "$APP"
[ "$(stat -f %z "$RESOURCES/claude")" = "$claude_bytes" ] || fail "signing the bundle changed the claude program"
echo "built $APP ($version)"
