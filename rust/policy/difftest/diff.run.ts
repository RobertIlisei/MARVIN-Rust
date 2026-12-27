// Same inputs to the original and to the Rust port; every difference reported.
//   POLICY_COUNT=…  inputs per group   POLICY_SEED=…  (see run.sh)
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import vm from "node:vm";

import { test } from "vitest";

import * as C from "./corpus";
import * as G from "./generated";
import * as H from "./hostile";
import * as R from "./reads";
import { MODULES, shape } from "./originals";
import { classifying, lookup, workDone } from "../../../sidecar/packages/tools/src/work";

const BIN = process.env.POLICY_BIN!;
const SCALE = Number(process.env.POLICY_SCALE ?? 1);
const REFUSAL = "MARVIN could not read this command, so it was not run.";
const { rnd, pick, chance, HOME, ROOT, TREE } = C;

// One input may take this long in the original; V8 stops it, regexps included.
const LIMIT = Number(process.env.POLICY_LIMIT_MS ?? 10_000);
// A call killed here skips its `finally` blocks, so the original's work budget
// stays open and every later answer in the run is compared against a stale
// count. A report with a too slow call is not a result: run it again with a
// longer POLICY_LIMIT_MS.
const sandbox: { run?: () => unknown } = vm.createContext({});
const script = new vm.Script("run()");
function limited<T>(run: () => T): T {
  sandbox.run = run;
  return script.runInContext(sandbox as vm.Context, { timeout: LIMIT }) as T;
}
const tooSlow: string[] = [];

const F: Record<string, (...a: any[]) => any> = {};
let boundary: any;
for (const [path, names] of Object.entries(MODULES)) {
  const module: any = await import(/* @vite-ignore */ path);
  for (const name of names) F[name] = module[name];
  if (path.endsWith("supervisor-boundary.ts")) boundary = module;
}

// Real folders with symlinks, so a rule that followed one would be seen to.
const scratch = mkdtempSync(join(tmpdir(), "marvin-policy-diff-"));
const linkRoot = join(scratch, "proj");
const linkTree = join(linkRoot, ".marvin", "worktrees", "tab-a");
mkdirSync(join(linkTree, "src"), { recursive: true });
mkdirSync(join(linkRoot, ".marvin", "worktrees", "tab-b"), { recursive: true });
mkdirSync(join(linkRoot, "src"), { recursive: true });
writeFileSync(join(linkRoot, "src", "a.ts"), "");
symlinkSync(join(linkRoot, "src"), join(linkTree, "out"));
symlinkSync(linkRoot, join(linkTree, "root"));
symlinkSync(linkTree, join(linkRoot, "tree-link"));
const LINKED = [`${linkTree}/out/a.ts`, `${linkTree}/root/src`, `${linkRoot}/tree-link/src`, `${linkTree}/out/../x`, `${linkTree}/src`, `${linkRoot}/src`];

type Env = { home: string; cwd: string; port: string; dataDir: string };
const envs: Env[] = [];
for (const home of [HOME, HOME, HOME, "/home/u", "/Users/A b", "/Users/x$&y", "/srv/a$$b", "/Users/é"]) {
  envs.push({ home, cwd: process.cwd(), port: pick(["3030", "3030", "4040", "80"]), dataDir: pick([`${home}/.marvin`, "/tmp/marvin-data-x"]) });
}
let current = "";
function enter(env: Env) {
  const key = JSON.stringify(env);
  if (key === current) return;
  current = key;
  process.env.HOME = env.home;
  process.env.MARVIN_DATA_DIR = env.dataDir;
  boundary.resetNotedSidecarPortForTests();
  boundary.noteSidecarPort(env.port);
  // The original keeps its last reading by text, not by HOME: read another.
  F.shellWrites?.(`: evict ${++evicted}`, { cwd: null });
}
let evicted = 0;

type Request = { fn: string; env: Env; args: any[]; exists?: Record<string, boolean> };
type Call = { request: Request; want: any };

function original(fn: string, env: Env, args: any[]): Call {
  enter(env);
  const request: Request = { fn, env, args };
  let passed = args;
  if (fn === "siblingTreeDenial") {
    const answers: Record<string, boolean> = {};
    passed = [args[0], { ...args[1], exists: (p: string) => lookup(`e${p}`, () => (answers[p] = /tab-[ab]$/.test(p) || existsSync(p)), false) }];
    request.exists = answers;
  }
  const lines: any[] = [];
  const { info, warn } = console;
  if (fn === "classifyToolCall") {
    console.info = console.warn = (line: unknown) => {
      const { at: _at, ...rest } = JSON.parse(String(line).slice("[marvin.telemetry] ".length));
      lines.push(rest);
    };
  }
  try {
    // One budget for the call, on both sides, and what it spent is compared too.
    let work: unknown;
    let value = shape(fn, limited(() => classifying(() => {
      const answer = F[fn]!(...passed);
      work = workDone();
      return answer;
    })));
    if (fn === "classifyToolCall") value = { ...value, telemetry: lines };
    // What reaches anything outside the process: JSON, and whole code points.
    const json = JSON.parse(JSON.stringify(value ?? null, (_k, v) => (typeof v === "string" ? v.toWellFormed() : v)));
    return { request, want: { ret: json, work } };
  } catch (error) {
    if ((error as { code?: string }).code === "ERR_SCRIPT_EXECUTION_TIMEOUT") return { request, want: { slow: true } };
    return { request, want: { throw: true, why: String(error).slice(0, 120) } };
  } finally {
    console.info = info;
    console.warn = warn;
  }
}

