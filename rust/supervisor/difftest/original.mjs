// The original side of the comparison: one JSON op per line on stdin, one
// answer per line on stdout. The world (tabs, cards, worktrees) is what the
// ops say it is; nothing is run.
import { readFileSync } from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";

const ROOT = process.env.ROOT;
const EPOCH = 1_800_000_000_000;
const PROJECT = "proj";
console.log = console.info = console.warn = console.error = () => {};

let now = EPOCH;
const Real = Date;
globalThis.Date = class extends Real {
  constructor(...args) {
    super(...(args.length ? args : [now]));
  }
  static now() {
    return now;
  }
};

const runtime = (name) => import(`${process.env.SIDE}/packages/runtime/src/${name}.ts`);
const stateMod = await runtime("supervisor-state");
const mcp = await runtime("supervisor-mcp");
const actions = await runtime("supervisor-inbox-actions");
const inbox = await runtime("supervisor-inbox");
const ledger = await runtime("supervisor-ledger");
const messages = await runtime("supervisor-messages");
const follows = await runtime("supervisor-follows");
const queue = await runtime("supervisor-queue");
const merge = await runtime("supervisor-merge");
const { ActionLimiter } = await runtime("supervisor-policy");
const dispatch = await runtime("supervisor-dispatch");
const confirms = await runtime("confirm-registry");
const { NextRequest } = await import("next/server");

stateMod.bootSupervisor();
const token = readFileSync(stateMod.supervisorTokenPath(), "utf8").trim();

let world = {};
let performed = [];
const did = (what) => performed.push(what);
const costs = async () => (id) => {
  const tier = /^claude-(haiku|sonnet|opus)-5$/.exec(id)?.[1];
  return tier ? { tier } : null;
};
const ok = { ok: true };
const of = (key, id) => world[key]?.[id];
const limiter = new ActionLimiter(() => stateMod.getSupervisorState(PROJECT).caps);

function deps(wakeId, conversation) {
  return {
    listRows: async () => structuredClone(world.rows ?? []),
    getPending: (turnId, toolUseId) => {
      const p = of("pending", `${turnId}|${toolUseId}`);
      return p ? { toolName: p.tool, originalInput: p.input, raisedBy: p.rule ?? null } : null;
    },
    readTranscriptTail: (s) => of("transcripts", s) ?? "",
    readBrief: (s) => of("briefs", s) ?? null,
    tabStartedAt: (s) => of("started", s) ?? null,
    readPlanText: (s) => of("plans", s) ?? "",
    modelLookup: costs,
    sendRefusal: (s) => of("refusal", s) ?? null,
    queuedDuplicate: (s) => of("duplicate", s) === true,
    coldTab: (s) => of("cold", s) ?? { idleMs: null, transcriptBytes: null },
    scopeMet: (s) => !!of("scopeMetAt", s),
    scopeMetAt: (s) => of("scopeMetAt", s) ?? null,
    failedTurnsInARow: (s) => of("failed", s) ?? 0,
    lastUserTurnAt: (s) => of("lastUser", s) ?? null,
    modelLabel: async (m) => m,
    worktrees: {
      list: async () => world.worktrees ?? [],
      preview: async () => world.preview ?? null,
      sweep: async () => (did({ sweep: true }), world.sweep ?? []),
    },
    userRequest: (id) => messages.getUserMessage(PROJECT, id),
    newTabBase: async () => world.base ?? null,
    postReply: (text, items = [], extra = {}) => {
      const origin = conversation ? { kind: "message", messageIds: conversation } : extra.followId ? { kind: "follow", followId: extra.followId } : null;
      if (!origin) throw new Error("a report names one of this wake's follows");
      return messages.addSupervisorReply(PROJECT, text, { wakeId: wakeId ?? "", origin, items, refs: extra.refs ?? [] });
    },
    listTabs: () => world.tabs ?? [],
    perform: {
      answer: (a) => (did({ answer: { turnId: a.turnId, toolUseId: a.toolUseId, answers: a.answers, other: a.other } }), world.answerError ? { ok: false, error: world.answerError } : ok),
      send: async (m) => (did({ send: { session: m.marvinSessionId, text: m.text, kind: m.kind } }), world.sendError ? { ok: false, code: "busy", reason: world.sendError } : { ok: true, queued: false }),
      cancel: (s) => (did({ cancel: s }), true),
      setPosture: async (a) => (did({ posture: { session: a.marvinSessionId, patch: a.patch } }), ok),
      confirm: (c) => (did({ confirm: { turnId: c.turnId, toolUseId: c.toolUseId, allow: c.decision === "allow", message: c.message ?? null } }), ok),
    },
  };
}

