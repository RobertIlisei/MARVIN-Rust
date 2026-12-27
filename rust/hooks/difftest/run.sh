#!/bin/sh
# Differential run: the TypeScript hooks against the Rust port.
#   sh rust/hooks/difftest/run.sh [first-seed] [seeds] [histories-per-seed]
#   HOOKS_RUN=pure.run for the functions without state (40 inputs a history).
# Seeds run side by side, at most HOOKS_JOBS (2) at once; each has its own
# folders, so nothing is shared between them.
set -eu
cd "$(dirname "$0")/../../.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
first=${1:-1}
seeds=${2:-4}
histories=${3:-60}
(cd rust && cargo build -j 4 -p marvin-hooks --example hooks_call)
bin=$PWD/rust/target/debug/examples/hooks_call
work=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/run.XXXXXX")" && pwd -P)
one() {
  dir="$work/s$1"
  mkdir -p "$dir/a/home" "$dir/a/data" "$dir/b/home" "$dir/b/data"
  HOME="$dir/a/home" MARVIN_DATA_DIR="$dir/a/data" HOOKS_BIN="$bin" HOOKS_DIR="$dir" HOOKS_SEED="$1" \
    HOOKS_HISTORIES="$histories" node_modules/.bin/vitest run "${HOOKS_RUN:-diff.run}" -c rust/hooks/difftest/diff.config.mjs \
    --maxWorkers=1 --disableConsoleIntercept 2>&1 | grep -E '^(seed|DIFF)|passed|failed|Error' || true
}
running=0
seed=$first
while [ "$seed" -lt $((first + seeds)) ]; do
  one "$seed" &
  running=$((running + 1))
  seed=$((seed + 1))
  if [ "$running" -ge "${HOOKS_JOBS:-2}" ]; then
    wait
    running=0
  fi
done
wait
echo "work: $work"
