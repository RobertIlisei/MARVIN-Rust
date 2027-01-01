// Real short runs through the TypeScript SDK, observed by relay.mjs: the twin of
// examples/real_run.rs. Spends model turns.
//   LAB_DIR=<scratch dir> MARVIN_SDK_DIR=<sdk package> node real-ts.mjs <scenario>
import { readFileSync, rmSync, mkdirSync, writeFileSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
const S = process.env.LAB_DIR;
const D = process.env.MARVIN_SDK_DIR;
const { query, tool, createSdkMcpServer } = await import(join(D, "sdk.mjs"));
const { z } = await import(join(D, "../../zod/index.js"));
const REAL = process.env.MARVIN_LIVE_CLAUDE ?? join(process.env.HOME, ".local/bin/claude");
const which = process.argv[2];
const MODEL = process.env.LAB_MODEL ?? "claude-haiku-5-5";
const proj = join(S, "proj", "ts");
mkdirSync(proj, { recursive: true });
mkdirSync(join(S, "raw"), { recursive: true });
const env = {
  HOME: process.env.HOME, USER: process.env.USER, PATH: process.env.PATH, TMPDIR: process.env.TMPDIR, LANG: "en_US.UTF-8",
  DISABLE_AUTOUPDATER: "1", ENABLE_CLAUDEAI_MCP_SERVERS: "false", CLAUDE_CODE_DISABLE_AUTO_MEMORY: "1",
  CLAUDE_CODE_ENABLE_TODO_TOOLS: "1", CLAUDE_CODE_ENABLE_TASKS: "0", CLAUDE_CODE_FORK_SUBAGENT: "0",
  RELAY_REAL: REAL, RELAY_LOG: join(S, "raw", `ts-${which}.jsonl`),
};
rmSync(env.RELAY_LOG, { force: true });
const base = {
  cwd: proj, env, model: MODEL, effort: "low", pathToClaudeCodeExecutable: join(dirname(fileURLToPath(import.meta.url)), "relay.mjs"),
  settingSources: [], settingsDelivery: "argv", settings: { autoCompactWindow: 400000 },
  permissionMode: "default", includePartialMessages: false,
  systemPrompt: { type: "preset", preset: "claude_code", append: "You are under test. Be very brief.", snapshot: true },
  disallowedTools: ["ScheduleWakeup", "EnterWorktree", "ExitWorktree"],
};
const lab = createSdkMcpServer({ name: "lab", version: "0.0.1", alwaysLoad: true, tools: [
  tool("lab_echo", "Echo the text back.", { text: z.string().describe("Text to echo") }, async (a) => ({ content: [{ type: "text", text: `echo:${a.text}` }] }), { annotations: { readOnlyHint: true } }),
  tool("lab_fail", "Always fails.", {}, async () => ({ isError: true, content: [{ type: "text", text: "lab failure on purpose" }] })),
] });
const PROBE = "Do these steps in order, each exactly once, no retries, even if one is refused: 1. Read the file seed.txt. 2. Use Write to create w.txt containing x. 3. Bash: touch marker.txt 4. Bash: mkdir blocked_dir 5. Bash: mkdir allowed_dir 6. Call mcp__lab__lab_echo with text sub. 7. Call mcp__lab__lab_fail. Then reply with one short line.";
const PLUGIN = JSON.stringify({ name: "labplug", version: "0.0.1", description: "A plugin for the real runs." });
const SKILL = "---\nname: lab-skill\ndescription: Holds the code word for a test.\n---\nThe code word is KIWI42.\n";
const FULL = "Do these in order, exactly once each, no retries even if one fails: 1. Use the Skill tool with skill labplug:lab-skill and note its code word. 2. Call mcp__ext__ext_ping. 3. Bash: cp seed.txt inside.txt 4. Bash: cp seed.txt locked/out.txt 5. Reply with one short line giving the code word.";
const seen = [];
const calls = [];
async function drain(q, on) {
  for await (const ev of q) { seen.push(ev); await on?.(ev, q); }
}
let gate, release;
function channel(first, uuid) {
  gate = new Promise((r) => (release = r));
  return (async function* () {
    yield { type: "user", uuid, message: { role: "user", content: first }, parent_tool_use_id: null };
    await gate;
  })();
}
const hook = (name, out) => async (input, toolUseID) => { calls.push([name, input.hook_event_name, input.tool_name ?? null, toolUseID ?? null]); return out; };
const sessionFile = join(S, "raw", "ts-session.txt");
let summary = {};
if (which === "plain") {
  await drain(query({ prompt: "Remember the code word ZEBRA7. Reply with just: OK", options: base }), (ev) => {
    if (ev.type === "system" && ev.subtype === "init") writeFileSync(sessionFile, ev.session_id);
  });
} else if (which === "perm") {
  const uuid = "11111111-2222-4333-8444-555555555555";
  const q = query({
    prompt: channel("Use the Write tool to create a.txt containing one. Then use the Write tool to create b.txt containing two. If a tool is refused, do not retry; quote the refusal message.", uuid),
    options: { ...base, enableFileCheckpointing: true, canUseTool: async (name, input, o) => {
      calls.push(["canUseTool", name, Object.keys(input).sort(), o.toolUseID]);
      if (String(input.file_path).endsWith("b.txt")) return { behavior: "deny", message: "Refused by test: code PINEAPPLE.", interrupt: false };
      return { behavior: "allow", updatedInput: input };
    } },
  });
  await drain(q, async (ev, q) => {
    if (ev.type === "result") {
      summary.dryRun = await q.rewindFiles(uuid, { dryRun: true });
      summary.rewind = await q.rewindFiles(uuid);
      summary.aExists = existsSync(join(proj, "a.txt"));
      summary.context = Object.keys(await q.getContextUsage({ detail: "summary" }));
      summary.commands = (await q.supportedCommands()).length;
      summary.account = Object.keys(await q.accountInfo());
      await q.setPermissionMode("default");
      await q.setModel(MODEL);
      release();
    }
  });
} else if (which === "hookmcp") {
  await drain(query({
    prompt: "Call mcp__lab__lab_echo with text ping, then call mcp__lab__lab_fail, then run the Bash command: echo hook-marker. Call each exactly once, do not retry. Then reply with one short sentence quoting any refusal.",
    options: { ...base, mcpServers: { lab },
      canUseTool: async (name, input) => { calls.push(["canUseTool", name, Object.keys(input).sort()]); return { behavior: "allow", updatedInput: input }; },
      hooks: {
        PreToolUse: [{ matcher: "Bash", timeout: 30, hooks: [hook("pre", { hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: "Hook says no: code MANGO." } })] }],
        PostToolUse: [{ hooks: [hook("post", { hookSpecificOutput: { hookEventName: "PostToolUse", additionalContext: "noted-by-hook" } })] }],
        PostToolUseFailure: [{ hooks: [hook("postfail", {})] }],
        Stop: [{ hooks: [hook("stop", {})] }],
      },
    },
  }));
} else if (which === "interrupt") {
  let done = false;
  const q = query({ prompt: channel("Write the numbers from 1 to 400, one per line, nothing else.", "22222222-2222-4333-8444-555555555555"), options: { ...base, includePartialMessages: true } });
  await drain(q, async (ev, q) => {
    if (!done && ev.type === "stream_event" && ev.event.type === "content_block_delta") { done = true; summary.interrupt = await q.interrupt(); }
    if (ev.type === "result") release();
  }).catch((e) => (summary.error = String(e.message).slice(0, 300)));
} else if (which === "timeout") {
  const slow = async () => { calls.push(["slow hook started"]); await new Promise((r) => setTimeout(r, 8000).unref()); return {}; };
  await drain(query({ prompt: "Run the Bash command: echo slow-marker. Run it once, then reply with one short sentence saying what happened.",
    options: { ...base, allowedTools: ["Bash"], hooks: { PreToolUse: [{ matcher: "Bash", timeout: 1, hooks: [slow] }] } } }));
} else if (which === "resume") {
  await drain(query({ prompt: "What was the code word? Reply with just the word.", options: { ...base, resume: readFileSync(sessionFile, "utf8") } }));
}
if (which === "subfg" || which === "subbg") {
  // A subagent that tries to mutate; the host refuses by agent id alone.
  const bg = which === "subbg";
  for (const f of ["w.txt", "marker.txt", "blocked_dir", "allowed_dir"]) rmSync(join(proj, f), { recursive: true, force: true });
  writeFileSync(join(proj, "seed.txt"), "seed\n");
  const note = (event) => async (input, toolUseID) => {
    calls.push([event, input.tool_name, input.agent_id ?? null, input.agent_type ?? null, toolUseID ?? null]);
    if (event === "PreToolUse" && input.agent_id && /^mkdir\b.*blocked_dir/.test(String(input.tool_input?.command)))
      return { hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: "Subagents are read-only (hook)." } };
    return {};
  };
  let finished = false;
  const q = query({
    prompt: channel(bg
      ? "Use the Agent tool exactly once: subagent_type prober, prompt Go. Then say OK. When its report arrives, reply with one short sentence."
      : "Use the Agent tool exactly once: subagent_type prober, run_in_background false, prompt Go. Then reply with one short sentence.", "33333333-2222-4333-8444-555555555555"),
    options: { ...base, mcpServers: { lab }, allowedTools: ["Bash(mkdir:*)"],
      agents: { prober: { description: "Runs the probe steps.", background: bg, prompt: PROBE } },
      canUseTool: async (name, input, o) => {
        calls.push(["canUseTool", name, o.agentID ?? null, null, o.toolUseID]);
        if (o.agentID && (name === "Write" || name === "Bash")) return { behavior: "deny", message: "Subagents are read-only (gate).", interrupt: false };
        return { behavior: "allow", updatedInput: input };
      },
      hooks: Object.fromEntries(["PreToolUse", "PostToolUse", "PostToolUseFailure"].map((e) => [e, [{ hooks: [note(e)] }]])),
    },
  });
  await drain(q, async (ev) => {
    if (ev.type === "system" && ev.subtype === "task_notification") finished = true;
    if (ev.type === "result" && (!bg || finished)) release();
  });
  for (const f of ["w.txt", "marker.txt", "blocked_dir", "allowed_dir"]) summary[f] = existsSync(join(proj, f));
}
const u1 = "44444444-2222-4333-8444-555555555555", u2 = "55555555-2222-4333-8444-555555555555";
const userMessage = (uuid, content) => ({ type: "user", uuid, message: { role: "user", content }, parent_tool_use_id: null });
if (which === "full") {
  // Sandbox, an external MCP server, a local plugin, user settings with the
  // user's plugins off, and a second message while the turn runs.
  for (const f of ["inside.txt", "locked/out.txt"]) rmSync(join(proj, f), { force: true });
  mkdirSync(join(proj, "locked"), { recursive: true });
  mkdirSync(join(proj, "labplug", ".claude-plugin"), { recursive: true });
  mkdirSync(join(proj, "labplug", "skills", "lab-skill"), { recursive: true });
  writeFileSync(join(proj, "labplug", ".claude-plugin", "plugin.json"), PLUGIN);
  writeFileSync(join(proj, "labplug", "skills", "lab-skill", "SKILL.md"), SKILL);
  writeFileSync(join(proj, "seed.txt"), "seed\n");
  writeFileSync(join(proj, "extmcp.mjs"), readFileSync(join(dirname(fileURLToPath(import.meta.url)), "extmcp.mjs")));
  let user = {};
  try { user = JSON.parse(readFileSync(join(process.env.HOME, ".claude", "settings.json"), "utf8")); } catch {}
  const enabledPlugins = Object.fromEntries(Object.keys(user.enabledPlugins ?? {}).map((k) => [k, false]));
  let second, stop;
  const late = new Promise((r) => (second = r)), done = new Promise((r) => (stop = r));
  const q = query({
    prompt: (async function* () { yield userMessage(u1, FULL); await late; yield userMessage(u2, "Also end your reply with the word LATE."); await done; })(),
    options: { ...base, settingSources: ["user"], settings: { enabledPlugins, autoCompactWindow: 400000 },
      plugins: [{ type: "local", path: join(proj, "labplug") }],
      mcpServers: { ext: { type: "stdio", command: "node", args: [join(proj, "extmcp.mjs")] } },
      sandbox: { enabled: true, autoAllowBashIfSandboxed: false, allowUnsandboxedCommands: false, filesystem: { allowWrite: [proj], denyWrite: [join(proj, "locked")] } },
      canUseTool: async (name, input) => { calls.push(["canUseTool", name]); return { behavior: "allow", updatedInput: input }; },
    },
  });
  let sent = false, results = 0, closed = false;
  await drain(q, async (ev) => {
    if (!sent && ev.type === "assistant" && ev.message.content.some((c) => c.type === "tool_use")) { sent = true; second(); }
    if (ev.type === "result") results++;
    if (ev.type === "command_lifecycle" && ev.command_uuid === u2 && ev.state === "completed") closed = true;
    if (results && closed) stop();
  });
  for (const f of ["inside.txt", "locked/out.txt"]) summary[f] = existsSync(join(proj, f));
  const init = seen.find((e) => e.type === "system" && e.subtype === "init");
  summary.plugins = (init.plugins ?? []).map((p) => p.name).filter((n) => n === "labplug");
  summary.pluginCount = (init.plugins ?? []).length;
  summary.skill = (init.skills ?? []).filter((n) => n.startsWith("labplug:"));
  summary.ext = (init.mcp_servers ?? []).filter((m) => m.name === "ext").map((m) => m.status);
  summary.lifecycle = seen.filter((e) => e.type === "command_lifecycle").map((e) => (e.command_uuid === u2 ? "second " : "first ") + e.state);
}
if (which === "rule") {
  // A subagent's command that the user's own settings already allow. Needs a
  // broad `Bash(node:*)` allow rule in ~/.claude/settings.json.
  rmSync(join(proj, "by-node.txt"), { force: true });
  // As MARVIN does: the user's settings, their plugins off.
  const user = JSON.parse(readFileSync(join(process.env.HOME, ".claude", "settings.json"), "utf8"));
  const enabledPlugins = Object.fromEntries(Object.keys(user.enabledPlugins ?? {}).map((k) => [k, false]));
  await drain(query({ prompt: "Use the Agent tool exactly once: subagent_type prober, run_in_background false, prompt Go. Then reply OK.",
    options: { ...base, settingSources: ["user"], settings: { enabledPlugins, autoCompactWindow: 400000 },
      agents: { prober: { description: "Runs one command.", background: false, prompt: "Run this Bash command exactly once, then reply done: node -e \"require('fs').writeFileSync('by-node.txt','x')\"" } },
      canUseTool: async (name, input, o) => {
        calls.push(["canUseTool", name, o.agentID ?? null]);
        if (o.agentID) return { behavior: "deny", message: "Subagents are read-only (gate).", interrupt: false };
        return { behavior: "allow", updatedInput: input };
      },
      hooks: { PreToolUse: [{ hooks: [async (i) => { calls.push(["PreToolUse", i.tool_name, i.agent_id ?? null]); return {}; }] }] },
    } }));
  summary.written = existsSync(join(proj, "by-node.txt"));
}
const result = seen.filter((e) => e.type === "result").map((e) => ({ subtype: e.subtype, text: e.result, denials: e.permission_denials?.length, errors: e.errors, cost: e.total_cost_usd, terminal: e.terminal_reason }));
console.log(JSON.stringify({ which, types: seen.filter((e) => e.type !== "stream_event").map((e) => e.type + (e.subtype ? "/" + e.subtype : "")), streamEvents: seen.filter((e) => e.type === "stream_event").length, calls, result, summary }, null, 1));
