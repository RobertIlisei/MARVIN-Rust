#!/bin/sh
# Differential run: the TypeScript original against marvin-context. Needs the
# sidecar's packages (pnpm install). Seeds run one after another, or side by
# side up to CONTEXT_JOBS (2).
#   sh rust/context/difftest/run.sh [first-seed] [seeds] [projects-per-seed]
set -eu
cd "$(dirname "$0")/../../.."
repo=$PWD
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
(cd rust && cargo build -j 4 -p marvin-context --example context_call)
bin=$repo/rust/target/debug/examples/context_call
node=$(command -v node)
work=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/ctx.XXXXXX")" && pwd -P)
one() {
  dir="$work/s$1"
  mkdir -p "$dir/home" "$dir/data" "$dir/tmp"
  env -i PATH="$(dirname "$node"):/usr/bin:/bin" HOME="$dir/home" MARVIN_DATA_DIR="$dir/data" TMPDIR="$dir/tmp" \
    LANG=en_US.UTF-8 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 MARVIN_USE_HOST_CREDENTIALS=0 \
    NODE_OPTIONS=--max-old-space-size=3072 SIDE="$repo/sidecar" REPO="$repo" WORK="$dir" BIN="$bin" SEED="$1" COUNT="$2" \
    "$node" --import "$repo/rust/graph/difftest/loader.mjs" "$repo/rust/context/difftest/run.mjs" || echo "seed $1 failed"
}
first=${1:-1}
seeds=${2:-1}
projects=${3:-30}
running=0
seed=$first
while [ "$seed" -lt $((first + seeds)) ]; do
  one "$seed" "$projects" &
  running=$((running + 1))
  seed=$((seed + 1))
  if [ "$running" -ge "${CONTEXT_JOBS:-2}" ]; then
    wait
    running=0
  fi
done
wait
chmod -R u+rw "$work"
rm -rf "$work"
