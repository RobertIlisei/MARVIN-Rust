// The same turn histories to the original hooks and to the Rust port, each in
// its own copy of the same folders; every difference is reported with its input.
import { spawn } from "node:child_process";
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { isDeepStrictEqual } from "node:util";

import { test } from "vitest";

const R = "../../../sidecar/packages/runtime/src";
const design: any = await import(/* @vite-ignore */ `${R}/design-hooks.ts`);
const close: any = await import(/* @vite-ignore */ `${R}/turn-close-hook.ts`);
const advisor: any = await import(/* @vite-ignore */ `${R}/advisor-verdict.ts`);
const governor: any = await import(/* @vite-ignore */ `${R}/output-governor.ts`);
const nested: any = await import(/* @vite-ignore */ `${R}/nested-instructions.ts`);
const practice: any = await import(/* @vite-ignore */ `${R}/practice.ts`);
const metas: any = await import(/* @vite-ignore */ `${R}/session-meta.ts`);
const brief: any = await import(/* @vite-ignore */ `${R}/skill-brief.ts`);
const profiles: any = await import(/* @vite-ignore */ `${R}/skill-profiles.ts`);
const seeds: any = await import(/* @vite-ignore */ `${R}/plan-seed.ts`);
const spine: any = await import(/* @vite-ignore */ `${R}/plan-spine.ts`);
const planState: any = await import(/* @vite-ignore */ `${R}/plan-state.ts`);
const backlogStore: any = await import(/* @vite-ignore */ `${R}/backlog.ts`);

const DIR = process.env.HOOKS_DIR!;
const A = join(DIR, "a");
const B = join(DIR, "b");
const SEED = Number(process.env.HOOKS_SEED ?? 1);
const HISTORIES = Number(process.env.HOOKS_HISTORIES ?? 60);

// --- randomness ---
let state = SEED * 2654435761;
const rnd = (n: number) => {
  state = (state + 0x6d2b79f5) | 0;
  let t = Math.imul(state ^ (state >>> 15), 1 | state);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return (((t ^ (t >>> 14)) >>> 0) % n) | 0;
};
const pick = <T>(xs: readonly T[]): T => xs[rnd(xs.length)]!;
const chance = (percent: number) => rnd(100) < percent;
const some = <T>(xs: readonly T[], max: number) => Array.from({ length: rnd(max + 1) }, () => pick(xs));

// --- the port ---
const port = spawn(process.env.HOOKS_BIN!, [], {
  env: { ...process.env, HOME: join(B, "home"), MARVIN_DATA_DIR: join(B, "data") },
  stdio: ["pipe", "pipe", "inherit"],
});
const answers = createInterface({ input: port.stdout })[Symbol.asyncIterator]();
const mapTo = (value: unknown, from: string, to: string): any =>
  value === undefined ? undefined : JSON.parse(JSON.stringify(value).replaceAll(from, to));
async function rust(request: any): Promise<any> {
  port.stdin.write(`${JSON.stringify(mapTo(request, `${A}/`, `${B}/`))}\n`);
  const line = await answers.next();
  if (line.done) throw new Error(`the port stopped on ${JSON.stringify(request)}`);
  return mapTo(JSON.parse(line.value), `${B}/`, `${A}/`);
}

// --- what the original says on the console ---
let said: any[] = [];
const keep = (line: unknown) => {
  const text = String(line);
  if (text.startsWith("[marvin.telemetry] ")) said.push(JSON.parse(text.slice(19)));
};
const realLog = console.log;
console.log = keep;
console.info = keep;
console.warn = keep;

const ISO = /\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z/g;
const plain = (value: unknown) =>
  value === undefined
    ? null
    : JSON.parse(
        JSON.stringify(value, (key, v) => (key === "at" || key === "updatedAt" || key === "lastFiredAt" ? undefined : typeof v === "string" ? v.replace(ISO, "<time>").toWellFormed() : v)),
      );

const stats = { calls: 0, denies: 0, blocks: 0, rewrites: 0, context: 0, commits: 0, differences: 0 };
const kinds = new Map<string, number>();
function differ(what: string, request: unknown, want: unknown, got: unknown, history: number) {
  stats.differences++;
  if (stats.differences <= 12) {
    realLog(`DIFF seed ${SEED} history ${history} ${what}\nDIFF   input ${JSON.stringify(request)}\nDIFF   ts    ${JSON.stringify(want)}\nDIFF   rust  ${JSON.stringify(got)}`);
  }
}
function same(what: string, request: unknown, want: unknown, got: unknown, history: number) {
  if (!isDeepStrictEqual(plain(want), plain(got))) differ(what, request, plain(want), plain(got), history);
}

