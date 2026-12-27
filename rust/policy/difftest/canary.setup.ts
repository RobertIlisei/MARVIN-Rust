// The original's canary test (it runs the commands the rule calls auto, in a
// throw-away folder of secrets) with the port's answer in place of the
// original's. Disagreements go to CANARY_DIFF. The commands are the test's own
// fixed list; nothing else is ever run.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { vi } from "vitest";

const BIN = process.env.POLICY_LIVE!;
const DIFF = process.env.CANARY_DIFF!;


vi.mock("../../../sidecar/packages/tools/src/read-only-shell.ts", async (importOriginal) => {
  const original = await importOriginal<any>();
  return {
    ...original,
    isProvenRead: (command: string, scope: unknown) => {
      const line = JSON.stringify({ fn: "unprovenPart", args: [command, scope], env: {} });
      const answer = JSON.parse(execFileSync(BIN, { input: `${line}\n` }).toString());
      const port = answer.ret === null && !answer.throw && !answer.panic && !answer.timeout;
      appendFileSync(`${DIFF}.count`, port ? "y" : "n");
      if (port !== original.isProvenRead(command, scope)) appendFileSync(DIFF, `${JSON.stringify({ command, port, answer })}\n`);
      return port;
    },
  };
});
