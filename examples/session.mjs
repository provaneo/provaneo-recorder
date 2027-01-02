// An MCP client that runs one short session through the recorder: initialise, list the
// tools, then three calls, one of which the tool refuses and one of which does not exist.
// Usage: node <path to>/session.mjs <recorder binary> <config> [--dry-run]
//
// This is what a reader with no agent of their own runs to see receipts: the echo server
// beside it is a server and answers nobody until a client speaks to it.
import { spawn } from "node:child_process";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

const [, , binary, config, ...rest] = process.argv;

// Resolved against THIS file, not the working directory. Installed from the package these
// two files sit wherever `npm root -g` points, and the reader runs from their own folder,
// so a relative "examples/mcp-echo-server.mjs" found nothing and node exited with
// MODULE_NOT_FOUND from inside the recorder's child.
const server = fileURLToPath(new URL("./mcp-echo-server.mjs", import.meta.url));

const args = ["tap", "--config", config, ...rest, "--", "node", server];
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
