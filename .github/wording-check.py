#!/usr/bin/env python3
"""Refuses to build a release that brings back a sentence we have already corrected.

Every line below was published inside a download and was wrong: true when it was written
and left behind by a change in the program. Each was found by reading a document against
the binary, which is expensive, and each would be easy to reintroduce by copying an older
paragraph or by reverting a file. A correction nobody can lose is worth more than the
correction itself, so this runs in CI and again before a release is packaged.

It reads every file of ours, because these sentences migrate: the same wrong clause has
appeared in a guide, in a doc comment and in a --help string, and a check that watched one
file would have passed while the sentence came back in the next one along. Only this file
is allowed to quote them, because it ships to nobody. THE RELEASE NOTES ARE NOT EXEMPT:
they become the release page, which is the most-read surface we have and the only one that
cannot be fixed by shipping a new archive. A release note may describe a correction, but
it has to do so in its own words rather than by repeating the sentence.

Comparison is over letters and digits in lower case, so re-wrapping a paragraph, bolding
half of it, changing its capitalisation or putting it in a comment of any kind cannot hide
a sentence from it. Each of those was a way round an earlier version of this check, found
by somebody trying to break it rather than by running it.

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


# The one file allowed to quote a retired sentence, because listing them is its job and
# it ships to nobody.
MAY_QUOTE = {".github/wording-check.py"}

# Directories that hold nothing of ours.
SKIP = {"target", ".git", "node_modules", "fuzz"}


def plainly(text: str) -> str:
    """The text as a reader meets it: letters and digits, lower case, one space between.

    Every round of this check closed one way round it and left the next open, because each
    fix named one thing a reader ignores: a line break, then a doc-comment marker. A
    reader meets `**cannot**` as cannot, `Rules` as rules, and does not meet the `#` of a
    comment at all. So everything that is not a letter or a digit becomes a space on both
    sides, and both sides are lowered. That settles case, emphasis, punctuation, every
    comment marker, and the markers of whatever format we add next, at one cost worth
    stating: a sentence quoted ABOUT a correction matches too. That is why there is an
    exemption list with exactly one file on it, and why it is the file that ships to
    nobody.
    """
    return " ".join("".join(c if c.isalnum() else " " for c in text.lower()).split())


def ours(root: pathlib.Path):
    """Every text file in the tree. The suffix list this used to carry left out the
    examples, which are packaged into every archive, so a wrong sentence in a shipped
    example was invisible to a check whose whole point is that files ship inside archives.
    """
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        parts = path.relative_to(root).parts
        if any(part in SKIP for part in parts):
            continue
        relative = path.relative_to(root).as_posix()
        if relative in MAY_QUOTE:
            continue
        try:
            yield relative, path.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = pathlib.Path(sys.argv[1])
    found = []
    for words, files, why in RETIRED:
        for name in files:
            if not (root / name).exists():
                sys.exit(f"{name} is not there, so this check cannot answer for it")
    read = {relative: plainly(text) for relative, text in ours(root)}
    for words, _files, why in RETIRED:
        words = plainly(words)
        for relative, text in read.items():
            if words in text:
                found.append(f"{relative} says {words.splitlines()[0]!r} again: {why}")
    if found:
        print("A corrected sentence has come back:")
        for line in found:
            print(f"  {line}")
        sys.exit(1)
    print(
        f"{len(RETIRED)} corrected sentences checked against every file of ours, and "
        "none of them has come back."
    )


if __name__ == "__main__":
    main()
