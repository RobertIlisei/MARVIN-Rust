#!/usr/bin/env bash
# Download Anthropic's SDK (JavaScript) at the version of SDK_VERSION in
# rust/claude-cli/src/lib.rs, and the zod it is used with, into
# vendor/claude/node_modules. The tools beside this script compare the engine
# with it. Neither holds the `claude` program, and no build takes either.
#
#   rust/claude-cli/tools/fetch-sdk.sh
#
# What is there at the right version is not downloaded again. vendor/ is ignored
# by git.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
VENDOR="$REPO_ROOT/vendor/claude"
fail() { echo "fetch-sdk: $*" >&2; exit 1; }

# With a new SDK_VERSION, set this to it and renew the checksums: the
# `dist.integrity` of https://registry.npmjs.org/<package>/<version>.
CHECKED="0.3.354"
SHA_SDK="9lk05vJUrtQyb0O/iGxMuKXc6gOdb0oeqO1VJ5KlahWN9gez7NziMxHI4ktzptQLwPZ2GknYTCNRd4CC4BWeKg=="
ZOD="4.6.7"
SHA_ZOD="g8W2D2kU6a8untc053fX1uVBKzM7yqAxW/3zwk83+6RyF2+SKOuV+c0wBDhUwzV1PaGapmZH+rmcUzPf+3CGwg=="

version="$(sed -n 's/^pub const SDK_VERSION: &str = "\(.*\)";$/\1/p' "$REPO_ROOT/rust/claude-cli/src/lib.rs")"
[ "$version" = "$CHECKED" ] || fail "the engine follows $version, and this script has the checksum of $CHECKED"

tmp=""
trap '[ -z "$tmp" ] || rm -rf "$tmp"' EXIT

# fetch <package> <version> <SHA-512>
fetch() {
  local name="$1" version="$2" sha="$3" dir="$VENDOR/node_modules/$1" actual
  if [ "$(cat "$dir/.fetched" 2>/dev/null || true)" = "$sha" ]; then
    echo "fetch-sdk: $name $version is there"
    return
  fi
  mkdir -p "$VENDOR" "$(dirname "$dir")"
  tmp="$(mktemp -d "$VENDOR/.fetch-XXXXXX")"
  echo "fetch-sdk: downloading $name $version"
  curl -fsSL --retry 3 -o "$tmp/package.tgz" "https://registry.npmjs.org/$name/-/${name##*/}-$version.tgz"
  actual="$(openssl dgst -sha512 -binary "$tmp/package.tgz" | base64 | tr -d '\n')"
  [ "$actual" = "$sha" ] || fail "$name $version has the SHA-512 $actual, expected $sha"
  tar -xzf "$tmp/package.tgz" -C "$tmp"
  echo "$sha" >"$tmp/package/.fetched"
  rm -rf "$dir"
  mv "$tmp/package" "$dir"
  rm -rf "$tmp"
  echo "fetch-sdk: $dir"
}

fetch "@anthropic-ai/claude-agent-sdk" "$version" "$SHA_SDK"
fetch zod "$ZOD" "$SHA_ZOD"
