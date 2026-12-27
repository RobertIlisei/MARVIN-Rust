// The functions without state, on random text built from the shapes they read.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { isDeepStrictEqual } from "node:util";

import { test } from "vitest";

const R = "../../../sidecar/packages/runtime/src";
const F: Record<string, any> = {};
for (const m of ["design-hooks", "advisor-verdict", "turn-close-hook", "workflow-guard", "output-governor", "bash-search", "numbered-file-collision"]) {
  Object.assign(F, await import(/* @vite-ignore */ `${R}/${m}.ts`));
}
const rulesModule: any = await import("../../../sidecar/packages/project-context/src/instruction-rules.ts");

const SEED = Number(process.env.HOOKS_SEED ?? 1);
const COUNT = Number(process.env.HOOKS_HISTORIES ?? 60) * 40;
let state = SEED * 2654435761;
const rnd = (n: number) => {
  state = (state + 0x6d2b79f5) | 0;
  let t = Math.imul(state ^ (state >>> 15), 1 | state);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return (((t ^ (t >>> 14)) >>> 0) % n) | 0;
};
const pick = <T>(xs: readonly T[]): T => xs[rnd(xs.length)]!;
const chance = (p: number) => rnd(100) < p;
const many = <T>(f: () => T, max: number) => Array.from({ length: rnd(max + 1) }, f);
const text = (bits: readonly string[], max: number, join = "") => many(() => pick(bits), max).join(join);

