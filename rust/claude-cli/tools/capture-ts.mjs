// Runs the TypeScript SDK over `cases.json` against `fake-claude` and prints what
// the program received: argv, environment, stdin lines.
//   node capture-ts.mjs <sdk package dir> <fake-claude> <temp dir>
import { mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const [sdkDir, fake, tmp] = process.argv.slice(2);
const { query, tool, createSdkMcpServer } = await import(pathToFileURL(join(sdkDir, "sdk.mjs")));
const { z } = await import(pathToFileURL(join(sdkDir, "../../zod/index.js")));
const cases = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "cases.json"), "utf8");

const shape = (params) =>
  Object.fromEntries(
    Object.entries(params).map(([name, p]) => {
      let s = p.type === "number" ? z.number() : p.type === "enum" ? z.enum(p.values) : z.string();
      if (p.optional) s = s.optional();
      if (p.describe) s = s.describe(p.describe);
      return [name, s];
    }),
  );

const out = {};
for (const { name, prompt, options } of JSON.parse(cases)) {
  const cwd = join(tmp, name);
  mkdirSync(cwd, { recursive: true });
  const capture = join(tmp, `${name}.ts.jsonl`);
  const o = JSON.parse(JSON.stringify(options).replaceAll("<CWD>", cwd));
  o.cwd = cwd;
  o.pathToClaudeCodeExecutable = fake;
  o.env.FAKE_CLAUDE_CAPTURE = capture;
  if (o.canUseTool) o.canUseTool = async (_n, input) => ({ behavior: "allow", updatedInput: input });
  for (const [event, matchers] of Object.entries(o.hooks ?? {})) {
    o.hooks[event] = matchers.map((m) => ({ ...m, count: undefined, hooks: Array.from({ length: m.count }, () => async () => ({})) }));
  }
  for (const [server, s] of Object.entries(o.mcpServers ?? {})) {
    if (!s.sdk) continue;
    o.mcpServers[server] = createSdkMcpServer({
      name: server,
      version: s.version,
      alwaysLoad: s.alwaysLoad,
      tools: s.tools.map((t) => {
        const built = tool(t.name, t.description, shape(t.params), async () => ({ content: [] }), t.annotations ? { annotations: t.annotations } : undefined);
        return t.meta ? { ...built, _meta: { ...built._meta, ...t.meta } } : built;
      }),
    });
  }
  let release;
  const done = new Promise((r) => (release = r));
  async function* stream() {
    yield { type: "user", message: { role: "user", content: "hello" }, parent_tool_use_id: null };
    await done;
  }
  for await (const ev of query({ prompt: prompt === "text" ? "hello" : stream(), options: o })) {
    if (ev.type === "result") release();
  }
  out[name] = readFileSync(capture, "utf8").trim().split("\n").map((l) => JSON.parse(l));
}
console.log(JSON.stringify(out));
