// Records every call the original's own tests make to a ported function.
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { isDeepStrictEqual } from "node:util";

import { expect, vi } from "vitest";

import { shape } from "./originals";

const { seen, state } = vi.hoisted(() => ({ seen: new Set<string>(), state: { depth: 0 } }));
const OUT = process.env.POLICY_RECORD!;
// With POLICY_LIVE (the built `policy_call` example) each call is also asked of
// the port there and then, against the same files; OUT gets the differences.
const BIN = process.env.POLICY_LIVE;
const tally = { calls: 0 };

function compare(line: string, record: any) {
  const answer = JSON.parse(execFileSync(BIN!, { input: `${line}\n`, maxBuffer: 1 << 28 }).toString());
  const refused = answer.throw === true || /MARVIN could not read this command/.test(answer.ret?.reason ?? "");
  const same = record.throw ? refused : isDeepStrictEqual(answer.ret, JSON.parse(JSON.stringify(record.ret ?? null)));
  tally.calls++;
  appendFileSync(`${OUT}.count`, "1");
  if (!same) appendFileSync(OUT, `${JSON.stringify({ test: record.test, fn: record.fn, args: record.args, want: record.ret, got: answer })}\n`);
}

const ports = vi.hoisted(() => ({ read: (() => "3030") as () => string }));
ports.read = (await vi.importActual<any>("../../../sidecar/packages/tools/src/supervisor-boundary.ts")).sidecarPort;

function env() {
  const raw = (process.env.MARVIN_DATA_DIR ?? "").trim();
  return { home: homedir(), cwd: process.cwd(), port: ports.read(), dataDir: raw ? resolve(raw) : resolve(homedir(), ".marvin") };
}

function wrap(module: any, names: string[]) {
  const out: any = { ...module };
  for (const name of names) {
    const real = module[name];
    if (typeof real !== "function") throw new Error(`no function ${name}`);
    out[name] = (...args: any[]) => {
      // Only what a test calls itself: the inner calls are covered by it.
      const outer = state.depth === 0;
      if (!outer) return real(...args);
      const record: any = { fn: name, env: env(), test: expect.getState().currentTestName, file: expect.getState().testPath };
      let passed = args;
      if (name === "siblingTreeDenial") {
        const answers: Record<string, boolean> = {};
        const ask = args[1].exists ?? existsSync;
        passed = [args[0], { ...args[1], exists: (p: string) => (answers[p] = ask(p)) }];
        record.exists = answers;
      }
      const lines: any[] = [];
      const keep = (line: unknown) => {
        const text = String(line);
        if (!text.startsWith("[marvin.telemetry] ")) return;
        const { at: _at, ...rest } = JSON.parse(text.slice("[marvin.telemetry] ".length));
        lines.push(rest);
      };
      const gate = name === "classifyToolCall";
      const info = console.info;
      const warn = console.warn;
      if (gate) {
        console.info = keep;
        console.warn = keep;
      }
      const finish = () => {
        state.depth--;
        console.info = info;
        console.warn = warn;
        record.args = passed;
        const line = JSON.stringify(record, (_, v) => (v instanceof Map ? Object.fromEntries(v) : v));
        if (BIN && !seen.has(line)) {
          seen.add(line);
          compare(line, record);
          return;
        }
        if (!seen.has(line)) {
          seen.add(line);
          appendFileSync(OUT, line + "\n");
        }
      };
      state.depth++;
      try {
        const value = real(...passed);
        record.ret = shape(name, value);
        if (gate) record.ret = { ...record.ret, telemetry: lines };
        finish();
        return value;
      } catch (error) {
        record.throw = true;
        finish();
        throw error;
      }
    };
  }
  return out;
}

