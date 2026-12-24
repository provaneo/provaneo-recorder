#!/usr/bin/env python3
"""Refuses a release whose notes describe files it does not publish, or are hard wrapped.

The notes are the release body, and nothing keeps them in step with the build. A release
that promises a download it does not carry is read by a stranger as a broken release, and
a release carrying a file its notes never mention is a file nobody knows what to do with.
GitHub keeps the line breaks in a release body, which it does not do in a README. A
paragraph wrapped at 90 columns therefore renders as a narrow column down the left of the
page with the right half empty, and nobody notices while writing the file, because the
source looks tidy. So a paragraph here is one line, however long, and this refuses to
publish when it is not.
Usage: notes-check.py <version> <notes file> <directory of the files being published>
"""
import pathlib
import re
import sys


def listed(notes: str, version: str) -> list[str]:
    block = re.search(r"<!-- files:begin -->(.*?)<!-- files:end -->", notes, re.S)
    if not block:
        sys.exit("the notes carry no files:begin / files:end block, so nothing can be checked")
    names = []
    for line in block.group(1).splitlines():
        line = line.strip()
        if not line:
            continue
        found = re.fullmatch(r"-\s+`([^`]+)`", line)
        if not found:
            sys.exit(f"inside the file markers, this is not one file on a line: {line!r}")
        names.append(found.group(1).replace("<version>", version))
    return names


def unwrapped(notes: str) -> None:
    """Every paragraph and bullet on one line, outside code blocks and comments.

    A wrapped paragraph shows up as two non-empty lines in a row where the second one
    carries on a sentence. Headings, list items and the HTML comments are each a line of
    their own by nature, so they are what the rule has to allow rather than catch.
    """
    in_code = False
    in_comment = False
    previous = ""
    for number, line in enumerate(notes.splitlines(), start=1):
        stripped = line.strip()
        if stripped.startswith("```"):
            in_code = not in_code
            previous = ""
            continue
        if in_code:
            continue
        if stripped.startswith("<!--"):
            in_comment = "-->" not in stripped
            previous = ""
            continue
        if in_comment:
            in_comment = "-->" not in stripped
            continue
        starts_something = stripped.startswith(("#", "-", "*", ">", "|", "<")) or not stripped
        if previous and not starts_something:
            sys.exit(
                f"line {number} continues the line above it, so this paragraph is wrapped "
                f"and GitHub will render it as a narrow column: {stripped[:60]!r}"
            )
        previous = "" if not stripped or stripped.startswith(("#", "-", "*", ">", "|", "<")) else stripped


def main() -> None:
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    version, notes_path, directory = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
    notes = pathlib.Path(notes_path).read_text(encoding="utf-8")
    unwrapped(notes)
    names = listed(notes, version)
    present = sorted(p.name for p in directory.iterdir() if p.is_file())

    promised = sorted(set(names) - set(present))
    unmentioned = sorted(set(present) - set(names))
    if promised or unmentioned:
        for name in promised:
            print(f"the notes describe {name} and the release does not carry it")
        for name in unmentioned:
            print(f"the release carries {name} and the notes do not mention it")
        sys.exit(1)
    print(
        f"{len(names)} files published, the notes describe those files and no others, "
        "and no paragraph in them is wrapped."
    )


if __name__ == "__main__":
    main()
