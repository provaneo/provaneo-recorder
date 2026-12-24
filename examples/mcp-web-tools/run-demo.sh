#!/usr/bin/env bash
# An app reaches its tools through a web address, with a recorder in front of them.
#
#   app  ->  recorder (8930)  ->  notes tool server (8931)
#
# Nothing in the app or the server knows the recorder is there. Both are written with the
# official @modelcontextprotocol/sdk, they speak MCP over Streamable HTTP, and the only
# arrangement is that the address the app connects to is the recorder's.
#
#   STREAM=1   the server answers each call with a stream of events
#   SESSIONS=0 the server runs without sessions, as revision 2026-07-28 does
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
recorder="${RECORDER:-$here/../../target/debug/provaneo-recorder}"
work="${WORK:-$(mktemp -d)}"

[ -x "$recorder" ] || { echo "build the recorder first: cargo build" >&2; exit 2; }
[ -d "$here/node_modules" ] || { echo "install the example first: npm install" >&2; exit 2; }

pids=()
cleanup() {
  for pid in "${pids[@]:-}"; do kill "$pid" 2>/dev/null || true; done
  wait 2>/dev/null || true
}
trap cleanup EXIT

wait_for() {
  for _ in $(seq 1 100); do
    (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null && { exec 3>&-; return 0; }
    sleep 0.1
  done
  echo "nothing is listening on $1" >&2
  return 1
}

echo "== setting up the recorder in $work"
"$recorder" init --dir "$work" --shape gateway --fail-mode open --when-full keep-oldest \
  --for kapil --estate "notes" --tenant ten_notes >/dev/null 2>&1

echo "== starting the tool server"
PORT=8931 STREAM="${STREAM:-0}" SESSIONS="${SESSIONS:-1}" \
  node "$here/tool-server.mjs" >"$work/tool-server.log" 2>&1 &
pids+=($!)
wait_for 8931

echo "== starting the recorder in front of it"
"$recorder" gateway --config "$work/recorder.toml" --listen 127.0.0.1:8930 \
  --upstream http://127.0.0.1:8931 --principal-header X-Provaneo-Principal \
  --card-refresh-secs 0 >"$work/gateway.log" 2>&1 &
pids+=($!)
wait_for 8930

echo "== the app does its work"
SERVER=http://127.0.0.1:8930/mcp FOR="${FOR:-kapil}" node "$here/app.mjs"

sleep 0.5
echo
echo "== what the recorder wrote"
if [ -s "$work/receipts.jsonl" ]; then
  python3 - "$work/receipts.jsonl" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    r = json.loads(line)
    a, i = r.get("action", {}), r.get("invocation", {})
    print(f'   {r["sequence"]:>2} {a.get("tool","?"):<16} {a.get("protocol","?")}'
          f'  {a.get("resource",{}).get("server","?")}')
    print(f'      {r.get("outcome",{}).get("status")}  by {a.get("argument_names", [])}'
          f'  digest {a.get("tool_digest","(none)")}')
    print(f'      agent {r.get("agent",{}).get("id","?")}'
          f'  principal {json.dumps(r.get("principal",{}))}')
PY
else
  echo "   nothing"
fi
"$recorder" verify --config "$work/recorder.toml" || true

echo
echo "== what the recorder said while it ran"
grep -v "^$" "$work/gateway.log" | tail -5

echo
echo "work kept in $work"
