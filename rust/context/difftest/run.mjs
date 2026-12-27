// The TypeScript original against marvin-context, on invented projects.
//   sh rust/context/difftest/run.sh [first-seed] [seeds] [projects-per-seed]
import { execFileSync, spawn } from "node:child_process";
import {
  chmodSync, cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, readlinkSync,
  rmSync, statSync, symlinkSync, utimesSync, writeFileSync,
} from "node:fs";
import { dirname, join, relative } from "node:path";
import { createInterface } from "node:readline";

const { SIDE, REPO, WORK, BIN } = process.env;
const SEED = Number(process.env.SEED ?? 1);
const COUNT = Number(process.env.COUNT ?? 30);
const HOME = process.env.HOME;
const DATA = process.env.MARVIN_DATA_DIR;

const load = (path) => import(`${SIDE}/${path}`);
const [context, orchestrator, core, nav, obsidian, skillsPlugin, route, projects] = await Promise.all([
  load("packages/project-context/src/index.ts"),
  load("src/lib/turn-orchestrator.ts"),
  load("packages/runtime/src/core-skills.ts"),
  load("packages/runtime/src/code-nav.ts"),
  load("packages/runtime/src/obsidian-mcp.ts"),
  load("packages/runtime/src/project-skills-plugin.ts"),
  load("src/app/api/context/route.ts"),
  load("packages/runtime/src/projects.ts"),
]);
const next = await import(`${SIDE}/node_modules/next/server.js`);
const { NextRequest } = next.default ?? next;

const out = process.stdout.write.bind(process.stdout);
process.stdout.write = () => true;
console.log = console.warn = console.info = console.error = () => {};

// ── the port ──
const child = spawn(BIN, [], { cwd: process.cwd(), stdio: ["pipe", "pipe", "inherit"] });
const waiting = [];
createInterface({ input: child.stdout }).on("line", (line) => waiting.shift()?.(JSON.parse(line).answer));
const port = (q) =>
  new Promise((res) => {
    waiting.push(res);
    child.stdin.write(`${JSON.stringify(q)}\n`);
  });

// ── chance ──
let state = (SEED * 2654435761) >>> 0 || 1;
const rand = () => {
  state ^= state << 13; state >>>= 0;
  state ^= state >>> 17;
  state ^= state << 5; state >>>= 0;
  return state / 4294967296;
};
const chance = (p) => rand() < p;
const pick = (list) => list[Math.floor(rand() * list.length)];
const count = (max) => Math.floor(rand() * (max + 1));

// ── files ──
const put = (root, rel, body) => {
  const path = join(root, rel);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, body);
  return path;
};
const link = (root, rel, to) => {
  const path = join(root, rel);
  mkdirSync(dirname(path), { recursive: true });
  try { symlinkSync(to, path); } catch {}
};
const stamp = (path, at) => utimesSync(path, at, at);

const WORDS = ["build", "test", "deploy", "café", "naïve", "𝔘𝔫𝔦", "— dash", "`code`", "  spaced ", "tab\there",
  "rule", "gate", "é̂", "line\u2028break", "nbsp\u00a0x", "@nobody", "x".repeat(130), "😀😀"];
const line = () => Array.from({ length: 1 + count(8) }, () => pick(WORDS)).join(" ");
const prose = (n) => Array.from({ length: n }, line).join(pick(["\n", "\n", "\r\n"]));

function instructions(root, outside) {
  const imports = () => pick([
    "@AGENTS.md", "@docs/more.md", "see @docs/more.md now", "`@docs/more.md`", "@missing.md", "@.",
    "@docs/loop-a.md", `@${join(outside, "secret.md")}`, "@out-link.md", "```\n@docs/more.md\n```",
    "~~~\n@docs/more.md", "@docs/deep1.md", "@CLAUDE.md",
  ]);
  const body = () => `${prose(1 + count(6))}\n${chance(0.7) ? imports() : ""}\n${prose(count(3))}`;
  if (chance(0.6)) put(root, "CLAUDE.md", body());
  if (chance(0.2)) put(root, ".claude/CLAUDE.md", body());
  if (chance(0.2)) put(root, "CLAUDE.local.md", body());
  if (chance(0.5)) {
    const own = existsSync(join(root, "CLAUDE.md")) && chance(0.5)
      ? `${readFileSync(join(root, "CLAUDE.md"), "utf8")}\n${line()}` : body();
    put(root, "AGENTS.md", own);
  }
  if (chance(0.1)) put(root, ".claude/AGENTS.md", body());
  put(root, "docs/more.md", `more\n${chance(0.4) ? imports() : line()}`);
  put(root, "docs/loop-a.md", "a @loop-b.md");
  put(root, "docs/loop-b.md", "b @loop-a.md @more.md");
  for (let i = 1; i <= 6; i++) put(root, `docs/deep${i}.md`, `level ${i} @deep${i + 1}.md`);
  link(root, "out-link.md", join(outside, "secret.md"));
  const heads = ["", "---\npaths: src/**\n---\n", "---\npaths:\n  - \"*.ts\"\n---\n", "---\npaths: [a, b]\n---\n",
    "---\npaths: |\n---\n", "---\npaths: [a\n---\n", "---\nopen\n", "---\r\ntitle: x\r\n---\r\n", "\ufeff---\n---\n",
    "---\npaths:\n  nested: 1\n---\n", "---\n---x\n---\n"];
  for (let i = count(3); i > 0; i--) put(root, `.claude/rules/${pick(["", "sub/"])}r${i}.md`, pick(heads) + body());
  if (chance(0.08)) link(root, ".claude/rules/away", outside);
  if (chance(0.05)) link(root, ".claude/rules/away.md", join(outside, "secret.md"));
  if (chance(0.03)) put(root, ".claude/rules/big.md", "x".repeat(300_000));
}

