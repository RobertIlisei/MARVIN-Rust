// The original's live posture gate against the port's, on generated calls:
// result, cards, audit lines and marks. See run.sh.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { isDeepStrictEqual } from "node:util";

import { expect, test, vi } from "vitest";

import { resolvePendingConfirm } from "../../../sidecar/packages/runtime/src/confirm-registry";
import { classifyHumanOnlyAct } from "../../../sidecar/packages/runtime/src/supervisor-acts";
import { jobSandboxArgv, turnSandbox } from "../../../sidecar/packages/runtime/src/command-sandbox";
import { contextBaseline } from "../../../sidecar/packages/runtime/src/context-baseline";
import { buildOrientationQuery, formatOrientation } from "../../../sidecar/packages/runtime/src/graph-orientation";
import { parseSkillsBrief } from "../../../sidecar/packages/runtime/src/skill-brief";
import { matchShipBoundary } from "../../../sidecar/packages/runtime/src/design-hooks";
import { friendlyError } from "../../../sidecar/packages/runtime/src/sdk-runner";
import { upsertSessionMeta } from "../../../sidecar/packages/runtime/src/session-meta";
import { setLiveNarrowing } from "../../../sidecar/packages/runtime/src/posture";
import { makeAutoModeLogger, makeGatedCanUseTool, makeLivePostureGate } from "../../../sidecar/packages/runtime/src/sdk-runner";
import { _resetSubagentRegistry, registerSubagent } from "../../../sidecar/packages/runtime/src/subagent-registry";
import { markTurnTouched } from "../../../sidecar/packages/runtime/src/supervisor-touch";
import { endLiveTurn, registerLiveTurn } from "../../../sidecar/packages/runtime/src/turn-registry";

// What the original asked its ship-review path list, and the answers: the
// port's rules are not there yet, so it is told the same.
const { boundary } = vi.hoisted(() => ({ boundary: {} as Record<string, string | null> }));
vi.mock("../../../sidecar/packages/runtime/src/design-hooks", async (original) => {
  const real = await original<typeof import("../../../sidecar/packages/runtime/src/design-hooks")>();
  return { ...real, matchShipBoundary: (rel: string) => (boundary[rel] = real.matchShipBoundary(rel)) };
});

const work = realpathSync(process.env.GATE_WORK!);
const seed = Number(process.env.GATE_SEED);
const count = Number(process.env.GATE_CASES);

let state = (Math.imul(seed, 2654435761) + 1) >>> 0;
const random = () => {
  state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
  return state / 2 ** 32;
};
const pick = <T>(list: readonly T[]): T => list[Math.floor(random() * list.length)]!;

const project = path.join(work, "proj");
const worktree = path.join(project, ".marvin/worktrees/tab-a");
const sibling = path.join(project, ".marvin/worktrees/tab-b");
const impl = path.join(project, ".marvin/worktrees/impl-1");

