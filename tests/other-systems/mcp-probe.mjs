// One short MCP session against any tool server, run through the recorder, with no
// dependency of its own: initialise, list the tools, call one, then leave.
// Usage:
//   node examples/mcp-probe.mjs --binary <recorder> --config <recorder.toml> \
//        --tool <name> --args '<json>' [--protocol <version>] -- <server command...>
import { spawn } from "node:child_process";
import readline from "node:readline";

const argv = process.argv.slice(2);
const split = argv.indexOf("--");
if (split === -1) {
  console.error("usage: mcp-probe.mjs --binary B --config C --tool T --args J -- <server command>");
  process.exit(2);
}
const flags = {};
for (let i = 0; i < split; i += 2) flags[argv[i].replace(/^--/, "")] = argv[i + 1];
const server = argv.slice(split + 1);
if (!flags.binary || !flags.config || server.length === 0) {
  console.error("mcp-probe.mjs: --binary, --config and a server command are all required");
  process.exit(2);
}

const proxy = spawn(flags.binary, ["tap", "--config", flags.config, "--quiet", "--", ...server], {
  stdio: ["pipe", "pipe", "inherit"],
});
proxy.on("error", (error) => {
  console.error(`mcp-probe.mjs: could not start the recorder: ${error.message}`);
  process.exit(1);
});

const waiting = new Map();
readline.createInterface({ input: proxy.stdout }).on("line", (line) => {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return; // not protocol traffic
  }
  const settle = waiting.get(message.id);
  if (settle) {
    waiting.delete(message.id);
    settle(message);
  }
});

let next = 1;
const call = (method, params) =>
  new Promise((resolve, reject) => {
    const id = next++;
    const timer = setTimeout(() => reject(new Error(`${method} did not answer within 60s`)), 60_000);
    waiting.set(id, (message) => {
      clearTimeout(timer);
      resolve(message);
    });
    proxy.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
const notify = (method, params) =>
  proxy.stdin.write(JSON.stringify({ jsonrpc: "2.0", method, params }) + "\n");

const fail = (why) => {
  console.error(`mcp-probe.mjs: ${why}`);
  proxy.kill();
  process.exit(1);
};

try {
  const hello = await call("initialize", {
    protocolVersion: flags.protocol ?? "2025-06-18",
    capabilities: {},
    clientInfo: { name: "provaneo-compat-probe", version: "1.0.0" },
  });
  if (hello.error) fail(`the server refused the handshake: ${JSON.stringify(hello.error)}`);
  console.log(`  server:   ${hello.result?.serverInfo?.name} ${hello.result?.serverInfo?.version ?? ""}`.trimEnd());
  console.log(`  protocol: ${hello.result?.protocolVersion}`);
  notify("notifications/initialized", {});

  const listed = await call("tools/list", {});
  if (listed.error) fail(`tools/list failed: ${JSON.stringify(listed.error)}`);
  const tools = listed.result?.tools ?? [];
  console.log(`  tools:    ${tools.length} (${tools.slice(0, 4).map((t) => t.name).join(", ")}${tools.length > 4 ? ", ..." : ""})`);
  if (flags.tool && !tools.some((t) => t.name === flags.tool)) {
    fail(`the server does not offer ${flags.tool}, so this probe is out of date`);
  }

  if (flags.tool) {
    const answer = await call("tools/call", {
      name: flags.tool,
      arguments: JSON.parse(flags.args ?? "{}"),
    });
    if (answer.error) fail(`${flags.tool} failed: ${JSON.stringify(answer.error)}`);
    if (answer.result?.isError) fail(`${flags.tool} reported its own failure: ${JSON.stringify(answer.result.content)}`);
    console.log(`  called:   ${flags.tool}, the server answered`);
  }
} catch (error) {
  fail(error.message);
}

proxy.stdin.end();
const code = await new Promise((resolve) => proxy.on("exit", resolve));
if (code !== 0) fail(`the recorder exited ${code}`);
