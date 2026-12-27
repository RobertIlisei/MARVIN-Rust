// The original's loop with a made-up model: the user starts the supervisor and
// writes to it, one wake runs. Prints what the model was given and what the
// routes answer afterwards. `ROOT` holds `data` (with projects.json), `home`
// and `proj`; run with STUB_SDK set to sdk-stub.mjs.
import { readFileSync } from "node:fs";

globalThis.fetch = () => Promise.reject(new Error("no network in a comparison"));
const out = process.stdout.write.bind(process.stdout);
console.log = console.info = console.warn = console.error = () => {};
process.stdout.write = () => true;

const PROJECT = "proj";
const runtime = (name) => import(`${process.env.SIDE}/packages/runtime/src/${name}.ts`);
const stateMod = await runtime("supervisor-state");
const ledger = await runtime("supervisor-ledger");
const { NextRequest } = await import("next/server");
stateMod.bootSupervisor();
const token = readFileSync(stateMod.supervisorTokenPath(), "utf8").trim();

async function call(method, route, body) {
  const module = await import(`${process.env.SIDE}/src/app/api/supervisor${route}/route.ts`);
  const url = new URL(`http://127.0.0.1:3999/api/supervisor${route}`);
  if (method === "GET") url.searchParams.set("projectId", PROJECT);
  const headers = { "x-marvin-client": "1", origin: "http://127.0.0.1:3999", "x-marvin-supervisor-token": token };
  const res = await module[method](new NextRequest(url, { method, headers, ...(body ? { body: JSON.stringify({ projectId: PROJECT, ...body }) } : {}) }));
  return { status: res.status, body: JSON.parse((await res.text()) || "null") };
}

const started = await call("POST", "", { action: "start", charter: process.env.CHARTER });
const sent = await call("POST", "/message", { text: process.env.TEXT });
let status;
for (let i = 0; i < 600; i++) {
  status = await call("GET", "");
  if (status.body.status.messageRetry) break;
  await new Promise((r) => setTimeout(r, 50));
}
const calls = (globalThis.marvinWakeCalls ?? []).map(({ prompt, options }) => ({
  prompt,
  system: options.systemPrompt,
  model: options.model ?? null,
  effort: options.effort ?? null,
  maxTurns: options.maxTurns,
  disallowed: options.disallowedTools,
  settingSources: options.settingSources,
  servers: Object.keys(options.mcpServers),
}));
const result = { started: started.status, sent: sent.status, calls, status: status.body, messages: (await call("GET", "/message")).body, ledger: ledger.readLedger(PROJECT) };
out(`${JSON.stringify(result)}\n`);
process.exit(0);
