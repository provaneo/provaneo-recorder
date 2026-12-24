// What the gateway costs: added round trip, and memory while it is under load.
//
// It measures the same way the tap's figures were measured. Real traffic at a set rate,
// the same traffic twice, once straight to the agent and once through the recorder, and
// the difference between the two distributions is what the recorder added. A figure
// taken any other way is a figure about the machine, not about the recorder.
//
//   AGENT    port for the stand-in agent             (default 41251)
//   GATEWAY  where the recorder is already listening (default 127.0.0.1:8091)
//   COUNT    calls per phase                         (default 2000)
//   RATE     calls a second, 0 for as fast as it goes (default 200)
//   STREAM   "1" to measure streamed answers instead

import http from 'node:http';

const AGENT = Number(process.env.AGENT ?? 41251);
const GATEWAY = process.env.GATEWAY ?? '127.0.0.1:8091';
const COUNT = Number(process.env.COUNT ?? 2000);
const RATE = Number(process.env.RATE ?? 200);
const STREAM = process.env.STREAM === '1';

const method = STREAM ? 'SendStreamingMessage' : 'SendMessage';
const body = JSON.stringify({
  jsonrpc: '2.0',
  id: 1,
  method,
  params: {
    message: {
      messageId: 'm',
      contextId: 'ctx-load',
      role: 'ROLE_AGENT',
      parts: [{ text: 'x'.repeat(256) }, { data: { amount: 18400 } }],
      referenceTaskIds: ['task-earlier'],
      metadata: { skillId: 'invoice.pay' },
    },
  },
});

const answer = JSON.stringify({
  jsonrpc: '2.0',
  id: 1,
  result: { task: { id: 'task-load', contextId: 'ctx-load', status: { state: 'TASK_STATE_COMPLETED' } } },
});

const agent = http.createServer((req, res) => {
  let seen = 0;
  req.on('data', (chunk) => (seen += chunk.length));
  req.on('end', () => {
    if (req.url.startsWith('/.well-known/')) {
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify({ name: 'load-agent', version: '1.0.0' }));
      return;
    }
    if (STREAM) {
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.write(`data: {"task":{"id":"task-load","contextId":"ctx-load","status":{"state":"TASK_STATE_SUBMITTED"}}}\n\n`);
      res.end(`data: {"statusUpdate":{"taskId":"task-load","status":{"state":"TASK_STATE_COMPLETED"}}}\n\n`);
      return;
    }
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(answer);
  });
});

const keepAlive = new http.Agent({ keepAlive: true, maxSockets: 64 });

function once(host, port) {
  return new Promise((resolve, reject) => {
    const started = process.hrtime.bigint();
    const req = http.request(
      {
        host,
        port,
        path: '/',
        method: 'POST',
        agent: keepAlive,
        headers: {
          'content-type': 'application/json',
          'content-length': Buffer.byteLength(body),
          'a2a-version': '1.0',
          'x-provaneo-principal': 'kapil',
          'x-provaneo-agent': 'load-planner',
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
    const gap = RATE > 0 ? 1000 / RATE : 0;
  const samples = [];
  const started = Date.now();
  const pending = [];
  for (let n = 0; n < COUNT; n += 1) {
    pending.push(
      once(host, port).then(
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
    `${result.name.padEnd(22)} ${String(result.calls).padStart(6)} calls  ` +
      `${result.seconds.toFixed(1)}s  p50 ${result.p50.toFixed(2)}ms  ` +
      `p95 ${result.p95.toFixed(2)}ms  p99 ${result.p99.toFixed(2)}ms  ` +
      `max ${result.max.toFixed(2)}ms${result.failed ? `  ${result.failed} failed` : ''}`
  );
}

agent.listen(AGENT, '127.0.0.1', async () => {
  const [host, port] = GATEWAY.split(':');
  console.log(
    `${COUNT} calls a phase at ${RATE || 'full'} a second, ${STREAM ? 'streamed' : 'blocking'}`
  );
  const direct = await phase('straight to the agent', '127.0.0.1', AGENT);
  const through = await phase('through the recorder', host, Number(port));
  show(direct);
  show(through);
  console.log(
    `added p50 ${(through.p50 - direct.p50).toFixed(2)}ms, ` +
      `p95 ${(through.p95 - direct.p95).toFixed(2)}ms, ` +
      `p99 ${(through.p99 - direct.p99).toFixed(2)}ms`
  );
  agent.close();
  process.exit(0);
});
