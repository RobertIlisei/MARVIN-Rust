// The TypeScript side: one request per input line, one answer per output line.
// SIDE=<repo>/sidecar node --import ./loader.mjs original.mjs
import { createInterface } from "node:readline";

const root = `${process.env.SIDE}/packages/runtime/src/`;
const load = (name) => import(`${root}${name}.ts`);
const [backlog, backlogMcp, memoryMcp, groom, derive, similarity, spine, seed, plansIndex, planState, dedupe] =
  await Promise.all(
    ["backlog", "backlog-mcp", "memory-mcp", "backlog-groom", "backlog-derive", "backlog", "plan-spine", "plan-seed", "plans-index", "plan-state", "reminder-dedupe"].map(load),
  );

const answers = process.stdout.write.bind(process.stdout);
process.stdout.write = () => true; // telemetry lines are not answers
console.log = console.warn = console.info = console.error = () => {};

const servers = new Map();
async function connect(server) {
  const pending = new Map();
  const transport = { start: async () => {}, close: async () => {}, send: async (m) => pending.get(m.id)?.(m) };
  await server.instance.connect(transport);
  let n = 0;
  const call = (method, params) =>
    new Promise((res) => {
      const id = ++n;
      pending.set(id, res);
      transport.onmessage({ jsonrpc: "2.0", id, method, params });
    });
  await call("initialize", { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "x", version: "1" } });
  return call;
}

async function tool(q) {
  const key = JSON.stringify([q.server, q.root, q.session, q.branch]);
  if (!servers.has(key)) {
    const made =
      q.server === "memory"
        ? memoryMcp.createMemoryMcpServer(q.root)
        : backlogMcp.createBacklogMcpServer({ cwd: q.root, marvinSessionId: q.session, branch: q.branch });
    servers.set(key, await connect(made));
  }
  const reply = await servers.get(key)("tools/call", { name: q.name, arguments: q.args });
  if (!reply.result) return { error: reply.error?.message };
  return { content: reply.result.content, isError: reply.result.isError === true };
}

const ops = {
  tool,
  add: (q) => backlog.addBacklogItem(q.root, q.input),
  update: (q) => backlog.updateBacklogItem(q.root, q.id, q.fields),
  claim: (q) => backlog.claimBacklogItem(q.root, q.id, q.claim, q.now),
  status: (q) => backlog.setBacklogStatus(q.root, q.id, q.status, q.note),
  overview: (q) => backlog.backlogOverview(q.root),
  resolved: (q) => backlog.listResolved(q.root, q.opts),
  list: (q) => backlog.listBacklog(q.root, q.status === undefined ? undefined : { status: q.status }),
  get: (q) => backlog.getBacklogItem(q.root, q.id),
  rewrite: (q) => backlog.rewriteBacklogIndex(q.root),
  relink: (q) => backlog.relinkBacklogNotes(q.root),
  groom: async (q) => {
    const report = groom.groomBacklog(await backlog.listBacklog(q.root), { now: new Date(q.now), ...q.opts });
    return {
      scanned: report.scanned,
      live: report.live,
      truncated: report.truncated,
      findings: report.findings.map((f) => [f.kind, f.item.id, f.related.map((r) => r.id), f.detail, f.suggestion]),
    };
  },
  derive: async (q) => {
    const r = await derive.deriveBacklogFromGit(q.root, { force: true });
    return { branch: r.branch, skipped: r.skipped ?? null, resolved: r.resolved, ignored: r.ignored, held: r.held, commits: r.trailerCommits };
  },
  "rewrite-memory": (q) => memoryMcp.rewriteMemoryIndex(q.root),
  "rewrite-plans": (q) => plansIndex.rewritePlansIndex(q.root),

  // ---- pure units ----------------------------------------------------------
  checklist: (q) => seed.parseChecklist(q.text),
  stepText: (q) => seed.normalizeStepText(q.text),
  tag: (q) => spine.parsePlanTag(q.text),
  summarise: (q) => plansIndex.summarisePlan(q.slug, q.text),
  closedSteps: (q) => spine.stepsClosedByBatch(q.todos),
  apply: (q) => spine.applyTodosToSpine(q.state, q.todos, q.at),
  merge: (q) => seed.mergeClientPlanState(q.existing, q.incoming),
  tickKind: (q) => seed.commandTickKind(q.text),
  pathRefs: (q) => similarity.extractPathRefs(q.text),
  classify: (q) => backlog.classifyBacklogText(q.title, q.body),
  remember: (q) => memoryMcp.validateRememberPayload(q.input),
  reminder: (q) => dedupe.reminderForTurn(q.key, q.resume ?? undefined, q.slot, q.text ?? undefined, q.now),
  spineReminder: (q) => seed.seededSpineReminder(q.state, q.just),

  // ---- the plan spine on disk ------------------------------------------------
  planWrite: (q) => planState.writePlanState(q.project, q.session, q.state),
  planRead: (q) => planState.readPlanState(q.project, q.session),
  seed: (q) => seed.seedSpineFromMessage(q.project, q.session, q.text, q.at),
  tick: (q) => seed.autoTickSpine(q.project, q.session, q.event, q.at),
};

const input = createInterface({ input: process.stdin, crlfDelay: Number.POSITIVE_INFINITY });
for await (const line of input) {
  let out;
  try {
    const q = JSON.parse(line);
    out = { ok: (await ops[q.op](q)) ?? null };
  } catch (e) {
    out = { threw: String(e?.message ?? e) };
  }
  answers(`${JSON.stringify(out)}\n`);
}
