#!/bin/sh
# Each seed cut into independent parts of a few minutes, two at a time, one
# line per finished part.
#   sh rust/policy/difftest/parts.sh <out dir> <seed>...
#   PARTS (8) per seed, SCALE (0.5) per seed, JOBS (2), ONLY_PARTS (all)
# Run again to resume: a part that has its report is not run again. A report is
# of the code it was made with, so use a new folder after a change.
set -eu
cd "$(dirname "$0")/../../.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
out=$1
shift
mkdir -p "$out"
parts=${PARTS:-8}
scale=$(awk "BEGIN { print ${SCALE:-0.5} / $parts }")
(cd rust && cargo build --release -j 3 -p marvin-policy --example policy_call)
# A copy, so a later build cannot change the binary under a running part.
POLICY_BIN="$out/policy_call"
cp "$(cd rust && cargo build --release -j 3 -p marvin-policy --example policy_call --message-format=json 2>/dev/null |
  sed -n 's/.*"executable":"\([^"]*policy_call[^"]*\)".*/\1/p' | tail -1)" "$POLICY_BIN"
export POLICY_BIN
for seed in "$@"; do
  for part in ${ONLY_PARTS:-$(seq 1 "$parts")}; do
    [ -f "$out/seed$seed-part$part.json" ] || echo "$seed $part"
  done
done | xargs -n 2 -P "${JOBS:-2}" sh -c '
  name="$1/seed$3-part$4"
  started=$(date +%s)
  POLICY_PROGRESS="$name.progress" sh rust/policy/difftest/run.sh "$(($3 * 1000 + $4))" "$2" "$name.json" >"$name.log" 2>&1 || true
  node -e "
    const [file, label, secs] = process.argv.slice(1);
    let line = label + \": FAILED, see the log\";
    try {
      const r = JSON.parse(require(\"fs\").readFileSync(file, \"utf8\"));
      const stricter = Object.values(r.tally).reduce((n, t) => n + t.portStricter, 0);
      line = label + \": \" + r.total + \" inputs, \" + r.differ + \" unexplained, \" + stricter + \" port stricter, \" + r.tooSlow.length + \" too slow, \" + secs + \"s\";
    } catch {}
    console.log(line);
  " "$name.json" "seed $3 part $4" "$(($(date +%s) - started))" | tee -a "$1/progress.log"
' sh "$out" "$scale"
