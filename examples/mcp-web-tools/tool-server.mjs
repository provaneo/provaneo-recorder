// A tool server reached through a web address, written with the official MCP SDK.
//
// This is the thing an app connects to when its tools do not run as a child process:
// one HTTP endpoint, JSON-RPC in the body, and an answer that is either one object or a
// stream of events. The recorder stands in front of it and the server never knows.
//
// PORT        where to listen
// STREAM      1 to answer each call with a stream of events instead of one object
// SESSIONS    0 to run without sessions, as revision 2026-07-28 does
//
// npm install, then: PORT=8931 node tool-server.mjs

import express from 'express';
import { randomUUID } from 'node:crypto';
import { mkdtemp, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { StreamableHTTPServerTransport } from '@modelcontextprotocol/sdk/server/streamableHttp.js';
import {
  CallToolRequestSchema,
  ListToolsRequestSchema,
} from '@modelcontextprotocol/sdk/types.js';

const PORT = Number(process.env.PORT ?? 8931);
const STREAM = process.env.STREAM === '1';
const SESSIONS = process.env.SESSIONS !== '0';

const notes = await mkdtemp(join(tmpdir(), 'provaneo-notes-'));

const TOOLS = [
  {
    name: 'write_note',
    description: 'Write a note to the notes folder.',
    inputSchema: {
      type: 'object',
      properties: {
        name: { type: 'string', description: 'The file name.' },
        body: { type: 'string', description: 'What the note says.' },
      },
      required: ['name', 'body'],
    },
  },
];

function server() {
  const server = new Server(
    { name: 'notes', version: '1.4.0' },
    { capabilities: { tools: {} } },
  );

  server.setRequestHandler(ListToolsRequestSchema, async () => ({ tools: TOOLS }));

  server.setRequestHandler(CallToolRequestSchema, async (request) => {
    const { name, arguments: args } = request.params;
    if (name !== 'write_note') {
      return { isError: true, content: [{ type: 'text', text: `no tool named ${name}` }] };
    }
    const path = join(notes, String(args?.name ?? 'note.txt'));
    await writeFile(path, String(args?.body ?? ''), 'utf8');
    return { content: [{ type: 'text', text: `wrote ${path}` }] };
  });

  return server;
}

// One transport per session, which is how the revisions that have sessions work. The
// current revision has none, and then one stateless transport answers every request.
const open = new Map();

const app = express();
app.use(express.json({ limit: '4mb' }));

app.post('/mcp', async (request, response) => {
  const session = request.get('mcp-session-id');
  let transport = session ? open.get(session) : undefined;

  if (!transport) {
    transport = new StreamableHTTPServerTransport({
      sessionIdGenerator: SESSIONS ? () => randomUUID() : undefined,
      enableJsonResponse: !STREAM,
      onsessioninitialized: (id) => open.set(id, transport),
    });
    transport.onclose = () => {
      if (transport.sessionId) open.delete(transport.sessionId);
    };
    await server().connect(transport);
  }

  await transport.handleRequest(request, response, request.body);
});

app.delete('/mcp', async (request, response) => {
  const transport = open.get(request.get('mcp-session-id'));
  if (!transport) return response.status(404).end();
  await transport.handleRequest(request, response);
});

app.listen(PORT, '127.0.0.1', () => {
  const how = [STREAM ? 'streamed answers' : 'one answer per call', SESSIONS ? 'with sessions' : 'without sessions'];
  console.log(`notes 1.4.0 on http://127.0.0.1:${PORT}/mcp, ${how.join(', ')}, writing to ${notes}`);
});
