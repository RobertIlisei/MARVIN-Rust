// Turns raw relay logs into committable recordings. Keeps the protocol, drops
// everything about the account and the machine. Allow-lists, not deny-lists,
// for the parts that describe the user's setup.
//   node scrub.mjs <raw dir> <out dir> <folder to rewrite to /tmp/lab>...
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { homedir, userInfo } from "node:os";
import { join } from "node:path";

const [raw, out, ...labDirs] = process.argv.slice(2);
const home = homedir();
const user = userInfo().username;
const LAB_SERVERS = ["lab", "ext"];
const pick = (o, keys) => Object.fromEntries(keys.filter((k) => k in o).map((k) => [k, o[k]]));

function text(s) {
  for (const d of labDirs) {
    s = s.replaceAll(d, "/tmp/lab").replaceAll(d.replace(/^\/private/, ""), "/tmp/lab");
    s = s.replaceAll(d.replace(/[^A-Za-z0-9]/g, "-"), "-tmp-lab");
  }
  // The program's per-user temporary folder (task output files).
  s = s.replace(/\/private\/tmp\/claude-\d+\//g, "/tmp/lab/tmp/");
  return s.replaceAll(home, "/Users/user").replaceAll(user, "user");
}

function message(m) {
  if (m.type === "control_response" && m.response?.response?.commands) {
    const r = m.response.response;
    m.response.response = {
      ...pick(r, ["output_style", "claude_code_version", "current_permission_mode", "hooks_applied", "hook_on_failure_supported", "mcp_servers_applied"]),
      commands: [{ name: "compact", description: "", argumentHint: "" }],
      agents: [], models: [], account: { subscriptionType: "redacted" }, pid: 1,
    };
  } else if (m.type === "control_response" && m.response?.response?.categories) {
    m.response.response = { categories: [], totalTokens: 1, maxTokens: 2 };
  }
  if (m.type === "system" && m.subtype === "init") {
    for (const k of ["slash_commands", "terminal_slash_commands", "agents", "capabilities"]) if (k in m) m[k] = [];
    // Only what the real runs installed themselves.
    if (m.skills) m.skills = m.skills.filter((n) => n.startsWith("labplug:"));
    if (m.plugins) m.plugins = m.plugins.filter((p) => p.name === "labplug");
    delete m.messaging_socket_path;
    delete m.memory_paths;
    // The user's own MCP servers and their tools stay private.
    if (m.mcp_servers) m.mcp_servers = m.mcp_servers.filter((x) => LAB_SERVERS.includes(x.name));
    if (m.tools) m.tools = m.tools.filter((t) => !t.startsWith("mcp__") || LAB_SERVERS.some((n) => t.startsWith(`mcp__${n}__`)));
  }
  if (m.type === "system" && m.subtype === "commands_changed") m.commands = [];
  if (m.type === "rate_limit_event") m.rate_limit_info = { status: "allowed" };
  return walk(m);
}

// `--settings` names the user's plugins when they are switched off.
function argument(a, i, argv) {
  if (argv[i - 1] !== "--settings") return text(a);
  const settings = JSON.parse(a);
  if (settings.enabledPlugins) settings.enabledPlugins = {};
  return text(JSON.stringify(settings));
}

function walk(v) {
  if (Array.isArray(v)) return v.map(walk);
  if (v && typeof v === "object") {
    return Object.fromEntries(Object.entries(v).map(([k, x]) => {
      if (k === "signature") return [k, "redacted"];
      // API request and message ids link to the account on the server side.
      if (typeof x === "string" && /^(req|msg)_/.test(x)) return [k, x.slice(0, 4) + "redacted"];
      return [k, walk(x)];
    }));
  }
  return v;
}

mkdirSync(out, { recursive: true });
for (const name of readdirSync(raw).filter((n) => /^(ts|rs)-[a-z0-9-]+\.jsonl$/.test(n))) {
  const lines = [];
  for (const l of readFileSync(join(raw, name), "utf8").trim().split("\n")) {
    const r = JSON.parse(l);
    if (r.dir === "start") lines.push({ dir: "start", argv: r.argv.map(argument) });
    else if (r.dir === "out" && /^hook_/.test(JSON.parse(r.line).subtype ?? "")) continue;
    else if (r.dir === "in" || r.dir === "out") lines.push({ dir: r.dir, line: text(JSON.stringify(message(JSON.parse(r.line)))) });
    else if (r.dir === "exit") lines.push({ dir: "exit", code: r.code });
    else if (r.dir === "eof" || r.dir === "died") lines.push({ dir: r.dir, ...(r.by ? { by: r.by } : {}) });
    // stderr and signals are not part of the protocol.
  }
  writeFileSync(join(out, name), lines.map((x) => JSON.stringify(x)).join("\n") + "\n");
}
