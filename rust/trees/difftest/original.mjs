// The TypeScript side: one request per input line, one answer per output line.
import { createInterface } from "node:readline";

const load = (name) => import(`${process.env.SIDE}/packages/runtime/src/${name}.ts`);
const [wt, setup, integ, ckpt, rewind] = await Promise.all(
  ["worktrees", "worktree-setup", "integration", "change-checkpoints", "rewind"].map(load),
);
const { addProject } = await load("projects");
const turns = await load("turn-registry");
const route = (name) => import(`${process.env.SIDE}/src/app/api/${name}/route.ts`);
const [worktreesRoute, changesRoute, diffRoute, resolveRoute, { NextRequest }] = await Promise.all([
  route("worktrees"),
  route("changes"),
  route("changes/diff"),
  route("changes/resolve"),
  import("next/server"),
]);

const answers = process.stdout.write.bind(process.stdout);
process.stdout.write = () => true;
console.log = console.warn = console.info = console.error = () => {};

const BASE = "http://localhost:3030";
const headers = { "content-type": "application/json", "x-marvin-client": "1" };
async function http(handler, path, body) {
  const req = new NextRequest(`${BASE}${path}`, body === undefined ? { headers } : { method: "POST", headers, body: JSON.stringify(body) });
  const res = await handler(req);
  return { status: res.status, body: await res.json() };
}

let conversations = {};
let forks = 0;
const sdk = {
  getSessionMessages: async (id) => (conversations[id] ?? []).map((uuid) => ({ uuid })),
  forkSession: async () => ({ sessionId: `fork-${++forks}` }),
};
const captures = new Map();
const key = (q) => ({ projectId: q.project, marvinSessionId: q.session });

const ops = {
  register: (q) => void addProject({ workDir: q.dir }),
  tab: async (q) => {
    const made = await setup.createPreparedSessionWorktree(q.dir, { sessionId: q.session, title: q.title, replace: q.replace });
    return made;
  },
  task: (q) => wt.createWorktree(q.dir, q.task),
  bind: (q) => wt.bindWorktreeTask(q.dir, q.path, q.task),
  finished: (q) => wt.markWorktreeFinished(q.dir, q.task),
  close: (q) => wt.markSessionWorktreeClosed(q.dir, q.session),
  reopen: (q) => wt.reopenSessionWorktree(q.dir, q.session),
  find: (q) => wt.findSessionWorktree(q.dir, q.session),
  reconcile: (q) => wt.reconcileWorktreesAsync(q.dir, q.now),
  sweep: (q) => wt.sweepWorktreesAsync(q.dir, q.now),
  merge: (q) => wt.mergeWorktree(q.dir, q.slug),
  mergeAll: (q) => wt.mergeAllWorktrees(q.dir),
  remove: (q) => wt.removeWorktree(q.dir, q.slug, { force: q.force }),
  discard: (q) => wt.discardWorktree(q.dir, q.slug),
  name: (q) => wt.nameSessionBranchFromCommit(q.dir, q.session),
  own: (q) => wt.sessionOwnChanges({ path: q.path, base: q.base, baseRef: q.baseRef }),
  port: (q) => wt.ensurePortBlock(q.dir, q.path),
  wip: (q) => wt.commitWorktreeWorkInProgress(q.path, q.slug),
  preview: (q) => integ.previewIntegration(q.dir, { slugs: q.slugs, includeOpen: q.includeOpen }),
  list: (q) => http(worktreesRoute.GET, `/api/worktrees?cwd=${encodeURIComponent(q.dir)}`),
  post: (q) => http(worktreesRoute.POST, "/api/worktrees", q.body),
  changes: (q) => http(changesRoute.GET, `/api/changes?${new URLSearchParams(q.query)}`),
  diff: (q) => http(diffRoute.GET, `/api/changes/diff?${new URLSearchParams(q.query)}`),
  resolve: (q) => http(resolveRoute.POST, "/api/changes/resolve", q.body),
  live: (q) => {
    if (q.on) turns.registerLiveTurn({ turnId: "live", marvinSessionId: q.session, projectId: "p" });
    else if (turns.getLiveTurn(q.session)) turns.endLiveTurn(turns.getLiveTurn(q.session), { event: "turn.completed", data: {} });
  },
  turnover: (q) => ckpt.forgetUnchanged(key(q)),
  record: (q) => ckpt.recordPreImage({ key: key(q), cwd: q.cwd, turnId: q.turn, absPath: q.path }),
  begin: async (q) => {
    captures.set(q.turn, await rewind.beginTurnCapture({ projectId: q.project, marvinSessionId: q.session, turnId: q.turn, cwd: q.cwd }));
  },
  end: (q) => rewind.endTurnCapture(captures.get(q.turn) ?? null),
  look: async (q) => {
    conversations = q.conversations;
    return rewind.previewRewind({ ...key(q), turnId: q.turn }, sdk);
  },
  apply: async (q) => {
    conversations = q.conversations;
    return rewind.applyRewind({ ...key(q), turnId: q.turn, scope: q.scope, expect: q.expect }, sdk);
  },
  undo: (q) => rewind.undoRewind(key(q)),
  drop: (q) => rewind.dropSessionRewind(q.project, q.session),
};

for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  if (!line) continue;
  const q = JSON.parse(line);
  let out;
  try {
    out = { ok: (await ops[q.op](q)) ?? null };
  } catch (error) {
    out = { error: String(error?.message ?? error) };
  }
  answers(`${JSON.stringify(out)}\n`);
}
process.exit(0);