// --- folders: every write goes to both copies ---
const both = (path: string) => [path, path.replace(`${A}/`, `${B}/`)];
function write(path: string, text: string) {
  for (const p of both(path)) {
    mkdirSync(dirname(p), { recursive: true });
    writeFileSync(p, text.replaceAll(`${A}/`, p.startsWith(`${B}/`) ? `${B}/` : `${A}/`));
  }
}
const GIT_ENV = {
  ...process.env,
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@example.invalid",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@example.invalid",
  GIT_AUTHOR_DATE: "2026-01-01T00:00:00Z",
  GIT_COMMITTER_DATE: "2026-01-01T00:00:00Z",
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1",
};
function git(cwd: string, args: string[]) {
  for (const dir of both(cwd)) {
    try {
      execFileSync("git", ["-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main", ...args], { cwd: dir, env: GIT_ENV, stdio: "ignore" });
    } catch {
      // A step that does not apply here does not apply to either copy.
    }
  }
}
function read(path: string): string {
  return existsSync(path) ? readFileSync(path, "utf-8") : "";
}

// --- the generator ---
const FILES = [
  "src/a.ts", "src/b.ts", "src/c.tsx", "src/util/long.ts", "lib/x.py", "app/view.swift", "server/auth/login.ts", "src/permissions/check.ts",
  "migrations/0001_init.sql", "db/migrations/V20260101__one.sql", ".github/workflows/ci.yml", "Dockerfile", "docker-compose.yml",
  "scripts/deploy.sh", ".env", "config/credentials.json", "README.md", "docs/decisions/0001-first.md", "docs/decisions/0002-second.md",
  "package.json", "pnpm-lock.yaml", "src/a.test.ts", "src/with space.ts", "src/café.ts", "pkg/nested/deep/mod.ts", "pkg/nested/one.ts",
  "migrations/0002_mine.sql", "docs/decisions/0003-mine.md", "db/migrations/V20260102__mine.sql", "src/d.ts", "src/e.ts", "src/f.ts", "src/g.ts", "src/h.ts", "node_modules/dep/index.js", ".marvin/notes.md", ".marvin/plans/p.md",
];
const SKILLS = ["pr-review", "security-audit", "ponytail", "ponytail-review", "frontend-design", "Plugin:Ponytail", "test-driven-development", "unknown-one"];
const PROJECT_SKILLS = ["local-skill", "Deploy"];
const lines = (n: number, tag: string) => Array.from({ length: n }, (_, i) => `// ${tag} ${i}`).join("\n") + "\n";

type History = { id: number; root: string; cwd: string; project: string; session: string; spine: boolean };

