// Writes the supervisor's system prompts as the original builds them, so no
// word of them is typed by hand. `SIDE` and `MODULES` as in hooks.mjs:
//   node --import ./loader.mjs prompts.mjs ../src/prompts
import { writeFileSync } from "node:fs";

const out = process.argv[2];
const { buildSupervisorSystemPrompt } = await import(`${process.env.SIDE}/packages/runtime/src/supervisor-prompt.ts`);
for (const mode of ["marvin", "neutral", "ultron"]) {
  writeFileSync(`${out}/${mode}.txt`, buildSupervisorSystemPrompt(mode));
}
