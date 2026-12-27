#!/usr/bin/env node
// Logging relay: starts the real program, tees stdin/stdout lines to RELAY_LOG.
import { spawn } from "node:child_process";
import { appendFileSync, existsSync } from "node:fs";
const log = process.env.RELAY_LOG, real = process.env.RELAY_REAL;
const rec = (o) => appendFileSync(log, JSON.stringify({ t: Date.now(), ...o }) + "\n");
const args = process.argv.slice(2);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("RELAY_")));
rec({ dir: "start", argv: args, envKeys: Object.keys(env).sort(), env: Object.fromEntries(Object.entries(env).filter(([k]) => /^(CLAUDE_|DEBUG|BUN_|ENABLE_|DISABLE_)/.test(k) && !/TOKEN|KEY|SECRET/.test(k))) });
const child = spawn(real, args, { env, stdio: ["pipe", "pipe", "pipe"] });
rec({ dir: "pid", pid: child.pid });
// RELAY_ACTION breaks the connection at a chosen moment, as a broken host would:
//   close-stdin@<subtype>  close the program's stdin when it asks <subtype>
//   die@<subtype>          SIGKILL this relay when the program asks <subtype>
//   die@file:<path>        SIGKILL this relay when <path> exists
const [action, when] = (process.env.RELAY_ACTION ?? "").split(/@(.*)/);
let cut = false;
const act = () => {
  cut = true;
  setTimeout(() => {
    rec({ dir: action === "die" ? "died" : "eof", by: "relay" });
    if (action === "die") process.kill(process.pid, "SIGKILL");
    child.stdin.end();
  }, 1500);
};
if (when?.startsWith("file:")) {
  const watch = setInterval(() => { if (existsSync(when.slice(5))) { clearInterval(watch); act(); } }, 100);
  watch.unref();
}
const tee = (from, to, dir) => {
  let buf = "";
  from.setEncoding("utf8");
  from.on("data", (d) => { buf += d; let i; while ((i = buf.indexOf("\n")) >= 0) { const line = buf.slice(0, i); buf = buf.slice(i + 1); rec({ dir, line }); to(line + "\n"); if (dir === "out" && action && !cut && line.includes(`"subtype":"${when}"`)) act(); } });
};
tee(process.stdin, (l) => { if (!child.stdin.writableEnded) child.stdin.write(l); }, "in");
process.stdin.on("end", () => { rec({ dir: "eof" }); child.stdin.end(); });
tee(child.stdout, (l) => process.stdout.write(l), "out");
child.stderr.on("data", (d) => { rec({ dir: "err", line: String(d) }); process.stderr.write(d); });
for (const s of ["SIGTERM", "SIGINT"]) process.on(s, () => { rec({ dir: "signal", signal: s }); child.kill(s); });
child.on("exit", (code, signal) => { rec({ dir: "exit", code, signal }); setTimeout(() => process.exit(code ?? 1), 50); });
