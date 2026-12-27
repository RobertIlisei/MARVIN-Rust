// What the original shows of a ledger this engine wrote, for a user who goes
// back to it. Run with DATA (a fresh folder) and SIDE; prints the entries the
// original reads with the intent lines beside the ledger, as they are written,
// and, for comparison, inside it.
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";

process.env.MARVIN_DATA_DIR = process.env.DATA;
const { readLedger } = await import(`${process.env.SIDE}/packages/runtime/src/supervisor-ledger.ts`);

const act = { id: "a1", at: "2027-01-15T08:00:00.000Z", projectId: "proj", kind: "verb", verb: "send", tab: "tab", wakeId: "w", reason: "sent", decision: "act" };
const intent = { ...act, kind: "intent", decision: undefined };
for (const [name, ledger, intents] of [
  ["beside", [act], [intent]],
  ["inside", [intent, act], []],
]) {
  const dir = path.join(process.env.DATA, "supervisor", name);
  mkdirSync(dir, { recursive: true });
  const text = (lines) => lines.map((l) => `${JSON.stringify(l)}\n`).join("");
  writeFileSync(path.join(dir, "ledger.jsonl"), text(ledger));
  writeFileSync(path.join(dir, "intents.jsonl"), text(intents));
  console.log(name, JSON.stringify(readLedger(name).map((e) => [e.id, e.kind, e.verb, e.decision ?? null])));
}