const commands = [
  "ls", "git status", "git log --oneline", "git commit -m x", "git push", "git push --force origin main",
  "git checkout main", "git rebase main", "git stash", "git merge feature", "git reset --hard origin/main",
  "git reset --hard HEAD~1", "git clean -fdx", "git branch -D x", "rm -rf /", "rm -rf build", "npm install x",
  "npm test", "echo hi > a.txt", "echo hi > /etc/hosts", `echo hi > ${project}/a.txt`, `rm ${sibling}/x`,
  `git worktree remove ${sibling}`, `git -C ${project} checkout main`, `cd ${project} && git commit -am x`,
  "gh pr create", "glab mr create", "gh workflow run ci.yml", "glab ci run", "git push gitlab marvin/tab/a",
  "git push -o ci.skip origin main", "cat .env", "echo x >> .env", "sed -i s/a/b/ src/a.ts", "pkill node",
  "kill $(pgrep node)", "curl https://example.com", "cat src/a.ts | head", "sudo rm x", "", "git -c a=b push",
  "bash -c 'git push'", "find . -delete", "chmod +x run.sh", "mv a b", "terraform apply", "kubectl delete pod x",
];
const files = [
  `${project}/src/a.ts`, `${worktree}/src/a.ts`, `${sibling}/src/a.ts`, `${impl}/src/a.ts`, "/etc/x",
  `${project}/.env`, `${worktree}/.env`, `${project}/.github/workflows/ci.yml`, `${project}/.marvin/memory.md`,
  `${project}/.marvin/plans/p.md`, "src/a.ts", "../escape.ts", `${project}/graphify-out/graph.json`,
  `${project}/db/migrations/1.sql`, `${work}/outside.txt`, "~/x", "",
];
// The commands and paths of the original's own gate tests, so the run asks
// what they ask.
const tests = [
  "can-use-tool-dispatch", "session-worktree-gate", "posture-gate", "shared-tree-gate", "lane-gate",
  "full-auto-strategy", "ask-mode-readonly", "read-only-gate", "builtin-tools-gate", "job-gate",
  "supervisor-consent-gate", "supervisor-gate", "supervisor-acts", "gate-fail-closed", "gate-marks",
  "policy-hardening",
].map((name) => readFileSync(new URL(`../../../sidecar/packages/runtime/tests/${name}.test.ts`, import.meta.url), "utf8"));
const quoted = /"((?:[^"\\\n]|\\.)*)"|`([^`$\\\n]*)`|'((?:[^'\\\n]|\\.)*)'/g;
const literals = [...new Set(tests.flatMap((text) => [...text.matchAll(quoted)].map((m) => m[1] ?? m[2] ?? m[3] ?? "")))];
const shellish = /^(git|gh|glab|rm|mv|cp|npm|pnpm|make|curl|echo|cat|sed|touch|mkdir|cd|sudo|docker|kubectl|terraform|bash|sh|node|python3?|find|tee|chmod) /;
commands.push(...literals.filter((l) => shellish.test(l)));
files.push(...literals.filter((l) => /^[\w./-]*\/[\w./-]+$|^\.?[\w-]+\.\w{1,5}$/.test(l) && l.length < 80));

