#!/bin/sh
# Differential run of the gate: the original's live posture gate against the
# port, on generated calls.
#   sh rust/runner/difftest/run.sh [seed] [cases]
set -eu
cd "$(dirname "$0")/../../.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
bin=$(cd rust && cargo build -j 4 -p marvin-runner --example gate_call --message-format=json 2>/dev/null |
  sed -n 's/.*"executable":"\([^"]*gate_call[^"]*\)".*/\1/p' | tail -1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# A HOME that is not under a temporary folder, and no user data.
HOME=/Users/nobody-x MARVIN_DATA_DIR="$work/data" MARVIN_CONFIRM_TIMEOUT_MS=0 MARVIN_KEEP_AWAKE=0 GATE_WORK="$work" GATE_BIN="$bin" \
  GATE_SEED="${1:-1}" GATE_CASES="${2:-4000}" \
  node_modules/.bin/vitest run gate.run -c rust/runner/difftest/gate.config.mjs --maxWorkers=2
