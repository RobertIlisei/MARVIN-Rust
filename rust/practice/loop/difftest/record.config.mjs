// Run through record.sh.
import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

const root = fileURLToPath(new URL("../../../..", import.meta.url));

export default defineConfig({
  root,
  resolve: { alias: [{ find: "../src/practice-extractors", replacement: fileURLToPath(new URL("recorder.ts", import.meta.url)) }] },
  test: { include: ["sidecar/packages/runtime/tests/practice{,-v10}.test.ts"], environment: "node" },
});
