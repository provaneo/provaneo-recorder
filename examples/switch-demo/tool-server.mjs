// A tool server over a web address, small enough to read in a minute. It exists so the
// switch can be shown working without anybody's real estate: it answers initialize,
// tools/list and tools/call, and nothing else.

import { createServer } from "node:http";

const PORT = Number(process.env.PORT ?? 8941);
const PROTOCOL = "2026-07-28";

const TOOLS = [
  {
    name: "payments.refunds.create",
    description: "Refund a payment.",
    inputSchema: {
      type: "object",
      properties: { payment_id: { type: "string" }, amount: { type: "number" } },
      required: ["payment_id", "amount"],
    },
  },
];

createServer(async (request, response) => {
  let text = "";
  for await (const chunk of request) text += chunk;
  const message = text ? JSON.parse(text) : {};
  const reply = (result) =>
    answer(response, { jsonrpc: "2.0", id: message.id ?? null, result });

  switch (message.method) {
    case "initialize":
      return reply({
        protocolVersion: PROTOCOL,
        serverInfo: { name: "payments", version: "1.4.0" },
        capabilities: { tools: {} },
      });
    case "tools/list":
      return reply({ tools: TOOLS });
    case "tools/call":
      process.stderr.write(
        `tool server: ${message.params?.name} called with ${JSON.stringify(message.params?.arguments ?? {})}\n`
      );
      return reply({
        content: [{ type: "text", text: `refunded ${message.params?.arguments?.payment_id}` }],
      });
    default:
      return reply({});
  }
}).listen(PORT, "127.0.0.1", () =>
  process.stderr.write(`tool server on http://127.0.0.1:${PORT}\n`)
);

function answer(response, body) {
  const text = JSON.stringify(body);
  response.writeHead(200, { "content-type": "application/json" });
  response.end(text);
}