async function setup(id: number): Promise<History> {
  const root = join(A, `p${id}`);
  for (const dir of both(root)) mkdirSync(dir, { recursive: true });
  git(root, ["init", "-q"]);
  for (const f of FILES) if (chance(60)) write(join(root, f), lines(pick([1, 3, 40, 70, 260]), f));
  write(join(root, ".gitignore"), "graphify-out/\n.marvin/\nnode_modules/\n");
  if (chance(70)) {
    const nodes = ["src/a.ts", "src/b.ts", "lib/x.py", "pkg/nested/one.ts", "app/view.swift"].map((f, i) => ({ id: `n${i}`, label: `sym${i}`, source_file: f }));
    write(join(root, "graphify-out/graph.json"), JSON.stringify({ nodes, links: [] }));
  }
  if (chance(40)) write(join(root, "pkg/CLAUDE.md"), "Package rules.\n@extra.md\n");
  if (chance(40)) write(join(root, "pkg/extra.md"), "Extra rules `@not.md`.\n");
  if (chance(40)) write(join(root, "pkg/nested/AGENTS.md"), "Nested agents.\n");
  if (chance(40)) write(join(root, ".claude/rules/ts.md"), pick(['---\npaths: src/**/*.ts, "lib/**"\n---\nTS rule.\n', "---\npaths:\n  - '*.{sql,yml}'\n  - pkg/\n---\nOther rule.\n", "no front matter\n", "---\npaths: [a, b\n---\nbroken\n"]));
  if (chance(50)) write(join(root, ".claude/skills/local-skill/SKILL.md"), "---\nname: local-skill\n---\n");
  if (chance(30)) write(join(root, ".claude/commands/Deploy.md"), "deploy\n");
  if (chance(40)) {
    const config: any = {};
    if (chance(50)) config.strict = true;
    if (chance(40)) config.optional = some(["ponytail", "pr-review"], 2);
    if (chance(30)) config.first = ["ponytail"];
    if (chance(30)) config.after_last_edit = ["ponytail-review", "pr-review"];
    write(join(root, ".marvin/skills.json"), JSON.stringify(config));
  }
  if (chance(20)) write(join(root, ".marvin/skill-profiles.json"), JSON.stringify({ profiles: [{ name: "ui", paths: ["app/**", "src/**"], skills: ["frontend-design"], first: ["frontend-design"] }] }));
  git(root, ["add", "-A"]);
  if (chance(90)) git(root, ["commit", "-qm", "base"]);
  let cwd = root;
  if (chance(35)) {
    cwd = join(root, ".marvin/worktrees/tab-a");
    git(root, ["worktree", "add", "-q", "-b", "marvin/tab/a", ".marvin/worktrees/tab-a"]);
    if (!existsSync(cwd)) cwd = root;
  }
  if (chance(35)) {
    const sib = join(root, ".marvin/worktrees/tab-b");
    git(root, ["worktree", "add", "-q", "-b", "marvin/tab/b", ".marvin/worktrees/tab-b"]);
    if (existsSync(sib)) {
      write(join(sib, pick(["migrations/0002_other.sql", "docs/decisions/0003-there.md", "db/migrations/V20260102__there.sql"])), "x\n");
      if (chance(50)) git(sib, ["add", "-A"]);
    }
  }
  const h = { id, root, cwd, project: `proj${id}`, session: `s${id}`, spine: chance(80) };
  if (h.spine) {
    const posture = { model: "m", advisorModel: null, personality: "marvin", permissionStrategy: "auto", thinkingMode: "high" };
    metas.upsertSessionMeta(h.project, h.session, { workDir: root, tree: { mode: "shared" }, posture });
    if (chance(60)) {
      const named = some(SKILLS.slice(0, 6), 3).map((s) => `\`${s}\`${chance(30) ? " (first)" : ""}`);
      const message = `${pick(["Do it.", "Build the thing."])}\n\n${named.length ? `Skills: ${named.join(", ")}\n` : ""}${chance(20) ? "Skills first: ponytail\n" : ""}`;
      brief.seedTurnSkills({ projectId: h.project, sessionId: h.session, message, turnId: "t0", isFirstTurn: () => true, workDir: root });
    }
    if (chance(55)) seeds.seedTurnSpine({ projectId: h.project, sessionId: h.session, message: pick(["## Steps\n1. Add the parser\n2. Run the tests\n3. Merge the branch\n", "Done when:\n- [ ] one\n- [ ] two\n- [ ] three\n- [ ] four\n- [ ] five\n"]), turnId: "t0" });
    share(h);
  }
  if (chance(30)) {
    for (let i = 0; i < rnd(4) + 1; i++) {
      const added = await backlogStore.addBacklogItem(root, {
        title: `Item ${i} about ${pick(FILES)}`,
        body: `See ${pick(FILES)} and ${pick(["ADR-0001", "marvin/tab/a", "nothing"])}.`,
        sessionId: h.session,
      });
      if (added.ok && chance(30)) await backlogStore.claimBacklogItem(root, added.item.id, { sessionId: h.session, branch: "b" });
    }
    if (existsSync(join(root, ".marvin"))) cpSync(join(root, ".marvin/backlog"), both(root)[1] + "/.marvin/backlog", { recursive: true, force: true });
    if (existsSync(join(root, ".marvin/backlog.md"))) cpSync(join(root, ".marvin/backlog.md"), `${both(root)[1]}/.marvin/backlog.md`);
  }
  return h;
}

// The session's meta and plan, written by the original, copied to the port.
function share(h: History) {
  const from = join(A, "data/sessions", h.project);
  if (!existsSync(from)) return;
  cpSync(from, join(B, "data/sessions", h.project), { recursive: true, force: true });
  for (const name of [`${h.session}.meta.json`]) {
    const path = join(B, "data/sessions", h.project, name);
    if (existsSync(path)) writeFileSync(path, read(path).replaceAll(`${A}/`, `${B}/`));
  }
}

