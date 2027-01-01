#!/usr/bin/env bash
# Switching one agent off, end to end, on one machine.
#
# A tool server, a recorder standing in front of it, a control plane that compiles and
# signs plans, and an agent that calls a tool. The agent calls once and is answered, the
# switch is thrown, and the agent calls again and is refused at the gateway. What comes
# out is a receipt for the revocation and a receipt for the refused call.
#
# Everything runs on 127.0.0.1 and nothing leaves the machine.
#
#   ./run-demo.sh
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
core="${SWITCH_CORE:-$root/../switch-core}"
run="$here/run"
recorder="${RECORDER:-$root/target/debug/provaneo-recorder}"

TOOL_PORT=8941
GATEWAY_PORT=8940
ADMIN_PORT=8942
CONTROL_PORT=8943
AGENT="spiffe://acme.example/ns/prod/agent/refund-bot"
TENANT="ten_dev"

rm -rf "$run"
mkdir -p "$run/state"

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
pids=()
cleanup() { for pid in "${pids[@]:-}"; do kill "$pid" 2>/dev/null || true; done; }
trap cleanup EXIT

# The gateway's own admin token. Generated here, read from a file by both sides, and
# never passed as an argument, because an argument is in the process list.
mkdir -p "$run/keys"
head -c 32 /dev/urandom | base64 | tr -d '\n=/+' > "$run/keys/gateway-admin.token"
printf 'dev-control-plane-token' > "$run/keys/control-plane.token"

say "1. The tool server"
node "$here/tool-server.mjs" & pids+=($!)
sleep 0.4

say "2. The recorder, standing in the path, with its switch interface on a port of its own"
"$recorder" init --dir "$run" --estate payments --shape gateway --fail-mode open \
  --when-full stop --tenant "$TENANT" --force >/dev/null
cd "$run"
"$recorder" gateway --config recorder.toml \
  --listen "127.0.0.1:$GATEWAY_PORT" \
  --upstream "http://127.0.0.1:$TOOL_PORT" \
  --caller-header X-Provaneo-Agent \
  --principal-header X-Provaneo-Principal \
  --switch-listen "127.0.0.1:$ADMIN_PORT" \
  --switch-token-file "keys/gateway-admin.token" \
  --switch-list "state/revocations.json" \
  --quiet & pids+=($!)
sleep 0.8

say "3. The control plane, which compiles and signs plans and holds no estate credential"
"$recorder" switch systems --json > "state/connectors.json"
node "$core/bin/dev-control-plane.mjs" --port "$CONTROL_PORT" --state "$run/state" \
  --tenant "$TENANT" --connectors "$run/state/connectors.json" & pids+=($!)

sleep 0.6

# The [switch] section: where plans come from, what their signature is checked against,
# and one entry per connected system with the credential that system needs. Those
# credentials are on this machine and nowhere else.
cat >> recorder.toml <<TOML

[switch]
control_plane = "http://127.0.0.1:$CONTROL_PORT"
token_file = "keys/control-plane.token"
trust_root = "state/trust-root.json"
executor_id = "exec-demo"

[switch.estate.mcp-gateway]
address = "http://127.0.0.1:$ADMIN_PORT"
token_file = "keys/gateway-admin.token"
TOML

say "4. The agent calls a tool, and is answered"
SERVER="http://127.0.0.1:$GATEWAY_PORT/" AGENT="$AGENT" node "$here/agent.mjs"

say "5. What switching it off would do. Nothing is run here."
"$recorder" switch off --target "$AGENT" \
  --reason "credential suspected leaked in ticket 884213" | tee preview.txt
plan="$(grep -o 'rvp_[0-9A-HJKMNP-TV-Z]\{26\}' preview.txt | head -1)"

# The guardrail, shown rather than described: the name has to match, and a run that does
# not have it changes nothing.
say "6. The same command with the name typed wrongly. Nothing runs."
if "$recorder" switch run --plan "$plan" --confirm "refund-bot"; then
  echo "FAILED: a run was accepted with the wrong name typed back" >&2
  exit 1
fi

say "7. Carrying it out, with the target typed back"
"$recorder" switch run --plan "$plan" --confirm "$AGENT"

say "8. The agent calls again"
if SERVER="http://127.0.0.1:$GATEWAY_PORT/" AGENT="$AGENT" node "$here/agent.mjs"; then
  echo "FAILED: the call went through after the agent was switched off" >&2
  exit 1
