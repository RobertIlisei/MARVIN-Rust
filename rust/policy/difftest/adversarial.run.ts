// Long hostile commands through every Bash rule, timed on both sides.
import { spawnSync } from "node:child_process";
import { appendFileSync, writeFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";
import { runInNewContext } from "node:vm";

import { test } from "vitest";

import { MODULES, shape } from "./originals";

const BIN = process.env.POLICY_BIN!;
const SIZES = [2_000, 20_000, 100_000];
/** The longest the port may take on one input. */
const LIMIT_MS = 5_000;
/** The original is cut off after this long: some of its regexes backtrack without end. */
const ORIGINAL_LIMIT_MS = 3_000;

const F: Record<string, (...a: any[]) => any> = {};
for (const [path, names] of Object.entries(MODULES)) {
  const module: any = await import(/* @vite-ignore */ path);
  for (const name of names) F[name] = module[name];
}

const PIECES = [
  "git ", "rm -rf ", "$(", "`", "<(", ")", "(", "( ", "{ ", "} ", "<<EOF\n", "<<a ", "<<<", "a|", "a | ", "; ", "& ", "&& ", "sh -c ", "bash <<< ", "echo x | ", "1", "1 ", "a1 ", ">", "> ", "2>&1 ",
  "'", '"', "\\", '"\\', "'\"", "git push ", "git push --x ", "gh api ", "glab ci ", "xargs rm ", "xargs git ", "find . -exec ", "git submodule foreach ", "curl x | tee y; ", "curl x | sh; ", "cat y | ", "rm x | ",
  "cd a;", "cd .. && ", " ", "\n", "\t\u00a0", "é", "a=1 ", "sudo ", "command -p ", "env -S ", "nice -n ", "timeout 5 ", "graphify-out/", "%25", "%2525", "/api/", "localhost:3030/api/", "//", "..", "../", "~/", ".marvin/backlog ",
  ".marvin/plans/ ", "mv a b; ", "tee a ", "find / -delete; ", "# ", "-", "--", "-o ", "kill $(", "pgrep x | ", "rm \\; ", "eval ", "x/*", "\\\n", "for x in ", "case x in ", "a) ", "if ", "do ", "git -c ", "git -C . ", "gh -R ", "echo git ", "grep rm ", "$((", "${", "git mv ", "open('", "marvin/", "git ".repeat(1) + "add x; ",
  "D=a; ", "D=$D/x; ", "for d in a b; do ", "cp x.sh y; ", "mv a.sh b.sh; ", "cat > a.sh <<E\nx\nE\n", "sh a.sh; ", "$(dirname ", "{a,b}", "{a,b}/{c,d} ", "pushd a; ", "popd; ", "> $D ", "while read -r f; do ", "git branch --show-current ",
];
const HEADS = ["", "git push ", "rm -rf x ", "echo ", "curl http://localhost:3030 ", "sh -c '", "git "];

function calls(command: string): [string, any[]][] {
  const env = { home: "/Users/nobody-x" };
  return [
    ["classifyToolCall", ["Bash", { command }, {}]],
    ["sessionWorktreePolicy", ["Bash", { command }, "/repo/proj/.marvin/worktrees/tab-a", "/repo/proj"]],
    ["implementerWorktreePolicy", ["Bash", { command }, "/repo/proj/.marvin/worktrees/tab-a", "/repo/proj"]],
    ["localOnlyIntegrationPolicy", ["Bash", { command }, { mode: "shared" }, null]],
    ["classifyMeteredCiRisk", [command]],
    ["classifySharedTreeRisk", [command]],
    ["unprovenPart", [command, { cwd: "/repo/proj", project: "/repo/proj", ...env }]],
    ["shellPlaces", [command, { cwd: "/repo/proj", ...env }]],
    ["siblingTreeDenial", [command, { worktree: "/repo/proj/.marvin/worktrees/tab-a", workDir: "/repo/proj", ...env }]],
  ];
}

test("adversarial length", () => {
  const env = { home: "/Users/nobody-x", cwd: process.cwd(), port: "3030", dataDir: "/Users/nobody-x/.marvin" };
  process.env.HOME = env.home;
  const rows: any[] = [];
  const slowOriginal = new Set<string>();
  const info = console.info;
  console.info = () => {};
  for (const size of SIZES) {
    for (const [n, piece] of PIECES.entries()) {
      const head = HEADS[n % HEADS.length]!;
      for (const command of [piece.repeat(Math.ceil(size / piece.length)), head + piece.repeat(Math.ceil(size / piece.length)) + " x"]) {
        for (const [fn, args] of calls(command)) {
          appendFileSync(`${process.env.POLICY_REPORT}.progress`, `${size} ${fn} ${JSON.stringify(head)} ${JSON.stringify(piece)}\n`);
          const request = { fn, env, args, time: true, exists: {} };
          const run = spawnSync(BIN, { input: `${JSON.stringify(request)}\n`, encoding: "utf8", maxBuffer: 1 << 30, timeout: 60_000 });
          const row: any = { fn, piece, head: command.startsWith(head) ? head : "", size, chars: command.length };
          rows.push(row);
          if (run.status !== 0) {
            row.port = `failed ${run.status} ${run.signal} ${run.stderr.slice(0, 300)}`;
            continue;
          }
          const got = JSON.parse(run.stdout);
          row.port = got.ms;
          // Do not wait minutes for an original already seen to be quadratic.
          const key = `${fn}:${piece}`;
          if (slowOriginal.has(key)) {
            row.original = "skipped";
            continue;
          }
          const started = performance.now();
          let want: any;
          try {
            const passed = fn === "siblingTreeDenial" ? [args[0], { ...args[1], exists: () => false }] : args;
            const value = runInNewContext("run()", { run: () => F[fn]!(...passed) }, { timeout: ORIGINAL_LIMIT_MS });
            want = { ret: JSON.parse(JSON.stringify(shape(fn, value) ?? null)) };
          } catch (error: any) {
            want = error?.code === "ERR_SCRIPT_EXECUTION_TIMEOUT" ? { hang: true } : { throw: String(error).slice(0, 80) };
          }
          row.original = performance.now() - started;
          // Quadratic in the original: five times the input is 25 times the wait.
          if (row.original > 100) slowOriginal.add(key);
          if (want.hang) {
            row.original = `over ${ORIGINAL_LIMIT_MS}`;
            row.portAnswer = JSON.stringify(got.ret ?? got).slice(0, 120);
          }
          if (fn === "classifyToolCall" && want.ret) delete got.ret?.telemetry;
          const refused = got.throw || got.ret?.reason?.endsWith("MARVIN could not read this command, so it was not run.");
          if (want.ret !== undefined && !isDeepStrictEqual(got.ret, want.ret)) row.verdict = refused ? "port refuses, original answers" : `DIFFER ${JSON.stringify([want.ret, got.ret]).slice(0, 300)}`;
          if (want.throw) row.verdict = refused ? "both refuse" : `original threw ${want.throw}, port answered`;
        }
      }
    }
  }
  console.info = info;
  const worst = (side: "port" | "original") => rows.filter((r) => typeof r[side] === "number").sort((a, b) => b[side] - a[side]).slice(0, 12);
  const summary = {
    calls: rows.length,
    failed: rows.filter((r) => typeof r.port === "string"),
    overLimit: rows.filter((r) => r.port > LIMIT_MS),
    verdicts: rows.filter((r) => r.verdict),
    worstPort: worst("port"),
    worstOriginal: worst("original"),
    originalHangs: rows.filter((r) => typeof r.original === "string" && r.original.startsWith("over")),
  };
  writeFileSync(process.env.POLICY_REPORT!, JSON.stringify(summary, null, 1));
  if (summary.failed.length || summary.overLimit.length || summary.verdicts.some((v: any) => v.verdict.startsWith("DIFFER") || v.verdict.includes("port answered"))) {
    throw new Error(`see ${process.env.POLICY_REPORT}`);
  }
}, 3_600_000);
