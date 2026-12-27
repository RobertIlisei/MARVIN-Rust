// The `it.each` tables of the tests that need files on disk, as data for the
// hand-written Rust versions (tests/hardening.rs builds the same trees).
//   node tables.mjs <repo root>
import { readFileSync, writeFileSync } from "node:fs";

const root = process.argv[2];
const files = [
  "tools/tests/hardening.test.ts",
  "tools/tests/read-only-shell.test.ts",
  "runtime/tests/policy-hardening.test.ts",
  "runtime/tests/read-only-gate.test.ts",
  "tools/tests/proven-read-attacks.test.ts",
  "tools/tests/proven-read-second-review.test.ts",
];
const SECRET_NAMES = [".dockerconfigjson", ".yarnrc.yml", ".m2/settings.xml", "gh/hosts.yml", "kubeconfig", ".mcp.json", ".bash_history", ".zsh_history", "passwords.txt", "private_key.txt", "token.txt", "server.pem.1", ".npmrc", "id_rsa"];
const names = { SECRET_NAMES, NB: "\u00a0", project: "{P}", tree: "{T}", P: "{P}", T: "{T}", home: "{H}", scope: { dataDir: "{D}" } };
const out = {};
for (const file of files) {
  const source = readFileSync(`${root}/sidecar/packages/${file}`, "utf8");
  const lists = [];
  for (const m of source.matchAll(/(?:it\.each\(|const (?:READS|NOT_PROVEN|HOLES) = )(?=\[)/g)) {
    const from = m.index + m[0].length;
    for (let end = source.indexOf("]", from); end >= 0; end = source.indexOf("]", end + 1)) {
      try {
        lists.push(new Function(...Object.keys(names), `return ${source.slice(from, end + 1)}`)(...Object.values(names)));
        break;
      } catch {}
    }
  }
  // `it.each(NAME)` has no literal and is not collected.
  out[file] = lists;
}
writeFileSync(new URL("../tests/fixtures/hardening-tables.json", import.meta.url), `${JSON.stringify(out, null, 1)}\n`);
for (const [file, lists] of Object.entries(out)) console.log(file, lists.map((l) => l.length).join(" "));
