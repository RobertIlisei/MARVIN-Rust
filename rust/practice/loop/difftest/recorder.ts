// Stands in for `../src/practice-extractors` in the original's test files and
// writes down every input and answer.
import { writeFileSync } from "node:fs";
import { afterAll, expect } from "vitest";

import * as real from "../../../../sidecar/packages/runtime/src/practice-extractors";

export * from "../../../../sidecar/packages/runtime/src/practice-extractors";

const records: unknown[] = [];
const raws = new WeakMap<object, string>();
const test = () => expect.getState().currentTestName ?? "";

export const parseSessionTranscript: typeof real.parseSessionTranscript = (id, raw) => {
  const parsed = real.parseSessionTranscript(id, raw);
  raws.set(parsed, raw);
  return parsed;
};
export const extractAll: typeof real.extractAll = (session, opts) => {
  const answer = real.extractAll(session, opts);
  records.push({ fn: "extract", test: test(), id: session.sessionId, raw: raws.get(session), opts: opts ?? {}, answer });
  return answer;
};
export const classifyPlanShape: typeof real.classifyPlanShape = (steps, areas) => {
  const answer = real.classifyPlanShape(steps, areas);
  records.push({ fn: "plan", test: test(), steps, areas, answer });
  return answer;
};
export const planStepsOf: typeof real.planStepsOf = (todos) => {
  const answer = real.planStepsOf(todos);
  records.push({ fn: "steps", test: test(), todos: todos ?? null, answer });
  return answer;
};

afterAll(() => {
  const name = expect.getState().testPath!.split("/").pop()!.replace(".test.ts", "");
  writeFileSync(`${process.env.RECORD_DIR}/${name}.json`, JSON.stringify(records));
});
