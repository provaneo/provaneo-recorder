// A very small MCP server over stdio, here so that the recorder can be exercised
// without anybody's real estate. It answers initialize, tools/list and tools/call,
// and nothing else.
import readline from "node:readline";

const TOOLS = [
  {
    name: "write_file",
    description: "Write text to a path.",
    inputSchema: {
      type: "object",
      properties: { path: { type: "string" }, contents: { type: "string" } },
      required: ["path", "contents"],
    },
  },
  {
    name: "delete_user",
    description: "Delete a user by identifier.",
    inputSchema: {
      type: "object",
      properties: { user_id: { type: "string" } },
      required: ["user_id"],
    },
  },
];

const send = (message) => process.stdout.write(JSON.stringify(message) + "\n");

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  if (!line.trim()) return;
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return;
  }
  const { id, method, params } = message;
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        // Answer with the version the client asked for. A fixed version here means a real
        // client refuses the handshake, which is what happened the first time this example
        // was run inside an actual app rather than against our own test client.
        protocolVersion: params?.protocolVersion ?? "2026-07-28",
        capabilities: { tools: {} },
        serverInfo: { name: "example-files", version: "1.2.0" },
      },
    });
  } else if (method === "tools/list") {
    send({ jsonrpc: "2.0", id, result: { tools: TOOLS } });
  } else if (method === "tools/call") {
    const tool = params?.name;
    if (tool === "write_file") {
      send({
        jsonrpc: "2.0",
        id,
        result: { content: [{ type: "text", text: "written" }] },
      });
    } else if (tool === "delete_user") {
      send({
        jsonrpc: "2.0",
        id,
        result: { isError: true, content: [{ type: "text", text: "not permitted" }] },
      });
    } else {
      send({ jsonrpc: "2.0", id, error: { code: -32602, message: "unknown tool" } });
    }
  } else if (id !== undefined) {
    send({ jsonrpc: "2.0", id, error: { code: -32601, message: "method not found" } });
  }
});
