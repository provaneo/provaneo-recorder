// Drives a steady stream of tool calls at a tool server and reports what recording them
// cost. The same traffic runs twice, once straight to the server and once through the
// recorder's tap, and the difference between the two is what recording added. A figure
// taken any other way is a figure about the machine.
//
// The other half of the point is whether memory settles and stays settled while receipts
// are being written and shipped at the same time, so the recorder's own resident memory
// is sampled through its leg.
//
// Usage: node examples/load.mjs <recorder binary> <config> <calls per minute> <seconds>
import { spawn } from "node:child_process";
import readline from "node:readline";
import fs from "node:fs";

const [, , binary, config, ratePerMinute, seconds] = process.argv;
const rate = Number(ratePerMinute);
const duration = Number(seconds) * 1000;
const gap = 60000 / rate;

const server = ["node", "examples/mcp-echo-server.mjs"];
const throughRecorder = [binary, "tap", "--config", config, "--quiet", "--", ...server];

// One leg: spawn the command, drive the traffic, time the tool calls. `watchMemory` is
// true only for the recorder's own leg, where the process being sampled is the recorder.
async function leg(command, watchMemory) {
  const child = spawn(command[0], command.slice(1), { stdio: ["pipe", "pipe", "inherit"] });

  const waiting = new Map();
  readline.createInterface({ input: child.stdout }).on("line", (line) => {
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
  // Only tool calls are timed. The session's own initialise and tools/list happen while
  // the upstream server is still starting, so counting them would mislead.
  const call = (method, params, timed = false) =>
    new Promise((resolve) => {
      const id = next++;
      const started = process.hrtime.bigint();
      waiting.set(id, () => {
        if (timed) latencies.push(Number(process.hrtime.bigint() - started) / 1e6);
        resolve();
      });
      child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    });

  // Resident memory, sampled once a second. VmHWM is the high water mark the kernel kept,
  // so a spike between samples cannot be missed.
  const samples = [];
  const sample = () => {
    try {
      const status = fs.readFileSync(`/proc/${child.pid}/status`, "utf8");
      const rss = /VmRSS:\s+(\d+) kB/.exec(status);
      const peak = /VmHWM:\s+(\d+) kB/.exec(status);
      if (rss) {
        samples.push({ rss: Number(rss[1]), peak: Number(peak?.[1] ?? rss[1]) });
      }
    } catch {
      // the process has gone
    }
  };
  const sampler = watchMemory ? setInterval(sample, 1000) : null;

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
  if (sampler) {
    clearInterval(sampler);
    sample();
  }

  child.stdin.end();
  await new Promise((resolve) => child.on("exit", resolve));

  return { latencies, samples, sent, elapsed };
}

// Sorted once per leg: a flood produces tens of thousands of readings, and both
// re-sorting per percentile and spreading them into Math.max cost more than they give.
function stats(latencies) {
  const sorted = [...latencies].sort((a, b) => a - b);
  const at = (p) => sorted[Math.min(sorted.length - 1, Math.floor((sorted.length * p) / 100))];
  return { p50: at(50), p95: at(95), p99: at(99), slowest: sorted[sorted.length - 1] };
}
const line = (label, s) =>
  `${label.padEnd(14)} median ${s.p50.toFixed(2)} ms, p95 ${s.p95.toFixed(2)} ms, ` +
  `p99 ${s.p99.toFixed(2)} ms, slowest ${s.slowest.toFixed(2)} ms`;

// Straight first, so the recorder's leg is the one that runs against a warm machine
// rather than the one that pays for warming it.
const straight = await leg(server, false);
const recorded = await leg(throughRecorder, true);

const straightStats = stats(straight.latencies);
const recordedStats = stats(recorded.latencies);
const rss = recorded.samples;
const start = rss.length ? rss[0].rss : 0;
const end = rss.length ? rss[rss.length - 1].rss : 0;
const peak = rss.reduce((top, s) => Math.max(top, s.peak), 0);

console.log(`
calls          ${recorded.sent} in ${recorded.elapsed.toFixed(1)}s, ` +
  `${((recorded.sent / recorded.elapsed) * 60).toFixed(0)} a minute
${line("straight", straightStats)}
${line("recorded", recordedStats)}
added          median ${(recordedStats.p50 - straightStats.p50).toFixed(2)} ms, ` +
  `p95 ${(recordedStats.p95 - straightStats.p95).toFixed(2)} ms, ` +
  `p99 ${(recordedStats.p99 - straightStats.p99).toFixed(2)} ms
resident       ${(start / 1024).toFixed(1)} MB at the start, ${(end / 1024).toFixed(1)} MB at the end, ` +
  `${(peak / 1024).toFixed(1)} MB at its highest
samples        ${rss.length} readings, one a second`);
