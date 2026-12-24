#!/usr/bin/env python3
"""Refuses to build a release that brings back a sentence we have already corrected.

Every line below was published inside a download and was wrong: true when it was written
and left behind by a change in the program. Each was found by reading a document against
the binary, which is expensive, and each would be easy to reintroduce by copying an older
paragraph or by reverting a file. A correction nobody can lose is worth more than the
correction itself, so this runs in CI and again before a release is packaged.

Add a line here whenever a published sentence is corrected. Take one away only when the
behaviour changes back, which is a decision somebody should have to argue for.
Usage: wording-check.py <the root of the working tree>
"""
import pathlib
import sys

# (the retired words, the files that must not contain them, why they were wrong)
RETIRED = [
    (
        "leaves no receipt, and your rules cannot be evaluated",
        ["docs/gateway.md"],
        "a call too large to read leaves a receipt in both fail modes, since 0.1.10",
    ),
    (
        "is forwarded in full and is not recorded",
        ["crates/gateway/src/proxy.rs"],
        "the fail mode decides whether it is refused or forwarded, and both are recorded",
    ),
    (
        "A body above this\n        /// is forwarded in full",
        ["crates/recorder/src/main.rs"],
        "the same sentence in the help for --max-body-bytes",
    ),
    (
        "Until the engine ships",
        ["docs/configuration.md"],
        "the policy engine shipped in 0.1.8",
    ),
    (
        "why it is not possible yet",
        ["README.md"],
        "a gateway takes the principal from a header, which the guides already said",
    ),
    (
        "the format anchors batches to a\ntransparency log",
        ["docs/load.md"],
        "it anchors to a witness, which anchoring.md says is not a transparency log",
    ),
    (
        "but it is not\nusable yet",
        ["INSTALL.md"],
        "nothing public says what is coming; it says what is true today",
    ),
    (
        "does not write `email_hash` yet",
        ["docs/configuration.md"],
        "the same rule: what is true today, with no future tense",
    ),
    (
        "does not work for yet",
        ["docs/connecting-your-app.md"],
        "the same rule, in a heading",
    ),
    (
        "this page will say so",
        ["docs/reproducing-a-build.md"],
        "the same rule, about a claim nobody has earned",
    ),
]


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = pathlib.Path(sys.argv[1])
    found = []
    for words, files, why in RETIRED:
        for name in files:
            path = root / name
            if not path.exists():
                sys.exit(f"{name} is not there, so this check cannot answer for it")
            if words in path.read_text(encoding="utf-8"):
                found.append(f"{name} says {words.splitlines()[0]!r} again: {why}")
    if found:
        print("A corrected sentence has come back:")
        for line in found:
            print(f"  {line}")
        sys.exit(1)
    print(f"{len(RETIRED)} corrected sentences checked, and none of them has come back.")


if __name__ == "__main__":
    main()