const SPACE = [" ", " ", "  ", "\n", "\n\n", "\t", "\r\n", " ", " ", "﻿", "\u2028"];
const PROSE = ["go", "Go", "GO", "reject", "Rejected", "go-with-caveats", "go with caveats", "caveats", "verdict", "Verdict", "VERDICT:", "## ", "### ", "#", "**", "`", "```", "marvin-verdict", "Marvin-Verdict", "- ", "* ", "• ", "1. ", "2) ", "(1) ", "(2) ", "(12) ", ". ", "; ", ": ", "? ", "!", "But ", "However", "Overall", "add a test", "the index", "é", "😀", "ß", "K", "ſ", "İ", "agentId: ", "abc123ff", "Async agent launched", "\"", "'", "_", ", ", "|", ...SPACE];
const CLOSE = ["Done.", "Scope met", "**Scope met:**", "<!-- marvin:scope-met -->", "Scope is not met", "not done yet", "Shall I go ahead", "Should I proceed", "want me to start", "ready to begin", " or ", "?", ".", ": ", "! ", "\n\n", "\n", " ", "*", "`", ")", "\"", "Skill not used", "skill not used", "**Skill not used**", ":", "—", "–", "-", "--", " ponytail ", "`pr-review`", "plugin:x", "because it is prose", "Handed over", " to ", "item-0", "the next tab", "> ", "- ", "I am waiting on your approval", "in the background", "Want me to", "Which", "é", "ſ", "K", " ", " ", "\r\n"];
const PATHS = ["src/a.ts", "src/b/c.tsx", "auth/login.ts", "Auth/Login.TS", "server/permissions/x.py", "migrations/0001_a.sql", "db/V202601011__x.sql", ".github/workflows/ci.yml", ".gitlab-ci.yml", "Dockerfile", "dockerfile.prod", "docker-compose.yaml", "compose.yml", "scripts/x.sh", "X.SH", ".env", ".env.local", "secrets/key.pem", "token-store.ts", "PassWord.md", "docs/a.md", "README.md", "pnpm-lock.yaml", "Cargo.lock", "a.test.ts", "__tests__/a.ts", "spec/x.rb", "sudoers.d/x", "policy.ts", "tool-policy.ts", "sandbox.ts", "schema.prisma", "db/schema.ts", "api/route.ts", "openapi.yaml", "x.tf", "k8s/dep.yaml", "helm/v.yaml", "nginx.conf", "a b/é.sql", "docs/decisions/0901-x.md", "docs/adr/0002-y.md", ".marvin/x.md", "apps/web/DocumentType.java", "web/index.ts", "infrastructure/storage/storage.toml", "0042_add.py", "V1__x.sql", "2026-01-02-note.md", "001.sql", "v2.1.3__x.sql", "123.4_5-x.txt", "./src/a.ts"];
const path = () => (chance(70) ? pick(PATHS) : `${text(["a", "b", "src", "auth", "/", ".", "-", "_", "0", "1", "2", "V", "é", " ", "test", "spec", "lock", "md", "sql", "env"], 8)}`);
const SHELL = ["cat", "sed", "-n", "'1,20p'", "1,900p", "head", "tail", "-n", "5", "+3", "-f", "awk", "'NR>=1 && NR<=9'", "'{print $1}'", "'/x/p'", "grep", "rg", "-r", "-rn", "-A3", "-e", "foo", "'a|b'", "\"x y\"", "-g", "'*.ts'", "'*.md'", "--include=*.json", "--type", "java", "-tjs", "--", "find", "fd", "-name", "-e", "ts", "xargs", "-I", "{}", "ls", "git", "ls-files", "grep", "commit", "add", "-A", "-am", "-m", "'msg'", "-C", "--amend", "cd", "for", "f", "in", "do", "done", "$f", "${f}", "|", "|", "&&", "||", ";", "\n", "&", ">", "2>&1", "<", "<<'EOF'", "EOF", "$(", ")", "`", "src", "src/a.ts", "src/b.tsx", ".", "..", "/etc", "/proj/src", "lib/x.py", "node_modules/a.js", "README.md", "sudo", "A=1", "command", "/usr/bin/rg", "-l", "--files", "--version", "-i", "sed", "-i", "kill", "pkill", "\\", "(", "{", "}", "'", "\""];
const command = () => text(SHELL, 14, chance(90) ? " " : "");
// Every shape the commit reader looks at.
const COMMIT_BITS = ["git", "git", "git", "commit", "commit", "commit", "add", "stage", "-C", "/r", "sub", "-am", "-a", "-amfix", "-S", "-uno", "--all", "-A", ".", ":/", ":/x", "-u", "--update", "-m", "--message", "--fixup", "-c", "u=v", "--git-dir", "--git-dir=/r/.git", "--work-tree", "--work-tree=/w", ".git", "a.ts", "~", "~/r", "~x", "\"", "\"", "'", "'", "\\", "\\", "\n", "\n", "\r\n", "\u2028", "\t", " ", "\uFEFF", "#", "#c", "&&", "||", ";", ";;", "|", "&", "(", ")", "()", "{", "}", "$(", "`", "<(", ">", ">>", "2>&1", "&>", "2>", "<", "<<", "<<-", "<<<", "<&", "<>", ">|", "1", "12", "EOF", "<<'EOF'", "bash", "sh", "zsh", "-c", "-lc", "eval", "trap", "find", "-exec", "-execdir", "\\;", "+", "xargs", "-I", "env", "--chdir", "command", "-v", "-p", "sudo", "nohup", "time", "if", "then", "do", "while", "case", "in", "x)", "function", "f()", "cd", "pushd", "which", "type", "rev-parse", "--show-toplevel", "git-commit", "/usr/bin/git", "src/git", "$HOME/git", "\\git", "FOO=1", "GIT_CONFIG_COUNT=1", "echo", "--", "é", "😀"] as const;
const GLOB = ["src", "a", "/", "**", "*", "?", "{", "}", ",", "[", "]", "!", "^", "-", ".ts", "ts", "md", "..", ".", "\\", "(", ")", "+", "|", "$", "é", "&", "~", "["];

const status = () => pick(["pending", "in_progress", "completed", "superseded"]);
const label = () => pick(["[1] one", "[2] two", "[3.1] sub", "[9] far", "[2-4] range", "plain", "", "  ", "é".repeat(130), "😀".repeat(70), "Ab", "ab "]);
const todo = () => pick<any>([{ content: label(), status: status() }, { activeForm: label(), status: status() }, { content: label() }, null, "x", 3, []]);
const todos = () => (chance(90) ? many(todo, 6) : pick<any>(["x", {}, null]));
const names = () => many(() => pick(["ponytail", "pr-review", "security-audit", "x:y", "a", "frontend-design", "item-0"]), 4);
const brief = () => ({ id: pick(["a", "item-0", "é"]), title: pick(["T", "é".repeat(80), "😀".repeat(40), ""]) });
// The caller sets `todoWrittenThisTurn` from whether there was a list at all.
const turnFacts = () => written({
  mutations: rnd(6),
  lastTodos: chance(60) ? todos() : undefined,
  machineTurn: chance(10),
  alreadyFired: chance(10),
  planOpenSteps: many(label, 4),
  todoWrittenThisTurn: false as boolean,
  seededOpenSteps: many(label, 6),
  mode: pick(["agent", "agent", "plan", "ask"]),
  askedUserQuestion: chance(10),
  seededStepCount: rnd(5),
});
const written = <T extends { lastTodos: unknown; todoWrittenThisTurn: boolean }>(f: T): T => ({ ...f, todoWrittenThisTurn: f.lastTodos !== undefined });
const facts = () => {
  const strict = chance(50);
  return {
    required: names(),
    used: names(),
    unavailable: chance(30) ? names() : [],
    blocks: rnd(4),
    strict,
    optional: names(),
    stale: chance(40) ? names().map((name) => ({ name, ranAt: "2026-01-01T10:00:00.000Z", editAt: pick(["2026-01-01T11:30:00.000Z", "2026-07-01T23:59:00Z", "nonsense", ""]) })) : [],
    ...(chance(40) ? { locked: names() } : {}),
    ...(chance(40) ? { via: Object.fromEntries(names().map((n) => [n, pick(["ui", "", "a, b"])])) } : {}),
  };
};
const closing = () => text(CLOSE, 16);
const parked = () => ({ id: pick(["a", "b", "item-0"]), title: `${pick(["DocumentType", "ADR-0901", "adr-0901", "storage.toml", "x"])} ${path()}`, body: text([...PATHS, " ", "marvin/tab/long-branch", "DocumentService", "Factory", ".", "é"], 6) });

