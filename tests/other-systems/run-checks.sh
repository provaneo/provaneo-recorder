#!/bin/sh
# Runs inside the system under test. $1 = directory holding the unpacked archive.
# Prints one PASS/FAIL line per check and exits non-zero if any failed.
set -u
kit=${1:-/opt/provaneo}
bin="$kit/provaneo-recorder"
run="$kit/run"
failed=0
say() { echo "  $1 $2"; [ "$1" = "FAIL" ] && failed=1; return 0; }

echo "system: $( (. /etc/os-release 2>/dev/null; echo "${PRETTY_NAME:-unknown}") )"
echo "libc:   $(ldd --version 2>&1 | head -1)"

"$bin" --version >"$kit/version.txt" 2>&1
if [ $? -eq 0 ]; then say PASS "runs: $(cat "$kit/version.txt")"; else
  say FAIL "does not run: $(head -2 "$kit/version.txt" | tr '\n' ' ')"
  echo "exit 1 (nothing else can be tested)"; exit 1
fi

rm -rf "$run"
if "$bin" init --dir "$run" --fail-mode open --when-full keep-oldest --for compat-probe --tenant compat >"$kit/init.txt" 2>&1; then
  say PASS "init wrote $(ls "$run" | tr '\n' ' ')"
else
  say FAIL "init failed: $(tail -3 "$kit/init.txt" | tr '\n' ' ')"; exit 1
fi

if "$bin" init --dir "$run/closed-tap" --fail-mode closed --when-full keep-oldest >"$kit/refuse.txt" 2>&1; then
  say FAIL "a tap that claims it closes was accepted"
else
  [ -d "$run/closed-tap" ] && say FAIL "refusal left a folder behind" || say PASS "refuses a fail mode a tap cannot honour"
fi

cd "$kit" || exit 1
"$bin" tap --config "$run/recorder.toml" --quiet -- /bin/sh "$kit/mcp-stub.sh" \
  < "$kit/session.jsonl" > "$kit/replies.jsonl" 2>"$kit/tap.txt"
tap_exit=$?
spool="$run/receipts.jsonl"
if [ $tap_exit -eq 0 ] && [ -s "$spool" ]; then
  say PASS "recorded a session: $(wc -l < "$spool" | tr -d ' ') receipts, $(grep -c '"result"' "$kit/replies.jsonl" | tr -d ' ') replies returned to the client"
else
  say FAIL "tap exit $tap_exit: $(tail -3 "$kit/tap.txt" | tr '\n' ' ')"
fi

for tool in write_file delete_user; do
  grep -q "\"$tool\"" "$spool" 2>/dev/null && say PASS "receipt names the tool $tool" || say FAIL "no receipt names $tool"
done
grep -q '"subject":"compat-probe"' "$spool" 2>/dev/null && say PASS "receipt names who the agent acts for" || say FAIL "principal missing from the receipts"

if "$bin" verify --config "$run/recorder.toml" >"$kit/verify.txt" 2>&1; then
  if grep -q '^signature *valid' "$kit/verify.txt" && grep -q '^chain *contiguous' "$kit/verify.txt"; then
    say PASS "verify: signature valid, chain contiguous"
  else
    say FAIL "verify exited 0 without a valid signature and a contiguous chain"
  fi
else
  say FAIL "verify exit $?: $(tail -4 "$kit/verify.txt" | tr '\n' ' ')"
fi

if "$bin" read --config "$run/recorder.toml" >"$kit/read.txt" 2>&1; then
  say PASS "read: $(head -1 "$kit/read.txt")"
else
  say FAIL "read exit $?: $(tail -3 "$kit/read.txt" | tr '\n' ' ')"
fi

# A tampered receipt must be caught, on this system, by this binary.
tampered="$kit/tampered.json"
tail -1 "$spool" | sed 's/"delete_user"/"delete_usex"/' > "$tampered"
if ! grep -q "delete_usex" "$tampered"; then
  say FAIL "the tamper step changed nothing, so it proves nothing"
else
  "$bin" verify --config "$run/recorder.toml" "$tampered" >"$kit/tamper.txt" 2>&1
  tamper_exit=$?
  if [ $tamper_exit -eq 1 ] && grep -q '^signature *invalid' "$kit/tamper.txt"; then
    say PASS "an edited receipt is caught: signature invalid, exit 1"
  else
    say FAIL "an edited receipt was not caught the expected way (exit $tamper_exit)"
  fi
fi

[ $failed -eq 0 ] && echo "ALL CHECKS PASSED" || echo "SOME CHECKS FAILED"
exit $failed
