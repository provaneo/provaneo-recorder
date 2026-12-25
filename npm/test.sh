#!/usr/bin/env bash
# Checks the built npm packages the way somebody installing them would, from packed
# tarballs rather than from the build directory.
#
#   ./test.sh <output directory from build.sh> [work directory]
#
# It packs every package, installs the pair for this machine into an empty project,
# and runs the quickstart through the installed command: init, a real MCP session
# through the tap, verify and read. It also checks that each packaged binary is byte
# for byte the one in the release archive it came from, and that the wrapper refuses
# clearly on a machine it has no binary for.
set -euo pipefail

OUT="$(cd "${1:?output directory from build.sh}" && pwd)"
WORK="${2:-$(mktemp -d)}"
mkdir -p "$WORK"
WORK="$(cd "$WORK" && pwd)"
cd "$WORK"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=linux-x64 ;;
  Linux-aarch64 | Linux-arm64) platform=linux-arm64 ;;
  *) echo "This script runs the installed command, so it needs a machine the package has a binary for. Found $(uname -s)-$(uname -m)." >&2; exit 1 ;;
esac

fail() { echo "FAIL: $*" >&2; exit 1; }
pass() { echo "ok: $*"; }

echo "== packing"
rm -rf packed && mkdir packed
for d in "$OUT"/*/; do (cd "$d" && npm pack --pack-destination "$WORK/packed" --silent >/dev/null); done
ls -l packed | tail -n +2 | awk '{printf "  %-50s %s\n", $9, $5}'

echo
echo "== installing into an empty project, nothing else in it"
rm -rf project && mkdir project && cd project
echo '{"name":"stranger","private":true}' > package.json
# --omit=optional keeps npm from asking a registry for the other three; the one this
# machine needs is given directly, so the resolution the wrapper does is still the real one.
npm install --silent --no-fund --no-audit --omit=optional \
  "$WORK/packed/provaneo-recorder-0."*.tgz \
  "$WORK/packed/provaneo-recorder-$platform-"*.tgz
PATH="$PWD/node_modules/.bin:$PATH"

command -v provaneo-recorder >/dev/null || fail "the command was not installed"
version="$(provaneo-recorder --version)"
pass "the installed command runs: $version"

grep -rl 'preinstall\|postinstall' node_modules/provaneo-recorder/package.json >/dev/null 2>&1 \
  && fail "the package declares an install script" || pass "no install scripts"

echo
echo "== the quickstart, through the installed command"
rm -rf run && mkdir run && cd run
provaneo-recorder init --fail-mode open --when-full keep-oldest --for your-username --tenant acme >/dev/null 2>&1
[ -f recorder.toml ] && [ -f trust-root.json ] || fail "init wrote nothing"
pass "init wrote the folder"

printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"stranger-probe","version":"1.0.0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write_file","arguments":{"path":"test.txt","contents":"hello"}}}' \
  > session.jsonl

server="$(cd ../node_modules/provaneo-recorder/examples && pwd)/mcp-echo-server.mjs"
provaneo-recorder tap --config recorder.toml -- node "$server" < session.jsonl > out.jsonl 2> tap.log
grep -q '"result"' out.jsonl || { cat tap.log >&2; fail "the tool server answered nothing"; }
pass "a real MCP session went through the tap"

[ "$(wc -l < receipts.jsonl)" -ge 2 ] || fail "fewer receipts than the session should write"
provaneo-recorder verify > verify.txt
grep -q 'signature    valid' verify.txt || { cat verify.txt >&2; fail "verify did not pass"; }
grep -q 'chain        contiguous' verify.txt || { cat verify.txt >&2; fail "the chain is not contiguous"; }
pass "verify: signature valid, chain contiguous"
provaneo-recorder read > read.txt
grep -q 'write_file' read.txt || fail "read did not name the tool"
pass "read printed the call in plain words"
cd ..

echo
echo "== the packaged binaries are the published ones"
node -e '
const fs = require("node:fs"), path = require("node:path"), crypto = require("node:crypto");
const out = process.argv[1];
let checked = 0;
for (const dir of fs.readdirSync(out)) {
  const readme = path.join(out, dir, "README.md");
  if (!fs.existsSync(readme)) continue;
  const text = fs.readFileSync(readme, "utf8");
  const stated = text.match(/SHA-256: `([0-9a-f]{64})`/);
  if (!stated) continue;
  const binDir = path.join(out, dir, "bin");
  const [file] = fs.readdirSync(binDir);
  const actual = crypto.createHash("sha256").update(fs.readFileSync(path.join(binDir, file))).digest("hex");
  if (actual !== stated[1]) { console.error(`FAIL: ${dir} ships ${actual}, its README states ${stated[1]}`); process.exit(1); }
  checked++;
}
if (checked !== 4) { console.error(`FAIL: checked ${checked} binaries, expected 4`); process.exit(1); }
console.log("ok: all 4 packaged binaries match the digest their README states");
' "$OUT"

echo
echo "== a machine with no binary is told so"
node -e '
const { createRequire } = require("node:module");
const req = createRequire(process.argv[1] + "/");
const cases = [["darwin","arm64","macOS"],["freebsd","x64","freebsd-x64"]];
for (const [platform, arch, expected] of cases) {
  Object.defineProperty(process, "platform", { value: platform, configurable: true });
  Object.defineProperty(process, "arch", { value: arch, configurable: true });
  delete require.cache[req.resolve("./lib/binary-path.js")];
  const { resolveBinary } = req("./lib/binary-path.js");
  const result = resolveBinary();
  if (result.path) { console.error(`FAIL: ${platform}-${arch} resolved a binary`); process.exit(1); }
  if (!result.message.includes(expected)) { console.error(`FAIL: ${platform}-${arch} message does not name ${expected}`); process.exit(1); }
  if (!result.message.includes("github.com/provaneo/provaneo-recorder")) { console.error(`FAIL: ${platform}-${arch} message offers nowhere to go`); process.exit(1); }
}
console.log("ok: macOS and an unknown machine both get a message naming what is published");
' "$PWD/node_modules/provaneo-recorder"

echo
echo "All checks passed. Working copy: $WORK"
