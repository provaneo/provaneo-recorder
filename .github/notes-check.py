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


def reader_tag(notes: str, notes_path: pathlib.Path) -> None:
    """The reader version the notes claim must be the one the workflows check out.

    The notes say which version of the published reader this release was built from,
    because the binary cannot show that and a person checking our strongest claim about
    `verify` has nothing else to go on. A sentence like that rots the moment somebody
    moves the pin, and it rots silently, so the two are compared here.
    """
    claimed = re.findall(r"built against the reader's (v[0-9]+(?:\.[0-9]+)*)", notes)
    if not claimed:
        return
    root = notes_path.parent.parent
    pinned = set()
    for workflow in sorted((root / ".github" / "workflows").glob("*.yml")):
        text = workflow.read_text(encoding="utf-8")
        for ref in re.findall(r"repository: provaneo/provaneo-receipt\s*\n\s*ref: (\S+)", text):
            pinned.add(ref)
    wrong = {tag for tag in claimed if {tag} != pinned}
    if wrong:
        sys.exit(
            f"the notes say this release was built against the reader's {', '.join(sorted(wrong))}, "
            f"and the workflows check out {', '.join(sorted(pinned)) or 'nothing'}"
        )


def newest_section(notes: str, version: str) -> None:
    """The newest `What is new in X` heading must be the version being published.

    This is what stops a correction already written up from being left out of the release
    that was supposed to carry it: the entry is written into the notes when the work is
    done, and the release of that version then cannot go out without it. It also catches
    the opposite mistake, notes describing a version nobody is publishing.
    """
    headings = re.findall(r"^## What is new in ([0-9][^\s]*)\s*$", notes, re.M)
    if not headings:
        sys.exit("the notes have no `What is new in <version>` section")
    plain = version[1:] if version.startswith("v") else version
    if headings[0] != plain:
        sys.exit(
            f"the newest section of the notes is {headings[0]} and this release is "
            f"{plain}. Either the notes are missing this version's entry, or a section "
            "was written for a version that is not being published."
        )


def main() -> None:
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    version, notes_path, directory = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
    notes = pathlib.Path(notes_path).read_text(encoding="utf-8")
    unwrapped(notes)
    newest_section(notes, version)
    reader_tag(notes, pathlib.Path(notes_path))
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
        "no paragraph in them is wrapped, and the newest section is this version's."
    )


if __name__ == "__main__":
    main()
