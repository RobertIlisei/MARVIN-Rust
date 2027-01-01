#!/usr/bin/env node
// Asks the REAL program what it does, without a model: a local server plays the
// Messages API and names the tool calls. No sign-in is used and nothing leaves
// the machine (run it through probe-offline.sh, which also blocks the network).
//   LAB_DIR=<scratch dir> MARVIN_SDK_DIR=<sdk package> node probe-offline.mjs <join|env|stop>
import { createServer } from "node:http";
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const S = process.env.LAB_DIR, D = process.env.MARVIN_SDK_DIR, which = process.argv[2];
const here = dirname(fileURLToPath(import.meta.url));
const proj = join(S, "proj", which), home = join(S, "home"), log = join(S, "raw", `ts-${which}.jsonl`);
rmSync(proj, { recursive: true, force: true });
for (const d of [proj, home, join(S, "raw")]) mkdirSync(d, { recursive: true });
rmSync(log, { force: true });

// One entry per call: what the PreToolUse hooks answer, and the command.
const pre = (o) => ({ hookSpecificOutput: { hookEventName: "PreToolUse", ...o } });
const deny = (why) => pre({ permissionDecision: "deny", permissionDecisionReason: why });
const ask = pre({ permissionDecision: "ask" }), allow = pre({ permissionDecision: "allow" });
const input = (name) => pre({ updatedInput: { command: `touch ${name}` } });
const error = "error";
const JOIN = {
  "none-none": [{}, {}],
  "deny-none": [deny("first refuses"), {}],
  "none-deny": [{}, deny("second refuses")],
  "deny-ask": [deny("first refuses"), ask],
  "ask-deny": [ask, deny("second refuses")],
  "deny-deny": [deny("first refuses"), deny("second refuses")],
  "ask-none": [ask, {}],
  "ask-allow": [ask, allow],
  "allow-none": [allow, {}],
  "input-none": [input("by-first"), {}],
  "input-input": [input("by-first"), input("by-second")],
  "none-none-ask": [{}, {}, ask],
  "deny-none-ask": [{}, deny("middle refuses"), ask],
  "error-none": [error, {}],
  "error-ask": [error, ask],
  "ask-error": [ask, error],
  "none-error-ask": [{}, error, ask],
  "error-deny": [error, deny("second refuses")],
  "error-input": [error, input("by-third")],
  "allowinput-none": [pre({ permissionDecision: "allow", updatedInput: { command: "touch by-fourth" } }), {}],
};
// The Stop hook blocks twice, then lets go.
let stops = 0;
const stopHook = async (e) => {
  stops += 1;
  return stops <= 2 ? { decision: "block", reason: `Not yet (${stops}).` } : {};
};
const calls = which === "stop" ? [] : which === "join"
  ? Object.keys(JOIN).map((name) => ({ name, command: `touch ${name}` }))
  : [{ name: "env", command: 'printf "%s|%s\\n" "$MARVIN_ENGINE_CHILD" "$MARVIN_SESSION_ID" > env.txt' }];

let next = 0;
const event = (res, type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
function reply(res, model, block) {
  res.writeHead(200, { "content-type": "text/event-stream" });
  const usage = { input_tokens: 1, output_tokens: 1 };
  event(res, "message_start", { message: { id: `msg_${next}`, type: "message", role: "assistant", model, content: [], stop_reason: null, stop_sequence: null, usage } });
  const start = block.type === "text" ? { type: "text", text: "" } : { ...block, input: {} };
  event(res, "content_block_start", { index: 0, content_block: start });
  event(res, "content_block_delta", { index: 0, delta: block.type === "text" ? { type: "text_delta", text: block.text } : { type: "input_json_delta", partial_json: JSON.stringify(block.input) } });
  event(res, "content_block_stop", { index: 0 });
  event(res, "message_delta", { delta: { stop_reason: block.type === "text" ? "end_turn" : "tool_use", stop_sequence: null }, usage });
  event(res, "message_stop", {});
  res.end();
}
const server = createServer((req, res) => {
  let body = "";
  req.on("data", (d) => (body += d));
  req.on("end", () => {
    if (!req.url.startsWith("/v1/messages") || req.url.includes("count_tokens")) return res.writeHead(200, { "content-type": "application/json" }).end('{"input_tokens":1}');
    const m = JSON.parse(body);
    const main = (m.tools ?? []).some((t) => t.name === "Bash");
    const call = main ? calls[next] : undefined;
    if (!call) return reply(res, m.model, { type: "text", text: "OK" });
    next += 1;
    reply(res, m.model, { type: "tool_use", id: `toolu_${String(next).padStart(3, "0")}`, name: "Bash", input: { command: call.command } });
  });
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));

const { query } = await import(join(D, "sdk.mjs"));
const env = {
  HOME: home, CLAUDE_CONFIG_DIR: join(home, "config"), USER: "user", PATH: process.env.PATH, TMPDIR: process.env.TMPDIR, LANG: "en_US.UTF-8",
  ANTHROPIC_BASE_URL: `http://127.0.0.1:${server.address().port}`, ANTHROPIC_API_KEY: "invented-not-a-key",
  DISABLE_AUTOUPDATER: "1", ENABLE_CLAUDEAI_MCP_SERVERS: "false", CLAUDE_CODE_DISABLE_AUTO_MEMORY: "1", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
  MARVIN_ENGINE_CHILD: "probe-marker", MARVIN_SESSION_ID: "probe-session",
  RELAY_REAL: process.env.MARVIN_LIVE_CLAUDE ?? join(process.env.HOME, ".local/bin/claude"), RELAY_LOG: log,
};
// The hooks of the call being judged, by position.
const hook = (i) => async (e) => {
  const out = JOIN[e.tool_input.command.slice("touch ".length)]?.[i] ?? {};
  if (out === error) throw new Error("hook broke on purpose");
  return out;
};
const asked = [];
const seen = [];
const q = query({
  prompt: "Do the steps.",
  options: {
    cwd: proj, env, model: "claude-haiku-5-5", pathToClaudeCodeExecutable: join(here, "relay.mjs"), settingSources: [], permissionMode: "default",
    settingsDelivery: "argv", settings: { permissions: { allow: which === "join" ? ["Bash(touch:*)"] : ["Bash"] } },
    canUseTool: async (name, i) => { asked.push(i.command); return { behavior: "allow", updatedInput: i }; },
    hooks: which === "stop" ? { Stop: [{ hooks: [stopHook] }] } : { PreToolUse: [{ hooks: [hook(0), hook(1), hook(2)] }] },
  },
});
const timer = setTimeout(() => { q.close(); server.close(); process.exit(1); }, 90_000);
for await (const ev of q) seen.push(ev);
clearTimeout(timer);
server.close();
const results = seen.flatMap((e) => (e.type === "user" && Array.isArray(e.message.content) ? e.message.content : [])).filter((c) => c.type === "tool_result");
console.log(JSON.stringify(Object.fromEntries(calls.map((c, i) => [c.name, {
  asked: asked.includes(c.command),
  result: String(typeof results[i]?.content === "string" ? results[i].content : JSON.stringify(results[i]?.content)).slice(0, 80),
}])), null, 1));
const made = [...Object.keys(JOIN), "by-first", "by-second", "by-third", "by-fourth"].filter((f) => existsSync(join(proj, f)));
console.log(JSON.stringify({ asked, made, env: existsSync(join(proj, "env.txt")) ? readFileSync(join(proj, "env.txt"), "utf8") : null }));
