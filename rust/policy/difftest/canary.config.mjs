// POLICY_LIVE=<policy_call> CANARY_DIFF=<file> vitest run -c <this file>
import { fileURLToPath } from "node:url";
import { defineConfig, mergeConfig } from "vitest/config";

import base from "../../../vitest.config";

const setup = fileURLToPath(new URL("./canary.setup.ts", import.meta.url));

export default mergeConfig(base, defineConfig({ test: { setupFiles: [setup] } }));
