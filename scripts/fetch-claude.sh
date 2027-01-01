#!/usr/bin/env bash
# Download the `claude` program that the engine speaks to: Anthropic's own npm
# package, at the version of SDK_VERSION in rust/claude-cli/src/lib.rs, checked
# against the SHA-512 below.
#
#   scripts/fetch-claude.sh          this machine's program (about 340 MB
#       unpacked), into vendor/claude/package, where build-rust-app.sh finds it
#   scripts/fetch-claude.sh --sdk    Anthropic's SDK (JavaScript) and the zod it
#       is used with, into vendor/claude/node_modules, for rust/claude-cli/tools
#   scripts/fetch-claude.sh --package
#       downloads nothing: prints the name, the version and the SHA-512 of the
#       program's package for Apple silicon, for the build that does not carry it
#
# What is there at the right version is not downloaded again. vendor/ is ignored
# by git.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VENDOR="$REPO_ROOT/vendor/claude"
fail() { echo "fetch-claude: $*" >&2; exit 1; }

# With a new SDK_VERSION, set this to it and renew the three checksums: the
# `dist.integrity` of https://registry.npmjs.org/<package>/<version>.
CHECKED="0.3.354"
ARM64="@anthropic-ai/claude-agent-sdk-darwin-arm64"
SHA_ARM64="wk7N+gGWy1ffNljaoHDk6VVg+xypvHz9mzkL7xy23hv6Ihs3cGQOpxGV4Gy0lwUqhKaMtLRrIuTC6QtNHhVkCg=="
SHA_X64="AnSG2VDpYaln3RvUsIUnSxd1iyqhGTw5qqrjRWZE+6Dr4crwUN1kWs257Ms3q18Rm5CZPUsLsvMiV/YdOaQROw=="
SHA_SDK="9lk05vJUrtQyb0O/iGxMuKXc6gOdb0oeqO1VJ5KlahWN9gez7NziMxHI4ktzptQLwPZ2GknYTCNRd4CC4BWeKg=="
ZOD="4.6.7"
SHA_ZOD="g8W2D2kU6a8untc053fX1uVBKzM7yqAxW/3zwk83+6RyF2+SKOuV+c0wBDhUwzV1PaGapmZH+rmcUzPf+3CGwg=="

version="$(sed -n 's/^pub const SDK_VERSION: &str = "\(.*\)";$/\1/p' "$REPO_ROOT/rust/claude-cli/src/lib.rs")"
[ "$version" = "$CHECKED" ] || fail "the engine needs $version, and this script has the checksums of $CHECKED"

tmp=""
trap '[ -z "$tmp" ] || rm -rf "$tmp"' EXIT

# fetch <package> <version> <SHA-512> <folder>
fetch() {
  local name="$1" version="$2" sha="$3" dir="$4" actual
  if [ "$(cat "$dir/.fetched" 2>/dev/null || true)" = "$sha" ] && [ -s "$dir/.bytes" ]; then
    echo "fetch-claude: $name $version is there"
    return
  fi
  mkdir -p "$VENDOR"
  tmp="$(mktemp -d "$VENDOR/.fetch-XXXXXX")"
  echo "fetch-claude: downloading $name $version"
  curl -fsSL --retry 3 -o "$tmp/package.tgz" "https://registry.npmjs.org/$name/-/${name##*/}-$version.tgz"
  actual="$(openssl dgst -sha512 -binary "$tmp/package.tgz" | base64 | tr -d '\n')"
  [ "$actual" = "$sha" ] || fail "$name $version has the SHA-512 $actual, expected $sha"
  tar -xzf "$tmp/package.tgz" -C "$tmp"
  echo "$sha" >"$tmp/package/.fetched"
  stat -f %z "$tmp/package.tgz" >"$tmp/package/.bytes"
  mkdir -p "$(dirname "$dir")"
  rm -rf "$dir"
  mv "$tmp/package" "$dir"
  rm -rf "$tmp"
  echo "fetch-claude: $dir"
}

case "${1:-}" in
  "")
    case "$(uname -m)" in
      arm64) fetch "$ARM64" "$version" "$SHA_ARM64" "$VENDOR/package" ;;
      x86_64) fetch "@anthropic-ai/claude-agent-sdk-darwin-x64" "$version" "$SHA_X64" "$VENDOR/package" ;;
      *) fail "no program for $(uname -m)" ;;
    esac
    ;;
  --sdk)
    fetch "@anthropic-ai/claude-agent-sdk" "$version" "$SHA_SDK" "$VENDOR/node_modules/@anthropic-ai/claude-agent-sdk"
    fetch zod "$ZOD" "$SHA_ZOD" "$VENDOR/node_modules/zod"
    ;;
  --package) printf '%s\n' "$ARM64" "$version" "$SHA_ARM64" ;;
  *) echo "usage: fetch-claude.sh [--sdk | --package]" >&2; exit 2 ;;
esac
