#!/usr/bin/env python3
"""Refuses a release whose notes describe files it does not publish.

The notes are the release body, and nothing keeps them in step with the build. A release
that promises a download it does not carry is read by a stranger as a broken release, and
a release carrying a file its notes never mention is a file nobody knows what to do with.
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


def main() -> None:
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    version, notes_path, directory = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3])
    names = listed(pathlib.Path(notes_path).read_text(encoding="utf-8"), version)
    present = sorted(p.name for p in directory.iterdir() if p.is_file())

    promised = sorted(set(names) - set(present))
    unmentioned = sorted(set(present) - set(names))
    if promised or unmentioned:
        for name in promised:
            print(f"the notes describe {name} and the release does not carry it")
        for name in unmentioned:
            print(f"the release carries {name} and the notes do not mention it")
        sys.exit(1)
    print(f"{len(names)} files published, and the notes describe those files and no others.")


if __name__ == "__main__":
    main()
