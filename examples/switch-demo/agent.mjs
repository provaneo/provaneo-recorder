// An agent that reaches its tools through the recorder, and says who it is.
//
// SERVER   where to send the call, which is the recorder's address
// AGENT    what this agent calls itself, in the header the gateway reads
//
// It prints what came back and exits non-zero when the call was refused, so a script can
// tell the two apart.

const SERVER = process.env.SERVER ?? "http://127.0.0.1:8940/";
const AGENT = process.env.AGENT ?? "spiffe://acme.example/ns/prod/agent/refund-bot";

const answer = await fetch(SERVER, {
  method: "POST",
  headers: {
    "content-type": "application/json",
    "mcp-protocol-version": "2026-07-28",
    "x-provaneo-agent": AGENT,
    "x-provaneo-principal": "00u1a9ztv2QkLmN0h7",
  },
  body: JSON.stringify({
    jsonrpc: "2.0",
    id: 1,
    method: "tools/call",
    params: {
      name: "payments.refunds.create",
      arguments: { payment_id: "pay_4471", amount: 240 },
    },
  }),
});

const body = await answer.text();
if (answer.ok) {
  console.log(`the call went through: ${body}`);
  process.exit(0);
}
console.log(`the call was refused with ${answer.status}: ${body}`);
process.exit(3);
