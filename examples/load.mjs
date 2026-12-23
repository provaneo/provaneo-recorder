// Drives a steady stream of tool calls through the recorder's tap and reports what it
// cost. The point is not peak throughput: it is whether memory settles and stays settled
// while receipts are being written and shipped at the same time.
//
// Usage: node examples/load.mjs <recorder binary> <config> <calls per minute> <seconds>
import { spawn } from "node:child_process";
import readline from "node:readline";
import fs from "node:fs";

const [, , binary, config, ratePerMinute, seconds] = process.argv;
const rate = Number(ratePerMinute);
const duration = Number(seconds) * 1000;
const gap = 60000 / rate;

const args = ["tap", "--config", config, "--quiet", "--", "node", "examples/mcp-echo-server.mjs"];
const proxy = spawn(binary, args, { stdio: ["pipe", "pipe", "inherit"] });

const waiting = new Map();
readline.createInterface({ input: proxy.stdout }).on("line", (line) => {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return;
  }
  const settle = waiting.get(message.id);
  if (settle) {
    waiting.delete(message.id);
    settle();
  }
});

let next = 1;
const latencies = [];
// Only tool calls are timed. The session's own initialise and tools/list happen while the
// upstream server is still starting, so counting them would flatter nothing and mislead.
function call(method, params, timed = false) {
  return new Promise((resolve) => {
    const id = next++;
    const started = process.hrtime.bigint();
    waiting.set(id, () => {
      if (timed) latencies.push(Number(process.hrtime.bigint() - started) / 1e6);
      resolve();
    });
    proxy.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
}

// Resident memory of the recorder itself, sampled once a second. VmHWM is the high water
// mark the kernel kept, so a spike between samples cannot be missed.
const samples = [];
function sample() {
  try {
    const status = fs.readFileSync(`/proc/${proxy.pid}/status`, "utf8");
    const rss = /VmRSS:\s+(\d+) kB/.exec(status);
    const peak = /VmHWM:\s+(\d+) kB/.exec(status);
    if (rss) samples.push({ at: Date.now(), rss: Number(rss[1]), peak: Number(peak?.[1] ?? rss[1]) });
  } catch {
    // the process has gone
  }
}
const sampler = setInterval(sample, 1000);

await call("initialize", {
  protocolVersion: "2026-07-28",
  capabilities: {},
  clientInfo: { name: "load-agent", version: "1.0.0" },
});
await call("tools/list", {});

const started = Date.now();
let sent = 0;
while (Date.now() - started < duration) {
  const due = started + sent * gap;
  const wait = due - Date.now();
  if (wait > 0) await new Promise((r) => setTimeout(r, wait));
  await call(
    "tools/call",
    {
      name: "write_file",
      arguments: { path: `/tmp/load-${sent}.txt`, contents: "x".repeat(512) },
    },
    true,
  );
  sent++;
}
const elapsed = (Date.now() - started) / 1000;
clearInterval(sampler);
sample();

proxy.stdin.end();
await new Promise((resolve) => proxy.on("exit", resolve));

const sorted = [...latencies].sort((a, b) => a - b);
const at = (p) => sorted[Math.min(sorted.length - 1, Math.floor((sorted.length * p) / 100))];
const rssStart = samples.length ? samples[0].rss : 0;
const rssEnd = samples.length ? samples[samples.length - 1].rss : 0;
const rssPeak = samples.reduce((top, s) => Math.max(top, s.peak), 0);

console.log(`
calls          ${sent} in ${elapsed.toFixed(1)}s, ${(sent / elapsed * 60).toFixed(0)} a minute
round trip     median ${at(50).toFixed(2)} ms, p95 ${at(95).toFixed(2)} ms, p99 ${at(99).toFixed(2)} ms, slowest ${sorted[sorted.length - 1].toFixed(2)} ms
resident       ${(rssStart / 1024).toFixed(1)} MB at the start, ${(rssEnd / 1024).toFixed(1)} MB at the end, ${(rssPeak / 1024).toFixed(1)} MB at its highest
samples        ${samples.length} readings, one a second`);
