#!/bin/sh
# Time and peak memory of one run over generated transcripts, both sides.
#   sh rust/practice/loop/difftest/bench.sh [sessions]
set -eu
cd "$(dirname "$0")/../../../.."
command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
(cd rust && cargo build -j 3 --release -p marvin-practice-loop --example practice_run)
work=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/bench.XXXXXX")" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/data" "$work/home"
echo '{"projects":[]}' >"$work/data/projects.json"
nice -n 15 node rust/practice/loop/difftest/bench.mjs "$work/data" "${1:-300}"
du -sh "$work/data/sessions"
echo "original:"
HOME="$work/home" MARVIN_DATA_DIR="$work/data" NODE_OPTIONS=--max-old-space-size=3072 \
  /usr/bin/time -l node_modules/.bin/vitest run bench -c rust/practice/loop/difftest/bench.config.mjs \
  --maxWorkers=1 --disableConsoleIntercept 2>&1 | grep -E '^read|real|maximum resident|Error'
cp "$work/data/practice/p-one/ledger.json" "$work/ledger.ts.json"
rm -rf "$work/data/practice"
echo "rust:"
HOME="$work/home" /usr/bin/time -l rust/target/release/examples/practice_run "$work/data" p-one 2>&1 |
  grep -E 'read|real|maximum resident'
node -e '
const fs = require("fs");
const read = (p) => JSON.parse(fs.readFileSync(p, "utf8"));
const strip = (l) => JSON.stringify({ ...l, runs: [] }, (k, v) => (k === "proposedAt" ? 0 : v));
const [a, b] = [strip(read(process.argv[1])), strip(read(process.argv[2]))];
let i = 0;
while (i < a.length && a[i] === b[i]) i++;
console.log("ledgers equal:", a === b);
if (a !== b) console.log("original:", a.slice(i - 200, i + 200), "\nrust:    ", b.slice(i - 200, i + 200));
' "$work/ledger.ts.json" "$work/data/practice/p-one/ledger.json"
