#!/usr/bin/env bash
# Build one of the apps with the Rust engine inside. Nothing is installed.
#
#   scripts/build-rust-app.sh            "MARVIN Rust", beside MARVIN: its own
#       name, id, icon, port and data folder. No Node. In macos/build-rust/.
#   scripts/build-rust-app.sh --replace  MARVIN itself with the Rust engine where
#       the Node one was: MARVIN's name, id, icon, port, data folder, logs and
#       settings. It carries the same pinned node as the normal bundle, for code
#       navigation, plugins and the programs of a turn. In macos/build-replace/.
#   scripts/build-rust-app.sh --release  the MARVIN that others may download: like
#       --replace, for Apple silicon, WITHOUT the claude program, which is
#       Anthropic's and may not be passed on. The app gets it from Anthropic's npm
#       package when the user says so (ADR-0023). Its version has no suffix. In
#       macos/build-release/. scripts/package-release.sh makes the zip.
#
# MARVIN_BUILD_LOCK=<file> runs the two compilers one at a time under `lockf`.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MACOS="$REPO_ROOT/macos"
release=""
case "${1:-}" in
  "") replace=""; condition=MARVIN_RUST; DERIVED="$MACOS/build-rust"; APP="$DERIVED/MARVIN Rust.app" ;;
  --replace) replace=1; condition=MARVIN_RUST_REPLACES; DERIVED="$MACOS/build-replace"; APP="$DERIVED/MARVIN.app" ;;
  --release) replace=1; release=1; condition=MARVIN_RUST_REPLACES; DERIVED="$MACOS/build-release"; APP="$DERIVED/MARVIN.app" ;;
  *) echo "usage: build-rust-app.sh [--replace | --release]" >&2; exit 2 ;;
esac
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
if [ -n "$release" ]; then
  # What the app will ask for comes from the package that was checked here.
  [ "$arch" = arm64 ] || fail "--release is built on Apple silicon"
  CLAUDE_PACKAGE="$REPO_ROOT/vendor/claude/package"
  { read -r package_name; read -r package_version; read -r package_sha; } < <("$REPO_ROOT/scripts/fetch-claude.sh" --package)
  [ "$(cat "$CLAUDE_PACKAGE/.fetched" 2>/dev/null || true)" = "${package_sha:-none}" ] && [ -s "$CLAUDE_PACKAGE/.bytes" ] ||
    fail "--release needs the package as it was downloaded: run scripts/fetch-claude.sh"
fi
if [ -z "$CLAUDE_PACKAGE" ]; then
  for dir in "$REPO_ROOT/vendor/claude/package" \
             "$modules/.pnpm/@anthropic-ai+$name@$sdk/node_modules/@anthropic-ai/$name" \
             "$modules/@anthropic-ai/$name"; do
    if [ -x "$dir/claude" ]; then CLAUDE_PACKAGE="$dir"; break; fi
  done
fi
[ -n "$CLAUDE_PACKAGE" ] && [ -x "$CLAUDE_PACKAGE/claude" ] ||
  fail "the claude program of SDK $sdk is not there: run scripts/fetch-claude.sh, or set MARVIN_CLAUDE_PACKAGE to the $name package folder"
have="$(plutil -extract version raw -o - "$CLAUDE_PACKAGE/package.json" 2>/dev/null || true)"
[ "$have" = "$sdk" ] || fail "$CLAUDE_PACKAGE is version '$have', the engine needs $sdk: run scripts/fetch-claude.sh"
# SDK 0.3.N ships Claude Code 2.1.N.
probe="$(mktemp -d -t marvin-rust-claude)"
says="$(HOME="$probe" "$CLAUDE_PACKAGE/claude" --version 2>/dev/null || true)"
rm -rf "$probe"
case "$says" in
  "2.1.${sdk##*.} "*) ;;
  *) fail "the claude program says '$says', expected 2.1.${sdk##*.}" ;;
esac

if [ -n "$release" ]; then
  # Anthropic's identifier and team, and the very program of this package.
  hash="$(codesign -dvvv "$CLAUDE_PACKAGE/claude" 2>&1 | sed -n 's/^CDHash=//p')"
  requirement="identifier \"com.anthropic.claude-code\" and anchor apple generic and certificate leaf[subject.OU] = Q6L2SF6YDW and cdhash H\"$hash\""
  codesign --verify --strict -R="$requirement" "$CLAUDE_PACKAGE/claude" ||
    fail "the claude program is not signed by Anthropic as the app will ask for"
fi

xcode_flags=()
if [ -n "$release" ]; then
  xcode_flags=(ARCHS=arm64 ONLY_ACTIVE_ARCH=NO)
  # No folder of this Mac in the program: the last mapping that fits is used.
  cargo_home="${CARGO_HOME:-$HOME/.cargo}"
  sep=$'\x1f'
  export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${sep}--remap-path-prefix=$cargo_home/registry/src=/crates${sep}--remap-path-prefix=$REPO_ROOT=/marvin"
  export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/home"
fi

