// Times the whole path, from pressing the switch to the receipt being written.
//
// It uses the same control plane and the same executor path the demo does, so what is
// measured is the product and not a benchmark of something adjacent to it. Every run
// switches the agent off and puts it back, so the measurement is of a real withdrawal and
// a real read-back each time.

import { spawn } from "node:child_process";
import { mkdtemp, writeFile, mkdir, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

const RUNS = Number(process.argv[2] ?? 20);
const here = path.dirname(new URL(import.meta.url).pathname);
const root = path.resolve(here, "../..");
const core = process.env.SWITCH_CORE ?? path.resolve(root, "../switch-core");
const recorder = process.env.RECORDER ?? path.join(root, "target/debug/provaneo-recorder");

const PORTS = { tool: 8951, gateway: 8950, admin: 8952, control: 8953 };
const AGENT = "spiffe://acme.example/ns/prod/agent/measured";
const TENANT = "ten_measure";
const TOKEN = "dev-control-plane-token";

const run = await mkdtemp(path.join(tmpdir(), "provaneo-measure-"));
await mkdir(path.join(run, "state"), { recursive: true });
await mkdir(path.join(run, "keys"), { recursive: true });
await writeFile(path.join(run, "keys/gateway-admin.token"), "a-measurement-token-of-32-characters-plus");
await writeFile(path.join(run, "keys/control-plane.token"), TOKEN);

const children = [];
const start = (command, args, options = {}) => {
  const child = spawn(command, args, { stdio: ["ignore", "ignore", "pipe"], ...options });
  children.push(child);
  return child;
};
process.on("exit", () => children.forEach((child) => child.kill()));

start("node", [path.join(here, "tool-server.mjs")], { env: { ...process.env, PORT: String(PORTS.tool) } });
await wait(400);

await exec(recorder, ["init", "--dir", run, "--estate", "payments", "--shape", "gateway",
  "--fail-mode", "open", "--when-full", "stop", "--tenant", TENANT, "--force"]);

start(recorder, ["gateway", "--config", "recorder.toml",
  "--listen", `127.0.0.1:${PORTS.gateway}`,
  "--upstream", `http://127.0.0.1:${PORTS.tool}`,
  "--caller-header", "X-Provaneo-Agent",
  "--switch-listen", `127.0.0.1:${PORTS.admin}`,
  "--switch-token-file", "keys/gateway-admin.token",
  "--switch-list", "state/revocations.json", "--quiet"], { cwd: run });
await wait(800);

const connectors = path.join(run, "state/connectors.json");
await writeFile(connectors, await exec(recorder, ["switch", "systems", "--json"]));
start("node", [path.join(core, "bin/dev-control-plane.mjs"), "--port", String(PORTS.control),
  "--state", path.join(run, "state"), "--tenant", TENANT, "--connectors", connectors]);
await wait(600);

await writeFile(
  path.join(run, "recorder.toml"),
  (await readFile(path.join(run, "recorder.toml"), "utf8")) +
    `
[switch]
control_plane = "http://127.0.0.1:${PORTS.control}"
token_file = "keys/control-plane.token"
trust_root = "state/trust-root.json"
executor_id = "exec-measure"

[switch.estate.mcp-gateway]
address = "http://127.0.0.1:${PORTS.admin}"
token_file = "keys/gateway-admin.token"
`
);

const control = `http://127.0.0.1:${PORTS.control}`;
const headers = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };
const samples = [];

for (let i = 0; i < RUNS; i += 1) {
  const mode = i % 2 === 0 ? "revoke" : "restore";
  const began = performance.now();

  const requested = await post(`${control}/v1/revocations`, {
    target: { agent_id: AGENT },
    reason: "measuring how long this takes",
    mode,
    // The estates this runner is configured for, which is what the command line sends
    // too. Without it the compiler plans every available estate, including ones this
    // machine holds no credential for, and the run reports partial.
    connected_estates: ["mcp-gateway"],
  });
  const planId = requested.plan.plan_id;
  const compiled = performance.now();

  await exec(recorder, ["switch", "run", "--config", "recorder.toml", "--plan", planId,
    "--confirm", AGENT], { cwd: run });
  const finished = performance.now();

  const read = await (await fetch(`${control}/v1/revocations/${planId}`, { headers })).json();
  if (read.state !== "completed") throw new Error(`run ${i} ended ${read.state}`);

  if (mode === "revoke") {
    samples.push({
      compile: compiled - began,
      perform: finished - compiled,
      total: finished - began,
    });
  }
}

const receipts = await readFile(path.join(run, "state/control-plane-receipts.jsonl"), "utf8");
const written = receipts.trim().split("\n").length;

report("compiling and signing the plan", samples.map((s) => s.compile));
report("carrying it out, read-back included", samples.map((s) => s.perform));
report("the whole thing", samples.map((s) => s.total));
console.log(`\n${samples.length} withdrawals and ${samples.length} restorations, ${written} receipts written.`);
console.log("Each figure includes starting the command line process, which a console or an API caller does not pay.");
process.exit(0);

function report(what, values) {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (q) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
  console.log(
    `${what.padEnd(36)} median ${ms(at(0.5))}  p95 ${ms(at(0.95))}  slowest ${ms(sorted.at(-1))}`
  );
}

function ms(value) { return `${value.toFixed(0)} ms`.padStart(7); }

async function post(url, body) {
  const answer = await fetch(url, { method: "POST", headers, body: JSON.stringify(body) });
  const text = await answer.text();
  if (!answer.ok) throw new Error(`${url}: ${answer.status} ${text}`);
  return JSON.parse(text);
}

function exec(command, args, options = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { stdio: ["ignore", "pipe", "pipe"], ...options });
    let out = "";
    let err = "";
    child.stdout.on("data", (chunk) => (out += chunk));
    child.stderr.on("data", (chunk) => (err += chunk));
    child.on("close", (code) =>
      code === 0 ? resolve(out) : reject(new Error(`${command} ${args.join(" ")}: ${err || code}`))
    );
  });
}

function wait(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