function indexes(root) {
  for (const name of ["PROJECT_STATUS.md", "BUSINESS_OVERVIEW.md", "README.md"]) {
    if (chance(0.4)) put(root, name, chance(0.05) ? "  \n " : chance(0.05) ? prose(9000) : prose(1 + count(5)));
  }
  if (chance(0.15)) put(root, "README.md", Buffer.from([35, 32, 255, 254, 195, 40, 13, 10, 237, 160, 128, 65]));
  if (chance(0.5)) {
    const dir = pick(["docs/adr", "docs/adrs", "docs/decisions"]);
    const n = chance(0.3) ? 20 + count(12) : 1 + count(6);
    for (let i = 0; i < n; i++) {
      const name = pick([`${String(i).padStart(4, "0")}-x.md`, `${i}-y.md`, `INDEX${i}.md`, `12345-z${i}.md`]);
      const head = pick([`# ${line()}`, `## ${line()}  `, "no heading", `#### deep`, `\n\n# late ${i}\r\n`, "#\ttab\ttitle", `# a\rb`, "# x"]);
      stamp(put(root, `${dir}/${name}`, `${head}\n${line()}`), 1_700_000_000 + count(50) * 100);
    }
    if (chance(0.2)) put(root, `${dir}/note.txt`, "no");
    if (chance(0.1)) mkdirSync(join(root, dir, "folder.md"), { recursive: true });
  }
  if (chance(0.6)) {
    const many = chance(0.5);
    const lines = Array.from({ length: many ? 30 + count(30) : 1 + count(3) }, (_, i) => `- [f${i}](memory/f${i}.md) — ${line()}`);
    put(root, ".marvin/memory.md", `# Project Memory Index\n\n${lines.join(pick(["\n", "\r\n"]))}\n`);
    const facts = chance(0.8) ? count(9) : 0;
    for (let i = 0; i < facts; i++) {
      const name = pick([`f${i}`, `F${i}`, `é${i}`, `_f${i}`, `f-${i}`]);
      const front = pick([`---\nname: ${line()}\ndescription: ${line()}\n---\n`, `---\ndescription: ${"d".repeat(100 + count(20))}\n---\n`,
        "name:\n  next line\ndescription:\n", "no front", `name: a\r\ndescription: ${"😀".repeat(60)}\r\n`]);
      stamp(put(root, `.marvin/memory/${name}.md`, front + line()), 1_700_000_000 + count(4));
    }
  }
  if (chance(0.4)) {
    const items = Array.from({ length: chance(0.4) ? 200 : 1 + count(4) }, () => `- [ ] ${line()}`);
    put(root, ".marvin/backlog.md", chance(0.15) ? "# Backlog\n_No open backlog items._\n" : `# Backlog\n${items.join("\n")}`);
  }
  if (chance(0.3)) put(root, "graphify-out/reflections/LESSONS.md", chance(0.4) ? prose(600) : prose(3));
}

