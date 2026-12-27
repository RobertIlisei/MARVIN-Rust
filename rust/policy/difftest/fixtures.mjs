// Turns a recording (POLICY_RECORD) into tests/fixtures: one line per distinct
// call, with the tests that made it, and no machine-specific path left in it.
//   node fixtures.mjs <record.jsonl> <vitest.json> <repo root> <scratch dir>
import { readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";

const [record, report, root, scratch] = process.argv.slice(2);
const user = tmpdir().replace(/\/T\/?$/, "").replace(/^\/private/, "");
const clean = (text) =>
  text.replaceAll(root, "/repo").replaceAll(scratch, "/tmp/scratch").replaceAll(user, "/var/folders/aa/bbbb");
const relative = (file) => file.replace(`${root}/sidecar/packages/`, "");

const calls = new Map();
const called = new Set();
for (const line of readFileSync(record, "utf8").split("\n").filter(Boolean)) {
  const { test, file, ...call } = JSON.parse(line);
  const where = `${relative(file)} :: ${test}`;
  // The job gate's cases run in a real checkout: only its pure rewrite can be
  // replayed, and the rest is rewritten by hand.
  if (file.endsWith("job-gate.test.ts") && call.fn !== "asShellCall") continue;
  // A proven `git` read inside a real temporary repository cannot be replayed
  // once the repository is gone.
  if (call.ret?.class === "auto" && call.args?.[1]?.command?.startsWith("git ") && call.args[2]?.cwd?.includes("/T/marvin-")) continue;
  called.add(where);
  const key = clean(JSON.stringify(call));
  if (!calls.has(key)) calls.set(key, new Set());
  calls.get(key).add(where);
}
const lines = [...calls].map(([key, tests]) => JSON.stringify({ ...JSON.parse(key), tests: [...tests] }));
writeFileSync(new URL("../tests/fixtures/originals.jsonl", import.meta.url), `${lines.join("\n")}\n`);

// Every original test, and whether it called a ported function.
const tests = [];
for (const suite of JSON.parse(readFileSync(report, "utf8")).testResults) {
  for (const t of suite.assertionResults) {
    const name = [...t.ancestorTitles, t.title].join(" > ");
    const where = `${relative(suite.name)} :: ${name}`;
    tests.push({ file: relative(suite.name), name, recorded: called.has(where) });
  }
}
writeFileSync(new URL("../tests/fixtures/original-tests.json", import.meta.url), `${JSON.stringify(tests, null, 1)}\n`);

const table = {};
for (const t of tests) {
  table[t.file] ??= { all: 0, recorded: 0 };
  table[t.file].all++;
  if (t.recorded) table[t.file].recorded++;
}
console.log(lines.length, "distinct calls");
console.table(table);
