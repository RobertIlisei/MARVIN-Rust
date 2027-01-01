#!/bin/sh
# The offline probes of the real program, with every network address but this
# machine's refused.   tools/probe-offline.sh <scratch dir> [join] [env] [stop]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
LAB_DIR=${1:?scratch dir}
shift
mkdir -p "$LAB_DIR"
LAB_DIR=$(cd "$LAB_DIR" && pwd -P)
export LAB_DIR
MARVIN_SDK_DIR=${MARVIN_SDK_DIR:-$repo/vendor/claude/node_modules/@anthropic-ai/claude-agent-sdk}
[ -f "$MARVIN_SDK_DIR/sdk.mjs" ] || { echo "no SDK there: run rust/claude-cli/tools/fetch-sdk.sh" >&2; exit 1; }
export MARVIN_SDK_DIR
[ $# -gt 0 ] || set -- join env stop
for s in "$@"; do
  nice -n 15 sandbox-exec -p '(version 1)(allow default)(deny network-outbound (remote ip))(allow network-outbound (remote ip "localhost:*"))' node "$here/probe-offline.mjs" "$s"
done
node "$here/scrub.mjs" "$LAB_DIR/raw" "$here/../tests/fixtures/offline" "$LAB_DIR"
