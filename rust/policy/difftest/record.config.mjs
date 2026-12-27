import { fileURLToPath } from "node:url";
import { defineConfig, mergeConfig } from "vitest/config";

import base from "../../../vitest.config";

export default mergeConfig(base, defineConfig({ test: { setupFiles: [fileURLToPath(new URL("./record.setup.ts", import.meta.url))] } }));