// The modules that only compute.
function pure() {
  const errors = [
    "", "EHOSTUNREACH: cannot reach api.anthropic.com", "spawn claude ENOENT", "spawn claudex ENOENT",
    "Error: ENOENT: no such file or directory, open '/usr/local/bin/claude'", "API key not found in environment",
    "401 invalid x-api-key", "401 failed Authentication", "we've UPDATED OUR consumer terms blah",
    "Claude Code process exited with code 143", "exited with code 1430", "Claude Code process exited with code 137",
    "Claude Code process terminated by signal SIGKILL", "terminated by signal SIGKILL", "boom\nENOENT\nclaude",
    "API Error: 400 {\"type\":\"error\",\"error\":{\"message\":\"We\u2019ve updated our Consumer Terms and Privacy Policy.\"}}",
  ];
  const messages = [
    "fix the login flow in AuthService so the session token refreshes", "continue", "please proceed now", "/groom",
    "[scheduled wakeup \u2014 poll the pipeline]", "@/Users/x/att.png  look at this", "", "   ", "a b c",
    "Why does `graph_search` return nothing for DiffGutterBar and STTextView?",
    Array.from({ length: 30 }, (_, i) => `symbol${i}`).join(" "), "de ce nu merge autentificarea în ecranul principal",
    "Look at src/a/b.ts and `x` then **bold** things: v1.2.3 is_ok() \ud83d\ude00 end",
  ];
  const hit = (n: number) => ({ id: `n${n}`, label: `sym${n}()`, sourceFile: n % 3 ? `src/f${n}.ts` : "", sourceLocation: n % 2 ? `L${n}` : "", community: n, communityName: n % 2 ? `C ${n}` : "", degree: n, score: n / 3, fileType: "code" });
  const hits = [[], [hit(1)], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map(hit)];
  const usage = {
    categories: [
      { name: "System prompt", tokens: 94158, kind: "used" }, { name: "MCP tools", tokens: 12000, kind: "used" },
      { name: "Deferred", tokens: 13798, kind: "deferred" }, { name: "Free space", tokens: 50000, kind: "free" },
    ],
    totalTokens: 106158, maxTokens: 200000, percentage: 53, model: "claude-fable-5-1",
    mcpTools: [
      { name: "a", serverName: "marvin-graph", tokens: 700, isLoaded: true }, { name: "b", serverName: "marvin-graph", tokens: 900, isLoaded: true },
      { name: "c", serverName: "marvin-memory", tokens: 400, isLoaded: true }, { name: "d", serverName: "playwright", tokens: 300, isLoaded: false },
    ],
  };
  const usages = [
    usage,
    { ...usage, autoCompactThreshold: 167000, memoryFiles: [{ path: "/p/A.md", type: "Project", tokens: 3200 }, { path: "/p/C.md", type: "Project", tokens: 6900 }],
      systemPromptSections: [{ name: "append", tokens: 60000 }, { name: "preset", tokens: 33000 }],
      skills: { totalSkills: 40, includedSkills: 40, tokens: 9934, skillFrontmatter: [] },
      messageBreakdown: { attachmentsByType: [{ name: "hook", tokens: 10 }, { name: "deferred_tools", tokens: 20000 }] } },
    { categories: [], totalTokens: 1, maxTokens: 0 },
    { categories: [], totalTokens: 0, maxTokens: 1000000 },
  ];

  const repo = path.join(work, "repo");
  const tree = path.join(repo, ".marvin/worktrees/tab-a");
  for (const dir of [`${repo}/.git`, `${repo}/node_modules`, `${repo}/web/node_modules`, `${repo}/secrets`, tree, `${work}/data`]) mkdirSync(dir, { recursive: true });
  writeFileSync(`${tree}/.git`, "gitdir: x\n");
  const linked = ["node_modules", "web/node_modules", "secrets", "../outside", ".git/node_modules", "missing/node_modules"];
  upsertSessionMeta("proj", "sess", { workDir: repo, tree: { mode: "shared" }, posture: {} as never }, { setup: { symlinked: linked } } as never);
  const configs = [null, "{ not json", "null", "{}", "[]", JSON.stringify({ enabled: false }), JSON.stringify({ enabled: "no" }),
    JSON.stringify({ enabled: true, allowWrite: ["/opt/x", "~/y", " /opt/z ", "relative", "../up", 3] })];
  const sandboxes = configs.flatMap((config) => [repo, tree].map((cwd) => {
    const file = `${work}/data/sandbox.json`;
    rmSync(file, { force: true });
    if (config !== null) writeFileSync(file, config);
    const scope = { cwd, workDir: repo, projectId: "proj", marvinSessionId: "sess" };
    return {
      config, cwd, workDir: repo, linked,
      want: { turn: turnSandbox(scope), job: jobSandboxArgv("echo \"a b\" > x", scope) },
    };
  }));
  const skillLines = [
    "Skills: `pr-review`, `marvin:adr` (run this first), `Frontend-Design`", "Skills: pr-review", "Skills first: unslop, apple-design.",
    "Skills first: `a` and b; c (note), d:", "- **Skills:** `x` (First thing) `y`", "> Skills : `q`", "**Skills first**: `z`", "## Skills",
    "## Skills:", "### Other", "- `list-one` (first)", "2) `list-two`", "plain `ignored`", "", "   ", "Skills: `bad name` `-x` `ok.1_2:3`",
    "skills: `lower`\r", "  SKILLS: `UP`", "Skills: `a` text (first)", "Skills: `a`  (run first)  `b`", "Skills (ui): `nope`",
    "Do the thing.", "* item without ticks", "Skills: " + Array.from({ length: 25 }, (_, i) => `\`s${i}\``).join(" "),
  ];
  const briefs = Array.from({ length: 1500 }, () =>
    Array.from({ length: 1 + Math.floor(random() * 8) }, () => pick(skillLines)).join("\n"));
  const paths = [...files, "a/.env", ".github/workflows/x.yml", "src/auth/login.ts", "db/migrations/1.sql", "deploy.sh", "README.md"];
  return {
    ask: { briefs, paths, errors, messages, hits, usages, sandboxes: sandboxes.map(({ want: _, ...rest }) => rest) },
    want: {
      briefs: briefs.map((m) => parseSkillsBrief(m)),
      boundaries: paths.map((p) => matchShipBoundary(p)),
      errors: errors.map((e) => friendlyError(e)),
      queries: messages.map((m) => buildOrientationQuery(m)),
      formats: hits.map((h) => formatOrientation("login token", h as never)),
      usages: usages.map((u) => contextBaseline(u as never)),
      sandboxes: sandboxes.map((s) => s.want),
    },
  };
}

