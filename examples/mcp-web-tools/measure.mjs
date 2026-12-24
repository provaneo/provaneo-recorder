// What the gateway costs on the web-address path: added round trip, and memory under load.
//
// Measured the same way the tap's figures and the handover figures were: real traffic at
// a set rate, the same traffic twice, once straight to the tool server and once through
// the recorder, and the difference between the two distributions is what the recorder
// added. A figure taken any other way is a figure about the machine.
//
// The list of tools is fetched through each target first, so that every recorded call
// carries a tool digest. Hashing the definition is work the recorder does per call and
// a measurement that skipped it would flatter us.
//
//   SERVER   port for the stand-in tool server        (default 8941)
//   GATEWAY  where the recorder is already listening  (default 127.0.0.1:8940)
//   COUNT    calls per phase                          (default 2000)
//   RATE     calls a second, 0 for as fast as it goes (default 200)
//   STREAM   "1" to measure streamed answers instead

import http from 'node:http';

const SERVER = Number(process.env.SERVER ?? 8941);
const GATEWAY = process.env.GATEWAY ?? '127.0.0.1:8940';
const COUNT = Number(process.env.COUNT ?? 2000);
const RATE = Number(process.env.RATE ?? 200);
const STREAM = process.env.STREAM === '1';
const SESSION = 'session-load';

const TOOL = {
  name: 'write_note',
  description: 'Write a note to the notes folder.',
  inputSchema: {
    type: 'object',
    properties: { name: { type: 'string' }, body: { type: 'string' } },
    required: ['name', 'body'],
  },
};

const call = JSON.stringify({
  jsonrpc: '2.0',
  id: 1,
  method: 'tools/call',
  params: { name: 'write_note', arguments: { name: 'load.txt', body: 'x'.repeat(256) } },
});
const list = JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'tools/list' });

const listed = JSON.stringify({ jsonrpc: '2.0', id: 2, result: { tools: [TOOL] } });
const answer = JSON.stringify({
  jsonrpc: '2.0',
  id: 1,
  result: { content: [{ type: 'text', text: 'wrote /tmp/load.txt' }] },
});

const server = http.createServer((req, res) => {
  const chunks = [];
  req.on('data', (chunk) => chunks.push(chunk));
  req.on('end', () => {
    if (req.url.startsWith('/.well-known/')) {
      res.writeHead(404).end();
      return;
    }
    const method = JSON.parse(Buffer.concat(chunks).toString() || '{}').method;
    if (method === 'tools/list') {
      res.writeHead(200, { 'content-type': 'application/json' }).end(listed);
      return;
    }
    if (STREAM) {
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.write('data: {"jsonrpc":"2.0","method":"notifications/progress","params":{"progress":1}}\n\n');
      res.end(`data: ${answer}\n\n`);
      return;
    }
    res.writeHead(200, { 'content-type': 'application/json' }).end(answer);
  });
});

const keepAlive = new http.Agent({ keepAlive: true, maxSockets: 64 });

function once(host, port, body) {
  return new Promise((resolve, reject) => {
    const started = process.hrtime.bigint();
    const req = http.request(
      {
        host,
        port,
        path: '/mcp',
        method: 'POST',
        agent: keepAlive,
        headers: {
          'content-type': 'application/json',
          accept: 'application/json, text/event-stream',
          'content-length': Buffer.byteLength(body),
          'mcp-protocol-version': '2025-11-25',
          'mcp-session-id': SESSION,
          'x-provaneo-principal': 'kapil',
        },
      },
      (res) => {
        res.resume();
        res.on('end', () => resolve(Number(process.hrtime.bigint() - started) / 1e6));
      }
    );
    req.on('error', reject);
    req.end(body);
  });
}

async function phase(name, host, port) {
  await once(host, port, list);
  const gap = RATE > 0 ? 1000 / RATE : 0;
  const samples = [];
  const started = Date.now();
  const pending = [];
  for (let n = 0; n < COUNT; n += 1) {
    pending.push(
      once(host, port, call).then(
        (ms) => samples.push(ms),
        () => samples.push(Number.NaN)
      )
    );
    if (gap) {
      const due = started + (n + 1) * gap;
      const wait = due - Date.now();
      if (wait > 0) await new Promise((r) => setTimeout(r, wait));
    }
  }
  await Promise.all(pending);
  const good = samples.filter((ms) => !Number.isNaN(ms)).sort((a, b) => a - b);
  const at = (q) => good[Math.min(good.length - 1, Math.floor(good.length * q))];
  return {
    name,
    calls: samples.length,
    failed: samples.length - good.length,
    seconds: (Date.now() - started) / 1000,
    p50: at(0.5),
    p95: at(0.95),
    p99: at(0.99),
    max: good[good.length - 1],
  };
}

function show(result) {
  console.log(
    `${result.name.padEnd(26)} ${String(result.calls).padStart(6)} calls  ` +
      `${result.seconds.toFixed(1)}s  p50 ${result.p50.toFixed(2)}ms  ` +
      `p95 ${result.p95.toFixed(2)}ms  p99 ${result.p99.toFixed(2)}ms  ` +
      `max ${result.max.toFixed(2)}ms${result.failed ? `  ${result.failed} failed` : ''}`
  );
}

server.listen(SERVER, '127.0.0.1', async () => {
  const [host, port] = GATEWAY.split(':');
  console.log(
    `${COUNT} calls a phase at ${RATE || 'full'} a second, ${STREAM ? 'streamed' : 'blocking'}`
  );
  const direct = await phase('straight to the server', '127.0.0.1', SERVER);
  const through = await phase('through the recorder', host, Number(port));
  show(direct);
  show(through);
  console.log(
    `added p50 ${(through.p50 - direct.p50).toFixed(2)}ms, ` +
      `p95 ${(through.p95 - direct.p95).toFixed(2)}ms, ` +
      `p99 ${(through.p99 - direct.p99).toFixed(2)}ms`
  );
  server.close();
  process.exit(0);
});
