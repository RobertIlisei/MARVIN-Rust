// Runs the original's TypeScript as it is. `SIDE` is the sidecar whose sources
// are compared, `MODULES` one whose node_modules are installed.
import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const modules = process.env.MODULES;
const ts = createRequire(`${modules}/package.json`)("typescript");
const installed = [modules, `${modules}/packages/runtime`].map((dir) => pathToFileURL(`${dir}/package.json`).href);
const source = (base) => [`${base}.ts`, `${base}/index.ts`].find((c) => existsSync(c));
const found = (file) => ({ url: pathToFileURL(file).href, shortCircuit: true });

const SDK = "@anthropic-ai/claude-agent-sdk";

export async function resolve(spec, ctx, next) {
  // `STUB_SDK` puts a made-up model in the SDK's place; `sdk:real` is what the
  // stub itself takes everything else from.
  if (spec === "sdk:real") return resolve(SDK, { ...ctx, parentURL: pathToFileURL(`${modules}/packages/runtime/package.json`).href, real: true }, next);
  if (spec === SDK && process.env.STUB_SDK && !ctx.real) return found(process.env.STUB_SDK);
  if ((spec.startsWith(".") || spec.startsWith("/")) && ctx.parentURL?.startsWith("file:")) {
    const file = source(path.resolve(path.dirname(fileURLToPath(ctx.parentURL)), spec));
    if (file) return found(file);
  }
  const own = /^@marvin\/([^/]+)(?:\/(.+))?$/.exec(spec);
  if (own) {
    const file = source(`${process.env.SIDE}/packages/${own[1]}/src/${own[2] ?? "index"}`);
    if (file) return found(file);
  }
  if (spec.startsWith("@/")) {
    const file = source(`${process.env.SIDE}/src/${spec.slice(2)}`);
    if (file) return found(file);
  }
  const bare = spec === "next/server" ? "next/server.js" : spec;
  try {
    return await next(bare, ctx);
  } catch (error) {
    for (const parentURL of installed) {
      try {
        return await next(bare, { ...ctx, parentURL });
      } catch {}
    }
    throw error;
  }
}

export async function load(url, ctx, next) {
  if (!url.endsWith(".ts")) return next(url, ctx);
  const out = ts.transpileModule(readFileSync(fileURLToPath(url), "utf8"), {
    compilerOptions: { module: 99, target: 99 },
    fileName: url,
  });
  return { format: "module", source: out.outputText, shortCircuit: true };
}