function rules(h: History) {
  const now = "2026-01-01T00:00:00.000Z";
  const row = (id: string, extra: any) => ({
    id, fingerprint: id, title: id, tier: pick(["prompt", "nudge", "deny"]), trigger: null, message: `Message of ${id}.`,
    status: chance(85) ? "active" : "retired", scope: { projectId: chance(85) ? null : h.project },
    provenance: { findingId: "f", distinctSessions: 3, costTotal: 1, value: 1 },
    metrics: { fired: 0, lastFiredAt: null, bypasses: 0 }, createdAt: now, acceptedAt: now, updatedAt: now, ...extra,
  });
  const out: any[] = [];
  if (chance(70)) {
    for (const id of practice.BUILTIN_RULE_IDS) {
      if (chance(50)) out.push(row(id, { builtin: true, message: chance(25) ? `Own words for ${id}.` : "" }));
    }
  }
  const triggers = [
    { tool: "^Bash$", field: "command", pattern: "git\\s+push" },
    { tool: "Edit|Write", field: "file_path", pattern: "\\.sql$", requireSkillThisSession: ["ponytail"] },
    { tool: "^Bash$", boundaryPaths: true, requireSkillThisSession: ["security-audit"] },
    { tool: "^Bash$", field: "command", pattern: "commit", paths: ["db/migrations/**", "*.sql", "docs/"], requireSkillThisSession: ["frontend-design", "Plugin:ponytail"] },
    { tool: "TodoWrite", planShape: "horizontal" },
    { tool: "^Read$", conditions: [{ counter: "graphCallCount", op: pick(["eq", "lt", "gte"]), value: rnd(3) }] },
    { tool: "(", pattern: "x" },
    { tool: "Grep|Glob|Read", field: "file_path", pattern: "(?<!x)src(?=/)" },
  ];
  for (let i = 0; i < rnd(4); i++) out.push(row(`rule-${i}`, { trigger: pick(triggers), tier: pick(["prompt", "nudge", "deny", "deny"]) }));
  const text = JSON.stringify({ version: 1, rules: out });
  write(join(A, "data/practice/rules.json"), text);
  practice.__resetBuiltinCacheForTests();
}

