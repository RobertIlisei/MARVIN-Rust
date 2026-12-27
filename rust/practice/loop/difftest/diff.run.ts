import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, utimesSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { expect, it } from "vitest";

import * as practice from "../../../../sidecar/packages/runtime/src/practice";
import * as draft from "../../../../sidecar/packages/runtime/src/practice-draft";
import * as fit from "../../../../sidecar/packages/runtime/src/practice-fit";
import * as auditor from "../../../../sidecar/packages/runtime/src/session-auditor";
import * as supervisor from "../../../../sidecar/packages/runtime/src/supervisor-audit";
import { script } from "./gen.mjs";

const dir = process.env.PRACTICE_DIR!;
const data = process.env.MARVIN_DATA_DIR!;
const seed = Number(process.env.PRACTICE_SEED ?? 1);
const now = Date.now();
const work = (root: string, p: string) => join(root, "work", p);

function put(path: string, text: string) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
}

function prepare(root: string, dataDir: string, ops: any[]) {
  const projects = ["p-one", "p-two"].map((id) => ({ id, name: id, workDir: work(root, id) }));
  put(join(dataDir, "projects.json"), JSON.stringify({ projects }));
  for (const p of projects) {
    put(join(p.workDir, "CLAUDE.md"), `# ${p.id}\nKeep the kestrel tidy.\n`);
    // Three areas, so plans can be told apart.
    const nodes = ["db/brindle_table", "db/kestrel_table", "db/marmot_table", "server/brindle_service", "server/kestrel_service", "server/marmot_service", "web/brindle_page", "web/kestrel_page", "web/marmot_page"].flatMap(
      (f) => ["", "_log", "_view", "_sync"].map((n) => ({ id: `${f}${n}`, label: `${f}${n}`, file_type: "code", source_file: `src/${f}${n}.ts` })),
    );
    put(join(p.workDir, "graphify-out", "graph.json"), JSON.stringify({ nodes, links: [] }));
  }
  const sup = ops.find((o) => o.op === "supervisor");
  for (const [name, rows] of [["ledger", sup.ledger], ["inbox", sup.inbox]] as const)
    put(join(dataDir, "supervisor", sup.project, `${name}.jsonl`), rows.map((r: unknown) => JSON.stringify(name === "inbox" ? { at: "x", item: r } : r)).join("\n") + "\n");
}

function read(path: string): unknown {
  try {
    return JSON.parse(readFileSync(path, "utf-8"));
  } catch {
    return null;
  }
}

function ts(root: string, op: any): unknown {
  const p = op.project;
  const nth = <T>(list: T[]): T | undefined => list[op.k % Math.max(list.length, 1)];
  const finding = () => nth(practice.practiceView(p).findings)?.id ?? "none";
  const rule = () => nth(practice.practiceView(p).rules.filter((r) => !r.builtin))?.id ?? "none";
  switch (op.op) {
    case "write": {
      const path = join(data, "sessions", p, `${op.sid}.jsonl`);
      put(path, op.raw);
      utimesSync(path, op.mtime / 1000, op.mtime / 1000);
      return null;
    }
    case "run": {
      const record = practice.runPractice(p, { now: op.now, force: Boolean(op.force) });
      return { record, ledger: read(join(data, "practice", p, "ledger.json")), rules: read(join(data, "practice", "rules.json")) };
    }
    case "view":
      return practice.practiceView(p);
    case "approve":
      return practice.approveFinding(p, finding(), { tier: op.tier, message: op.message, global: op.global });
    case "dismiss":
      return practice.dismissFinding(p, finding(), op.reason);
    case "undismiss": {
      const dismissed = practice.practiceView(p).findings.filter((f) => f.state === "dismissed");
      return practice.undismissFinding(p, nth(dismissed)?.id ?? finding());
    }
    case "fixed":
      return practice.markFindingFixed(p, finding(), op.note);
    case "escalate": {
      const ruled = practice.practiceView(p).findings.filter((f) => f.ruleId);
      return practice.escalateFinding(p, nth(ruled)?.id ?? finding());
    }
    case "skillrule":
      return practice.createSkillRule(p, op.spec);
    case "rule":
      return practice.updateRule(rule(), op.patch);
    case "adopt":
      return practice.adoptRule(p, nth(practice.practiceView(p).starters)?.ruleId ?? "none");
    case "draft": {
      const packet = draft.buildDraftPacket(p, finding());
      return { packet, prompt: packet && draft.renderDraftPrompt(packet), parsed: draft.parseDraft(op.answer) };
    }
    case "audit":
      return auditor.renderAuditPrompt(auditor.buildAuditPacket({ projectId: p, sessionId: op.sid, cwd: work(root, p) }));
    case "supervisor": {
      const packet = supervisor.buildSupervisorAuditPacket(p, { since: op.since });
      return { prompt: supervisor.renderSupervisorAuditPrompt(packet), candidates: supervisor.supervisorAuditCandidates(packet) };
    }
    case "report":
      return { count: auditor.countFindings(op.report), findings: auditor.parseFindings(op.report) };
    case "fit": {
      const result = fit.fitPracticeWeights(op.projects);
      return { result, config: op.apply ? fit.applyFittedWeights(result) : null };
    }
    case "config":
      return practice.writePracticeConfig(op.patch);
    case "reset":
      practice.resetPracticeLedger(p);
      return practice.readLedger(p);
    default:
      throw new Error(op.op);
  }
}

