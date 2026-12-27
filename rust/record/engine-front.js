// Stands in front of marvin-engine during a replay, so that preload.js can put
// the confirm token into a request whichever side of the engine minted it: the
// preload reaches node servers, and the routes answered in Rust are not one.
// Loaded with the preload; runs the engine given as its argument.
const http = require("node:http");
const { spawn } = require("node:child_process");

const port = Number(process.env.PORT);
const inner = Number(process.env.MARVIN_PORT);
const engine = spawn(process.argv[2], { stdio: "inherit" });
engine.on("exit", (code) => process.exit(code ?? 1));
for (const signal of ["SIGTERM", "SIGINT", "SIGHUP"]) process.on(signal, () => engine.kill(signal));
process.on("exit", () => engine.kill());

const front = http.createServer((req, res) => {
  // The preload changes `headers`; the rest goes on as it arrived.
  const headers = [];
  for (let i = 0; i < req.rawHeaders.length; i += 2) {
    const name = req.rawHeaders[i];
    const lower = name.toLowerCase();
    const value = lower === "x-marvin-confirmed" ? req.headers[lower] : req.rawHeaders[i + 1];
    headers.push(name, value);
  }
  const forward = http.request(
    { host: "127.0.0.1", port: inner, method: req.method, path: req.url, headers },
    (answer) => {
      res.writeHead(answer.statusCode, answer.rawHeaders);
      answer.on("data", (chunk) => res.write(chunk));
      answer.on("end", () => res.end());
    },
  );
  forward.on("error", () => res.destroy());
  req.pipe(forward);
});

// Ready only once the engine is.
(function wait() {
  const probe = http.get({ host: "127.0.0.1", port: inner, path: "/api/_rust/status" }, (answer) => {
    answer.resume();
    front.listen(port, "127.0.0.1");
  });
  probe.on("error", () => setTimeout(wait, 50));
})();
