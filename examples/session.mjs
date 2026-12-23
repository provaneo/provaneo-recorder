// An MCP client that runs one short session through the recorder: initialise, list the
// tools, then three calls, one of which the tool refuses and one of which does not exist.
// Usage: node examples/session.mjs <recorder binary> <config> [--dry-run]
import { spawn } from "node:child_process";
import readline from "node:readline";

const [, , binary, config, ...rest] = process.argv;
const args = ["tap", "--config", config, ...rest, "--", "node", "examples/mcp-echo-server.mjs"];
const proxy = spawn(binary, args, { stdio: ["pipe", "pipe", "inherit"] });

const waiting = new Map();
readline.createInterface({ input: proxy.stdout }).on("line", (line) => {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return; // not protocol traffic
  }
  const resolve = waiting.get(message.id);
  if (resolve) {
    waiting.delete(message.id);
    resolve(message);
  }
});

let next = 1;
const call = (method, params) =>
  new Promise((resolve) => {
    const id = next++;
    waiting.set(id, resolve);
    proxy.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });

await call("initialize", {
  protocolVersion: "2026-07-28",
  capabilities: {},
  clientInfo: { name: "example-agent", version: "0.4.1" },
});
await call("tools/list", {});
await call("tools/call", {
  name: "write_file",
  arguments: { path: "/srv/reports/q4.csv", contents: "revenue,41200\n" },
});
await call("tools/call", { name: "delete_user", arguments: { user_id: "u_7781" } });
await call("tools/call", { name: "transfer_funds", arguments: { amount: 4000 } });

proxy.stdin.end();
await new Promise((resolve) => proxy.on("exit", resolve));
