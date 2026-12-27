import { readFileSync, existsSync, statSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
import path from "node:path";
const require = createRequire(process.env.SIDE + "/package.json");
const ts = require("typescript");
export async function resolve(spec, ctx, next) {
  if ((spec.startsWith(".") || spec.startsWith("/")) && ctx.parentURL?.startsWith("file:")) {
    const base = path.resolve(path.dirname(fileURLToPath(ctx.parentURL)), spec);
    for (const c of [base + ".ts", base + "/index.ts"]) if (existsSync(c)) return { url: pathToFileURL(c).href, shortCircuit: true };
  }
  const m = /^@marvin\/([^/]+)\/(.+)$/.exec(spec);
  if (m) {
    const c = `${process.env.SIDE}/packages/${m[1]}/src/${m[2]}.ts`;
    if (existsSync(c)) return { url: pathToFileURL(c).href, shortCircuit: true };
  }
  if (spec.startsWith("@/")) return { url: pathToFileURL(`${process.env.SIDE}/src/${spec.slice(2)}.ts`).href, shortCircuit: true };
  if (spec === "next/server") return next("next/server.js", ctx);
  return next(spec, ctx);
}
export async function load(url, ctx, next) {
  if (url.endsWith(".ts")) {
    const out = ts.transpileModule(readFileSync(fileURLToPath(url), "utf8"), { compilerOptions: { module: 99, target: 99 }, fileName: url });
    return { format: "module", source: out.outputText, shortCircuit: true };
  }
  return next(url, ctx);
}
