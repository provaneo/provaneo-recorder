#!/usr/bin/env bash
# Runs measure.mjs with a recorder in front of the stand-in agent, and samples the
# recorder's resident memory while the load is running.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
recorder="${RECORDER:-$here/../../target/release/provaneo-recorder}"
work="${WORK:-$(mktemp -d)}"

[ -x "$recorder" ] || { echo "build first: cargo build --release" >&2; exit 2; }

mkdir -p "$work"
"$recorder" init --dir "$work" --shape gateway --fail-mode open --when-full keep-oldest \
  --for kapil --estate load --tenant ten_load >/dev/null 2>&1

"$recorder" gateway --config "$work/recorder.toml" --listen 127.0.0.1:8091 \
  --upstream "http://127.0.0.1:${AGENT:-41251}" --principal-header X-Provaneo-Principal \
  --caller-header X-Provaneo-Agent --quiet >"$work/gateway.log" 2>&1 &
gateway=$!
trap 'kill $gateway 2>/dev/null || true; wait 2>/dev/null || true' EXIT

(
  peak=0
  while kill -0 "$gateway" 2>/dev/null; do
    rss=$(awk '/VmRSS/{print $2}' "/proc/$gateway/status" 2>/dev/null || echo 0)
    [ "${rss:-0}" -gt "$peak" ] && peak=$rss && echo "$peak" >"$work/peak-rss-kb"
    sleep 1
  done
) &

sleep 0.5
GATEWAY=127.0.0.1:8091 node "$here/measure.mjs"

sleep 1
echo "peak resident memory: $(( $(cat "$work/peak-rss-kb" 2>/dev/null || echo 0) / 1024 )) MB"
echo "receipts written: $(wc -l <"$work/receipts.jsonl")"
echo "spool size: $(du -h "$work/receipts.jsonl" | cut -f1)"
kill $gateway 2>/dev/null || true
sleep 0.5
tail -4 "$work/gateway.log"
echo "work kept in $work"