fi

say "9. Another agent is untouched"
SERVER="http://127.0.0.1:$GATEWAY_PORT/" AGENT="spiffe://acme.example/ns/prod/agent/reporting" \
  node "$here/agent.mjs"

say "10. The receipt for the revocation itself"
# The key buys a session and the session is what the route takes, the same as the hosted
# service. The executor does this for itself; this is a reader asking the same way.
session=$(curl -s -X POST -H "authorization: Bearer dev-control-plane-token" \
  "http://127.0.0.1:$CONTROL_PORT/v1/session" |
  sed -n 's/.*"session_token": "\([^"]*\)".*/\1/p')
curl -s -H "authorization: Bearer $session" \
  "http://127.0.0.1:$CONTROL_PORT/v1/receipts" | tee receipts.json | head -120

say "11. And the receipts the recorder wrote, the refused call among them"
"$recorder" read --config recorder.toml || true

say "12. And the published checker reads the revocation receipt with no change"
checker="${CHECKER:-$root/../provaneo-receipt/target/debug/provaneo}"
if [ -x "$checker" ]; then
  head -1 "state/control-plane-receipts.jsonl" > state/revocation-receipt.json
  "$checker" verify --trust-root state/trust-root.json state/revocation-receipt.json
else
  echo "the checker was not built, so this step was skipped: $checker" >&2
fi

# A RUNNER THAT WAITS, which is the half of the off switch a customer could not have.
# Everything above needed somebody at this machine typing a plan's identifier at the
# moment of an incident. Here the console's part is done with curl, the way a browser
# would do it, and nothing is typed on this side.
say "13. A second agent, switched off by a runner that was already waiting"
OTHER="spiffe://acme.example/ns/prod/agent/invoice-bot"
SERVER="http://127.0.0.1:$GATEWAY_PORT/" AGENT="$OTHER" node "$here/agent.mjs"
"$recorder" switch off --target "$OTHER" \
  --reason "second credential suspected leaked" | tee preview-2.txt
other_plan="$(grep -o 'rvp_[0-9A-HJKMNP-TV-Z]\{26\}' preview-2.txt | head -1)"

say "13a. The console promotes it. The person types the name THERE, not here."
session=$(curl -s -X POST -H "authorization: Bearer dev-control-plane-token" \
  "http://127.0.0.1:$CONTROL_PORT/v1/session" |
  sed -n 's/.*"session_token": "\([^"]*\)".*/\1/p')
curl -s -X POST -H "authorization: Bearer $session" -H "content-type: application/json" \
  -d "{\"confirm_target\":\"$OTHER\"}" \
  "http://127.0.0.1:$CONTROL_PORT/v1/revocations/$other_plan/execute" > promote.json
# The promote answer carries the signed plan, when it started and what runs next. It has
# no state field: the state is read from the record, which is what the runner does too.
grep -q '"started_at"' promote.json || {
  echo "FAILED: the plan was not promoted, so there is nothing for a runner to find" >&2
  exit 1
}

say "13b. The runner asks what is waiting and carries it out. No identifier is typed."
"$recorder" switch follow --once | tee follow.txt
grep -q "carrying out $other_plan" follow.txt || {
  echo "FAILED: the waiting runner did not find the promoted plan" >&2
  exit 1
}
# A work list holds one stage at a time, so this takes two passes, and the pass that
# carried out the withdrawal must NOT announce the plan as finished: the read-back had not
# happened yet. The state after each pass is read from the record rather than from the
# pass's own results.
grep -q "$other_plan is executing" follow.txt || {
  echo "FAILED: a pass over one stage did not report the plan as still executing" >&2
  exit 1
}
grep -q "read back: the access is gone" follow.txt || {
  echo "FAILED: the read-back stage was never carried out" >&2
  exit 1
}
grep -q "$other_plan is completed" follow.txt || {
  echo "FAILED: the plan did not finish" >&2
  exit 1
}

say "13c. That agent's next call is refused, and the first agent's state is unchanged"
if SERVER="http://127.0.0.1:$GATEWAY_PORT/" AGENT="$OTHER" node "$here/agent.mjs"; then
  echo "FAILED: the call went through after the runner carried the plan out" >&2
  exit 1
fi

say "Done. Everything is under $run"