/** Clock readings and random ids differ between the sides; nothing else may. */
function normalise(value: unknown, root: string): string {
  const ids: string[] = [];
  return JSON.stringify(value ?? null)
    .split(root)
    .join("ROOT")
    .replace(/\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z/g, (at) => {
      const t = Date.parse(at);
      return t >= now && t < now + 600_000 ? "<now>" : at;
    })
    .replace(/rule-[0-9a-z]+-[0-9a-z]+/g, (id) => {
      if (!ids.includes(id)) ids.push(id);
      return `rule-${ids.indexOf(id)}`;
    })
    .replace(/"durationMs":\d+/g, '"durationMs":0');
}

it(`seed ${seed}`, () => {
  const ops = script(seed, now);
  const a = join(dir, "a");
  const b = join(dir, "b");
  prepare(a, data, ops);
  prepare(b, join(b, "data"), ops);
  const input = join(dir, "ops.json");
  put(input, JSON.stringify(ops));
  const out = execFileSync(process.env.PRACTICE_BIN!, [input, b], {
    env: { PATH: process.env.PATH, HOME: join(b, "home"), MARVIN_DATA_DIR: join(b, "data") },
    maxBuffer: 1 << 29,
  })
    .toString()
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l));
  expect(out.length).toBe(ops.length);
  let differences = 0;
  const seen: Record<string, number> = {};
  ops.forEach((op, i) => {
    const left = normalise(ts(a, op), a);
    const right = normalise(out[i], b);
    seen[op.op] = (seen[op.op] ?? 0) + 1;
    if (left === right) return;
    differences += 1;
    if (differences > 3) return;
    let at = 0;
    while (left[at] === right[at]) at += 1;
    console.log(`DIFF seed ${seed} op ${i} ${op.op} ${op.project ?? ""} at ${at}\n  ts   ${left.slice(Math.max(0, at - 200), at + 200)}\n  rust ${right.slice(Math.max(0, at - 200), at + 200)}`);
  });
  // What the histories reached, so an empty comparison cannot pass unnoticed.
  const states: Record<string, number> = {};
  for (const p of ["p-one", "p-two"])
    for (const run of ops.map((o, i) => [o, out[i]] as const).filter(([o]) => o.op === "run" && o.project === p))
      for (const f of Object.values((run[1] as any).ledger?.findings ?? {}) as any[]) states[f.state] = (states[f.state] ?? 0) + 1;
  const verbs = ops.map((o, i) => [o.op, out[i] as any] as const);
  const ok = (name: string) => verbs.filter(([o, r]) => o === name && (r === true || r?.ok === true)).length;
  const kinds = new Set<string>();
  for (const [o, r] of verbs) if (o === "run") for (const f of Object.values(r.ledger?.findings ?? {}) as any[]) kinds.add(f.kind);
  console.log(
    `seed ${seed}: kinds ${[...kinds].sort().join(" ")}, ${ops.length} ops, ${differences} differences; approved ${ok("approve")}, escalated ${ok("escalate")}, adopted ${ok("adopt")}, undone ${ok("undismiss")}; states ${JSON.stringify(states)}`,
  );
  expect(differences).toBe(0);
}, 600_000);