const tally: Record<string, { inputs: number; same: number; bothRefuse: number; portStricter: number; differ: number }> = {};
const samples: Record<string, string[]> = {};
let queue: Call[] = [];
const reached: Record<string, number> = {};

const refuses = (got: any) => got.throw === true || ((got.ret?.class === "deny" || got.ret?.decision === "deny") && got.ret?.reason?.endsWith(REFUSAL));

function flush() {
  if (!queue.length) return;
  const input = `${queue.map((c) => JSON.stringify(c.request)).join("\n")}\n`;
  const run = spawnSync(BIN, { input, encoding: "utf8", maxBuffer: 1 << 30, timeout: 600_000 });
  const answers = run.stdout.split("\n").filter(Boolean);
  if (run.status !== 0 || answers.length !== queue.length) {
    writeFileSync(join(scratch, "crash.jsonl"), input);
    throw new Error(`driver failed (${run.status} ${run.signal}) after ${answers.length}/${queue.length}: ${run.stderr.slice(0, 2000)}; inputs in ${scratch}/crash.jsonl`);
  }
  answers.forEach((line, i) => {
    const { request, want } = queue[i]!;
    const got = JSON.parse(line);
    const t = (tally[request.fn] ??= { inputs: 0, same: 0, bothRefuse: 0, portStricter: 0, differ: 0 });
    t.inputs++;
    // No answer to compare with: listed, not counted as agreeing.
    if (want.slow) {
      tooSlow.push(`${request.fn} ${JSON.stringify(request.args).slice(0, 200)} port: ${line.slice(0, 120)}`);
      return;
    }
    let kind: "same" | "bothRefuse" | "portStricter" | "differ";
    if (got.timeout || got.panic) kind = "differ";
    else if (want.throw) kind = refuses(got) ? "bothRefuse" : "differ";
    else if (isDeepStrictEqual(got.ret, want.ret) && isDeepStrictEqual(got.work, want.work) && !got.throw) kind = "same";
    else kind = refuses(got) ? "portStricter" : "differ";
    t[kind]++;
    if (kind === "portStricter" && process.env.POLICY_STRICT) {
      appendFileSync(process.env.POLICY_STRICT, `${JSON.stringify({ fn: request.fn, args: request.args, want, got })}\n`);
    }
    // Which answers the original gave, so a rule nothing reached shows up.
    const reason: unknown = typeof want.ret === "string" ? want.ret : (want.ret?.reason ?? want.ret?.risk ?? want.ret?.verb);
    if (typeof reason === "string") {
      const shape = `${request.fn}: ${reason.replace(/`[^`]*`|\/\S+|"[^"]*"|\([^)]*\)|\d+/g, "_").slice(0, 70)}`;
      reached[shape] = (reached[shape] ?? 0) + 1;
    }
    if (kind !== "same") {
      const list = (samples[`${request.fn}:${kind}`] ??= []);
      if (list.length < 8) list.push(JSON.stringify({ args: request.args, home: request.env.home, want, got }).slice(0, 1500));
    }
  });
  queue = [];
  queued = 0;
  if (process.env.POLICY_PROGRESS) {
    const sum = (key: "inputs" | "differ") => Object.values(tally).reduce((n, t) => n + t[key], 0);
    appendFileSync(process.env.POLICY_PROGRESS, `seed ${process.env.POLICY_SEED}: ${sum("inputs")} inputs, ${sum("differ")} differences, ${tooSlow.length} too slow\n`);
  }
}

let queued = 0;
function check(fn: string, args: any[], env: Env = pick(envs)) {
  const call = original(fn, env, args);
  queue.push(call);
  queued += JSON.stringify(call.request).length + JSON.stringify(call.want).length;
  if (queue.length >= 4000 || queued > 24_000_000) flush();
}

// POLICY_ONLY=assignments runs that block (and the fixed cases) alone.
const ONLY = process.env.POLICY_ONLY;
const repeat = (n: number, f: () => void, name?: string) => {
  if (ONLY && name !== ONLY) return;
  for (let i = Math.ceil(n * SCALE); i > 0; i--) f();
};

const path = (): string => {
  if (chance(8)) return pick(LINKED);
  const base = pick([ROOT, TREE, `${ROOT}/src`, `${ROOT}/.marvin`, `${ROOT}/graphify-out`, "src", "", HOME, "/tmp", "graphify-out", ".marvin", "test", "a/.git", linkTree]);
  const tail = Array.from({ length: rnd(4) }, () =>
    pick(["..", ".", "", "src", "a.ts", "b.test.ts", "plans", "Plans", "memory", "memory.md", "notices.json", "role-models.json", ".marvin", ".Marvin",
      "worktrees", "tab-a", "tab-b", "graphify-out", "graph.json", "backlog", "backlog.md", "x y", "é", "é", "..a", ".env", "id_rsa", "k.pem", "node_modules", ".git", "out", "__tests__", "a_test.go", "FooTests.swift"]),
  );
  return [base, ...tail].join(chance(96) ? "/" : "//") + (chance(5) ? "/" : "");
};

