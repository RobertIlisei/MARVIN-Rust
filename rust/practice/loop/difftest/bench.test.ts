// The original's side of bench.sh: one run over MARVIN_DATA_DIR.
import { it } from "vitest";

import { runPractice } from "../../../../sidecar/packages/runtime/src/practice";

it("one run", () => {
  const before = process.resourceUsage().maxRSS;
  const started = performance.now();
  const run = runPractice("p-one");
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  console.log(
    `read ${run.sessionsRead} sessions, ${run.occurrences} occurrences in ${seconds} s; peak ${Math.round(process.resourceUsage().maxRSS / 1024)} MB (${Math.round(before / 1024)} MB before the run)`,
  );
}, 1_800_000);
