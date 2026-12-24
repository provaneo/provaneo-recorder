// An app that reaches its tools through a web address, written with the official MCP SDK.
//
// The only thing the recorder asks of it is the address: point the app at the recorder
// instead of at the tool server. Optionally it also names the person the work is for, in
// a header of its own, which is the one thing no MCP revision carries.
//
// SERVER      the address to connect to, which is the recorder's
// FOR         who the work is for, sent as X-Provaneo-Principal
// NAME        what this app calls itself in the handshake
//
// node app.mjs

import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';

const SERVER = process.env.SERVER ?? 'http://127.0.0.1:8930/mcp';
const FOR = process.env.FOR ?? '';
const NAME = process.env.NAME ?? 'note-taker';

const headers = FOR ? { 'X-Provaneo-Principal': FOR } : {};
const transport = new StreamableHTTPClientTransport(new URL(SERVER), {
  requestInit: { headers },
});

const client = new Client({ name: NAME, version: '0.2.0' });
await client.connect(transport);

const { tools } = await client.listTools();
console.log(`${NAME} sees ${tools.length} tool: ${tools.map((tool) => tool.name).join(', ')}`);

const answer = await client.callTool({
  name: 'write_note',
  arguments: {
    name: 'handover.txt',
    body: 'Pay invoice INV-4471 to Acme Ltd, approved by the finance lead.',
  },
});
console.log(`${NAME} called write_note: ${answer.content?.[0]?.text ?? '(no answer)'}`);

const refused = await client
  .callTool({ name: 'no_such_tool', arguments: {} })
  .catch((e) => ({ isError: true, content: [{ text: e.message }] }));
console.log(`${NAME} called a tool that does not exist: ${refused.content?.[0]?.text ?? ''}`);

await client.close();