const text = () => pick([
  "", "x", "expect(a).toBe(1)", "it.skip('x', () => {})", "it('x')", "// expect(a).toBe(1)", "assert_eq!(a, 1);", "assert x", "xit(", "@Disabled", "t.Skip(",
  "pytest.mark.skip", "describe . only", "x.should.be", "expect(a).to.equal(1)", "  # assert y", "XCTAssertTrue(x)", "test.concurrent.skip", "\n * expect(", "a\r// assert b", "a\u2028* assert(", "é it.todo", "Ωit.only", "expect (x) assertion", "asserting", "unittest.skip",
]) + (chance(30) ? C.junk(8) : "");

const TOOL_NAMES = [
  "Bash", "Bash", "Bash", "Edit", "Write", "Read", "Grep", "Glob", "WebFetch", "WebSearch", "Task", "Agent", "NotebookEdit", "MultiEdit", "Monitor", "PowerShell",
  "Workflow", "RemoteTrigger", "CronCreate", "Artifact", "SavePlugin", "TodoWrite", "SendMessage", "Skill", "LSP", "SetGoal", "agent", "bash", "Spawn", "", "__proto__", "constructor",
  "mcp__marvin-graph__graph_search", "mcp__marvin-memory__remember", "mcp__marvin-backlog__backlog_add", "mcp__marvin-control__schedule_wakeup",
  "mcp__marvin-obsidian__obsidian_init", "mcp__marvin-obsidian__obsidian_status", "mcp__marvin-supervise__send", "mcp__marvin-supervisex__a",
  "mcp__playwright__browser_snapshot", "mcp__playwright__browser_click", "mcp__playwright__browser_run_code_unsafe", "mcp__playwright__", "mcp__other__tool", "mcp__", "MCP__x",
];

function toolInput(tool: string): any {
  if (chance(1)) return null;
  const out: Record<string, any> = {};
  const bashish = tool === "Bash" || tool === "Monitor" || tool === "PowerShell";
  if (bashish || chance(8)) out.command = chance(97) ? C.anyCommand() : pick([5, null, true, ["rm"], {}]);
  if (bashish && chance(5)) out.run_in_background = pick([true, false, "true", 1]);
  if (/Edit|Write|Read|Grep|Glob/.test(tool) || chance(8)) {
    const key = pick(["file_path", "file_path", "file_path", "notebook_path", "path", "pattern", "glob"]);
    out[key] = chance(96) ? path() : pick([5, null, "", ["x"]]);
    if (chance(10)) out[pick(["notebook_path", "path"])] = path();
    if (chance(70)) out.old_string = text();
    if (chance(60)) out.new_string = text();
    if (chance(30)) out.content = text();
  }
  if (tool === "WebFetch" || chance(3)) out.url = pick([path(), "http://localhost:3030/api/confirm", `http://h:${pick(["3030", "4040", "80", "13030"])}//api/${pick(["chat", "chatbot", "Sessions", "models/roles", "health", "%77orktrees", "notices%2F", "confirm?x"])}`]);
  if (tool === "Task" || tool === "Agent" || chance(5)) {
    if (chance(90)) out.subagent_type = pick(["scout", "advisor", "general-purpose", "graph-extractor", "Explore", "Plan", "implementer", "worker", "", "Scout", 5, null]);
    if (chance(40)) out.run_in_background = pick([true, false, "false", 0, null]);
    out.prompt = pick(["read graphify-out/x and extract nodes", "Analyse graphify-out/ report", "`graphify-out/c.json` chunk_01", "GRAPHIFY-OUT/ Semantic", "see/graphify-out/ edges", "x", ""]);
    if (chance(50)) out.description = pick(["extraction", "hyperedges", "graphify-out/ nodes", 3]);
  }
  return out;
}

const tree = () => pick([TREE, TREE, TREE, `${TREE}/`, ".marvin/worktrees/tab-a", "/tmp/wt", linkTree, `${TREE}/../tab-a`, "/repo/proj/.marvin/worktrees/a b"]);
const root = () => pick([ROOT, ROOT, ROOT, `${ROOT}/`, linkRoot, "/", "."]);
const opts = () => {
  const o: any = {};
  if (chance(30)) o.agentID = pick(["scout-1", "impl-1", "", "é"]);
  if (chance(15)) o.readOnly = pick([true, false]);
  if (chance(20)) {
    o.worktree = chance(95) ? tree() : "";
    if (chance(90)) o.workDir = root();
  }
  if (chance(10)) o.mcpServer = { name: "s", source: pick(["sdk", "local", "project", "plugin", "", "SDK"]) };
  if (chance(25)) o.reads = chance(50) ? { cwd: R.WT, project: R.PROJ } : { cwd: tree(), project: pick([ROOT, linkRoot]) };
  return o;
};