const GENERATORS: Record<string, () => any[]> = {
  parseAdvisorReply: () => [text(PROSE, 40)],
  parseVerdictBlock: () => [`${text(PROSE, 4)}\`\`\`${pick(["", " "])}marvin-verdict\n${pick(["", "  "])}${pick(["verdict:", "Verdict:"])} ${text(["\"", "'", "`", "*", "_", " "], 2)}${pick(["go", "GO", "reject", "go with caveats", "Go-With-Caveats", "maybe"])}${text([".", "*", " ", "\"", " x", "\r"], 2)}\n${pick(["caveats:", "Caveats: ", "notes:"])}\n${text(["- one", "* two", "1. three", "12) four", "  and more", "key: v", "-", " ", "•  five "], 8, "\n")}\n\`\`\`${text(PROSE, 4)}`],
  extractCaveats: () => [text(["1. ", "2) ", "(1) ", "(2) ", "- ", "* ", "add a test", "it", ". ", "But", " However", "\n", "\n", " ", "é", "Some Other But", "\r"], 30)],
  caveatTitle: () => [text(["quantify the gap", " ", "  ", ". ", "; ", "é", "😀", ".", "\n", " ", "x".repeat(30)], 14)],
  openTodos: () => [todos()],
  openPlanSteps: () => [pick<any>([{ activePlanId: pick(["a", "b", "", 3]), plans: many(() => pick<any>([{ id: pick(["a", "b"]), steps: todos() }, null, "x"]), 3) }, { plans: "x" }, null])],
  scopeOfDoneEntirelyUnticked: () => [text(["## Scope of Done", "### scope OF done", "## Scope of Doneness", "#Scope of Done", "- [ ] ", "* [x] ", "- [X]", "-[ ]", "[ ]", "text", "\n", "\n", "\n", " ", "## Next", "#", "\r", "\u2028", ":"], 24)],
  mergeOpenItems: () => [many(label, 8), many(label, 8)],
  ownChangeTokens: () => [many(path, 6), pick([undefined, "b", "marvin/tab/long-branch"])],
  ownChangeConsequences: () => [many(parked, 5), many(path, 4), pick([undefined, "marvin/tab/long-branch"])],
  parseHandovers: () => [text(["Handed over", "handed OVER", "**Handed over:**", ":", " ", " ", "\n", "- ", "> ", "**", "`", "item-0", "a.b", " to ", " TO ", "the next tab", " — ", " – ", " - ", " -- ", "why not", "x", "é", "\r"], 20)],
  buildReconcilePrompt: () => [{ openTodos: names(), untickedAdrs: many(path, 3), openConditions: chance(50) ? names() : [], untaggedClose: chance(50), ownConsequences: chance(50) ? many(() => ({ id: "a", title: "t", because: path() }), 3) : [] }],
  decideTurnClose: () => [closing(), turnFacts()],
  decideGoAheadClose: () => [chance(50) ? closing() : `${closing()}\n\n${pick(["Shall I go ahead", "Should I start", "Do you want me to proceed", "Ready to get started"])}${pick(["?", " with 1?", " or not?", "??", "?**", "?\")", "? ", "."])}`, turnFacts()],
  decideBacklogClose: () => [closing(), { claimed: many(brief, 4), related: many(brief, 4) }],
  decideSeededClose: () => [closing(), many(label, 7)],
  parseSkillWaivers: () => [closing()],
  lockedWaiverRequests: () => [closing(), facts()],
  decideSkillClose: () => [`${closing()}${chance(70) ? "\n**Scope met:** x\n<!-- marvin:scope-met -->" : ""}${chance(50) ? `\nSkill not used: ${pick(names().concat("ponytail"))} — not needed here` : ""}`, facts()],
  governText: () => [many(() => pick(["x", "\n", "é", "😀", "line of output ".repeat(20), "y".repeat(700), "z\n".repeat(300)]), 40).join(""), pick([null, "/d/tool-output/s/t.txt"])],
  classifyBashSourceAccess: () => [command(), pick(["/proj", "/proj/.marvin/worktrees/t"]), "/proj"],
  bashSearchTarget: () => [chance(95) ? { command: command() } : { command: 3 }, "/proj"],
  searchesWithoutPath: () => [command()],
  parseCommitCommand: () => [chance(20) ? command() : text(COMMIT_BITS, chance(10) ? 60 : 16, pick([" ", " ", ""]))],
  classifyShipDiff: () => [{ files: many(path, 7), changedLines: pick([0, 1, 50, 51, 900]), movedFrom: chance(30) ? many(path, 3) : [] }],
  matchAdrTrigger: () => ["/proj", chance(80) ? `/proj/${path()}` : path()],
  matchShipBoundary: () => [path()],
  sequenceToken: () => [path()],
  ruleMatches: () => [many(() => text(GLOB, 9), 3), path()],
};

