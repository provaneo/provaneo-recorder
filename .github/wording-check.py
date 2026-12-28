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
import re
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
        "1.25 ms at the 99th percentile of added round trip",
        ["README.md"],
        "that figure was the whole round trip through the recorder, not the cost it added; "
        "the tap generator had no straight leg until it was given one on 28 December 2026",
    ),
    (
        "| Added round trip | median 0.85 ms",
        ["docs/load.md"],
        "the same figure in its table: a round trip relabelled as added cost",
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
    (
        "receipts record the names, never the values",
        ["README.md", "crates/recorder/src/plain.rs"],
        "a prefix or enumerate facet puts part or all of a value in a receipt, so the "
        "program said in its own output that it cannot tell you a thing it had just "
        "recorded; corrected in 0.1.13",
    ),
    (
        "rather than copied from it",
        ["crates/recorder/src/plain.rs"],
        "the same fault in the next paragraph: a prefix facet is copied from the value",
    ),
]


# The one file allowed to quote a retired sentence, because listing them is its job and
# it ships to nobody.
MAY_QUOTE = {".github/wording-check.py"}

# Directories that hold nothing of ours.
SKIP = {"target", ".git", "node_modules", "fuzz"}

# Files this check could not read as text, named in its own output.
UNREADABLE: list[str] = []


# In a document, each of these starts a new block. NOT in a source file, where `#` opens a
# comment rather than a heading and `*` can open a line of anything: there a blank line is
# the only boundary, which is what cost us a round when a wrapped `#` comment in a TOML
# file slipped through a boundary written for Markdown headings.
BOUNDARY = re.compile(r"^\s*(?:[-*+]\s|\d+[.)]\s|#|\||>|$)")
BLANK = re.compile(r"^\s*$")


def spans(text: str, document: bool) -> list[str]:
    """The text in blocks, because joining lines is right inside a paragraph and wrong
    across a boundary.

    Reducing a whole file to one run of words let two correct neighbours form a sentence
    nobody wrote: the end of one list item and the start of the next read as the retired
    clause, and the check named a sentence the author had never written, which is a hard
    thing to argue with while trying to ship. A blank line, a list marker, a heading, a
    table row and a quote each start a fresh block.
    """
    boundary = BOUNDARY if document else BLANK
    blocks: list[list[str]] = [[]]
    for line in text.split("\n"):
        if boundary.match(line):
            blocks.append([line])
        else:
            blocks[-1].append(line)
    return ["\n".join(block) for block in blocks if any(line.strip() for line in block)]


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
        except UnicodeDecodeError:
            # A file whose name says it holds words of ours and which cannot be read as
            # text is a fault, not a picture: one stray byte from another encoding, or an
            # editor that wrote UTF-16, takes a whole document out of this check.
            # Not readable as text. A picture belongs here; a guide saved as UTF-16 or
            # carrying one stray byte from another encoding does not, and the two look
            # identical from here. So they are counted and named rather than skipped in
            # silence, which is how a whole document could leave this check without a word.
            UNREADABLE.append(relative)
        except OSError:
            UNREADABLE.append(relative)


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = pathlib.Path(sys.argv[1])
    found = []
    for words, files, why in RETIRED:
        for name in files:
            if not (root / name).exists():
                sys.exit(f"{name} is not there, so this check cannot answer for it")
    read = {
        relative: [plainly(block) for block in spans(text, relative.endswith(".md"))]
        for relative, text in ours(root)
    }
    for words, _files, why in RETIRED:
        words = plainly(words)
        for relative, blocks in read.items():
            if any(words in block for block in blocks):
                found.append(f"{relative} says {words.splitlines()[0]!r} again: {why}")
    if found:
        print("A corrected sentence has come back:")
        for line in found:
            print(f"  {line}")
        sys.exit(1)
    print(
        f"{len(RETIRED)} corrected sentences checked against {len(read)} files, and none "
        "of them has come back."
    )
    words_live_here = {".md", ".rs", ".toml", ".yml", ".yaml", ".py", ".mjs", ".js", ".txt",
                       ".json", ".sh", ".cedar", ".cedarschema"}
    unreadable = [n for n in UNREADABLE if pathlib.Path(n).suffix in words_live_here]
    if UNREADABLE:
        print(f"{len(UNREADABLE)} files could not be read as text and were not checked:")
        for name in UNREADABLE:
            print(f"  {name}")
    if unreadable:
        sys.exit(
            "those are files that hold words of ours, so this check has answered for less "
            "than it was asked about. Save them as UTF-8."
        )


if __name__ == "__main__":
    main()