const abs = (h: History, f: string) => join(chance(85) ? h.cwd : h.root, f);
function command(h: History): string {
  const f = () => pick(FILES);
  const q = (s: string) => (s.includes(" ") || chance(20) ? `'${s}'` : s);
  const reads = [`cat ${q(f())}`, `sed -n '1,${pick([20, 200, 201, 900])}p' ${q(f())}`, `head -n ${pick([5, 500])} ${q(f())}`, `tail ${q(f())}`, `grep -rn foo ${pick(["", ".", "src", "pkg/nested", q(f())])}`, `rg needle ${pick(["", "src/", "lib", "/etc"])}`, `find . -name '*.ts'`, `ls | grep x`, `cd src && cat a.ts`, `cat ${q(f())} | grep x`, `git grep -n foo`, `git grep -I foo -- src`, `git log --oneline | grep fix`, `wc -l src/a.ts`, `awk '{print $1}' src/a.ts`];
  const commits = [`git commit -m "x"`, `git commit -am x`, `git add -A && git commit -m x`, `git add ${q(f())} ${q(f())} && git commit -m x`, `cd . && git commit -m x`, `git -C ${h.cwd} commit -m x`, `git commit --amend --no-edit`, `git add . && git commit -qm "feat: y" && git log -1`, `git -c user.name=t commit -m x`, `FOO=1 git commit -m x`];
  const others = ["pkill -f node", "killall vitest", "kill $(pgrep node)", "kill 123", "npm test", "make check", "echo hi", "git status", "git push origin main", "cargo build 2>&1 | tail -5", "false", "rm -rf build", "git stash", "python3 - <<'EOF'\nprint(open('src/a.ts').read())\nEOF", "grep -q x", "cat <<EOF > src/a.ts\nx\nEOF"];
  return chance(25) ? commitForm(h) : pick([pick(reads), pick(reads), pick(commits), pick(commits), pick(others)]);
}
// Every way of writing a commit, and of only mentioning one.
function commitForm(h: History): string {
  const f = () => pick(FILES);
  const q = (s: string) => (s.includes(" ") || chance(20) ? `'${s}'` : s);
  const sub = pick(["src", "pkg/nested", "pkg", "docs", "migrations", "nowhere", "server/auth"]);
  const name = () => pick(["a.ts", "one.ts", "login.ts", "b.ts", "../src/a.ts", "./a.ts", ".", "deep/mod.ts", "0002_mine.sql", ":/", `:/${f()}`, join(h.cwd, f()), "*.ts", ""]);
  const add = pick(["", "git add -A && ", "git stage -u; ", `git add ${q(f())} && `, `git add ${q(name())} ${q(name())} > log 2>&1 && `]);
  const commit = pick(["git commit -m x", "git commit -am x", "git commit -amfix", "git commit --all -m x", `git commit -m x ${q(f())}`, `git commit -m m -- ${q(f())} ${q(f())}`, "git commit -F msg.txt --author 'A <a@b>'", "git --no-pager commit -m x", "git -c a.b=c -c d=e commit -qm y", "git-commit -m x", "/usr/bin/git commit -m x", "\\git commit -m x"]);
  const c = `${add}${commit}`;
  return pick([
    c, `FOO=1 ${c}`, `env X=1 git commit -m x`, `env -C ${sub} git commit -m x`, `command -p git commit -m x`, `timeout 60 ${commit}`, `sudo -u me ${commit}`,
    `( cd ${sub} && ${c} )`, `(cd ${sub} && ls) && ${c}`, `cd ${sub} && git add ${q(name())} && git commit -m x`, `cd ${sub} && git commit -m x ${q(name())}`, `cd ${sub}; git commit -am x`, `git -C ${sub} commit -m x`, `git --work-tree ${h.cwd} --git-dir ${h.cwd}/.git commit -m x`, `git -C /nowhere commit -m x`,
    `bash -c '${add}git commit -m x'`, `sh -lc "cd ${sub} && git commit -m x"`, `eval 'git commit -m x'`, `trap 'git commit -m x' EXIT`, `bash <<'EOF'\n${c}\nEOF`, `echo $(git commit -m x)`, `find . -maxdepth 0 -exec git commit -m x \\;`, `echo . | xargs git commit -m x`, `true | git commit -F -`, `if true; then ${c}; fi`, `for f in a b; do git commit -m $f; done`, `case x in a) ${commit};; esac`, `f() { ${commit}; }; f`,
    `ls # it's here\n${c} # isn't it`, `cd "$(git rev-parse --show-toplevel)" && ${c}`, `$(which git) commit -m x`, `echo "git commit"`, `grep -rn 'git commit' .`, `git log --grep commit`, `cat > notes <<'EOF'\ngit commit -m x\nEOF`, `command -v git commit`, `git commit -m x \\"a\\ "b`, `git \\\n  commit -m x`,
  ]);
}
function todos(): any {
  const status = () => pick(["pending", "in_progress", "completed"]);
  const content = () => pick(["[1] Add the parser", "[2] Run the tests", "[3] Merge the branch", "[1] database schema", "[2] database migration", "[3] API endpoints", "[4] UI screen", "[9] far", "untagged step", "[2.1] sub", "[1] one"]);
  return chance(5) ? "broken" : Array.from({ length: rnd(5) }, () => (chance(5) ? null : { content: content(), activeForm: "doing", status: status() }));
}
function call(h: History): { tool: string; input: any } {
  const f = () => abs(h, pick(FILES));
  const kind = rnd(100);
  if (kind < 30) return { tool: "Bash", input: { command: command(h), ...(chance(15) ? { description: "d" } : {}), ...(chance(10) ? { run_in_background: true } : {}) } };
  if (kind < 45) return { tool: "Read", input: { file_path: chance(10) ? pick(FILES) : f(), ...(chance(20) ? { offset: 1, limit: pick([10, 400]) } : {}) } };
  if (kind < 52) return { tool: pick(["Grep", "Glob"]), input: { pattern: pick(["foo", "**/*.ts", "src/*"]), ...(chance(60) ? { path: chance(20) ? "/etc" : abs(h, pick(["src", "pkg", ".", "lib"])) } : {}) } };
  if (kind < 66) return { tool: pick(["Edit", "Write", "Edit", "Write", "NotebookEdit"]), input: chance(5) ? {} : { file_path: chance(15) ? pick([...FILES, "/tmp/out.txt", "../up.ts", "..hidden/x.ts", "policy.ts"]) : f(), old_string: "a", new_string: "b", content: "c" } };
  if (kind < 72) return { tool: "Skill", input: { skill: pick([...SKILLS, ...PROJECT_SKILLS, "LOCAL-SKILL", "deploy", "plugin:pr-review"]) } };
  if (kind < 77) return { tool: "TodoWrite", input: { todos: todos() } };
  if (kind < 85) return { tool: pick(["Agent", "Task"]), input: { subagent_type: pick(["advisor", "scout", "general-purpose"]), description: pick(["advisor: the schema", "look around", "Advisor: auth"]), prompt: "p", ...(chance(15) ? { run_in_background: true } : {}) } };
  if (kind < 95) return { tool: `mcp__marvin-graph__graph_${pick(["search", "summary", "change_impact", "neighbors", "affected"])}`, input: { query: "q" } };
  return { tool: pick(["mcp__marvin-control__run_background_job", "WebFetch", "mcp__marvin-memory__remember"]), input: { command: command(h), url: "u" } };
}
const VERDICTS = [
  "## Verdict\ngo", "## Verdict\n**reject** — no", "**Verdict: go-with-caveats**\n1. keep the index small. Then more text that goes on and on to make a long caveat sentence here.\n2. add a test; also this\n",
  "```marvin-verdict\nverdict: go-with-caveats\ncaveats:\n- first one\n  continued\n- second one\n```\n", "```marvin-verdict\nverdict: reject\n```", "```marvin-verdict\nverdict: go\n```",
  "Async agent launched successfully. agentId: abc123def", "nothing to say", "### verdict\ngo with caveats (1) one thing here (2) another thing there. But overall fine.", "## Verdict\n\n",
];
function response(tool: string, h: History): unknown {
  const long = lines(pick([1, 200, 400, 900]), "out é 😀");
  if (tool === "Bash") return chance(5) ? "text" : { stdout: chance(60) ? "ok\n" : long, stderr: chance(10) ? long : "", interrupted: false };
  if (tool === "Agent" || tool === "Task") return chance(50) ? { content: [{ type: "text", text: pick(VERDICTS) }] } : pick(VERDICTS);
  if (tool.startsWith("mcp__marvin-graph__")) {
    const text = pick([`${join(h.root, "src/a.ts")}:L12 src/b.ts pkg/nested/one.ts`, "nothing", "see lib/x.py, app/view.swift:40", JSON.stringify({ source_file: "src/c.tsx" })]);
    return chance(70) ? [{ type: "text", text }] : { content: [{ type: "text", text }] };
  }
  return { ok: true };
}
const MET = "\n<!-- marvin:scope-met -->";
const BASE_MESSAGES = [
  "Done. **Scope met:** the parser is in. Anything else, or should I stop?", "**Scope met:** all.\nSkill not used: ponytail — nothing to cut here", "Scope met: done\n- **Skill not used:** `pr-review` - docs only change",
  "I will continue with the next step.", "Shall I go ahead?", "Should I proceed with the plan or stop?", "Ready to start?", "Which one do you want?", "Scope not met: the tests fail.", "I am waiting on your approval to deploy.",
  "The job runs in the background; I will report when it ends.", "", "Fixed it.\n\nWant me to get started?", "**Scope met:** done.\n\nHanded over: item-0 to the next tab — it is theirs",
];
const MESSAGES = [...BASE_MESSAGES, ...BASE_MESSAGES.filter((m) => /scope met/i.test(m)).flatMap((m) => [m + MET, m + MET, m + MET])];

