#!/bin/sh
# Writes tests/fixtures/cases.json from the original's extractor cases: their
# inputs (invented) and the original's answers.
set -eu
cd "$(dirname "$0")/../../../.."
tmp=$(mktemp -d "${TMPDIR:-/tmp}/record.XXXXXX")
RECORD_DIR="$tmp" NODE_OPTIONS=--max-old-space-size=3072 node_modules/.bin/vitest run -c rust/practice/loop/difftest/record.config.mjs --maxWorkers=1
node -e 'const fs=require("fs");const d=process.argv[1];const all=fs.readdirSync(d).sort().flatMap(f=>JSON.parse(fs.readFileSync(d+"/"+f)));fs.mkdirSync("rust/practice/loop/tests/fixtures",{recursive:true});fs.writeFileSync("rust/practice/loop/tests/fixtures/cases.json","[\n"+all.map(r=>JSON.stringify(r)).join(",\n")+"\n]\n");console.log(all.length,"calls,",new Set(all.map(r=>r.test)).size,"cases")' "$tmp"
rm -rf "$tmp"