if [ -n "$replace" ]; then
  node_arch="$(uname -m)"; [ "$node_arch" = x86_64 ] && node_arch=x64
  # One that was fetched without its licence text is fetched again.
  [ -z "$release" ] || [ -s "$REPO_ROOT/vendor/node/darwin-$node_arch/LICENSE" ] ||
    rm -rf "$REPO_ROOT/vendor/node/darwin-$node_arch"
  "$REPO_ROOT/scripts/fetch-node.sh" "$node_arch"
  NODE="$REPO_ROOT/vendor/node/darwin-$node_arch/bin/node"
  [ -x "$NODE" ] || fail "no node at $NODE"
fi

( cd "$REPO_ROOT/rust" && heavy cargo build --release -j 2 -p marvin-engine )
ENGINE="${CARGO_TARGET_DIR:-$REPO_ROOT/rust/target}/release/marvin-engine"

( cd "$MACOS" && xcodegen generate --quiet )
( cd "$MACOS" && heavy xcodebuild -project MARVIN.xcodeproj -scheme MARVIN \
    -configuration Release -derivedDataPath "$DERIVED" -jobs 2 -quiet \
    SWIFT_ACTIVE_COMPILATION_CONDITIONS="\$(inherited) $condition" ${xcode_flags[@]+"${xcode_flags[@]}"} build )

rm -rf "$APP"
cp -R "$DERIVED/Build/Products/Release/MARVIN.app" "$APP"
PLIST="$APP/Contents/Info.plist"

version="$(plutil -extract CFBundleShortVersionString raw "$MACOS/MARVIN/Info.plist")"
commit="$(git -C "$REPO_ROOT" rev-parse --short HEAD)"
[ -n "$release" ] || version="$version+rust.$commit"
set_key() { plutil -replace "$1" -string "$2" "$PLIST"; }
if [ -z "$replace" ]; then
  mv "$APP/Contents/MacOS/MARVIN" "$APP/Contents/MacOS/MARVIN Rust"
  set_key CFBundleName "MARVIN Rust"
  set_key CFBundleDisplayName "MARVIN Rust"
  set_key CFBundleExecutable "MARVIN Rust"
  set_key CFBundleIdentifier net.marvin.macos.rust
fi
executable="$(plutil -extract CFBundleExecutable raw "$PLIST")"
set_key CFBundleShortVersionString "$version"
set_key CFBundleVersion "$version"

RESOURCES="$APP/Contents/Resources"
if [ -z "$replace" ]; then
  icons="$(mktemp -d -t marvin-rust-icon)"
  trap 'rm -rf "$icons"' EXIT
  swift "$REPO_ROOT/scripts/rust-app-icon.swift" "$MACOS/MARVIN/Resources/AppIcon.icns" "$icons/AppIcon.iconset"
  iconutil -c icns -o "$RESOURCES/AppIcon.icns" "$icons/AppIcon.iconset"
  # The icon file, not a catalog entry of the same name, is what is shown.
  plutil -remove CFBundleIconName "$PLIST" 2>/dev/null || true
else
  cp "$NODE" "$RESOURCES/node"
  if [ -n "$release" ]; then
    mkdir -p "$RESOURCES/licenses"
    cp "$(dirname "$NODE")/../LICENSE" "$RESOURCES/licenses/node.txt"
  fi
fi

# The engine, and what it looks for beside it. The skills are those of ADOPTED in
# rust/context/src/core_skills.rs; a test compares the two lists.
cp "$ENGINE" "$RESOURCES/marvin-engine"
mkdir -p "$RESOURCES/scripts" "$RESOURCES/skills"
cp "$REPO_ROOT/scripts/build-knowledge-graph.py" "$RESOURCES/scripts/"
for skill in pr-review security-audit systematic-debugging test-driven-development verification-before-completion; do
  cp -R "$REPO_ROOT/.claude/skills/$skill" "$RESOURCES/skills/$skill"
done

strip -S "$APP/Contents/MacOS/$executable" "$RESOURCES/marvin-engine"
if [ -n "$release" ]; then
  set_key MarvinCommit "$commit"
  set_key MarvinClaudePackage "$package_name"
  set_key MarvinClaudeVersion "$package_version"
  set_key MarvinClaudeSHA512 "$package_sha"
  set_key MarvinClaudeDownloadBytes "$(cat "$CLAUDE_PACKAGE/.bytes")"
  set_key MarvinClaudeBytes "$(stat -f %z "$CLAUDE_PACKAGE/claude")"
  set_key MarvinClaudeProgramVersion "${says%% *}"
  set_key MarvinClaudeRequirement "$requirement"
  codesign --force --deep --sign - "$APP"
  echo "built $APP ($version, $commit, without the claude program)"
  exit 0
fi
# Signed on its own, and its size recorded: the app runs no other one.
cp "$CLAUDE_PACKAGE/claude" "$RESOURCES/claude"
codesign --force --sign - --preserve-metadata=entitlements "$RESOURCES/claude"
claude_bytes="$(stat -f %z "$RESOURCES/claude")"
set_key MarvinClaudeBytes "$claude_bytes"
codesign --force --deep --sign - "$APP"
[ "$(stat -f %z "$RESOURCES/claude")" = "$claude_bytes" ] || fail "signing the bundle changed the claude program"
echo "built $APP ($version)"
