#!/usr/bin/env bash
# Take a published archive and unpack it, checking it against the published checksums first.
# Usage: fetch-release.sh [tag] <platform> <destination> [binary name]
#        (a blank tag means the latest release)
set -euo pipefail
tag=${1:-}
platform=$2
dest=$3
binary=${4:-provaneo-recorder}

if [ -z "$tag" ]; then
  tag=$(gh release view --json tagName --jq .tagName)
  echo "No tag given, so taking the latest release: $tag"
fi

work=$(mktemp -d)
gh release download "$tag" --repo "${GITHUB_REPOSITORY:-provaneo/provaneo-recorder}" \
  --pattern "*-$platform.tar.gz" --pattern SHA256SUMS --dir "$work"

archive=$(ls "$work"/*-"$platform".tar.gz)
( cd "$work" && grep "$(basename "$archive")" SHA256SUMS | sha256sum -c - )

# A release that is missing a platform verifies perfectly against its own checksums, so the
# absence has to be stated rather than inferred from a clean check.
if ! grep -q -- "-$platform\." "$work/SHA256SUMS"; then
  echo "SHA256SUMS does not list a $platform archive, so this release is incomplete" >&2
  exit 1
fi

rm -rf "$dest" && mkdir -p "$dest"
tar -xzf "$archive" -C "$work"
inner=$(ls -d "$work"/*/ | head -1)
cp -r "$inner". "$dest"/
rm -rf "$work"
echo "Unpacked $tag ($platform) into $dest:"
"$dest/$binary" --version || true
