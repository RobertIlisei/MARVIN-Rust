#!/bin/sh
# Differential run: the TypeScript practice loop and auditors against the Rust port.
#   sh rust/practice/loop/difftest/run.sh [first-seed] [seeds]
# Seeds run side by side, at most 2 at once; each has its own folders.
set -eu
cd "$(dirname "$0")/../../../.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
first=${1:-1}
seeds=${2:-6}
(cd rust && cargo build -j 3 -p marvin-practice-loop --example practice_diff)
bin=$PWD/rust/target/debug/examples/practice_diff
work=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/run.XXXXXX")" && pwd -P)
one() {
  dir="$work/s$1"
  mkdir -p "$dir/a/home" "$dir/a/data" "$dir/b/home" "$dir/b/data"
  HOME="$dir/a/home" MARVIN_DATA_DIR="$dir/a/data" PRACTICE_BIN="$bin" PRACTICE_DIR="$dir" PRACTICE_SEED="$1" \
    NODE_OPTIONS=--max-old-space-size=3072 node_modules/.bin/vitest run diff.run -c rust/practice/loop/difftest/diff.config.mjs \
    --maxWorkers=1 --disableConsoleIntercept 2>&1 | grep -E -A2 '^(seed|DIFF)|passed|failed|Error' || true
}
running=0
seed=$first
while [ "$seed" -lt $((first + seeds)) ]; do
  one "$seed" &
  running=$((running + 1))
  seed=$((seed + 1))
  if [ "$running" -ge 2 ]; then
    wait
    running=0
  fi
done
wait
rm -rf "$work"
