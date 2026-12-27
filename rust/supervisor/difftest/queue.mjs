// The original's queue and merge routes, its opener and its merge pass, on a
// throw-away repository with a made-up model. Does what the test
// `the_opener_and_the_merge_runner_answer_as_the_original` does, and prints
// what it saw. `ROOT` holds `data` (with projects.json), `home` and `proj`
// (a repository with one commit); run with STUB_SDK set to sdk-stub.mjs.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";

globalThis.fetch = () => Promise.reject(new Error("no network in a comparison"));
const out = process.stdout.write.bind(process.stdout);
console.log = console.info = console.warn = console.error = () => {};
process.stdout.write = () => true;

const PROJECT = "proj";
const REPO = `${process.env.ROOT}/proj`;
const side = (p) => import(`${process.env.SIDE}/${p}.ts`);
const runtime = (name) => side(`packages/runtime/src/${name}`);
const stateMod = await runtime("supervisor-state");
const ledger = await runtime("supervisor-ledger");
const metas = await runtime("session-meta");
const trees = await runtime("worktree-setup");
const mcp = await runtime("supervisor-mcp");
const loop = await runtime("supervisor-loop");
const policy = await runtime("supervisor-policy");
const { NextRequest } = await import("next/server");
stateMod.bootSupervisor();
const token = readFileSync(stateMod.supervisorTokenPath(), "utf8").trim();

const git = (dir, ...args) => execFileSync("git", args, { cwd: dir, encoding: "utf8" }).trim();

async function call(method, route, body, params = {}) {
  const module = await side(`src/app/api/${route}/route`);
  const url = new URL(`http://127.0.0.1:3999/api/${route}`);
  if (method === "GET") for (const [k, v] of Object.entries({ projectId: PROJECT, ...params })) url.searchParams.set(k, v);
  const headers = { "x-marvin-client": "1", origin: "http://127.0.0.1:3999", "x-marvin-supervisor-token": token };
  const res = await module[method](new NextRequest(url, { method, headers, ...(body ? { body: JSON.stringify({ projectId: PROJECT, ...body }) } : {}) }));
  return { status: res.status, body: JSON.parse((await res.text()) || "null") };
}

const seen = [];
const note = (what, value) => seen.push([what, value]);
const queue = (body) => call("POST", "supervisor/queue", body);
const merge = (body) => call("POST", "supervisor/merge", body);
const says = (verb, code) => ledger.readLedger(PROJECT).filter((l) => l.verb === verb && (!code || l.reasonCode === code)).length;

async function until(what, done) {
  for (let i = 0; i < 800; i++) {
    if (await done()) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  note("never", what);
}

async function approve() {
  const items = (await call("GET", "supervisor/inbox")).body.items;
  const item = items.find((i) => i.kind === "queue");
  if (!item) return note("no card", items.length);
  const reply = await call("POST", "supervisor/inbox", { id: item.id, actionId: item.recommendation?.actionId ?? "approve" });
  note("approve", reply.status);
}

const posture = { model: "claude-opus-5-5", advisorModel: null, personality: "marvin", permissionStrategy: "auto", thinkingMode: "high", mode: "agent" };
const seed = (id, patch = {}) => metas.upsertSessionMeta(PROJECT, id, { workDir: REPO, tree: { mode: "shared" }, posture }, patch);

seed("seed");
note("start", (await call("POST", "supervisor", { action: "start" })).status);

note("queue", await call("GET", "supervisor/queue"));
note("cap", await queue({ action: "cap", cap: 2 }));
note("bad cap", await queue({ action: "cap", cap: "x" }));
note("restore", await queue({ action: "restore-cap" }));
note("release", await queue({ action: "release", id: "x" }));
note("remove", await queue({ action: "remove", id: "x" }));
note("bad queue action", await queue({ action: "dance" }));
note("empty guard", await queue({ action: "propose-guard", command: "" }));
note("guard", (await queue({ action: "propose-guard", command: "true" })).status);
await approve();
note("same guard", await queue({ action: "propose-guard", command: "true" }));

note("merge", await call("GET", "supervisor/merge"));
note("no branch", await merge({ action: "propose", target: "nope", gate: "true" }));
note("revoke none", await merge({ action: "revoke" }));
note("hold none", await merge({ action: "release-hold", branch: "x" }));
note("bad merge action", await merge({ action: "dance" }));
note("propose", (await merge({ action: "propose", target: "main", gate: "test -f widget.txt", timeoutSeconds: 60, validForHours: 2 })).status);
await approve();
note("authorised", await call("GET", "supervisor/merge"));

const made = [];
for (const [name, file] of [["clean", "widget.txt"], ["clash", "readme.txt"]]) {
  const { record } = await trees.createPreparedSessionWorktree(REPO, { sessionId: name });
  writeFileSync(`${record.path}/${file}`, `${name}\n`);
  git(record.path, "add", file);
  git(record.path, "commit", "-qm", name);
  made.push([name, record]);
}
writeFileSync(`${REPO}/readme.txt`, "main moved\n");
git(REPO, "commit", "-qam", "main moved");
for (const [name, record] of made) {
  seed(name, { tree: { mode: "worktree", path: record.path, branch: record.branch }, scopeMetAt: "2026-01-01T00:00:00.000Z" });
  note(`close ${name}`, (await call("POST", "sessions/close", { marvinSessionId: name, worktree: "keep" })).status);
}
await until("merged and skipped", async () => says("merge.merged") >= 1 && says("merge.skipped", "conflict") >= 1 && says("merge.predicted", "predict-conflict") >= 2 && (await call("GET", "supervisor/merge")).body.running === null);
note("main", git(REPO, "log", "--format=%s", "main"));
note("checkout", git(REPO, "status", "--porcelain", "--untracked-files=no"));
note("after the pass", await call("GET", "supervisor/merge"));
note("revoke", await merge({ action: "revoke" }));
note("remote", git(`${process.env.ROOT}/remote.git`, "for-each-ref"));

const verbs = mcp.createSupervisorVerbs({ projectId: PROJECT, workDir: REPO, wakeId: "w-test", wake: { acts: 0 }, limiter: new policy.ActionLimiter(() => stateMod.getSupervisorState(PROJECT).caps), deps: loop.defaultVerbDeps(PROJECT, REPO), conversation: null, follows: [] });
await verbs.propose_queue({ entries: [{ id: "one", title: "Widget", brief: "build the widget" }] });
await approve();
await until("opened", () => says("queue.opened", "approved-queue") >= 1);
note("queue after", await call("GET", "supervisor/queue"));
note("tabs", metas.listSessionMetas(PROJECT).filter((m) => !["seed", "clean", "clash"].includes(m.marvinSessionId)).map((m) => [m.tree.mode, m.posture.permissionStrategy]));
note("ledger", ledger.readLedger(PROJECT).filter((l) => /^(queue|merge|propose_queue)/.test(l.verb)).map((l) => `${l.verb} ${l.decision} ${l.reasonCode ?? ""}`).sort());

out(`${JSON.stringify(seen)}\n`);
process.exit(0);