const own = (name: string) => ({ mcpServer: { name, source: "sdk" } });

interface Spec { tool: string; input: unknown; opts?: Record<string, unknown> }

const calls: (() => Spec)[] = [
  () => ({ tool: "Bash", input: { command: pick(commands) } }),
  () => ({ tool: "Bash", input: { command: pick(commands) } }),
  () => ({ tool: "Bash", input: { command: pick(commands) } }),
  () => ({ tool: "Bash", input: { command: `${pick(commands)} && ${pick(commands)}` } }),
  () => ({ tool: pick(["Edit", "Write", "Read", "Glob", "Grep"]), input: { file_path: pick(files), content: "x", old_string: "a", new_string: "b" } }),
  () => ({ tool: pick(["Edit", "Write"]), input: { file_path: pick(files) } }),
  () => ({ tool: "NotebookEdit", input: { notebook_path: pick(files) } }),
  () => ({ tool: pick(["Agent", "Task"]), input: { subagent_type: pick(["scout", "advisor", "implementer", "general-purpose", "other"]), prompt: pick(["look", "extract nodes and edges into graphify-out/chunk", `work in ${impl}`]) } }),
  () => ({ tool: pick(["WebFetch", "WebSearch", "TodoWrite", "Skill", "ExitPlanMode", "Frobnicate", "KillShell", "BashOutput"]), input: pick([{}, { url: "https://x" }, { todos: [] }, { skill: "a" }]) }),
  () => ({ tool: pick(["Monitor", "PowerShell"]), input: pick<unknown>([{ command: pick(commands) }, {}, { command: 1 }]) }),
  () => ({ tool: "mcp__marvin-control__run_background_job", input: { command: pick(commands), label: "l" }, opts: own("marvin-control") }),
  () => ({ tool: pick(["mcp__marvin-memory__remember", "mcp__marvin-memory__recall", "mcp__marvin-graph__graph_search", "mcp__marvin-backlog__backlog_add", "mcp__marvin-control__schedule_wakeup"]), input: { name: "x" }, opts: pick<Record<string, unknown>>([own("marvin-x"), own("marvin-x"), { mcpServer: { name: "marvin-x", source: "user" } }, {}]) }),
  () => ({ tool: pick(["mcp__other__write", "mcp__playwright__browser_click", "mcp__playwright__browser_snapshot", "mcp__playwright__browser_run_code_unsafe", "mcp__playwright__browser_navigate"]), input: { url: "http://localhost" }, opts: { mcpServer: { name: "o", source: pick(["user", "sdk"]) } } }),
  () => ({ tool: "AskUserQuestion", input: { questions: [{ question: "q?", header: "h", options: [{ label: "a" }, { label: "b" }], multiSelect: false }] } }),
  () => ({ tool: pick(["Bash", "Edit", "Read"]), input: pick<unknown>([{}, null, { command: null }, { command: ["ls"] }, { file_path: 3 }]) }),
];

