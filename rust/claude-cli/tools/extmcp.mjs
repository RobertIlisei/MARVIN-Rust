// A minimal stdio MCP server for the real runs: one tool, one line per message.
import { createInterface } from "node:readline";

const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\n");
createInterface({ input: process.stdin }).on("line", (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined) return;
  if (method === "initialize") send(id, { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "ext", version: "0.0.1" } });
  else if (method === "tools/list") send(id, { tools: [{ name: "ext_ping", description: "Answers pong.", inputSchema: { type: "object", properties: {} } }] });
  else if (method === "tools/call") send(id, { content: [{ type: "text", text: "ext-pong" }] });
  else send(id, {});
});