const commandText = () => (chance(70) ? C.anyCommand() : `${pick(["cd ", "git -C ", "rm ", "cp a ", "mv ", "echo x > ", "cat ", "sed -i s/a/b/ ", "dd of=", "git --git-dir=", "GIT_WORK_TREE=", "node -e \"fs.writeFileSync('", "python3 -c \"open('", "ls ", "rsync -t ", "mkdir -p "])}${path()}${pick(["", "')\"", "','w')\"", " && git commit -m x", " ; rm -rf .", "/.git add .", " x", "\n git reset --hard", " | tee y"])}`);

test("differential", () => {
  // POLICY_CASES=file: only those calls, one `[fn, args]` per line, printed.
  if (process.env.POLICY_CASES) {
    for (const line of readFileSync(process.env.POLICY_CASES, "utf8").split("\n").filter(Boolean)) {
      const [fn, args] = JSON.parse(line);
      check(fn, args, { home: HOME, cwd: process.cwd(), port: "3030", dataDir: `${HOME}/.marvin` });
      const want = queue[0]!.want;
      const got = JSON.parse(spawnSync(BIN, { input: `${JSON.stringify(queue[0]!.request)}\n`, encoding: "utf8" }).stdout);
      process.stdout.write(`${fn}\n  ts   ${JSON.stringify(want).slice(0, 300)} ${JSON.stringify(want.work)}\n  rust ${JSON.stringify(got).slice(0, 300)} ${JSON.stringify(got.work)}\n`);
      queue = [];
    }
    return;
  }
  // The gate.
  repeat(130_000, () => {
    const tool = chance(62) ? "Bash" : pick(TOOL_NAMES);
    check("classifyToolCall", [tool, toolInput(tool), opts()]);
  });
  // Shell reading.
  repeat(60_000, () => {
    const c = C.anyCommand();
    check("splitStages", [c]);
    check("stageWords", [c]);
    check(pick(["takeHeredocs", "takeSubstitutions"]), [c]);
  });
  repeat(50_000, () => check("readShell", [C.anyCommand(), { home: pick(envs).home, cwd: pick([null, ".", ROOT, "/", HOME]) }]));
  repeat(50_000, () => check("vcsInvocations", [C.anyCommand()]));
  repeat(40_000, () => {
    const env = pick(envs);
    check("canonicalForms", [C.anyCommand(), { home: env.home }], env);
    check("protectedPathDenial", [C.anyCommand(), { home: env.home }], env);
    check("toolPolicy", ["Bash", { command: C.anyCommand() }], env);
  });
  // Commands that set the variables they then use.
  repeat(40_000, () => {
    const env = pick(envs);
    const name = () => pick(["d", "e", "dir", "HOME", "OLDPWD", "_x", "d2"]);
    const value = () => pick([
      "~", "$HOME", "${HOME}", '"$HOME"', "'$HOME'", '"~"', "~/x", "$HOME/x/..", "/", "/usr", "/tmp/x", ".", "..", "", "x y", "$d", "$e", '"$d/.."', "$OLDPWD", "$PWD",
      "$(mktemp -d)", "$(pwd)", "`pwd`", "a}b", "}", '"a"b', "${d:-x}", "$1", "~user", "*", "{a,b}", "$d$d$d$d$d$d$d$d$d", "é🙂", "a".repeat(rnd(3000)),
    ]);
    const lead = () => pick(["", "", "", "export ", "local ", "declare -x ", "readonly ", "typeset -r ", "then ", "do ", "{ ", "( ", "exportx ", "export= "]);
    const set = () => `${lead()}${name()}${pick(["=", "=", "=", "=", "+="])}${value()}${pick(["", "", ` ${name()}=${value()}`, "}", ")"])}`;
    const use = () => `${pick(["rm -rf", "mv", "rm", "cd", "find", "echo x >", "dd", "d=1 rm -rf"])} ${pick(['"$d"', "$d", "${d}", '"$e"', "$dir/.", "$d/*", "$OLDPWD", '"$HOME"', "'$d'", "$d$e", "$_x", "$d2", "$d -delete", "of=$d", "a$d", "\\$d", ".", "-"])}`;
    const other = () => pick([
      "cd ~", "cd /tmp", "cd \"$d\"", "read d", "while read -r e; do :; done", "unset d", "source x", ". ./x", "printf -v d x", "getopts a d", "for d in a b", "echo \"for e in\"", "bash -c 'd=~'", "x=$(d=/usr; echo)", "eval d=/", "f() { d=~; }", C.junk(8),
    ]);
    const command = Array.from({ length: 2 + rnd(6) }, () => pick([set, set, use, use, other])()).join(pick(["; ", " && ", "\n", " | ", " || ", " & "]));
    if (chance(75)) check("protectedPathDenial", [command, { home: env.home }], env);
    else check("toolPolicy", ["Bash", { command }], env);
  }, "assignments");
  repeat(30_000, () => {
    check("siblingTreeDenial", [commandText(), { worktree: tree(), workDir: root(), home: HOME }]);
    check("mainTreeRedirect", [commandText(), root(), tree()]);
    check("classifyMeteredCiRisk", [C.anyCommand()]);
    check("classifySharedTreeRisk", [C.anyCommand()]);
    check("localOnlyIntegrationPolicy", [pick(["Bash", "Bash", "Edit"]), { command: C.anyCommand() }, pick([{ mode: "worktree", branch: "marvin/tab/x" }, { mode: "shared" }, null]), pick([null, "", "impl-1"])]);
  });
  repeat(20_000, () => {
    const tool = pick(["Bash", "Bash", "Edit", "Write", "NotebookEdit", "Read", "Grep", "Glob", "Task"]);
    const input = tool === "Bash" ? { command: commandText(), x: 1 } : toolInput(tool);
    check("sessionWorktreePolicy", [tool, input, tree(), root()]);
    // Never "/": an implementer's reads are looked up on disk inside this.
    check("implementerWorktreePolicy", [tool, input, tree(), pick([ROOT, linkRoot])]);
  });
  // Paths, lanes, names, ops.
  repeat(10_000, () => {
    check("isInsideWorktree", [path(), pick([tree(), path()])]);
    check("resolvePath", [chance(50) ? path() : C.junk(20), pick(envs).home, pick([null, ".", ROOT, "a/b", "/"])]);
    check("laneVerdict", [path(), [path(), pick(["src", "./src/", ".", "", "/x/"])], pick([ROOT, TREE, "rel"])]);
    check("isInsideLane", [path(), Array.from({ length: rnd(3) }, path)]);
    check("normaliseRel", [chance(50) ? path() : C.junk(20)]);
    check("describeLane", [Array.from({ length: rnd(7) }, path)]);
    const p = chance(70) ? path() : C.junk(20);
    check("hasDenySegment", [p]);
    check("isSecretFileName", [p.split("/").pop()]);
    check("writesUnderGraphOut", [pick(["Write", "Edit", "NotebookEdit", "Bash"]), { [pick(["file_path", "notebook_path"])]: p }, pick([ROOT, R.PROJ, "", null])]);
    const name = chance(50) ? C.junk(12) : pick(["main", "a..b", "-x", "a/.lock", "v1", "x@{1}", "a//b", ".a", "a.", "a/", "é", "K", "a".repeat(rnd(300)), "🙂".repeat(rnd(60)), "a".repeat(1020 + rnd(8)), "a".repeat(16380 + rnd(8))]);
    for (const fn of ["isSafeRef", "isSafeRemote", "isSafePathspec", "isSafeCommitMessage"]) check(fn, [name]);
    check("containsForbiddenFlag", [[pick(["-c", "-C", "-cx", "--git-dir=/x", "--git-dirx", "log", name]), pick(["--upload-pack", "-C=", "--", ""])]]);
    const paths = Array.from({ length: rnd(3) }, () => "p");
    const flag = () => chance(50);
    const n = () => pick([0, 1, 2, 7]);
    check("fsWritePolicy", [
      pick<any>([
        { kind: "create-file", path: p, bytes: pick([0, 5242880, 5242881]) }, { kind: "create-dir", path: p },
        { kind: "write-file", path: p, bytes: pick([1, 9e9]), overwrite: flag() }, { kind: "rename", from: p, to: pick([p, p.toUpperCase(), path()]) },
        { kind: "move", from: pick([[], [p], [p, path()], [ROOT], ["/repo"]]), to: path() }, { kind: "delete-trash", paths: pick([[], [p], [ROOT, p]]) },
        { kind: "delete-permanent", paths: pick([[], [p], [path(), p]]) },
      ]),
      pick([ROOT, `${ROOT}/`, TREE, "/"]),
    ]);
    check("gitWritePolicy", [pick<any>([
      { kind: "stage", paths }, { kind: "unstage", paths }, { kind: "discard", paths, mode: pick(["working", "staged", "untracked"]) },
      { kind: "commit", message: pick(["", " \u00a0\ufeff", "\u0085", "x", name]), amend: flag(), hasPushedHead: flag() },
      { kind: "branch-create", name, from: pick(["main", name]) }, { kind: "branch-switch", name, workingTreeClean: flag(), ...(flag() ? { detach: flag() } : {}) },
      { kind: "branch-delete", name, merged: flag(), isCurrent: flag() },
      { kind: "push", force: pick(["none", "with-lease", "plain"]), branch: name, upstreamAhead: n(), ...(flag() ? { setUpstream: flag() } : {}) },
      { kind: "pull", strategy: pick(["ff-only", "rebase", "merge"]) }, { kind: "fetch", remote: name },
      { kind: "stash", action: pick(["push", "pop", "apply", "drop"]), entryCount: n() },
    ])]);
    const record = () => pick([
      `# branch.oid ${pick(["(initial)", "abc"])}`, `# branch.head ${pick(["(detached)", "main", ""])}`, "# branch.upstream o/m",
      `# branch.ab +${rnd(99)} ${pick(["-", "--", ""])}${rnd(99)}`, "# branch.ab +-1\u00a0--0", "# x", "#", "1 .M N... 1 2 3 h i a b.txt", "2 R. N... 1 2 3 h i R100 new name",
      "u UU N... 1 2 3 4 h i j c.txt", "? new file", "! ig", "1 M", "2", "u", "?", "1 🙂M N... 1 2 3 h i p", "1 𝔸 x", "?🙂x", "!é", "old", "", C.junk(30), `${pick(["1", "2", "u", "?"])} ${C.junk(40)}`,
    ]);
    check("parsePorcelainV2", [Array.from({ length: rnd(8) }, record).join("\0")]);
    check("mcpToolPolicy", [chance(80) ? pick(TOOL_NAMES) : `mcp__${C.junk(10)}`, ...(chance(40) ? [{ name: "s", source: pick(["sdk", "x"]) }] : [])]);
    const tool = pick(TOOL_NAMES);
    check("supervisorBoundaryDenial", [tool, toolInput(tool)]);
    check("supervisorBoundaryDenial", [pick(["Bash", "WebFetch"]), { command: `${pick(["curl ", "node -e ", "nc localhost ", "cat ", "python3 -c ", "echo x >/dev/tcp/h/"])}${pick(["", "http://localhost:", "127.0.0.1 ", ":"])}${pick(["3030", "4040", "80", "13030", "3%30%33%30"])}${pick(["/api/", "//api//", "%2Fapi%2F", "%252Fapi/", "/API/", " /api/"])}${pick(["confirm", "chat", "CHAT", "chatx", "sessions", "worktrees", "notices", "supervisor", "models/roles", "health", "api/chat", "api/api/sessions", "apichat"])}${pick(["", "x", "/1", "%", "%ff", "é"])}` }]);
    check("toolPolicy", [pick(["Edit", "Write", "NotebookEdit", "Task", "Agent", "Read", "WebFetch"]), toolInput(pick(["Edit", "Write", "Task", "Agent"]))]);
    check("remapGraphExtractionDispatch", [pick(["Task", "Agent", "Bash"]), toolInput("Task")]);
    check("isMutatingToolCall", [tool, toolInput(tool) ?? {}]);
    check("commandIndex", [Array.from({ length: rnd(6) }, () => pick(["sudo", "env", "-u", "x", "A=1", "GIT_CONFIG_X=1", "GIT_EXEC_PATH=", "nice", "-n", "5", "5s", "timeout", "-s", "git", "xargs", "-I", "{}", "(", "then", "constructor", "-x", "/usr/bin/env", "stdbuf", "caffeinate", "-t"]))]);
    check("gitArgs", [Array.from({ length: rnd(6) }, () => pick(["-C", "-c", "x", "--git-dir=a", "--no-pager", "-p", "--config-env", "alias.p=x", "push", "-v", "--exec-path", "$S", "{}", "--list-cmds=a", ""]))]);
  });
  // The read-only shell rule, over a real tree.
  repeat(120_000, () => check("isProvenRead", [R.readCommand(), R.scope()]));
  repeat(20_000, () => {
    const s = R.scope();
    check("toolPolicy", ["Bash", { command: R.readCommand(), ...(chance(5) ? { run_in_background: true } : {}) }, s]);
  });
  repeat(20_000, () => {
    const o: any = { reads: { cwd: pick([R.PROJ, R.WT]), project: R.PROJ } };
    if (chance(30)) o.agentID = "scout-1";
    if (chance(15)) o.readOnly = true;
    if (chance(20)) Object.assign(o, { worktree: R.WT, workDir: R.PROJ });
    check("classifyToolCall", ["Bash", { command: chance(60) ? R.readCommand() : R.writeCommand() }, o]);
  });
  // The path rules.
  repeat(30_000, () => {
    check("branchOnlyLists", [R.branchArgs()]);
    check("toolPolicy", ["Bash", { command: `${chance(70) ? R.curlStage() : `git branch ${R.branchArgs().join(" ")}`}${chance(20) ? ` | ${R.curlStage()}` : ""}` }]);
  });
  // The strict rule: its reason as well as its answer.
  repeat(60_000, () => check("unprovenPart", [R.readCommand(), R.scope()]));
  repeat(20_000, () => check("unprovenPart", [chance(70) ? R.shapedWrite() : C.anyCommand(), R.scope()]));
  repeat(60_000, () => check("isProvenRead", [G.line(), G.scope]));
  repeat(20_000, () => check("unprovenPart", [G.line(), G.scope]));
  repeat(20_000, () => check("unprovenPart", [R.globRead(), R.scope()]));
  repeat(2_000, () => {
    check("unprovenPart", [R.gitRead(), R.repoScope()]);
    const s = R.repoScope();
    check("localOnlyIntegrationPolicy", ["Bash", { command: `${pick(["", "git add -A && ", "git switch x && ", "cd .. && "])}git push ${pick(["", "-u "])}origin ${pick(['"$(git branch --show-current)"', "$(git rev-parse --abbrev-ref HEAD)", '"$B"', '$(git branch --show-current) "$B"', "HEAD", '"$(cat f)"', "$(git symbolic-ref --short HEAD)"])}` }, { mode: "shared" }, null, s.cwd]);
  });
  // The containment rules over shell built the way they follow it.
  repeat(60_000, () => {
    const c = R.shapedWrite();
    // The original remembers its last reading by command: one HOME per command.
    const env = pick(envs);
    const where = R.at();
    check("shellWrites", [c, where], env);
    check(pick(["shellPlaces", "shellBuilds", "shellHomeReferences", "readShell"]), [c, where], env);
    check("sessionWorktreePolicy", ["Bash", { command: c }, R.WT, R.PROJ], env);
    check("implementerWorktreePolicy", ["Bash", { command: c }, R.WT, R.PROJ], env);
    check("classifyToolCall", ["Bash", { command: c }, pick([{}, { agentID: "s" }, { worktree: R.WT, workDir: R.PROJ }, { reads: { cwd: R.WT, project: R.PROJ }, readOnly: true }])], env);
  });
  repeat(20_000, () => {
    check("harmlessLook", [pick(["[", "test", "ls", "cat", "head", "tail", "wc", "grep", "stat", "file", "cut", "cmp", "jq", "find", "rm", "readlink"]), Array.from({ length: rnd(4) }, () => pick(["-r", "-R", "-n", "-l", "-o", "-d", "--recursive", "--output=x", "--directories", "x", "recurse", "-la", "-x"])), chance(60) ? `${C.HOME}/${pick(["x", ".ssh", ".ssh/id_rsa", ".env", "notes.txt", ".claude/skills", ".claude/.credentials.json", ".marvin/projects.json", ".aws/config", ".zsh_history", ".npmrc", "a.pem", ".config/gh/hosts.yml", "", "Library/x"])}` : pick([C.HOME, "/", "/etc/passwd", R.aPath()]), C.HOME]);
    check("isReservedWorktreeEnvName", [pick(["", "git_", "GIT_", "npm_config_", "PNPM_CONFIG_", "DYLD_", "LD_", "CLAUDE_", "MARVIN_", "ANTHROPIC_", "MISE_", "NODENV_", "FNM_", "PYENV_", "ASDF_", "BUNDLE_", "UV_", ""]) + pick(["PATH", "path", "IFS", "CDPATH", "HOME", "DIR", "TRACE", "AUTHOR_NAME", "SHELL", "script_shell", "REGISTRY", "registry", "OPTIONS", "SDKROOT", "DEVELOPER_DIR", "developer_dir", "JAVA_HOME", "DATABASE_URL", "ROOT", "VERSION", "é", "ı", "ſ", "K", "ß", "", C.junk(6)])]);
    check("asShellCall", [pick(["mcp__marvin-control__run_background_job", "mcp__marvin-control__run_background_job", "Bash", "Monitor", "PowerShell"]), chance(95) ? { command: chance(80) ? `${C.anyCommand()}${pick(["", " &", "&", " & # x", " &&", "\\&", " >&2 &", " |& ", "\n&\n"])}` : pick([5, null, ""]), ...(chance(50) ? { label: pick(["a job", "", 3, "é"]) } : {}), ...(chance(20) ? { run_in_background: true } : {}) } : pick([null, {}, 5])]);
    const long = pick([">a ", "rm a;", "cd a;", "a ", "git ", "cat <<E\nx\nE\n", "a|", "( ", "\n", "\u00a0", "é "]).repeat(pick([10, 399, 400, 401, 1999, 2000, 2001]));
    if (chance(5)) check("tooLongToFollow", [`ls ${long}`]);
  });
  repeat(40_000, () => {
    const c = R.writeCommand();
    // The original remembers its last reading by command: one HOME per command.
    const env = pick(envs);
    const where = R.at();
    check("shellWrites", [c, where], env);
    check(pick(["shellPlaces", "shellBuilds", "shellHomeReferences", "readShell"]), [c, where], env);
    check("sessionWorktreePolicy", ["Bash", { command: c }, R.WT, R.PROJ], env);
    check("implementerWorktreePolicy", [pick(["Bash", "Bash", "Write"]), { command: c, file_path: R.aPath() }, R.WT, R.PROJ], env);
    check("mainTreeRedirect", [c, R.PROJ, R.WT], env);
    check("localOnlyIntegrationPolicy", ["Bash", { command: c }, pick([{ mode: "shared" }, null, { mode: "worktree", branch: "marvin/tab/x" }]), pick([null, "", "impl-1"])], env);
    check("classifyToolCall", ["Bash", { command: c }, pick([{}, { agentID: "s" }, { worktree: R.WT, workDir: R.PROJ }])], env);
  });
  repeat(30_000, () => {
    const p = R.aPath();
    check("within", [p, pick([R.PROJ, R.WT, R.DATA, "/", "/tmp", R.aPath()]), chance(20)]);
    check("mayBeWithin", [p, pick([R.PROJ, R.WT, R.DATA, R.aPath()]), chance(20)]);
    check("physicalPath", [p, chance(30)]);
    check("lexicalPath", [p]);
    check("namings", [p]);
    check("foldName", [chance(50) ? p : C.junk(30)]);
    check("expandWord", [R.word(), R.at()]);
    check("expandPath", [R.word(), R.at()]);
    check("isInsideWorktree", [p, pick([R.WT, R.PROJ])]);
    check("laneVerdict", [p, [pick(["src", "src-link", "docs", "."])], R.PROJ]);
    check("fsWritePolicy", [pick<any>([{ kind: "create-file", path: p, bytes: 1 }, { kind: "delete-permanent", paths: [p] }, { kind: "move", from: [p], to: R.aPath() }]), pick([R.PROJ, R.WT])]);
    check("supervisorBoundaryDenial", ["Bash", { command: `cat ${pick(["~/.marvin", "$MARVIN_DATA_DIR", "/home/u/.marvin", "/USERS/nobody-x/.Marvin"])}${pick(["/supervisor", "/./supervisor", "/x/../supervisor", "/x/y/../../Supervisor", "//supervisor", "/../supervisor", "/x/../../supervisor"])}/${C.junk(5)}` }]);
    check("protectedPathDenial", [`${pick(["rm -rf", "mv", "find", "rm"])} ${p}${pick(["", "/", "/*", " -delete"])}`, { home: pick([R.PROJ, C.HOME]) }]);
    check("canonicalForms", [`rm -rf ${p}`, { home: C.HOME }]);
  });
  repeat(300, () => {
    const piece = pick(["gh api ", "git push --x ", "glab x ", "git ", "git push -o ci.pipeline ", "gh pr list; ", "x "]);
    const c = piece.repeat(pick([200, 999, 1000, 1001, 1500, 9000, 20000])) + pick(["", "--help", "glab mr create", " -h"]);
    check("classifyMeteredCiRisk", [c]);
    if (c.length < 20_000) check("vcsInvocations", [c]);
    // Each of these answers can be tens of megabytes.
    if (queue.length >= 8) flush();
  });
  // What spends the budget.
  repeat(6_000, () => {
    const command = H.hostile();
    check("classifyToolCall", ["Bash", { command }, opts()]);
    const where = { cwd: pick([".", ROOT, TREE, null]), home: HOME };
    const [first, second] = [pick(["toolPolicy", "unprovenPart", "sessionWorktreePolicy", "implementerWorktreePolicy", "localOnlyIntegrationPolicy"]), pick(["canonicalForms", "protectedPathDenial", "siblingTreeDenial", "classifyMeteredCiRisk", "classifySharedTreeRisk", "mainTreeRedirect"])];
    for (const fn of [first, second]) {
      if (fn === "toolPolicy") check(fn, ["Bash", { command }, ...(chance(50) ? [{ cwd: ROOT, project: ROOT }] : [])]);
      else if (fn === "unprovenPart") check(fn, [command, { cwd: ROOT, project: ROOT, home: HOME, dataDir: `${HOME}/.marvin` }]);
      else if (fn === "sessionWorktreePolicy" || fn === "implementerWorktreePolicy") check(fn, ["Bash", { command }, TREE, ROOT]);
      else if (fn === "localOnlyIntegrationPolicy") check(fn, ["Bash", { command }, pick([{ mode: "shared" }, null, { mode: "worktree", branch: "marvin/tab/x" }]), pick([null, "impl-1"])]);
      else if (fn === "canonicalForms" || fn === "protectedPathDenial") check(fn, [command, { home: HOME }]);
      else if (fn === "siblingTreeDenial") check(fn, [command, { worktree: TREE, workDir: ROOT, home: HOME }]);
      else if (fn === "mainTreeRedirect") check(fn, [command, ROOT, TREE]);
      else check(fn, [command]);
    }
    // The readers on their own, where the answer is not megabytes.
    if (command.length < 9_000) for (const fn of ["vcsInvocations", "shellWrites", "shellPlaces", "readShell"]) check(fn, fn === "vcsInvocations" ? [command] : [command, where]);
  });
  // MARVIN's own tools, every caller and mode; the forced removal.
  repeat(60_000, () => {
    const tool = pick(H.OWN);
    const input: any = chance(2) ? null : { command: "ls", ...(chance(80) ? { force: pick(H.FORCE) } : {}), ...(chance(80) ? { slug: pick(H.SLUG) } : {}) };
    const o: any = {};
    if (chance(45)) o.agentID = pick(["scout-1", "impl-1", "", "é", "0"]);
    if (chance(35)) o.readOnly = pick([true, false]);
    if (chance(20)) Object.assign(o, { worktree: TREE, workDir: ROOT });
    if (chance(35)) o.mcpServer = { name: "marvin-control", source: pick(["sdk", "sdk", "local", "plugin", ""]) };
    check("classifyToolCall", [tool, input, o]);
    check("marvinToolRefusal", [tool, { agentID: o.agentID, readOnly: o.readOnly }]);
    if (input) check("discardsWork", [tool, input]);
  });
  flush();

  const total = Object.values(tally).reduce((n, t) => n + t.inputs, 0);
  const differ = Object.values(tally).reduce((n, t) => n + t.differ, 0);
  writeFileSync(process.env.POLICY_REPORT!, JSON.stringify({ seed: process.env.POLICY_SEED ?? "1", total, differ, tooSlow, tally, reached, samples }, null, 1));
  process.stdout.write(`${total} inputs, ${differ} unexplained differences\n`);
  console.table(tally);
  if (differ) throw new Error(`${differ} differences; see ${process.env.POLICY_REPORT}`);
}, 3_600_000);
