// Writes `count` transcripts of about 5 MB into a data folder, one at a time.
import { closeSync, mkdirSync, openSync, utimesSync, writeSync } from "node:fs";
import { join } from "node:path";
import { script } from "./gen.mjs";

const [data, count] = [process.argv[2], Number(process.argv[3])];
const dir = join(data, "sessions", "p-one");
mkdirSync(dir, { recursive: true });
const now = Date.now();
// Invented sessions, repeated; their results are padded as real tool output is long.
const pool = [1, 2, 3, 4].flatMap((seed) => script(seed, now).filter((o) => o.op === "write").map((o) => o.raw));
const pad = "brindle kestrel marmot ".repeat(200);
for (let i = 0; i < count; i++) {
  const file = join(dir, `s${i}.jsonl`);
  const fd = openSync(file, "w");
  let size = 0;
  for (let n = i; size < 5 * 1024 * 1024; n++) {
    const raw = pool[n % pool.length].replaceAll('"content":"ok"', `"content":"${pad}"`).replace(/\n?$/, "\n");
    size += writeSync(fd, raw);
  }
  closeSync(fd);
  const at = (now - 3_600_000 - i * 60_000) / 1000;
  utimesSync(file, at, at);
}
