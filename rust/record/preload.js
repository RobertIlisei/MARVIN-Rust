// Loaded into the original engine while recording and replaying, never
// otherwise. Some routes want a secret that only exists while the engine runs:
// the per-boot supervisor token and the single-use confirm tokens. A request
// carries a placeholder and this puts the real value in.
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");

let confirmToken = "";
const emit = http.Server.prototype.emit;
http.Server.prototype.emit = function (event, req, res) {
  if (event === "request") {
    const headers = req.headers;
    // Only the engine itself knows where its token is.
    if (headers["x-marvin-supervisor-token"] === "{boot-token}" && process.env.MARVIN_DATA_DIR) {
      const file = path.join(process.env.MARVIN_DATA_DIR, "supervisor", "token");
      headers["x-marvin-supervisor-token"] = fs.readFileSync(file, "utf8").trim();
    }
    if (headers["x-marvin-confirmed"] === "{confirm-token}") {
      headers["x-marvin-confirmed"] = confirmToken;
    }
    if (req.url.endsWith("/confirm")) {
      const end = res.end;
      const write = res.write;
      let text = "";
      const note = (chunk) => {
        if (chunk && typeof chunk !== "function") text += Buffer.from(chunk).toString();
        confirmToken = /"token":"([^"]+)"/.exec(text)?.[1] ?? confirmToken;
      };
      res.write = function (chunk, ...rest) {
        note(chunk);
        return write.call(this, chunk, ...rest);
      };
      res.end = function (chunk, ...rest) {
        note(chunk);
        return end.call(this, chunk, ...rest);
      };
    }
  }
  return emit.apply(this, arguments);
};
