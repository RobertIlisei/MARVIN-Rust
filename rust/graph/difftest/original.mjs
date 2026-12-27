// The TypeScript side: one request per input line, one answer per output line.
// SIDE=<repo>/sidecar node --import ./loader.mjs original.mjs
import { createInterface } from "node:readline";

const bridge = `${process.env.SIDE}/packages/graphify-bridge/src/`;
const load = (name) => import(`${bridge}${name}.ts`);
const [mcp, areas, cross, terse, cycles, stale] = await Promise.all(
  ["mcp-server", "plan-areas", "cross-layer-refs", "terse-cli", "cycles", "stale-guard"].map(load),
);
const api = `${process.env.SIDE}/src/app/api/graph/`;
const routes = { query: await import(`${api}query/route.ts`), html: await import(`${api}html/route.ts`) };
const { NextRequest } = await import(`${process.env.SIDE}/node_modules/next/server.js`).then((m) => m.default ?? m);

const answers = process.stdout.write.bind(process.stdout);
process.stdout.write = () => true;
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

const ops = {
  async tool(q) {
    const key = JSON.stringify([q.root, q.cwd]);
    if (!servers.has(key)) servers.set(key, await connect(mcp.createGraphMcpServer(q.root, { cwd: q.cwd })));
    const reply = await servers.get(key)("tools/call", { name: q.name, arguments: q.args });
    if (!reply.result) return { error: reply.error?.message };
    return { content: reply.result.content.map((c) => c.text), isError: reply.result.isError === true };
  },
  async route(q) {
    const req = new NextRequest(`http://127.0.0.1:1${q.path}?${q.query}`, {
      method: q.method,
      ...(q.method === "POST" ? { body: q.body, headers: { "x-marvin-client": "1", "content-type": "application/json" } } : {}),
    });
    const module = q.path.endsWith("html") ? routes.html : routes.query;
    let res;
    try {
      res = await module[q.method](req);
    } catch {
      return { status: 500, body: "" };
    }
    return { status: res.status, body: await res.text() };
  },
  areas(q) {
    const found = areas.discoverAreas(q.graph);
    if (!found) return { areas: null };
    return { areas: found, titles: q.titles.map((t) => [areas.areasOfTitle(found, t), areas.areasOfTitle(found, t, { structural: true })]) };
  },
  tokens: (q) => areas.tokensOf(q.text),
  cycles: (q) => cycles.formatCycles(q.text),
  callers: (q) => {
    const r = terse.parseTerseCallers(q.text);
    return { rows: r.rows, cross: r.crossCheck ?? null };
  },
  ambiguity: (q) => terse.parseTerseAmbiguity(q.text),
  refusal: (q) => stale.detectRefusal(q.text),
  segments: (q) => [...cross.routeSegments(q.text)],
  cross(q) {
    const hunks = cross.parseUnifiedDiff(q.diff);
    const plan = cross.planTokens(hunks, q.changed, (f) => q.files[f] ?? null);
    const report = cross.buildReport(plan, q.hits, new Set(q.changed));
    return {
      tokens: [...plan.tokens].map(([t, k]) => [t, k]),
      siblings: [...plan.siblingsOf],
      text: cross.renderCrossLayer(report),
    };
  },
};

for await (const line of createInterface({ input: process.stdin })) {
  if (!line.trim()) continue;
  const q = JSON.parse(line);
  let answer;
  try {
    answer = { ok: await ops[q.op](q) };
  } catch (e) {
    answer = { thrown: String(e?.message ?? e) };
  }
  answers(`${JSON.stringify(answer)}\n`);
}
