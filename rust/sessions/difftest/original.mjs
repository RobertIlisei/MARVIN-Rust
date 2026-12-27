// The TypeScript side: one request per input line, one answer per output line.
// SIDE=<repo>/sidecar node --import ./loader.mjs original.mjs
import { createInterface } from "node:readline";

const root = `${process.env.SIDE}/packages/runtime/src/`;
const load = (name) => import(`${root}${name}.ts`);
const [session, meta, activity, attention, recovery, posture, cost, stretch, watch, registry, guard, extractors] = await Promise.all(
  ["session", "session-meta", "session-activity", "session-attention", "session-recovery", "posture", "cost-tracker", "wait-stretch", "session-watch", "turn-registry", "workflow-guard", "practice-extractors"].map(load),
);

const answers = process.stdout.write.bind(process.stdout);
process.stdout.write = () => true; // telemetry lines are not answers
console.log = console.warn = console.info = console.error = () => {};

/** `[[key, value]]`; a value of {"__remove": true} is `undefined`. */
const patchOf = (pairs) => Object.fromEntries((pairs ?? []).map(([k, v]) => [k, v?.__remove ? undefined : v]));
/** As the route does it: nothing reaches a change unchecked. */
const checked = (input) => {
  const v = posture.validatePosturePatch(input);
  if (!v.ok) throw new Error(v.error);
  return v.patch;
};
const lookupOf = (models) => (id) => (Object.hasOwn(models, id) ? models[id] : null);

