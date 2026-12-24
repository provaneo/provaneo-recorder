#!/usr/bin/env bash
# Warns, never fails, when a workflow pins the reader behind its latest release.
#
# It reads every checkout of the reader in .github/workflows, rather than one line
# somebody remembered to keep in step, so a pin added in a new job is covered the day
# it is added. It does NOT resolve the latest tag into the build: doing that would let
# a reader release silently redefine what this repository builds against, the lock
# would stop matching, and every check here would break for whoever pushed next rather
# than for whoever released. The pin stays explicit; this step only says it is behind.
set -uo pipefail

latest=$(gh api repos/provaneo/provaneo-receipt/releases/latest --jq .tag_name 2>/dev/null)
# A failed call can still print something on stdout, so the answer has to look like a
# tag before it is compared with one. A check that cannot read the answer says so and
# passes: this step exists to tell somebody a pin has aged, never to stop a build.
if [[ ! "${latest:-}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "::warning title=Pin check skipped::Could not read the reader's latest release as a version tag."
  exit 0
fi
echo "Reader's latest release: $latest"

behind=0
found=0
while IFS= read -r line; do
  file=${line%%:*}
  pin=${line##*: }
  found=1
  echo "$file pins $pin"
  if [ "$pin" != "$latest" ]; then
    behind=1
    echo "::warning file=$file,title=Reader pin is behind::$file checks out $pin while the reader's latest release is $latest. Move the pin and regenerate Cargo.lock together, in a commit of their own."
  fi
done < <(awk '/repository: provaneo\/provaneo-receipt/{f=1; next} f && /ref:/{sub(/^[ \t]*/,""); print FILENAME": "$0; f=0}' .github/workflows/*.yml)

if [ "$found" = 0 ]; then
  # Nothing found is not the same as nothing wrong. If a checkout is ever written
  # another way, this step would otherwise report an all-clear about no pins at all.
  echo "::warning title=Pin check found nothing::No checkout of provaneo/provaneo-receipt was found in .github/workflows. If the checkouts have been written differently, this check needs updating."
elif [ "$behind" = 0 ]; then
  echo "Every reader pin matches $latest."
fi
exit 0