vi.mock("../../../sidecar/packages/tools/src/policy.ts", async (original) => wrap(await original(), ["toolPolicy", "mcpToolPolicy", "isTrustedMcpName", "isSubagentDispatch", "looksLikeSubagentDispatch"]));
vi.mock("../../../sidecar/packages/tools/src/supervisor-boundary.ts", async (original) => wrap(await original(), ["supervisorBoundaryDenial"]));
vi.mock("../../../sidecar/packages/tools/src/vcs-command.ts", async (original) => wrap(await original(), ["vcsInvocations", "tooLongToFollow", "gitArgs", "takeHeredocs", "takeSubstitutions", "commandIndex", "cleanArg", "basename"]));
vi.mock("../../../sidecar/packages/tools/src/shell-words.ts", async (original) => wrap(await original(), ["splitStages", "stageWords"]));
vi.mock("../../../sidecar/packages/tools/src/shell-commands.ts", async (original) => wrap(await original(), ["shellCommands", "readShell", "resolvePath"]));
vi.mock("../../../sidecar/packages/tools/src/destructive-forms.ts", async (original) => wrap(await original(), ["canonicalForms"]));
vi.mock("../../../sidecar/packages/tools/src/protected-paths.ts", async (original) => wrap(await original(), ["protectedPathDenial", "siblingTreeDenial"]));
vi.mock("../../../sidecar/packages/tools/src/fs-constants.ts", async (original) => wrap(await original(), ["hasDenySegment", "isSecretFileName", "isGraphifyCacheDir", "isMarvinScratchDir"]));
vi.mock("../../../sidecar/packages/tools/src/fs-write-policy.ts", async (original) => wrap(await original(), ["fsWritePolicy"]));
vi.mock("../../../sidecar/packages/tools/src/lanes.ts", async (original) => wrap(await original(), ["normaliseRel", "isInsideLane", "laneVerdict", "describeLane"]));
vi.mock("../../../sidecar/packages/tools/src/metered-ci.ts", async (original) => wrap(await original(), ["classifyMeteredCiRisk", "describeMeteredCiRisk", "meteredCiAlternative"]));
vi.mock("../../../sidecar/packages/tools/src/paths.ts", async (original) => wrap(await original(), ["expandWord", "expandPath", "lexicalPath", "physicalPath", "foldName", "within", "mayBeWithin", "namings"]));
vi.mock("../../../sidecar/packages/tools/src/shell-writes.ts", async (original) => wrap(await original(), ["shellWrites", "shellBuilds", "shellHomeReferences", "shellPlaces"]));
vi.mock("../../../sidecar/packages/tools/src/read-only-commands.ts", async (original) => wrap(await original(), ["branchOnlyLists"]));
vi.mock("../../../sidecar/packages/tools/src/read-only-shell.ts", async (original) => wrap(await original(), ["isProvenRead", "unprovenPart", "harmlessLook"]));
vi.mock("../../../sidecar/packages/tools/src/shared-tree.ts", async (original) => wrap(await original(), ["classifySharedTreeRisk", "describeSharedTreeRisk"]));
vi.mock("../../../sidecar/packages/git/src/argv-guards.ts", async (original) => wrap(await original(), ["isSafeRef", "isSafePathspec", "isSafeRemote", "isSafeCommitMessage", "containsForbiddenFlag"]));
vi.mock("../../../sidecar/packages/git/src/git-write-policy.ts", async (original) => wrap(await original(), ["gitWritePolicy"]));
vi.mock("../../../sidecar/packages/git/src/parse-porcelain-v2.ts", async (original) => wrap(await original(), ["parsePorcelainV2"]));
vi.mock("../../../sidecar/packages/runtime/src/sdk-runner.ts", async (original) => wrap(await original(), ["classifyToolCall", "writesUnderGraphOut", "remapGraphExtractionDispatch", "isMutatingToolCall", "skipsContainmentConfirms"]));
vi.mock("../../../sidecar/packages/runtime/src/worktrees.ts", async (original) => wrap(await original(), ["isInsideWorktree", "implementerWorktreePolicy", "sessionWorktreePolicy", "mainTreeRedirect", "localOnlyIntegrationPolicy"]));
vi.mock("../../../sidecar/packages/runtime/src/worktree-setup.ts", async (original) => wrap(await original(), ["isReservedWorktreeEnvName"]));
vi.mock("../../../sidecar/packages/runtime/src/job-gate.ts", async (original) => wrap(await original(), ["asShellCall"]));