// Where the two take the same facts in other shapes.
const ORIGINAL: Record<string, (args: any[]) => any> = {
  parseHandovers: ([t]) => [...F.parseHandovers(t)].map(([id, h]: any) => [id, h.who, h.reason]).sort((a: any, b: any) => (a[0] < b[0] ? -1 : 1)),
  parseSkillWaivers: ([t]) => [...parseWaivers(t)],
  decideTurnClose: ([t, f]) => F.decideTurnClose(t, f),
  governText: ([t, s]) => F.governText(t, s),
  ruleMatches: ([p, r]) => rulesModule.ruleMatches(p, r),
  openTodos: ([t]) => F.openTodos(t),
};
const brief_: any = await import(/* @vite-ignore */ `${R}/skill-brief.ts`);
const parseWaivers = brief_.parseSkillWaivers as (t: string) => Map<string, string>;

const port = spawn(process.env.HOOKS_BIN!, [], { env: process.env, stdio: ["pipe", "pipe", "inherit"] });
const answers = createInterface({ input: port.stdout })[Symbol.asyncIterator]();

test(`pure functions, seed ${SEED}`, { timeout: 3_600_000 }, async () => {
  const bad = new Map<string, number>();
  let calls = 0;
  const names = Object.keys(GENERATORS).filter((n) => !process.env.HOOKS_ONLY || n === process.env.HOOKS_ONLY);
  for (const name of names) {
    for (let i = 0; i < COUNT; i++) {
      const args = JSON.parse(JSON.stringify(GENERATORS[name]!(), (_k, v) => (typeof v === "string" ? v.toWellFormed() : v)));
      let want: any;
      try {
        const call = ORIGINAL[name] ?? ((a: any[]) => F[name](...a));
        const value = call(args);
        want = value === undefined ? null : JSON.parse(JSON.stringify(value, (_k, v) => (typeof v === "string" ? v.toWellFormed() : v)));
      } catch (error) {
        want = `the original threw: ${error}`;
      }
      port.stdin.write(`${JSON.stringify({ op: "pure", fn: name, args })}\n`);
      const line = await answers.next();
      if (line.done) throw new Error(`the port stopped on ${name} ${JSON.stringify(args)}`);
      const got = JSON.parse(line.value).output;
      calls++;
      if (!isDeepStrictEqual(want, got)) {
        bad.set(name, (bad.get(name) ?? 0) + 1);
        if (bad.get(name)! <= 2) process.stdout.write(`DIFF ${name}\nDIFF   args ${JSON.stringify(args).slice(0, 700)}\nDIFF   ts   ${JSON.stringify(want).slice(0, 500)}\nDIFF   rust ${JSON.stringify(got).slice(0, 500)}\n`);
      }
    }
  }
  process.stdout.write(`seed ${SEED}: pure functions ${names.length}, calls ${calls}, differences ${JSON.stringify(Object.fromEntries(bad))}\n`);
  port.stdin.end();
  if (bad.size) throw new Error("differences");
});
