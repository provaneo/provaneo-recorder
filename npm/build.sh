#!/usr/bin/env bash
# Builds the npm packages for provaneo-recorder from a published release.
#
#   ./build.sh <version> <directory holding the unpacked release archives> <output directory>
#
# The unpacked archives are expected as <dir>/<archive name>/provaneo-recorder[.exe],
# exactly as they come out of the release page.
set -euo pipefail

VERSION="${1:?version, e.g. 0.1.11}"
ARCHIVES="${2:?directory of unpacked release archives}"
OUT="${3:?output directory}"
SRC="$(cd "$(dirname "$0")" && pwd)/src"

REPO=https://github.com/provaneo/provaneo-recorder

rm -rf "$OUT"
mkdir -p "$OUT"
# Absolute from here on. A relative output directory used to build packages that were
# correct and then print no names at all, because `node -p "require('packages/x/package.json')"`
# resolves a relative path against the script rather than the working directory, and a
# command substitution that fails leaves an empty string without failing the script. The
# release workflow passes a relative path, so this was a silent hole on the one path nobody
# runs by hand.
OUT="$(cd "$OUT" && pwd)"

# npm name | release archive name | os | cpu | executable
PLATFORMS=(
  "@provaneo/recorder-linux-x64|linux-x86_64|linux|x64|provaneo-recorder"
  "@provaneo/recorder-linux-arm64|linux-arm64|linux|arm64|provaneo-recorder"
  "@provaneo/recorder-win32-x64|windows-x86_64|win32|x64|provaneo-recorder.exe"
  "@provaneo/recorder-win32-arm64|windows-arm64|win32|arm64|provaneo-recorder.exe"
)

main_source="$ARCHIVES/provaneo-recorder-v$VERSION-linux-x86_64"
[ -d "$main_source" ] || { echo "missing $main_source" >&2; exit 1; }

optional_entries=""
readme_table=""

for entry in "${PLATFORMS[@]}"; do
  IFS='|' read -r name archive os cpu exe <<<"$entry"
  dir="$OUT/${name#@provaneo/}"
  binary="$ARCHIVES/provaneo-recorder-v$VERSION-$archive/$exe"
  [ -f "$binary" ] || { echo "missing $binary" >&2; exit 1; }

  mkdir -p "$dir/bin"
  cp "$binary" "$dir/bin/$exe"
  chmod 755 "$dir/bin/$exe"
  cp "$main_source/LICENSE" "$main_source/NOTICE" "$dir/"

  digest="$(sha256sum "$dir/bin/$exe" | cut -d' ' -f1)"

  cat > "$dir/package.json" <<JSON
{
  "name": "$name",
  "version": "$VERSION",
  "description": "The provaneo-recorder binary for $os $cpu. Installed for you by provaneo-recorder.",
  "license": "Apache-2.0",
  "homepage": "https://provaneo.com",
  "repository": {
    "type": "git",
    "url": "git+$REPO.git"
  },
  "bugs": {
    "url": "$REPO/issues"
  },
  "os": [
    "$os"
  ],
  "cpu": [
    "$cpu"
  ],
  "files": [
    "bin/",
    "LICENSE",
    "NOTICE"
  ],
  "preferUnplugged": true
}
JSON

  cat > "$dir/README.md" <<MD
# $name

The \`provaneo-recorder\` binary for $os $cpu, and nothing else. Install
[\`provaneo-recorder\`](https://www.npmjs.com/package/provaneo-recorder) instead: it declares
this package as an optional dependency, so your package manager installs the one package
that matches your machine.

This binary is byte for byte the one inside
\`provaneo-recorder-v$VERSION-$archive\` on
[the v$VERSION release page]($REPO/releases/tag/v$VERSION).

SHA-256: \`$digest\`

Apache-2.0. Source: [$REPO]($REPO)
MD

  optional_entries="$optional_entries    \"$name\": \"$VERSION\",\n"
  readme_table="$readme_table$name $digest\n"
done

# --- the package people install ----------------------------------------------
main="$OUT/recorder"
mkdir -p "$main"
cp -r "$SRC/main/bin" "$SRC/main/lib" "$main/"
cp "$SRC/main/README.md" "$main/README.md"
cp "$main_source/LICENSE" "$main_source/NOTICE" "$main/"
cp -r "$main_source/docs" "$main_source/examples" "$main/"
find "$main/examples" -name node_modules -prune -exec rm -rf {} + 2>/dev/null || true

sed -i "s/VERSION_TAG/$VERSION/g" "$main/README.md"

# Fill the digests into the README from the binaries actually packaged.
while read -r name digest; do
  [ -n "$name" ] || continue
  case "$name" in
    *linux-x64) key=SHA_LINUX_X64 ;;
    *linux-arm64) key=SHA_LINUX_ARM64 ;;
    *win32-x64) key=SHA_WIN32_X64 ;;
    *win32-arm64) key=SHA_WIN32_ARM64 ;;
  esac
  sed -i "s/$key/$digest/" "$main/README.md"
done <<<"$(printf "%b" "$readme_table")"

# The examples travel with the package, minus the four shell scripts that do not. Each of
# those defaults to ../../target/{debug,release}/provaneo-recorder and tells the reader to
# run cargo, neither of which a package user has; they are for somebody working in a clone.
# The .mjs examples, the echo server and session.mjs among them, need none of that.
cat > "$main/package.json" <<JSON
{
  "name": "provaneo-recorder",
  "version": "$VERSION",
  "description": "Records a signed receipt for each tool call that goes through it. Anyone can check that receipt offline, with no account.",
  "license": "Apache-2.0",
  "homepage": "https://provaneo.com",
  "repository": {
    "type": "git",
    "url": "git+$REPO.git"
  },
  "bugs": {
    "url": "$REPO/issues"
  },
  "keywords": [
    "mcp",
    "model-context-protocol",
    "ai-agents",
    "audit-log",
    "audit-trail",
    "provenance",
    "tamper-evident",
    "agent-security",
    "observability"
  ],
  "bin": {
    "provaneo-recorder": "bin/provaneo-recorder.js"
  },
  "files": [
    "bin/",
    "lib/",
    "docs/",
    "examples/",
    "!examples/**/run-demo.sh",
    "!examples/**/measure.sh",
    "LICENSE",
    "NOTICE"
  ],
  "engines": {
    "node": ">=18.17.0"
  },
  "optionalDependencies": {
$(printf "%b" "$optional_entries" | sed '$ s/,$//')
  }
}
JSON

node -e 'for (const p of process.argv.slice(1)) JSON.parse(require("fs").readFileSync(p, "utf8"))' "$OUT"/*/package.json
echo "Built in $OUT:"
for d in "$OUT"/*/; do
  pkg_name="$(node -p "require('$d/package.json').name")"
  [ -n "$pkg_name" ] || { echo "could not read a name out of $d/package.json" >&2; exit 1; }
  printf '  %-26s %s\n' "$pkg_name" "$(du -sh "$d" | cut -f1)"
done
