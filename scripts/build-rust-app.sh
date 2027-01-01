#!/usr/bin/env bash
# Build one of the apps with the Rust engine inside. Nothing is installed.
#
#   scripts/build-rust-app.sh            "MARVIN Rust", beside MARVIN: its own
#       name, id, icon, port and data folder. No Node. In macos/build-rust/.
#   scripts/build-rust-app.sh --release  MARVIN itself, as others may download
#       it: for Apple silicon, with the pinned node for code navigation, plugins
#       and the programs of a turn. In macos/build-release/.
#       scripts/package-release.sh makes the zip.
#   scripts/build-rust-app.sh --replace  the same app, in macos/build-replace/,
#       with the commit in its version. A library whose licence does not allow a
#       download stops --release; here it is a warning.
#
# No bundle holds Anthropic's claude program: the engine finds the one the user
# installed (docs/decisions/0023-engine-bundled-in-the-app.md).
#
# MARVIN_BUILD_LOCK=<file> runs the two compilers one at a time under `lockf`.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MACOS="$REPO_ROOT/macos"
case "${1:-}" in
  "") release=""; condition=MARVIN_RUST; DERIVED="$MACOS/build-rust"; APP="$DERIVED/MARVIN Rust.app" ;;
  --release | --replace)
    release=1; condition=MARVIN_RUST_REPLACES; DERIVED="$MACOS/build-${1#--}"; APP="$DERIVED/MARVIN.app" ;;
  *) echo "usage: build-rust-app.sh [--release]" >&2; exit 2 ;;
esac
export PATH="$HOME/.cargo/bin:$PATH"

heavy() {
  if [ -n "${MARVIN_BUILD_LOCK:-}" ]; then
    lockf -k "$MARVIN_BUILD_LOCK" nice -n 19 "$@"
  else
    nice -n 19 "$@"
  fi
}

fail() { echo "build-rust-app: $*" >&2; exit 1; }

xcode_flags=()
if [ -n "$release" ]; then
  [ "$(uname -m)" = arm64 ] || fail "--release is built on Apple silicon"
  xcode_flags=(ARCHS=arm64 ONLY_ACTIVE_ARCH=NO)
  # No folder of this Mac in the program: the last mapping that fits is used.
  cargo_home="${CARGO_HOME:-$HOME/.cargo}"
  sep=$'\x1f'
  export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home${sep}--remap-path-prefix=$cargo_home/registry/src=/crates${sep}--remap-path-prefix=$REPO_ROOT=/marvin"
  export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/home"

  # One that was fetched without its licence text is fetched again.
  [ -s "$REPO_ROOT/vendor/node/darwin-arm64/LICENSE" ] || rm -rf "$REPO_ROOT/vendor/node/darwin-arm64"
  "$REPO_ROOT/scripts/fetch-node.sh" arm64
  NODE="$REPO_ROOT/vendor/node/darwin-arm64/bin/node"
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
# Two builds on one Mac are told apart by their commit.
[ "${1:-}" = --release ] || version="$version+rust.$commit"
set_key() { plutil -replace "$1" -string "$2" "$PLIST"; }
if [ -z "$release" ]; then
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
if [ -z "$release" ]; then
  icons="$(mktemp -d -t marvin-rust-icon)"
  trap 'rm -rf "$icons"' EXIT
  swift "$REPO_ROOT/scripts/rust-app-icon.swift" "$MACOS/MARVIN/Resources/AppIcon.icns" "$icons/AppIcon.iconset"
  iconutil -c icns -o "$RESOURCES/AppIcon.icns" "$icons/AppIcon.iconset"
  # The icon file, not a catalog entry of the same name, is what is shown.
  plutil -remove CFBundleIconName "$PLIST" 2>/dev/null || true
else
  cp "$NODE" "$RESOURCES/node"
  mkdir -p "$RESOURCES/licenses"
  cp "$(dirname "$NODE")/../LICENSE" "$RESOURCES/licenses/node.txt"
  draft=--draft
  [ "$1" = --replace ] || draft=""
  python3 "$REPO_ROOT/scripts/third-party-notices.py" --engine "$ENGINE" \
    --packages "$DERIVED/SourcePackages" --out "$RESOURCES/licenses/third-party.txt" $draft ||
    fail "no build for others: see the licences above"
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
set_key MarvinCommit "$commit"
codesign --force --deep --sign - "$APP"
echo "built $APP ($version, $commit)"
