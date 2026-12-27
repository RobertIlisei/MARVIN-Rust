// The original side of the comparison: one JSON op per line on stdin, one
// answer per line on stdout. `ROOT` holds the data folder and the project.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";

const ROOT = process.env.ROOT;
const EPOCH = 1_800_000_000_000;
const fake = process.env.CLOCK === "fake";
const realSetTimeout = globalThis.setTimeout;
const sleep = (ms) => new Promise((r) => realSetTimeout(r, ms));
console.log = console.info = console.warn = console.error = () => {};

// A clock that moves only when told, with the timers that hang on it.
let now = EPOCH;
let timers = [];
let serial = 0;
if (fake) {
  const Real = Date;
  globalThis.Date = class extends Real {
    constructor(...args) {
      super(...(args.length ? args : [now]));
    }
    static now() {
      return now;
    }
  };
  globalThis.setTimeout = (fn, ms = 0, ...args) => {
    const timer = { at: now + Math.max(0, ms), order: serial++, fn: () => fn(...args), unref() { return this; }, ref() { return this; } };
    timers.push(timer);
    return timer;
  };
  globalThis.clearTimeout = (t) => {
    timers = timers.filter((x) => x !== t);
  };
}
async function advance(ms) {
  const until = now + ms;
  for (;;) {
    const due = timers.filter((t) => t.at <= until).sort((a, b) => a.at - b.at || a.order - b.order)[0];
    if (!due) break;
    timers = timers.filter((t) => t !== due);
    now = Math.max(now, due.at);
    due.fn();
    await sleep(0);
  }
  now = until;
}

const runtime = (name) => import(`${process.env.SIDE}/packages/runtime/src/${name}.ts`);
const scheduler = await runtime("wakeup-scheduler");
const registry = await runtime("turn-registry");
const supervisor = await runtime("supervisor-state");
const tools = await runtime("wakeup-tools");
const jobs = await runtime("background-jobs");
const { NextRequest } = await import("next/server");

const fired = [];
scheduler.setWakeupFireHandler((r) => void fired.push(r));
const live = new Map();
let token = "";

async function tool(op) {
  const ctx = { ...op.ctx };
  const server = tools.createWakeupMcpServer(ctx);
  const call = server.instance.server._requestHandlers.get("tools/call");
  const out = await call({ method: "tools/call", params: { name: op.name, arguments: op.args } }, { signal: new AbortController().signal });
  return { text: out.content.map((c) => c.text).join("\n"), isError: !!out.isError };
}

async function http(op) {
  const route = await import(`${process.env.SIDE}/src/app/api/${op.route}/route.ts`);
  const url = new URL(`http://127.0.0.1:3999/api/${op.route}`);
  for (const [k, v] of Object.entries(op.query ?? {})) url.searchParams.set(k, v);
  const headers = { "x-marvin-client": "1", origin: "http://127.0.0.1:3999" };
  if (op.token === true) headers["x-marvin-supervisor-token"] = token;
  else if (typeof op.token === "string") headers["x-marvin-supervisor-token"] = op.token;
  const init = { method: op.method, headers };
  if (op.body !== undefined) init.body = op.body;
  try {
    const res = await route[op.method](new NextRequest(url, init));
    return { status: res.status, body: await res.text() };
  } catch {
    return { status: 500, body: "" };
  }
}

async function run(op) {
  switch (op.op) {
    case "tool":
      return tool(op);
    case "http":
      return http(op);
    case "fire":
      await scheduler.fireNow(op.record);
      return null;
    case "advance":
      if (fake) await advance(op.ms);
      else await sleep(op.ms);
      return null;
    case "arm":
      return scheduler.armAll();
    case "busy": {
      const held = live.get(op.session);
      if (op.on && !held) live.set(op.session, registry.registerLiveTurn({ turnId: `t-${op.session}`, marvinSessionId: op.session, projectId: op.project, kind: "human" }));
      if (!op.on && held) {
        registry.endLiveTurn(held, { event: "turn.completed", data: {} });
        live.delete(op.session);
      }
      return null;
    }
    case "boot":
      supervisor.bootSupervisor();
      token = readFileSync(supervisor.supervisorTokenPath(), "utf8").trim();
      return null;
    case "write": {
      const file = path.join(ROOT, op.path);
      mkdirSync(path.dirname(file), { recursive: true });
      writeFileSync(file, op.content.split("<ROOT>").join(ROOT));
      return null;
    }
    case "git": {
      const out = spawnSync("git", op.args, { cwd: path.join(ROOT, op.cwd), encoding: "utf8" });
      return { status: out.status };
    }
    case "jobs-done": {
      for (let i = 0; i < 1000 && jobs.listBackgroundJobs().length > 0; i++) await sleep(10);
      await sleep(100);
      return null;
    }
    default:
      throw new Error(`unknown op ${op.op}`);
  }
}

let seen = 0;
for await (const line of createInterface({ input: process.stdin })) {
  const op = JSON.parse(line.split("<ROOT>").join(ROOT));
  const result = await run(op);
  await sleep(fake ? 0 : 5);
  const news = fired.slice(seen);
  seen = fired.length;
  process.stdout.write(`${JSON.stringify({ result, fired: news })}\n`);
}
process.exit(0);