const ops = {
  list: (q) => JSON.stringify(session.listSessionSummaries(q.p)),
  listSessions: (q) => session.listSessions(q.p).map((s) => [s.sessionId, s.updatedAt, s.bytes]),
  load: (q) => {
    const r = session.loadSession(q.p, q.s);
    if (!r) return null;
    const turns = session.applyRewinds(r.turns);
    return { turns, total: turns.length, counts: session.sessionToolCounts(q.p, q.s) };
  },
  tail: (q) => {
    const r = session.loadSessionTail(q.p, q.s, q.n);
    return r && { turns: r.record.turns, truncated: r.truncated, total: r.totalTurns, counts: r.toolCounts };
  },
  preview: (q) => {
    const r = session.sessionPreview(q.p, q.s);
    return r && { first: r.firstUserMessage === null ? null : JSON.stringify(r.firstUserMessage), updatedAt: r.updatedAt };
  },
  last: (q) => session.lastSdkSessionId(q.p, q.s),
  append: (q) => session.appendSessionTurn(q.p, q.s, q.turn) ?? null,
  redact: (q) => [session.redactSecrets(q.text), session.containsSecretShape(q.text)],
  interrupted: (q) => recovery.findInterruptedSessions(q.p, { includeMarked: q.marked, maxAgeMs: q.maxAge, now: q.now }),
  mark: (q) => recovery.markInterruptedAtBoot(new Date(), new Set(q.stopped)),
  outcome: (q) => recovery.unknownOutcomeNotice(q.p, q.s, q.before ? { beforeTurnId: q.before } : {}),
  resume: (q) => {
    const m = meta.readSessionMeta(q.p, q.s);
    return m && recovery.buildResumeRecord(m, { now: q.now, ...(q.prompt === null ? {} : { prompt: q.prompt }) });
  },
  failure: (q) => recovery.classifyTurnFailure(q.error, q.cancelled),
  ending: (q) => [extractors.classifyTurnEnding(q.text), guard.hasScopeMet(q.text), guard.statesScopeNotMet(q.text)],
  attention: (q) => attention.decideAttention(q.input),

  upsert: (q) => meta.upsertSessionMeta(q.p, q.s, q.seed, patchOf(q.patch)),
  update: (q) => meta.updateSessionMeta(q.p, q.s, patchOf(q.patch)),
  write: (q) => meta.writeSessionMeta(q.meta),
  read: (q) => meta.readSessionMeta(q.p, q.s),
  metas: (q) => meta.listSessionMetas(q.p),
  cached: (q) => meta.listSessionMetasAsync(q.p, { ...(q.skip === null ? {} : { skipClosedOlderThanMs: q.skip }), include: q.include, now: q.now }),
  lane: (q) => meta.normaliseLane(q.lane),
  cwd: (q) => {
    const m = meta.readSessionMeta(q.p, q.s);
    return m && meta.resolveSessionCwd(m);
  },
  failedRow: (q) => meta.nextFailedTurnsInARow(q.prev ?? undefined, q.outcome) ?? null,
  stretch: (q) => stretch.nextWaitStretch(q.prev ?? undefined, q.event) ?? null,
  settle: (q) => (q.event.phase === "start" ? stretch.settleWaitStretchAtTurnStart(q.p, q.s, q.event) : stretch.settleWaitStretchAtTurnEnd(q.p, q.s, q.event)) ?? null,
  rearm: (q) => stretch.markRestartRearmed(q.p, q.s, q.since) ?? null,
  waiting: (q) => watch.watchWaitingOn({ ...q.input, job: q.input.job ?? undefined, wakeup: q.input.wakeup ?? undefined, stretch: q.input.stretch ?? undefined }),
  state: (q) => watch.deriveSessionState(q.input),
  plan: (q) => watch.planProgress(q.p, q.s),
  activity: (q) => activity.deriveActivity(q.event),

  validate: (q) => posture.validatePosturePatch(q.input),
  classify: (q) => posture.classifyPostureChange(q.from, checked(q.patch), lookupOf(q.models)),
  apply: (q) => {
    const patch = checked(q.patch);
    const turn = registry.registerLiveTurn({ turnId: q.turn, marvinSessionId: q.s, projectId: q.p });
    const r = posture.applyPostureChange({ projectId: q.p, marvinSessionId: q.s, patch, actor: q.actor, lookup: lookupOf(q.models), ledger: false });
    registry.endLiveTurn(turn, { event: "turn.completed", data: {} });
    return r.ok ? { ok: true, meta: r.meta, changes: r.changes, live: r.liveApplied } : { ok: false, status: r.status, error: r.error, changes: r.changes ?? [] };
  },
  hold: (q) => posture.apiPostureHold(meta.readSessionMeta(q.p, q.s), q.client ?? undefined),
  ack: (q) => posture.ackRevision(meta.readSessionMeta(q.p, q.s), q.client ?? undefined) ?? null,
  scheduled: (q) => posture.scheduledTurnPosture(q.record, q.tab, q.override ?? undefined, lookupOf(q.models)),

  turnCost: (q) => cost.recordTurnCost(q.input),
  balance: (q) => cost.recordOpenRouterBalance(q.credits, q.usage) ?? null,
  account: (q) => cost.recordAccountInfo(q.p, q.info) ?? null,
  keyUsage: (q) => cost.recordOpenRouterKeyUsage(q.usage) ?? null,
  rate: (q) => cost.recordClaudeRateLimit(q.info),
  summary: (q) => cost.summarizeCost({ ...q.filter, now: q.now }),
  totals: (q) => [...cost.sessionCostTotals(q.p)].map(([id, t]) => [id, t.turns, t.costUsd]),
  label: (q) => cost.windowLabel(q.type),
  visible: (q) => cost.visibleWindows(q.windows, q.latest ?? undefined, q.now),
  authMode: (q) => cost.classifyAuthMode(q.auth, q.signals ?? undefined),
  delta: (q) => cost.cumulativeDelta(q.current, q.baseline ?? undefined),
};

for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  const q = JSON.parse(line);
  process.env.MARVIN_DATA_DIR = q.data;
  let out;
  try {
    out = { ok: (await ops[q.op](q)) ?? null };
  } catch (e) {
    out = { threw: String(e?.message ?? e) };
  }
  answers(`${JSON.stringify(out)}\n`);
}
