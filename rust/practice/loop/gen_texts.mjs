// Copies the texts and tables of the original into `texts.json`:
//   node rust/practice/loop/gen_texts.mjs [out]
// It evaluates the literals of the source; nothing is retyped.
import { readFileSync, writeFileSync } from "node:fs";

const root = new URL("../../../sidecar/", import.meta.url);
const read = (p) => readFileSync(new URL(`packages/runtime/src/${p}`, root), "utf-8");

/** The literal assigned to `const <name>`, up to the line that closes it. */
function literal(source, name, open, close) {
  const at = source.search(new RegExp(`const ${name}\\b`));
  if (at < 0) throw new Error(`no ${name}`);
  const start = source.indexOf(`= ${open}`, at) + 2;
  const end = source.indexOf(`\n${close}`, start) + close.length + 1;
  return source.slice(start, end);
}
const value = (source, name, open, close, env = {}) =>
  new Function(...Object.keys(env), `return (${literal(source, name, open, close)});`)(...Object.values(env));

const practice = read("practice.ts");
const extractors = read("practice-extractors.ts");
const out = {
  defaultConfig: value(practice, "DEFAULT_PRACTICE_CONFIG", "{", "}"),
  reliability: value(practice, "RELIABILITY", "{", "}"),
  templates: value(practice, "RULE_TEMPLATES", "{", "}"),
  seeds: value(practice, "BUILTIN_SEEDS", "{", "}"),
  kinds: value(extractors, "FINGERPRINT_KINDS", "[", "]"),
  polarity: value(extractors, "POLARITY", "{", "}"),
  successPair: value(extractors, "SUCCESS_PAIR", "{", "}"),
  units: value(extractors, "COST_UNITS", "{", "}"),
  extractorVersion: Number(/EXTRACTOR_VERSION = (\d+);/.exec(extractors)[1]),
  draftPrompt: value(read("practice-draft.ts"), "DRAFT_SYSTEM_PROMPT", "[", "]").join("\n"),
  auditorPrompt: value(read("session-auditor.ts"), "AUDITOR_SYSTEM_PROMPT", "[", "]").join("\n"),
  supervisorAuditorPrompt: value(read("supervisor-audit.ts"), "SUPERVISOR_AUDITOR_SYSTEM_PROMPT", "[", "]").join("\n"),
};

const discoverer = read("project-skill-discoverer.ts");
const start = discoverer.indexOf("return `You are a skill-design subagent") + "return ".length;
const template = discoverer.slice(start, discoverer.indexOf("\n`;\n}", start) + 2);
// The prompt with each variable part replaced by a marker.
out.discoverPrompt = new Function(
  "workDir",
  "fingerprintTags",
  "structure",
  "memory",
  "commits",
  `return ${template};`,
)("{workDir}", { length: 1, map: () => ["{tags}"] }, { length: 1, map: () => ["{structure}"] }, "", { length: { valueOf: () => 1, toString: () => "{count}" }, map: () => ["{commits}"] });
out.discoverPrompt = out.discoverPrompt.replace("(no .marvin/memory.md yet)", "{memory}");

writeFileSync(process.argv[2] ?? new URL("texts.json", import.meta.url), `${JSON.stringify(out, null, 1)}\n`);
