// A stand-in for the original engine: it records what reaches it.
const http = require("node:http");
const { spawn } = require("node:child_process");
const seen = [];
let release = null;
let closed = 0;
// Something the engine started, which must not outlive it.
const helper = spawn("/bin/sleep", ["600"], { stdio: "ignore" });

http
  .createServer((req, res) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const body = Buffer.concat(chunks);
      const url = new URL(req.url, "http://x");
      const json = (status, value, headers = {}) => {
        res.writeHead(status, { "content-type": "application/json", ...headers });
        res.end(JSON.stringify(value));
      };
      if (url.pathname === "/api/health") {
        return json(200, { dataDir: process.env.MARVIN_DATA_DIR, memory: { level: "ok" } });
      }
      if (url.pathname === "/seen") {
        return json(200, { seen, closed, helper: helper.pid, pid: process.pid, env: {
          PORT: process.env.PORT, HOSTNAME: process.env.HOSTNAME, NODE_ENV: process.env.NODE_ENV,
        } });
      }
      seen.push(`${req.method} ${req.url}`);
      if (url.pathname === "/events") {
        res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" });
        res.on("close", () => (closed += 1));
        res.write("event: one\ndata: 1\n\n");
        // The second event waits until the test says it has read the first.
        release = () => res.write("event: two\ndata: 2\n\n");
        return;
      }
      if (url.pathname === "/silent") {
        // Never answers; only notes that the caller gave up.
        res.on("close", () => (closed += 1));
        return;
      }
      if (url.pathname === "/next") {
        release?.();
        return json(200, {});
      }
      if (url.pathname === "/die") {
        json(200, {});
        return setTimeout(() => process.exit(3), 50);
      }
      if (url.pathname === "/echo") {
        res.writeHead(418, { "x-echo-method": req.method, "x-echo-header": req.headers["x-test"] ?? "", "x-echo-key": req.headers["x-marvin-user-key"] ?? "none", "set-cookie": ["a=1", "b=2"] });
        return res.end(body);
      }
      json(200, { ok: true });
    });
  })
  .listen(Number(process.env.PORT), "127.0.0.1");