const hands = {
  answer: (a) => (did({ answer: { turnId: a.turnId, toolUseId: a.toolUseId, answers: a.answers, other: a.other } }), ok),
  confirm: (a) => (did({ confirm: { turnId: a.turnId, toolUseId: a.toolUseId, allow: a.decision === "allow" } }), ok),
  posture: async (a) => (did({ posture: { session: a.sessionId, patch: a.patch } }), ok),
  send: async (a) => (did({ send: { session: a.sessionId, text: a.text, kind: a.kind, edited: a.editedByUser, reopens: a.reopensScope } }), ok),
  notice: (a) => (did({ notice: a.text }), ok),
  queue: (a) => (did(a.what === "entries" ? { entries: a.entries.length } : a.what === "guard" ? { guard: a.command } : { merge: true }), ok),
  cancel: (s) => (did({ cancel: s }), ok),
  worktrees: async (a) => (did({ worktrees: { op: a.op, slugs: a.slugs, push: !!a.push, mr: !!a.openMergeRequest } }), ok),
  close: async (a) => (did({ close: { session: a.sessionId, worktree: a.worktree } }), ok),
  openTab: async (a) => (did({ openTab: { first: a.firstMessage, title: a.title ?? null, posture: a.posture, delegation: a.delegation ?? "answer-questions", edited: a.editedByUser, follow: a.follow?.until ?? null } }), { ok: true, marvinSessionId: "new-tab" }),
  supervisor: (a) => (did(a.action === "cap" ? { cap: a.capUsd } : { resume: true }), ok),
  modelLookup: costs,
};

const SAFE = new Set(["GET /inbox", "GET /ledger", "GET /follows", "GET /stats", "GET /message", "GET /queue", "GET /merge", "POST /follows", "POST /reveal"]);
let server = null;
const lines = (file) => {
  try {
    return readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
  } catch {
    return [];
  }
};

async function run(op) {
  switch (op.op) {
    case "action": {
      const r = stateMod.applySupervisorAction(op.body, token);
      return r.ok ? { ok: true } : { status: r.status, error: r.error };
    }
    case "world":
      world = op.world;
      for (const [key, p] of Object.entries(world.pending ?? {})) {
        const [turnId, toolUseId] = key.split("|");
        confirms.registerPendingConfirm(turnId, toolUseId, () => {}, p.input, 0, { toolName: p.tool, raisedBy: p.rule });
      }
      return null;
    case "wake": {
      const conversation = op.conversation ?? null;
      const ctx = {
        projectId: PROJECT,
        workDir: `${ROOT}/repo`,
        wakeId: op.id ?? null,
        wake: { acts: 0 },
        conversation: conversation ? { messageIds: conversation } : null,
        follows: op.follows ?? [],
        limiter,
        deps: deps(op.id ?? null, conversation),
      };
      server = mcp.createSupervisorMcpServer(ctx);
      return null;
    }
    case "call": {
      const call = server.instance.server._requestHandlers.get("tools/call");
      const out = await call({ method: "tools/call", params: { name: op.name, arguments: op.args } }, { signal: new AbortController().signal });
      return out.content.map((c) => c.text).join("\n");
    }
    case "message":
      return messages.addUserMessage(PROJECT, op.text).id;
    case "click": {
      const open = inbox.listInbox(PROJECT).filter((i) => i.state === "open");
      if (!open.length) return null;
      const id = open[op.pick % open.length].id;
      const r = await actions.actOnInboxItem(PROJECT, { id, actionId: op.action, edits: op.edits }, hands);
      return r.ok ? { ok: true, state: r.item.state, session: r.outcome.marvinSessionId ?? null } : { status: r.status, error: r.error, code: r.code ?? null };
    }
    case "gate": {
      const d = dispatch.supervisorToolDecision(op.tool, op.input, `${ROOT}/repo`, op.server);
      return d.allow ? { allow: true } : { allow: false, reason: d.reason, provenance: !!d.provenance };
    }
    // Only routes that start no supervisor loop, queue opener or merge runner.
    case "http": {
      if (!SAFE.has(`${op.method} ${op.route}`)) throw new Error(`not called from here: ${op.method} ${op.route}`);
      const route = await import(`${process.env.SIDE}/src/app/api/supervisor${op.route}/route.ts`);
      const url = new URL(`http://127.0.0.1:3999/api/supervisor${op.route}`);
      for (const [k, v] of Object.entries(op.query ?? {})) url.searchParams.set(k, v);
      const headers = { "x-marvin-client": "1", origin: "http://127.0.0.1:3999" };
      if (op.token) headers["x-marvin-supervisor-token"] = token;
      const init = { method: op.method, headers };
      if (op.body !== undefined) init.body = op.body;
      const res = await route[op.method](new NextRequest(url, init));
      return { status: res.status, body: JSON.parse((await res.text()) || "null") };
    }
    case "dump": {
      const dir = path.join(ROOT, "data/supervisor", PROJECT);
      return {
        ledger: ledger.readLedger(PROJECT),
        rawLedger: lines(path.join(dir, "ledger.jsonl")),
        inbox: inbox.listInbox(PROJECT),
        messages: messages.listMessages(PROJECT),
        follows: follows.listFollows(PROJECT),
        queue: queue.readQueue(PROJECT),
        merge: merge.readMerge(PROJECT),
        state: stateMod.getSupervisorState(PROJECT),
      };
    }
    default:
      throw new Error(`unknown op ${op.op}`);
  }
}

for await (const line of createInterface({ input: process.stdin })) {
  const op = JSON.parse(line.split("<ROOT>").join(ROOT));
  now += op.ms ?? 1000;
  let result;
  try {
    result = await run(op);
  } catch (error) {
    result = { threw: String(error.message ?? error) };
  }
  performed = performed.splice(0);
  process.stdout.write(`${JSON.stringify({ result, performed })}\n`);
  performed = [];
}
process.exit(0);