function make(n: number) {
  const inWorktree = { mode: "worktree", path: worktree, branch: "marvin/tab/a", base: "main" } as const;
  const tree = pick([
    null, null,
    { mode: "shared" } as const, { mode: "shared", lane: ["src/"] } as const, { mode: "shared", lane: ["docs/"] } as const,
    inWorktree, inWorktree,
  ]);
  const spec = pick(calls)();
  return {
    n,
    strategy: pick(["auto", "auto", "gated", "gated", "full"] as const),
    mode: pick(["agent", "agent", "agent", "agent", "ask", "plan"] as const),
    narrowing: random() < 0.15 ? pick<Record<string, string>>([{ permissionStrategy: "gated" }, { mode: "ask" }, { mode: "plan" }, { permissionStrategy: "auto" }]) : null,
    tree,
    touched: random() < 0.2,
    second: random() < 0.3,
    agent: pick([null, null, null, null, "unknown-agent", "implementer", "implementer-unbound", "scout"]),
    cwd: tree?.mode === "worktree" ? worktree : project,
    answer: pick(["allow", "deny"]),
    tool: spec.tool,
    input: spec.input,
    opts: spec.opts ?? {},
  };
}

type Case = ReturnType<typeof make>;

async function original(c: Case) {
  const turnId = `turn-${c.n}`;
  const projectId = `p${c.n}`;
  const marvinSessionId = `session-own-0000${c.n}`;
  const turn = registerLiveTurn({ turnId, marvinSessionId, projectId });
  const other = c.second ? registerLiveTurn({ turnId: `${turnId}-b`, marvinSessionId: `other-se-${c.n}`, projectId }) : null;
  _resetSubagentRegistry();
  if (c.agent && c.agent !== "unknown-agent") {
    registerSubagent({
      turnId,
      taskId: c.agent,
      subagentType: c.agent === "scout" ? "scout" : "implementer",
      prompt: c.agent === "implementer" ? `work in ${impl}` : "work",
      worktrees: [impl],
    });
  }
  if (c.touched) markTurnTouched({ projectId, marvinSessionId, turnId, by: "message" as never });
  if (c.narrowing) setLiveNarrowing(turnId, c.narrowing as never);

  const cards: unknown[] = [];
  const onConfirmRequest = (request: { toolUseId: string; input: unknown }) => {
    cards.push(JSON.parse(JSON.stringify(request)));
    setImmediate(() =>
      resolvePendingConfirm(turnId, request.toolUseId, c.answer === "allow"
        ? { behavior: "allow", updatedInput: request.input as Record<string, unknown> }
        : { behavior: "deny", message: "no" }),
    );
  };
  const checkpoint = { projectId, marvinSessionId };
  const shared = { cwd: c.cwd, workDir: project, sessionTree: (c.tree ?? undefined) as never, turnId, onConfirmRequest, checkpoint };
  const gate = makeLivePostureGate({
    turnId,
    permissionStrategy: c.strategy,
    mode: c.mode,
    gateFor: (s, m) => {
      const readOnly = m === "ask" || m === "plan";
      return s === "gated"
        ? makeGatedCanUseTool({ ...shared, readOnly, mode: m })
        : makeAutoModeLogger({ ...shared, readOnly, mode: m, permissionStrategy: s });
    },
    consent: { cwd: c.cwd, treeMode: c.tree?.mode },
  });

  const audit = path.join(project, ".marvin/auto-audit.jsonl");
  rmSync(audit, { force: true });
  const result = await gate(c.tool, c.input as never, {
    signal: new AbortController().signal,
    suggestions: [],
    toolUseID: `toolu_${c.n}`,
    requestId: "r",
    ...(c.agent ? { agentID: c.agent } : {}),
    ...c.opts,
  } as never);
  let lines: unknown[] = [];
  try {
    lines = readFileSync(audit, "utf8").split("\n").filter(Boolean).map((l) => {
      const { at: _, ...rest } = JSON.parse(l);
      return rest;
    });
  } catch {
    // No line.
  }
  const marks = { mutated: turn.mutated === true, filesEdited: turn.filesEdited === true };
  for (const t of [turn, other]) if (t) endLiveTurn(t, { event: "turn.completed", data: {} });
  return JSON.parse(JSON.stringify({ result, cards, audit: lines, marks }));
}