function stack(root) {
  if (chance(0.5)) {
    put(root, "package.json", JSON.stringify({ dependencies: Object.fromEntries(
      ["react", "next", "vite", "express", "typescript", "vitest", "prisma", "tailwindcss"].filter(() => chance(0.3)).map((d) => [d, "1"])) }));
  }
  if (chance(0.15)) put(root, "pom.xml", "<project><parent>spring-boot-starter-parent</parent>postgresql flyway</project>");
  if (chance(0.15)) put(root, "Cargo.toml", "[dependencies]\ntokio=1\naxum=1\n");
  if (chance(0.15)) put(root, "docs/glossary.md", "invoice farm parcel patient order payment");
  for (let i = count(5); i > 0; i--) put(root, `src/f${i}.ts`, "x\n");
  if (chance(0.3)) put(root, ".graphifyignore", pick(["node_modules\n", ""]));
  if (chance(0.3)) put(root, ".marvin/skills.md", "audited\n");
  if (chance(0.35)) {
    const nodes = Array.from({ length: 1 + count(30) }, (_, i) => ({ id: `n${i}`, label: pick([`Node ${i}`, line()]), community: count(8), ...(chance(0.3) ? { community_name: `Name ${count(3)}` } : {}) }));
    const links = Array.from({ length: count(60) }, () => ({ source: pick(nodes).id, target: pick(nodes).id, relation: "calls" }));
    const graph = put(root, "graphify-out/graph.json", chance(0.08) ? "{not json" : JSON.stringify({ nodes, links }));
    if (chance(0.4)) stamp(graph, 1_600_000_000);
  }
}

function skills(root) {
  rmSync(join(HOME, ".claude"), { recursive: true, force: true });
  rmSync(join(DATA, "practice"), { recursive: true, force: true });
  for (const [base, names] of [[join(HOME, ".claude/skills"), ["pdf", "pr-review", "zeta", "security-audit"]], [join(root, ".marvin/skills"), ["local-a", "B-local", "test-driven-development"]]]) {
    for (const name of names) {
      if (!chance(0.25)) continue;
      put(base, `${name}/SKILL.md`, pick([`---\nname: ${name}\ndescription: does ${name}\n---\nbody`, "no frontmatter", `---\nname: other\ndescription: d\n---\n`, `---\nname: ${name}\n---\n`]));
    }
  }
  if (chance(0.2)) put(root, ".marvin/skills.json", JSON.stringify({ enabled: ["pdf", "local-a"].filter(() => chance(0.5)) }));
  if (chance(0.3)) {
    const id = projects.slugifyWorkDir(root);
    put(DATA, "practice/rules.json", JSON.stringify({ version: 1, rules: Array.from({ length: 1 + count(3) }, (_, i) => ({
      id: `r${i}`, fingerprint: `r${i}`, title: `Title ${line()}`, message: line(), tier: pick(["prompt", "prompt", "nudge"]),
      status: pick(["active", "active", "retired"]), scope: { projectId: pick([null, id, "other"]) }, trigger: null,
      createdAt: "2026-01-01T00:00:00.000Z", updatedAt: "2026-01-01T00:00:00.000Z", evidence: [],
    })) }));
  }
}

// ── comparing ──
let compared = 0;
const differences = [];
const same = (what, input, a, b) => {
  compared++;
  const [x, y] = [JSON.stringify(a), JSON.stringify(b)];
  if (x === y) return true;
  let at = 0;
  while (x[at] === y[at]) at++;
  differences.push({ what, input, at, ts: x.slice(Math.max(0, at - 120), at + 160), rs: y.slice(Math.max(0, at - 120), at + 160) });
  return false;
};
/** Every file under `dir`: bytes, link targets, never following a link. */
function tree(dir, base = dir, into = {}) {
  if (!existsSync(dir)) return into;
  for (const name of readdirSync(dir).sort()) {
    const path = join(dir, name);
    const st = lstatSync(path);
    const rel = relative(base, path);
    if (st.isSymbolicLink()) into[rel] = `-> ${readlinkSync(path)}`;
    else if (st.isDirectory()) { into[`${rel}/`] = ""; tree(path, base, into); }
    else into[rel] = readFileSync(path).toString("base64");
  }
  return into;
}

const outside = join(WORK, "outside");
put(outside, "secret.md", "OUTSIDE SECRET\n");
put(outside, "rule.md", "outside rule\n");

