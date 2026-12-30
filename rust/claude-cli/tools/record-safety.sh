#!/bin/sh
# Renews the safety recordings from the real program: one short turn each, on the
# cheapest model, then scrubs them into tests/fixtures/safety/.
#   tools/record-safety.sh <scratch dir> [scenario ...]
# MARVIN_SDK_DIR overrides the SDK of `scripts/fetch-claude.sh --sdk`.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
LAB_DIR=${1:?scratch dir}
shift
mkdir -p "$LAB_DIR"
LAB_DIR=$(cd "$LAB_DIR" && pwd -P)
export LAB_DIR
MARVIN_SDK_DIR=${MARVIN_SDK_DIR:-$repo/vendor/claude/node_modules/@anthropic-ai/claude-agent-sdk}
[ -f "$MARVIN_SDK_DIR/sdk.mjs" ] || { echo "no SDK there: run scripts/fetch-claude.sh --sdk" >&2; exit 1; }
export MARVIN_SDK_DIR
[ $# -gt 0 ] || set -- r1 r2 r3 r3b r4 r4hook r5ask r5run r6 r10
for s in "$@"; do nice -n 15 node "$here/record-safety.mjs" "$s"; done
node "$here/scrub.mjs" "$LAB_DIR/raw" "$here/../tests/fixtures/safety" "$LAB_DIR"
