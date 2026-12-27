#!/bin/sh
# Differential run: the TypeScript original against the Rust port.
#   POLICY_RUN=adversarial.run for the timing run instead.
#   sh rust/policy/difftest/run.sh [seed] [scale] [report.json]
set -eu
cd "$(dirname "$0")/../../.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
seed=${1:-1}
scale=${2:-1}
work=$(mktemp -d)
report=${3:-$work/report.json}
bin=${POLICY_BIN:-}
if [ -z "$bin" ]; then
  (cd rust && cargo build --release -j 3 -p marvin-policy --example policy_call)
  bin=$(cd rust && cargo build --release -j 3 -p marvin-policy --example policy_call --message-format=json 2>/dev/null |
    sed -n 's/.*"executable":"\([^"]*policy_call[^"]*\)".*/\1/p' | tail -1)
fi
# A HOME that is not under a temporary folder, and no user data.
HOME=/Users/nobody-x MARVIN_DATA_DIR="$work/data" POLICY_BIN="$bin" POLICY_SEED="$seed" POLICY_SCALE="$scale" POLICY_REPORT="$report" \
  node_modules/.bin/vitest run "${POLICY_RUN:-diff.run}" -c rust/policy/difftest/diff.config.mjs --maxWorkers=2
echo "report: $report"