// ── links ──
put(outside, "package.json", '{"dependencies":{"express":"1"}}');
put(outside, "memory.md", "- OUTSIDE FACT GDPR multi-tenant\n");
put(outside, "0001-away.md", "# Away decision\n");
put(outside, "graph.json", '{"nodes":[{"id":"a","label":"AWAY"}],"links":[]}');
const LINKED = [
  "README.md", "PROJECT_STATUS.md", "BUSINESS_OVERVIEW.md", "CLAUDE.md", "CLAUDE.local.md", "AGENTS.md",
  ".claude/CLAUDE.md", ".claude/AGENTS.md", ".marvin/memory.md", ".marvin/backlog.md", ".marvin/memory", ".marvin/memory/f0.md",
  "graphify-out/reflections/LESSONS.md", "graphify-out/graph.json", "graphify-out", "docs/adr", "docs/decisions",
  "docs/adr/0009-linked.md", "docs/more.md", "docs", "package.json", "pom.xml", "Cargo.toml", "Package.swift",
  "macos/Package.swift", "go.mod", "Gemfile", "pyproject.toml", ".claude", ".claude/rules", "src",
];
/** Turn some paths of the project into links: out of it, inside it, or to nothing. */
function scatterLinks(root) {
  if (!chance(0.6)) return;
  put(root, "kept/inside.md", "# Inside\nKEPT TEXT @nothing\n");
  for (let i = 1 + count(chance(0.1) ? 30 : 4); i > 0; i--) {
    const rel = pick(LINKED);
    const folder = ["docs/adr", "docs/decisions", ".marvin/memory", "docs", ".claude", ".claude/rules", "src", "graphify-out"].includes(rel);
    const file = rel.split("/").pop();
    const away = folder ? outside
      : join(outside, existsSync(join(outside, file)) ? file : file.endsWith(".md") ? "secret.md" : "package.json");
    const to = pick([away, away, away, join(root, folder ? "kept" : "kept/inside.md"), join(root, "gone")]);
    try { rmSync(join(root, rel), { recursive: true, force: true }); link(root, rel, to); } catch {}
  }
}
/** Sometimes the project is a tab's worktree, or keeps `.marvin` elsewhere. */
function arrange(root, name) {
  if (chance(0.15) && existsSync(join(root, ".marvin"))) {
    const kept = join(WORK, "kept", name);
    rmSync(kept, { recursive: true, force: true });
    mkdirSync(dirname(kept), { recursive: true });
    cpSync(join(root, ".marvin"), kept, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
    rmSync(join(root, ".marvin"), { recursive: true, force: true });
    symlinkSync(kept, join(root, ".marvin"));
    if (chance(0.5)) link(root, "README.md", join(kept, "memory.md"));
    return root;
  }
  if (!chance(0.2)) return root;
  const tab = join(root, ".marvin/worktrees/tab-a");
  mkdirSync(tab, { recursive: true });
  for (const rel of ["README.md", "CLAUDE.md", "docs", "graphify-out", "package.json"]) {
    if (existsSync(join(root, rel))) {
      if (chance(0.7)) link(tab, rel, join(root, rel));
      else cpSync(join(root, rel), join(tab, rel), { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
    }
  }
  for (let i = 0; i < 4; i++) put(tab, `s${i}.txt`, "x");
  return tab;
}

const registered = [];
const register = (root) => {
  registered.push({ id: projects.slugifyWorkDir(root), name: "p", workDir: root, createdAt: "2026-01-01T00:00:00.000Z", lastOpenedAt: null });
  put(DATA, "projects.json", JSON.stringify({ version: 1, projects: registered }));
};

async function compareProject(root, name) {
  register(root);
  for (const first of [true, false]) {
    const ts = await context.buildProjectContext({ workDir: root, firstMessage: first }).catch(() => ({ text: "", breakdown: [] })); // as both callers do
    ts.text = ts.text.toWellFormed(); // a Rust string holds no half pair
    same("context", `${name} first=${first}`, ts, await port({ op: "context", workDir: root, first }));
  }
  for (const personality of ["marvin", "neutral", "ultron"]) {
    for (const skip of [false, true]) {
      const ts = await orchestrator.buildTurnSystemPrompt({ workDir: root, personality, skipProjectContext: skip });
      same("prompt", `${name} ${personality} skip=${skip}`, ts.toWellFormed(), await port({ op: "prompt", workDir: root, personality, skip }));
    }
  }
  for (const query of [`workDir=${encodeURIComponent(root)}&model=${pick(["", "claude-sonnet-5", "x[1m]", "%20"])}&personality=${pick(["marvin", "neutral", "ultron", "??", ""])}`,
    pick(["", "workDir=%20", "workDir=relative", "workDir=%2Fnot%2Fregistered"])]) {
    const res = await route.GET(new NextRequest(`http://127.0.0.1:1/api/context?${query}`));
    same("route", `${name} ?${query}`, { status: res.status, body: await res.text() }, await port({ op: "route", workDir: root, query }));
  }
  // the adopted and core skills, and that neither engine rewrites the other's
  rmSync(join(DATA, "core-skills"), { recursive: true, force: true });
  for (const d of readdirSync(DATA).filter((d) => d.startsWith("core-skills"))) rmSync(join(DATA, d), { recursive: true, force: true });
  const a = core.coreSkillsPluginConfig(undefined, { workDir: root });
  const wrote = tree(a.path);
  const inode = statSync(join(a.path, ".content-hash")).ino;
  same("core-kept", name, [a.path, inode], [await port({ op: "core", workDir: root }), statSync(join(a.path, ".content-hash")).ino]);
  rmSync(a.path, { recursive: true, force: true });
  const b = await port({ op: "core", workDir: root });
  same("core", name, [a.path, wrote], [b, tree(b)]);

  const manifest = join(root, ".marvin/.claude-plugin");
  const had = existsSync(manifest);
  const p = skillsPlugin.projectSkillsPluginConfig(root);
  const made = tree(manifest);
  if (!had) rmSync(manifest, { recursive: true, force: true });
  same("skills-plugin", name, [p?.path ?? null, made], [await port({ op: "skillsPlugin", workDir: root }), tree(manifest)]);
}

function fresh(name) {
  const root = join(WORK, "projects", name);
  rmSync(root, { recursive: true, force: true });
  mkdirSync(root, { recursive: true });
  rmSync(join(HOME, ".claude"), { recursive: true, force: true });
  rmSync(join(DATA, "practice"), { recursive: true, force: true });
  return root;
}

// ── the named projects ──
const named = {
  empty: () => {},
  imports: (r) => {
    put(r, "CLAUDE.md", "@AGENTS.md\n\n## Claude only\n- `@docs/x.md` stays\n@docs/x.md\n");
    put(r, "AGENTS.md", "# Rules\n- build with make\n@docs/x.md\n");
    put(r, "docs/x.md", "imported x\n");
  },
  "near-copy": (r) => {
    put(r, "CLAUDE.md", "one\ntwo\nthree\nfour\n");
    put(r, "AGENTS.md", "one\n  two \nfive\n");
    put(r, ".claude/AGENTS.md", "five\nsix\nseven\n");
  },
  nested: (r) => {
    put(r, "CLAUDE.md", "@a/one.md");
    put(r, "a/one.md", "1 @b/two.md");
    put(r, "a/b/two.md", "2 @c/three.md");
    put(r, "a/b/c/three.md", "3 @d/four.md");
    put(r, "a/b/c/d/four.md", "4 @e/five.md");
    put(r, "a/b/c/d/e/five.md", "5 never");
    put(r, "apps/web/CLAUDE.md", "nested, not loaded at the start");
    put(r, ".claude/rules/a/b/c/d/e/f/deep.md", "as deep as rules go");
    put(r, ".claude/rules/a/b/c/d/e/f/g/deeper.md", "too deep");
  },
  // Two links to their own folder are not here: the original's walk then never
  // ends (tests/faults.rs holds the bounded port).
  loops: (r) => {
    put(r, "CLAUDE.md", "@CLAUDE.md @a.md @a.md");
    put(r, "a.md", "a @b.md");
    put(r, "b.md", "b @a.md @CLAUDE.md");
    link(r, "docs/adr/self", ".");
    link(r, "docs/adr/loop.md", "loop.md");
    link(r, ".claude/rules/again", ".");
    put(r, ".claude/rules/one.md", "one rule");
  },
  large: (r) => {
    put(r, "CLAUDE.md", "rule line\n".repeat(20000));
    put(r, "README.md", "r".repeat(400000));
    put(r, ".marvin/memory.md", `${"- [f](memory/f.md) x\n".repeat(400)}`);
    put(r, ".marvin/backlog.md", `${"- item 😀\n".repeat(900)}z`);
    put(r, "graphify-out/reflections/LESSONS.md", `x${"😀".repeat(5000)}`);
    for (let i = 0; i < 40; i++) stamp(put(r, `docs/decisions/${String(i).padStart(4, "0")}-d.md`, `# Decision ${i}`), 1_700_000_000 + (i % 7));
    for (let i = 0; i < 205; i++) put(r, `.claude/rules/${String(i).padStart(3, "0")}.md`, `rule ${i}`);
    put(r, ".claude/rules/000.md", "y".repeat(262145));
  },
  "non-utf8": (r) => {
    const bytes = Buffer.from([255, 254, 0, 195, 40, 160, 161, 226, 40, 161, 240, 40, 140, 188, 237, 160, 128]);
    for (const f of ["CLAUDE.md", "AGENTS.md", "README.md", ".marvin/memory.md", ".marvin/backlog.md", "docs/adr/0001-b.md", ".claude/rules/b.md", "graphify-out/reflections/LESSONS.md"]) {
      put(r, f, Buffer.concat([Buffer.from("# t "), bytes, Buffer.from(`\n@${f}\n`)]));
      stamp(join(r, f), 1_700_000_000);
    }
  },
  crlf: (r) => {
    put(r, "CLAUDE.md", "```\r\n@x.md\r\n```\r\n@x.md\r\n");
    put(r, "x.md", "x\r\ny\r\n");
    put(r, ".claude/rules/c.md", "---\r\npaths: a\r\n---\r\nbody\r\n");
    put(r, ".claude/rules/d.md", "---\r\n---\r\nalways\r\n");
    put(r, ".claude/rules/e.md", "---\ra: 1\r---\rlone returns\r");
    stamp(put(r, "docs/adr/0002-c.md", "# Title\r\nbody\r\n"), 1_700_000_000);
    put(r, ".marvin/memory.md", `${"- f\r\n".repeat(500)}`);
    put(r, ".marvin/memory/a.md", "---\r\nname: A\r\ndescription: B\r\n---\r\n");
  },
  missing: (r) => {
    put(r, "CLAUDE.md", "@nothing.md @dir @/no/where\n");
    mkdirSync(join(r, "dir"), { recursive: true });
    mkdirSync(join(r, "README.md"), { recursive: true });
    link(r, "PROJECT_STATUS.md", "gone.md");
    link(r, "AGENTS.md", "gone.md");
    put(r, ".marvin/memory.md", `${"- f\n".repeat(900)}`);
  },
  "links-out": (r) => {
    link(r, "CLAUDE.md", join(outside, "secret.md"));
    put(r, "AGENTS.md", `@out.md @${join(outside, "secret.md")} @away/secret.md`);
    link(r, "out.md", join(outside, "secret.md"));
    link(r, "away", outside);
    link(r, ".claude/rules/out", outside);
    link(r, ".claude/rules/o.md", join(outside, "rule.md"));
    for (let i = 0; i < 4; i++) put(r, `s${i}.txt`, "x");
  },
  "many-links-out": (r) => {
    for (let i = 0; i < 26; i++) link(r, `docs/adr/${String(i).padStart(4, "0")}-é${i}.md`, join(outside, "secret.md"));
    link(r, "README.md", join(outside, "secret.md"));
    link(r, "package.json", join(outside, "package.json"));
    link(r, ".marvin/memory.md", join(outside, "memory.md"));
    link(r, "graphify-out/graph.json", join(outside, "graph.json"));
    for (let i = 0; i < 4; i++) put(r, `s${i}.txt`, "x");
  },
  "walk-links": (r) => {
    put(r, "walk/one.txt", "x");
    link(r, "walk/a", join(r, "walk"));
    link(r, "walk/b", join(r, "walk"));
  },
  indexes: (r) => {
    put(r, ".marvin/memory.md", "- [a](memory/a.md) — short fact\n");
    put(r, ".marvin/backlog.md", "# Backlog\n\n- [ ] one\n- [ ] two\n");
    for (let i = 0; i < 4; i++) put(r, `s${i}.txt`, "x");
  },
  "unreadable-instructions": (r) => {
    chmodSync(put(r, "CLAUDE.md", "secret"), 0);
    put(r, "README.md", "read me");
  },
};

for (const [name, build] of Object.entries(named)) {
  const root = fresh(name);
  build(root);
  await compareProject(root, name);
}
// this repository
{
  const root = fresh("marvin");
  execFileSync("/bin/sh", ["-c", `git -C "$0" archive HEAD | tar -x -C "$1"`, REPO, root]);
  await compareProject(root, "marvin");
}
out(`named projects done: ${compared} compared, ${differences.length} differ\n`);

for (let i = 0; i < COUNT; i++) {
  const root = fresh(`s${SEED}-${i}`);
  instructions(root, outside);
  indexes(root);
  stack(root);
  skills(root);
  scatterLinks(root);
  await compareProject(arrange(root, `s${SEED}-${i}`), `seed ${SEED} project ${i}`);
  if ((i + 1) % 10 === 0) out(`seed ${SEED}: ${i + 1} projects, ${compared} compared, ${differences.length} differ\n`);
}

// ── code navigation ──
const bins = join(WORK, "bin");
const exe = (path) => { put(dirname(path), path.split("/").pop(), "#!/bin/sh\n"); chmodSync(path, 0o755); };
for (let i = 0; i < COUNT * 2; i++) {
  rmSync(bins, { recursive: true, force: true });
  rmSync(join(DATA, "code-nav"), { recursive: true, force: true });
  const root = fresh("nav");
  mkdirSync(join(root, "node_modules/.bin"), { recursive: true });
  for (const name of ["sourcekit-lsp", "typescript-language-server", "pyright-langserver", "gopls", "rust-analyzer", "clangd", "jdtls", "tsc"]) {
    if (chance(0.5)) exe(join(bins, "a", name));
    if (chance(0.2)) exe(join(bins, "b", name));
    if (chance(0.2)) exe(join(root, "tools", name));
    if (chance(0.1)) { exe(join(root, "tools", `in-${name}`)); link(bins, `l/${name}`, join(root, "tools", `in-${name}`)); }
  }
  if (chance(0.7)) put(bins, "lib/tsserver.js", "");
  if (chance(0.3)) put(bins, "node_modules/typescript/lib/tsserver.js", "");
  const env = {
    HOME: chance(0.1) ? root : HOME,
    PATH: [join(bins, "l"), join(root, "tools"), "relative", "", join(root, "node_modules/.bin"), join(bins, "a"), join(bins, "a"), chance(0.5) ? join(bins, "b") : "/nowhere"].join(":"),
    ...(chance(0.5) ? { MARVIN_CODE_NAV: pick(["", "off", "0", "ON", " jdtls , gopls", "true", "false", "nonsense", "clangd"]) } : {}),
    ...(chance(0.4) ? { MARVIN_CODE_NAV_MAX: pick(["1", "16", "17", "0", "2.5", "0x3", " 4 ", "1e1", "x", ""]) } : {}),
    ...(chance(0.4) ? { MARVIN_CODE_NAV_IDLE_MS: pick(["100", "99", "5000", "-1"]) } : {}),
    ...(chance(0.3) ? { TMPDIR: join(root, "tmp") } : {}),
    ...(chance(0.3) ? { JAVA_HOME: "/opt/java", GOPATH: root, TOOLCHAINS: "x", LANG: "" } : {}),
    SECRET_TOKEN: "no",
  };
  const wellKnownDirs = [join(bins, "a"), dirname(process.execPath)].filter(() => chance(0.5));
  const input = { workDir: root, cwd: chance(0.5) ? root : join(root, ".marvin/worktrees/t"), env, dataDir: DATA, wellKnownDirs };
  const a = nav.codeNavPluginConfig(input);
  const wrote = a ? tree(a.path) : null;
  rmSync(join(DATA, "code-nav"), { recursive: true, force: true });
  const b = await port({ op: "nav", workDir: input.workDir, cwd: input.cwd, env, node: process.execPath, wellKnown: wellKnownDirs });
  same("nav", JSON.stringify(input), [a?.path ?? null, wrote], [b, b ? tree(b) : null]);
}
out(`seed ${SEED}: code navigation done, ${compared} compared, ${differences.length} differ\n`);

// ── the vault server ──
async function connect(server) {
  const pending = new Map();
  const transport = { start: async () => {}, close: async () => {}, send: async (m) => pending.get(m.id)?.(m) };
  await server.instance.connect(transport);
  return (message) => new Promise((res) => { pending.set(message.id, res); transport.onmessage(message); });
}
const initialize = { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "x", version: "1" } } };
const graphify = join(WORK, "graphify");
for (let i = 0; i < COUNT; i++) {
  const root = fresh("vault");
  if (chance(0.4)) put(root, ".obsidian/app.json", pick(['{"theme":"x","userIgnoreFilters":["dist/","mine/"]}', "{broken", '{"userIgnoreFilters":"no","n":1.50}', "{}"]));
  if (chance(0.4)) put(root, ".obsidian/community-plugins.json", pick(['["dataview"]', '["hidden-folders-access","dataview"]', '["show-hidden-files"]', "{}", "x"]));
  for (const [dir, n] of [["memory", count(2)], ["backlog", count(2)], ["plans", count(2)]]) {
    for (let k = 0; k < n; k++) {
      const front = dir === "memory" ? `---\nname: m${k}\ndescription: fact ${k}\ntype: invariant\n---\nbody\n`
        : dir === "backlog" ? `---\nid: b${k}\ntitle: Item ${k}\nstatus: open\nseverity: low\nkind: improvement\ncreated: 2026-01-0${k + 1}T00:00:00.000Z\nupdated: 2026-01-0${k + 1}T00:00:00.000Z\n---\nnote\n`
        : `# Plan ${k}\n\n- [x] [1] a\n- [ ] [2] b\n`;
      stamp(put(root, `.marvin/${dir}/${dir[0]}${k}.md`, front), 1_700_000_000 + k);
    }
  }
  if (chance(0.3)) put(root, "graphify-out/obsidian/graph.canvas", "{}");
  if (chance(0.2)) put(root, "MARVIN.md", "old");
  const behaviour = pick(["ok", "none", "fail", "missing"]);
  put(WORK, "graphify", behaviour === "fail" ? "#!/bin/sh\nexit 3\n"
    : behaviour === "none" ? "#!/bin/sh\nexit 0\n" : '#!/bin/sh\nprintf canvas > "$4/graph.canvas"\nprintf n > "$4/n.md"\n');
  chmodSync(graphify, 0o755);
  process.env.GRAPHIFY_BIN = behaviour === "missing" ? join(WORK, "no-graphify") : graphify;
  // Links where the set-up writes: out of the project, inside it, or nowhere.
  if (chance(0.5)) {
    const away = join(WORK, "away");
    rmSync(away, { recursive: true, force: true });
    put(away, "file", pick(["{}", "mine"]));
    put(root, "docs/index.md", "old");
    for (let k = 1 + count(2); k > 0; k--) {
      const rel = pick(["MARVIN.md", ".obsidian", ".obsidian/app.json", ".marvin/backlog.md", ".marvin/memory.md",
        ".marvin/plans.md", ".marvin/backlog/b9.md", "graphify-out/obsidian", "graphify-out/obsidian/graph.canvas"]);
      const folder = rel === ".obsidian" || rel === "graphify-out/obsidian";
      const to = pick(folder ? [away, away, join(root, "docs"), join(away, "gone")]
        : [join(away, "file"), join(away, "file"), join(root, "docs/index.md"), join(away, "gone")]);
      try { rmSync(join(root, rel), { recursive: true, force: true }); link(root, rel, to); } catch {}
    }
  } else rmSync(join(WORK, "away"), { recursive: true, force: true });
  const awayBackup = join(WORK, "away-backup");
  rmSync(awayBackup, { recursive: true, force: true });
  if (existsSync(join(WORK, "away"))) cpSync(join(WORK, "away"), awayBackup, { recursive: true });
  const backup = join(WORK, "vault-backup");
  rmSync(backup, { recursive: true, force: true });
  cpSync(root, backup, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });

  const calls = [
    { method: "tools/list" },
    { method: "tools/call", params: { name: "obsidian_status", arguments: pick([{}, { x: 1 }]) } },
    { method: "tools/call", params: { name: "obsidian_init", arguments: pick([{}, { exportGraph: false }, { exportGraph: true }, { exportGraph: "no" }, { exportGraph: null }]) } },
    { method: "tools/call", params: { name: "obsidian_status", arguments: {} } },
  ].map((c, n) => ({ jsonrpc: "2.0", id: n + 2, ...c }));
  const ask = await connect(obsidian.createObsidianMcpServer({ cwd: root }));
  await ask(initialize);
  const theirs = [];
  for (const c of calls) theirs.push((await ask(c)).result);
  const wrote = [tree(root), tree(join(WORK, "away"))];
  rmSync(root, { recursive: true, force: true });
  cpSync(backup, root, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
  rmSync(join(WORK, "away"), { recursive: true, force: true });
  if (existsSync(awayBackup)) cpSync(awayBackup, join(WORK, "away"), { recursive: true });
  // The environment of the running port is its own: pass the fake by path.
  const ours = [];
  for (const c of calls) ours.push((await port({ op: "mcp", workDir: root, message: c, graphify: process.env.GRAPHIFY_BIN })).result);
  // The export's scratch folder has a name of its own on each side.
  const plain = (v) => JSON.parse(JSON.stringify(v).replace(/marvin-canvas[-.][A-Za-z0-9-]+/g, "marvin-canvas"));
  theirs.splice(0, theirs.length, ...plain(theirs));
  ours.splice(0, ours.length, ...plain(ours));
  same("vault-replies", `${behaviour} ${JSON.stringify(calls[2].params.arguments)}`, theirs, ours);
  same("vault-files", `${behaviour} ${JSON.stringify(calls[2].params.arguments)}`, wrote, [tree(root), tree(join(WORK, "away"))]);
}

child.stdin.end();
const by = {};
for (const d of differences) (by[d.what] ??= []).push(d);
out(`seed ${SEED}: ${compared} compared, differences ${JSON.stringify(Object.fromEntries(Object.entries(by).map(([k, v]) => [k, v.length])))}\n`);
for (const list of Object.values(by)) {
  const seen = new Set();
  for (const d of list) {
    const key = `${d.ts.slice(100, 140)}|${d.rs.slice(100, 140)}`;
    if (seen.has(key) || seen.size >= 4) continue;
    seen.add(key);
    out(`DIFF ${d.what} [${d.input.slice(0, 200)}] at ${d.at}\n  ts ${d.ts}\n  rs ${d.rs}\n`);
  }
}
process.exit(0);
