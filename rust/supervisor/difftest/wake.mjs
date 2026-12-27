// The original's wake packet for each line of stdin (`renderWakePacket`).
import { createInterface } from "node:readline";

const { renderWakePacket } = await import(`${process.env.SIDE}/packages/runtime/src/supervisor-prompt.ts`);
for await (const line of createInterface({ input: process.stdin })) {
  process.stdout.write(`${JSON.stringify(renderWakePacket(JSON.parse(line).args))}\n`);
}