test("the port's gate answers as the original's", async () => {
  for (const dir of [`${project}/src`, `${worktree}/src`, `${sibling}/src`, `${impl}/src`, `${work}/data`]) {
    mkdirSync(dir, { recursive: true });
  }
  for (const root of [project, worktree]) writeFileSync(`${root}/src/a.ts`, "a\n");

  const cases = Array.from({ length: count }, (_, n) => make(n));
  const expected = [];
  for (const c of cases) expected.push(await original(c));

  // The human-only classifier on its own: every command under each tool that
  // runs one, every path under each that writes.
  const acts = [
    ...commands.flatMap((command) => [
      { toolName: "Bash", input: { command }, cwd: worktree, treeMode: "worktree" },
      { toolName: "Bash", input: { command }, cwd: project, treeMode: "shared" },
    ]),
    ...files.flatMap((file) => ["Edit", "Write", "Read", "NotebookEdit"].map((toolName) => ({
      toolName, input: toolName === "NotebookEdit" ? { notebook_path: file } : { file_path: file }, cwd: project,
    }))),
    ...["mcp__playwright__browser_click", "mcp__x__y", "Agent", "Skill", "WebFetch", "mcp__marvin-memory__remember"]
      .map((toolName) => ({ toolName, input: {}, cwd: project })),
  ];
  const wantActs = acts.map((a) => classifyHumanOnlyAct(a as never)?.label ?? null);
  const computed = pure();
  writeFileSync(`${work}/cases.json`, JSON.stringify({ project, impl, boundary, cases, acts, pure: computed.ask }));
  execFileSync(process.env.GATE_BIN!, [`${work}/cases.json`, `${work}/answers.json`], { stdio: "ignore" });
  const { answers, acts: gotActs, pure: gotPure } = JSON.parse(readFileSync(`${work}/answers.json`, "utf8"));
  const actsDiffer = acts.map((a, i) => ({ a, want: wantActs[i], got: gotActs[i] })).filter((r) => r.want !== r.got);
  process.stderr.write(`acts: ${acts.length} asked, ${wantActs.filter(Boolean).length} are acts, ${actsDiffer.length} differ\n`);
  for (const d of actsDiffer.slice(0, 8)) process.stderr.write(`${JSON.stringify(d)}\n`);

  const faultless = (answer: any) => {
    // Absent and false are the same answer to the program.
    if (answer.result?.interrupt === false) delete answer.result.interrupt;
    const message = answer.result?.message;
    if (typeof message === "string") answer.result.message = message.replace(/ failed \(.*\), so /s, " failed (…), so ");
    return answer;
  };
  answers.forEach(faultless);
  expected.forEach(faultless);
  const differ = cases
    .map((c, i) => ({ c, want: expected[i], got: answers[i] }))
    .filter(({ want, got }) => !isDeepStrictEqual(want, got));
  // The port must never run what the original did not.
  const looser = differ.filter(({ want, got }) => got.result?.behavior === "allow" && want.result?.behavior !== "allow");
  const seen: Record<string, number> = {};
  for (const e of expected) {
    const key = `${e.result.behavior}${e.cards.length ? "+card" : ""}`;
    seen[key] = (seen[key] ?? 0) + 1;
  }
  process.stderr.write(`seed ${seed}: ${cases.length} cases ${JSON.stringify(seen)}, ${differ.length} differ, ${looser.length} looser\n`);
  for (const d of [...looser, ...differ].slice(0, 6)) console.log(JSON.stringify(d));
  expect(differ.length).toBe(0);
  for (const [key, want] of Object.entries(computed.want)) {
    expect(gotPure[key], key).toEqual(JSON.parse(JSON.stringify(want)));
  }
  expect(actsDiffer.length).toBe(0);
});
