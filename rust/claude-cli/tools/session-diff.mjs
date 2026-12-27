// Differential check of the session functions: the SDK's and the crate's, on
// every session file of a config folder.
//   CLAUDE_CONFIG_DIR=<folder> MARVIN_SDK_DIR=<sdk> node session-diff.mjs <sessions example> [--golden <out.json>]
// Ids and times that are new in a fork are replaced before comparing. With
// --golden the SDK's answers are written for tests/sessions.rs.
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [binary, flag, goldenPath] = process.argv.slice(2);
const sdk = await import(join(process.env.MARVIN_SDK_DIR, "sdk.mjs"));
const projects = join(process.env.CLAUDE_CONFIG_DIR, "projects");
const ours = (what, sid, options) => JSON.parse(execFileSync(binary, [what, sid, JSON.stringify(options)], { maxBuffer: 1 << 29 }));
const lines = (path) => readFileSync(path, "utf8").split("\n").flatMap((l) => { try { return [JSON.parse(l)]; } catch { return []; } });

// A forked file with what differs between two forks taken out.
function normal(path, sid) {
  const rows = lines(path);
  const old = new Map(rows.filter((r) => r.forkedFrom).map((r) => [r.uuid, "new:" + r.forkedFrom.messageUuid]));
  old.set(sid, "NEW");
  const last = rows.findLast((r) => r.forkedFrom);
  const clean = rows.map((r) => {
    const c = { ...r };
    if (!c.forkedFrom && c.uuid) c.uuid = "ID";
    if (c.timestamp && (!c.forkedFrom || r === last)) c.timestamp = "NOW";
    return c;
  });
  return clean.map((r) => JSON.parse(JSON.stringify(r, (_, v) => (typeof v === "string" && old.has(v) ? old.get(v) : v))));
}
const sorted = (v) => Array.isArray(v) ? v.map(sorted) : v && typeof v === "object" ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, sorted(v[k])])) : v;
const same = (a, b) => JSON.stringify(sorted(a)) === JSON.stringify(sorted(b));

let compared = 0;
const differences = [], golden = {};
for (const folder of readdirSync(projects)) {
  const dir = join(projects, folder);
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".jsonl")).sort()) {
    const sid = file.slice(0, -6);
    const entry = (golden[sid] = { list: [], fork: [] });
    for (const options of [{}, { includeSystemMessages: true }, { offset: 1, limit: 2 }]) {
      const a = JSON.parse(JSON.stringify(await sdk.getSessionMessages(sid, options)));
      const b = ours("list", sid, options);
      compared++;
      if (!same(a, b)) differences.push({ sid, what: "list", options, sdk: a.map((m) => m.uuid?.slice(-6)), ours: b.map((m) => m.uuid?.slice(-6)), first: a.find((m, i) => !same(m, b[i])), mine: b.find((m, i) => !same(m, a[i])) });
      entry.list.push({ options, result: a });
    }
    const uuids = lines(join(dir, file)).flatMap((r) => (r.uuid ? [r.uuid, r.attachment?.source_uuid].filter(Boolean) : []));
    const some = uuids.length > 40 ? [uuids[0], uuids[2], uuids.at(-3), uuids.at(-1)] : uuids;
    for (const options of [{}, { title: "  Mine  " }, { title: " " }, ...some.map((u) => ({ upToMessageId: u })), { upToMessageId: "nope" }]) {
      const run = async (fork) => {
        const r = await fork();
        if (r.error) return r;
        const path = join(dir, r.sessionId + ".jsonl");
        const out = { rows: normal(path, r.sessionId), mode: statSync(path).mode & 0o777 };
        rmSync(path);
        return out;
      };
      const a = await run(() => sdk.forkSession(sid, options).catch((e) => ({ error: e.message })));
      const b = await run(() => ours("fork", sid, options));
      compared++;
      if (!same(a, b)) {
        const i = a.rows?.findIndex((r, i) => !same(r, b.rows?.[i])) ?? -1;
        differences.push({ sid, what: "fork", options, sdk: a.error ?? a.rows.map((r) => r.type).join(), ours: b.error ?? b.rows.map((r) => r.type).join(), at: i, a: a.rows?.[i], b: b.rows?.[i] });
      }
      // A title changes the last row only, so only that row is kept for it.
      entry.fork.push({ options, result: a.error ? a : { rows: "title" in options ? a.rows.slice(-1) : a.rows } });
    }
  }
}
console.log(`${compared} comparisons, ${differences.length} differ`);
if (process.env.KEYS) {
  const listKeys = new Set(), shapes = new Map();
  for (const d of differences) {
    if (d.first && d.mine) for (const k of new Set([...Object.keys(d.first), ...Object.keys(d.mine)])) if (!same(d.first[k], d.mine[k])) listKeys.add(`${k} sdk=${k in d.first} ours=${k in d.mine}`);
    if (d.what === "fork" && !(d.a && d.b)) shapes.set(`${Array.isArray(d.sdk) ? "rows" : d.sdk.slice(-200)} | ${d.ours.slice(-200)}`, d.options);
    if (d.a?.compactMetadata) console.log("meta", Object.keys(d.a.compactMetadata), Object.keys(d.b.compactMetadata), Object.keys(d.a.compactMetadata).filter((k) => !same(d.a.compactMetadata[k], d.b.compactMetadata[k])));
  }
  console.log("list keys", listKeys, [...shapes].slice(0, 3));
  const seen = new Map();
  for (const d of differences.filter((d) => d.a && d.b)) for (const k of new Set([...Object.keys(d.a), ...Object.keys(d.b)])) if (!same(d.a[k], d.b[k])) seen.set(`${d.a.type}/${d.b.type} ${k} sdk=${k in d.a} ours=${k in d.b}`, (seen.get(`${d.a.type}/${d.b.type} ${k} sdk=${k in d.a} ours=${k in d.b}`) ?? 0) + 1);
  console.log(seen, differences.filter((d) => !(d.a && d.b)).length, "without a row pair");
}
for (const d of differences.slice(0, Number(process.env.SHOW ?? 8))) console.log(JSON.stringify(d).replaceAll(/"(account|organization)[A-Za-z]*":"[^"]*"/g, "").slice(0, 900));
if (flag === "--golden") writeFileSync(goldenPath, JSON.stringify(golden) + "\n");
process.exitCode = differences.length ? 1 : 0;