// --- one history ---
async function history(id: number) {
  const h = await setup(id);
  const mode = pick(["enforce", "enforce", "enforce", "measure", "off"]);
  process.env.MARVIN_DESIGN_HOOKS = mode;
  const sessionId = chance(90) ? h.session : undefined;
  const turns = 1 + rnd(3);
  rules(h);
  for (let t = 0; t < turns; t++) {
    const turnId = `turn-${id}-${t}`;
    if (t > 0 && chance(20)) rules(h);
    const spineSession = h.spine ? { projectId: h.project, sessionId: h.session } : undefined;
    const orientedEarlier = chance(15);
    const advisorModel = chance(50) ? "claude-x" : undefined;
    const designCtx = design.createTurnDesignContext(turnId, h.root, { sessionCwd: h.cwd, spineSession, orientedEarlier });
    const key = turnId;
    const setupRequest = { op: "turn", key, turnId, cwd: h.root, sessionCwd: h.cwd, spine: h.spine ? [h.project, h.session] : null, orientedEarlier, mode, sessionId: sessionId ?? null, advisorModel: advisorModel ?? null, governor: true };
    await rust(setupRequest);
    const pre = design.makeDesignHooksPreToolUse({ cwd: h.root, turnId, designCtx });
    const posts = [
      governor.makeOutputGovernorPostToolUse({ marvinSessionId: sessionId ?? "unscoped", turnId }),
      advisor.makeAdvisorVerdictPostToolUse({ workDir: h.root, marvinSessionId: sessionId ?? "unscoped", turnId, advisorModel }),
      nested.makeNestedInstructionsPostToolUse({ sessionKey: sessionId ?? turnId, cwd: h.cwd }),
    ];
    let lastTodos: unknown;
    let asked = false;
    const stop = close.makeTurnCloseStopHook({
      turnId,
      facts: () => turnFacts(),
      backlog: async () => close.backlogCloseCandidates(await backlogStore.listBacklog(h.root), sessionId ?? "", [...designCtx.editedFilesThisTurn]),
      skills: () => (spineSession ? profiles.skillCloseFactsWithProfiles(h.project, h.session, h.root) : null),
      onSkillBlock: () => {
        if (spineSession) {
          brief.noteSkillBlock(h.project, h.session);
          profiles.noteProfileBlock(h.project, h.session, true);
        }
      },
      onWaiverRequest: (requests: any) => {
        if (spineSession) profiles.noteWaiverRequests(h.project, h.session, requests);
      },
      onFired: () => {},
    });
    const machineTurn = chance(10);
    const agentMode = pick(["agent", "agent", "agent", "plan", "ask"]);
    const planNow = () => (spineSession ? planState.readPlanState(h.project, h.session) : { ok: false });
    const seededOpen = (): string[] => {
      const ps: any = planNow();
      return ps.ok && ps.state ? seeds.seededOpenSteps(ps.state) : [];
    };
    function turnFacts() {
      const ps: any = planNow();
      const applied = ps.ok && ps.state && lastTodos !== undefined ? spine.applyTodosToSpine(ps.state, lastTodos, "2026-01-01T00:00:00.000Z").state : ps.state;
      return {
        mutations: designCtx.mutationCount,
        lastTodos,
        machineTurn,
        planOpenSteps: lastTodos === undefined && ps.ok && ps.state ? guard.openPlanSteps(ps.state) : [],
        todoWrittenThisTurn: lastTodos !== undefined,
        seededOpenSteps: ps.ok && ps.state ? seeds.seededOpenSteps(applied) : [],
        mode: agentMode,
        askedUserQuestion: asked,
        seededStepCount: ps.ok && ps.state ? seeds.seededStepCount(ps.state) : 0,
      };
    }

    const steps = 3 + rnd(20);
    const reading = chance(20);
    let previous: { tool: string; input: any } | null = null;
    for (let s = 0; s < steps; s++) {
      // The world moves between calls.
      if (chance(30)) {
        const f = join(h.cwd, pick(FILES));
        const op = rnd(14);
        if (op < 6) write(f, lines(pick([1, 10, 60, 120]), `v${s}`));
        else if (op === 6) for (const p of both(f)) rmSync(p, { force: true });
        else if (op === 7) git(h.cwd, ["add", "-A"]);
        else if (op === 8) git(h.cwd, ["commit", "-qam", `c${s}`]);
        else if (op === 9) git(h.cwd, ["mv", pick(FILES), pick([...FILES, "docs/moved.md"])]);
        else if (op === 10) for (let i = 0; i < 4; i++) write(join(h.cwd, pick(["src", "pkg/nested", "bulk", "docs/decisions", "migrations"]), pick([`n${i}.ts`, `000${i}_x.sql`, `000${i}-y.md`, `é ${i}.ts`])), lines(pick([1, 30]), "n"));
        else if (op === 11) for (const p of both(join(h.cwd, pick(["src/link", "link.ts", "pkg/link"])))) {
          mkdirSync(dirname(p), { recursive: true });
          try { symlinkSync(pick(["a.ts", "/nowhere", "."]), p); } catch { /* there already */ }
        }
        else if (op === 12 && chance(8)) for (let i = 0; i < 520; i++) write(join(h.cwd, "bulk", `${"n".repeat(200)}${i}.ts`), "x\n");
        else if (op === 13) { git(h.cwd, ["add", "-A"]); git(h.cwd, ["commit", "-qm", "tab"]); write(f, lines(2, `again${s}`)); git(h.cwd, ["add", "-A"]); }
      }
      // A repeat of the call just made: the once-per-target rules.
      const c = previous && chance(20) ? previous : reading && chance(80) ? { tool: "Read", input: { file_path: join(h.cwd, pick(FILES)) } } : call(h);
      previous = c;
      if (c.tool === "TodoWrite") lastTodos = c.input.todos;
      if (chance(3)) asked = true;
      if (c.tool === "Bash" && /git .*commit/.test(c.input.command ?? "")) stats.commits++;
      const toolUseId = chance(95) ? `tu-${id}-${t}-${s}` : undefined;
      const agent = chance(8) ? { agent_id: "agent-1" } : {};
      const input = { hook_event_name: "PreToolUse", session_id: "sdk", cwd: h.cwd, tool_name: c.tool, tool_input: c.input, tool_use_id: toolUseId, ...agent };
      stats.calls++;
      said = [];
      const want = await pre(input, toolUseId, { signal: new AbortController().signal });
      const request = { op: "pre", key, input, seededOpen: seededOpen() };
      const got = await rust(request);
      compare("pre", request, want, got, h);
      const denied = want?.hookSpecificOutput?.permissionDecision === "deny";
      if (denied) stats.denies++;
      if (want?.hookSpecificOutput?.updatedInput) stats.rewrites++;
      if (denied) continue;
      if (chance(12)) {
        const failed = { ...input, hook_event_name: "PostToolUseFailure", error: pick(["Exit code 1\nboom", "Exit code 127", "timed out"]) };
        design.noteBashFailure(designCtx, c.tool, c.input);
        await rust({ op: "failed", key, input: failed });
        continue;
      }
      const after = { ...input, hook_event_name: "PostToolUse", tool_response: response(c.tool, h) };
      said = [];
      let out: any = {};
      for (const hook of posts) {
        const one = await hook(after, toolUseId, { signal: new AbortController().signal });
        if (one && Object.keys(one).length) out = one;
      }
      design.noteGraphResult(designCtx, c.tool, (after as any).tool_response);
      const postRequest = { op: "post", key, input: after };
      const gotPost = await rust(postRequest);
      if (toolUseId === undefined) {
        // The governor names the file itself when the event has no id.
        const anonymous = (v: any) => JSON.parse(JSON.stringify(v).replace(/tool-output\/([^/]+)\/[^ "\\]+\.txt/g, "tool-output/$1/x.txt").replace(/"toolUseId":"[^"]*"/g, '"toolUseId":"x"'));
        said = anonymous(said);
        compare("post", postRequest, anonymous(out), anonymous(gotPost), h);
      } else compare("post", postRequest, out, gotPost, h);
      if (out?.hookSpecificOutput?.additionalContext) stats.context++;
      if (chance(4)) {
        said = [];
        design.recordAllowedTool(designCtx, "mcp__marvin-graph__graph_search", { query: "q" });
        const request = { op: "record", key, tool: "mcp__marvin-graph__graph_search", input: { query: "q" } };
        compare("record", request, {}, await rust(request), h);
      }
    }
    // The close, asked a few times as a blocked turn is.
    const closes = 1 + rnd(4);
    for (let i = 0; i < closes; i++) {
      const message = pick(MESSAGES);
      const stopHookActive = i > 0;
      const request = { op: "close", key, message, stopHookActive, sessionId: sessionId ?? "", facts: turnFacts() };
      said = [];
      const want = await stop({ hook_event_name: "Stop", session_id: "sdk", cwd: h.cwd, last_assistant_message: message, stop_hook_active: stopHookActive } as any, undefined, { signal: new AbortController().signal });
      compare("close", request, want, await rust(request), h);
      if ((want as any)?.decision === "block") stats.blocks++;
    }
    said = [];
    design.logDesignTurnSummary(designCtx);
    const summary = said.at(-1);
    const got = await rust({ op: "summary", key });
    same("summary", { key, mode }, summary ? { ...summary, at: undefined, kind: undefined } : null, got.output ? { ...got.output, at: undefined, kind: undefined } : null, id);
    design.clearTurnDesignContext(turnId);
    if (h.spine) {
      same("meta", { key }, metas.readSessionMeta(h.project, h.session), mapTo(JSON.parse(read(join(B, "data/sessions", h.project, `${h.session}.meta.json`)) || "null"), `${B}/`, `${A}/`), id);
    }
  }
  const counters = (side: string) => JSON.parse(read(join(side, "data/practice/rules.json")) || '{"rules":[]}').rules.map((r: any) => [r.id, r.metrics.fired, r.metrics.bypasses]);
  same("rule counters", { history: id }, counters(A), counters(B), id);
  const caveats = (dir: string) => read(join(dir, ".marvin/advisor-caveats.md"));
  same("caveats file", { history: id }, caveats(h.root), caveats(both(h.root)[1]!), id);

  function compare(what: string, request: any, want: any, got: any, h: History) {
    const telemetry = said.filter((e) => e.kind);
    const effects: any[] = got.effects ?? [];
    same(`${what} output`, request, want ?? {}, got.output ?? {}, h.id);
    const theirs = plain(telemetry);
    const ours = plain(effects.filter((e) => e.telemetry).map((e) => e.telemetry));
    same(`${what} telemetry`, request, theirs, ours, h.id);
    for (const e of theirs ?? []) kinds.set(e.kind, (kinds.get(e.kind) ?? 0) + 1);
    const audit = join(h.root, ".marvin/auto-audit.jsonl");
    const entries = read(audit).split("\n").filter(Boolean).map((l) => JSON.parse(l));
    const mine = effects.filter((e) => e.audit).map((e) => e.audit);
    const fresh = entries.slice(seen.get(h.id) ?? 0);
    seen.set(h.id, entries.length);
    same(`${what} audit`, request, fresh.map((e) => [e.tool, e.reason, e.toolUseId]), mine.filter((e) => ["Edit", "Write", "Bash"].includes(e.tool)).map((e) => [e.tool, e.reason, e.toolUseId]), h.id);
    said = [];
  }
}
const seen = new Map<number, number>();
const guard: any = await import(/* @vite-ignore */ `${R}/workflow-guard.ts`);

test(`seed ${SEED}`, { timeout: 3_600_000 }, async () => {
  for (let i = 1; i <= HISTORIES; i++) {
    await history(SEED * 1000 + i);
    if (i % 10 === 0 || i === HISTORIES) realLog(`seed ${SEED}: ${i}/${HISTORIES} histories, ${JSON.stringify(stats)}`);
    if (stats.differences > 40) break;
  }
  realLog(`seed ${SEED}: telemetry kinds ${JSON.stringify(Object.fromEntries([...kinds].sort()))}`);
  port.stdin.end();
  if (stats.differences) throw new Error(`${stats.differences} differences`);
});
