#!/usr/bin/env bash
# Three agents hand work to each other, with a recorder in front of two of them.
#
#   planner  ->  recorder A (8081)  ->  invoice-agent (41242)
#                                          |
#                                          v
#                invoice-agent  ->  recorder B (8082)  ->  ledger-agent (41243)
#
# Two recorders because one gateway stands in front of one agent, and because that is how
# this is deployed: each team runs the recorder in front of its own agents, and the
# receipts of one delegation end up in more than one place. Joining them is a separate
# job, which is why it is a separate program.
#
# Nothing in the agents knows the recorder is there. They are written with the official
# @a2a-js/sdk, they speak A2A 1.0 over JSON-RPC, and the only arrangement is that the
# address they publish is the recorder's.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
recorder="${RECORDER:-$here/../../target/debug/provaneo-recorder}"
work="${WORK:-$(mktemp -d)}"
stream="${STREAM:-0}"

[ -x "$recorder" ] || { echo "build the recorder first: cargo build" >&2; exit 2; }
[ -d "$here/node_modules" ] || { echo "install the agents first: npm install" >&2; exit 2; }

pids=()
cleanup() {
  for pid in "${pids[@]:-}"; do kill "$pid" 2>/dev/null || true; done
  wait 2>/dev/null || true
}
trap cleanup EXIT

wait_for() {
  for _ in $(seq 1 100); do
    curl -fsS "$1" >/dev/null 2>&1 && return 0
    sleep 0.1
  done
  echo "nothing answered at $1" >&2
  return 1
}

echo "== setting up two recorders in $work"
for side in a b; do
  mkdir -p "$work/$side"
  "$recorder" init --dir "$work/$side" --shape gateway --fail-mode open \
    --when-full keep-oldest --for kapil --estate "partner-agents" \
    --tenant "ten_${side}" >/dev/null 2>&1
done

echo "== starting the agents"
NAME=ledger-agent PORT=41243 PUBLIC_URL=http://127.0.0.1:8082/ \
  node "$here/agent.mjs" >"$work/ledger.log" 2>&1 &
pids+=($!)
NAME=invoice-agent PORT=41242 PUBLIC_URL=http://127.0.0.1:8081/ \
  DOWNSTREAM=http://127.0.0.1:8082 STREAM="$stream" \
  node "$here/agent.mjs" >"$work/invoice.log" 2>&1 &
pids+=($!)

# The agents first, so that each recorder can read the card of the agent it stands in
# front of before any traffic arrives. A recorder started first keeps asking every couple
# of seconds and catches up, but then the first receipt would not name the called agent,
# and this check is about what a complete record looks like.
wait_for http://127.0.0.1:41242/.well-known/agent-card.json
wait_for http://127.0.0.1:41243/.well-known/agent-card.json

echo "== starting the recorders"
"$recorder" gateway --config "$work/a/recorder.toml" --listen 127.0.0.1:8081 \
  --upstream http://127.0.0.1:41242 --principal-header X-Provaneo-Principal \
  --caller-header X-Provaneo-Agent --card-refresh-secs 0 >"$work/gateway-a.log" 2>&1 &
pids+=($!)
"$recorder" gateway --config "$work/b/recorder.toml" --listen 127.0.0.1:8082 \
  --upstream http://127.0.0.1:41243 --principal-header X-Provaneo-Principal \
  --caller-header X-Provaneo-Agent --caller-name invoice-agent \
  --card-refresh-secs 0 >"$work/gateway-b.log" 2>&1 &
pids+=($!)

wait_for http://127.0.0.1:8081/.well-known/agent-card.json
wait_for http://127.0.0.1:8082/.well-known/agent-card.json

echo "== the planner asks for the work to be done"
TARGET=http://127.0.0.1:8081 FOR="${FOR:-kapil}" AS=planner STREAM="$stream" \
  node "$here/planner.mjs"

sleep 0.5
echo
echo "== what each recorder wrote"
for side in a b; do
  echo "-- recorder $side"
  if [ -s "$work/$side/receipts.jsonl" ]; then
    python3 - "$work/$side/receipts.jsonl" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    r = json.loads(line)
    a, i = r.get("action", {}), r.get("invocation", {})
    hops = " -> ".join(h["actor"] for h in i.get("chain", []))
    print(f'   {r["sequence"]:>2} {a.get("tool","?"):<22} {hops or "(the recorder itself)"}')
    if i.get("task_id"):
        print(f'      task {i["task_id"]}  context {i.get("session_id","-")}'
              f'  references {",".join(i.get("reference_task_ids", [])) or "-"}')
    print(f'      {r.get("outcome",{}).get("status")}  '
          f'principal {json.dumps(r.get("principal",{}))}')
PY
  else
    echo "   nothing"
  fi
  "$recorder" verify --config "$work/$side/recorder.toml" || true
done

echo
echo "work kept in $work"
