#!/bin/sh
# The engine is replayed with MARVIN_RUST_ALLOW_TURNS=1: the recording holds
# refusals of the original on routes that could start a turn (RUST-009). No
# model can run here: the claude binary is a stand-in and there is no key.
#
# Rebuilds the fixture, then runs `original` or `engine` against it on $PORT,
# with an environment that holds no credential and nothing of the caller's.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
ROOT=/private/tmp/marvin-rust-fixture
server="${MARVIN_ORIGINAL_SERVER:-$repo/sidecar/.next/standalone/sidecar/server.js}"
sh "$here/fixture.sh"

node_bin=$(command -v node)
kind=${1:-original}

common="HOME=$ROOT/home"
if [ "$kind" = engine ]; then
  cd "$repo"
  # engine-front.js listens on $PORT and the engine behind it: see there.
  exec env -i "$common" TZ=UTC LANG=en_US.UTF-8 GIT_CONFIG_NOSYSTEM=1 \
    NODE_OPTIONS="--require $here/preload.js" \
    GIT_AUTHOR_DATE=2026-01-05T09:30:00Z GIT_COMMITTER_DATE=2026-01-05T09:30:00Z \
    PATH="$ROOT/bin:$(dirname "$node_bin"):/usr/bin:/bin:/usr/sbin:/sbin" \
    MARVIN_CLAUDE_BIN="$ROOT/bin/claude" MARVIN_USE_HOST_CREDENTIALS=0 NEXT_TELEMETRY_DISABLED=1 \
    PORT="$PORT" MARVIN_PORT="$((PORT + 2))" \
    MARVIN_ORIGINAL_PORT="${MARVIN_ORIGINAL_PORT:-$((PORT + 1))}" \
    MARVIN_RUST_DATA_DIR="$ROOT/home/data" MARVIN_ORIGINAL_SERVER="$server" \
    MARVIN_RUST_ALLOW_TURNS="${MARVIN_RUST_ALLOW_TURNS:-1}" \
    "$node_bin" "$here/engine-front.js" "${MARVIN_ENGINE_BIN:-$repo/rust/target/debug/marvin-engine}"
fi
cd "$(dirname "$server")"
exec env -i "$common" TZ=UTC LANG=en_US.UTF-8 GIT_CONFIG_NOSYSTEM=1 \
    NODE_OPTIONS="--require $here/preload.js" \
    GIT_AUTHOR_DATE=2026-01-05T09:30:00Z GIT_COMMITTER_DATE=2026-01-05T09:30:00Z \
  PATH="$ROOT/bin:$(dirname "$node_bin"):/usr/bin:/bin:/usr/sbin:/sbin" \
  MARVIN_CLAUDE_BIN="$ROOT/bin/claude" MARVIN_USE_HOST_CREDENTIALS=0 NEXT_TELEMETRY_DISABLED=1 \
  PORT="$PORT" HOSTNAME=127.0.0.1 NODE_ENV=production NEXT_SHARP_PATH= \
  MARVIN_DATA_DIR="$ROOT/home/data" "$node_bin" --max-old-space-size=8192 "$server"
