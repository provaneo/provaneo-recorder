#!/usr/bin/env python3
"""Refuse a dependency this product cannot ship, and say which one and why.

Two questions, both answered from the locked graph rather than from a fresh resolve:

1. Where does it come from? Anything that is not a published crates.io release is a
   dependency nobody else can reproduce from a public index, so it stops the build. The
   workspace's own crates and the reader checked out beside them are the only paths
   allowed, and the reader is allowed by name rather than by shape.
2. What may somebody do with it? Every licence term in the graph is checked against the
   list below. A term nobody here has read stops the build rather than passing quietly,
   which is the whole point: the list only means something if adding to it is a decision.

This is not a check for security advisories. It asks whether a dependency can be shipped
at all, which is the question that has to be answered before a customer's lawyer asks it.

Usage: dependency-review.py [--selftest]
"""
import json
import subprocess
import sys

# Permissive terms this product may ship under. Each was read before it was added, and
# adding one is a decision, not a formality.
ALLOWED = {
    "0BSD",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "CC0-1.0",
    "CDLA-Permissive-2.0",
    "ISC",
    "MIT",
    "MIT-0",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
}

# The reader is a path dependency here, because the record's shape and the thing that
# writes it have to move together. Nothing else may come from a path.
ALLOWED_PATHS = ("receipt-core",)

CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def acceptable(expression: str) -> bool:
    """True when at least one way of satisfying this expression uses only allowed terms.

    OR is a choice, so one acceptable alternative is enough: `MIT OR GPL-3.0-only` can be
    taken as MIT. AND is not a choice, so every term it joins has to be allowed:
    `ISC AND GPL-3.0-only` binds both at once. An earlier version of this accepted any
    expression with one allowed term anywhere in it and would have waved that through.
    """

    def parse(text: str) -> bool:
        text = text.strip()
        for operator in (" OR ", " AND "):
            parts, depth, token, index = [], 0, "", 0
            while index < len(text):
                character = text[index]
                if character == "(":
                    depth += 1
                elif character == ")":
                    depth -= 1
                if depth == 0 and text[index : index + len(operator)].upper() == operator:
                    parts.append(token)
                    token = ""
                    index += len(operator)
                    continue
                token += character
                index += 1
            parts.append(token)
            if len(parts) > 1:
                return (any if operator == " OR " else all)(parse(part) for part in parts)
        if text.startswith("(") and text.endswith(")"):
            return parse(text[1:-1])
        return text in ALLOWED

    # A few crates still write the older slash form, which means OR.
    return parse(expression.replace("/", " OR "))


def selftest() -> int:
    """Prove the expression reader still refuses what it is there to refuse.

    It runs in CI beside the review itself, because a reader that quietly started saying
    yes to everything would let the review pass for the wrong reason, and the graph as it
    stands would never show it.
    """
    cases = [
        ("MIT OR Apache-2.0", True),
        ("MIT/Apache-2.0", True),
        ("Apache-2.0 / MIT", True),
        ("(MIT OR Apache-2.0) AND Unicode-3.0", True),
        ("Apache-2.0 AND ISC", True),
        ("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT", True),
        ("MIT OR Apache-2.0 OR LGPL-2.1-or-later", True),
        ("GPL-3.0-only", False),
        ("AGPL-3.0", False),
        ("ISC AND GPL-3.0-only", False),
        ("Apache-2.0 AND SSPL-1.0", False),
        ("SomethingNobodyHasRead-1.0", False),
    ]
    wrong = [
        (expression, expected)
        for expression, expected in cases
        if acceptable(expression) is not expected
    ]
    for expression, expected in wrong:
        print(
            f"::error title=Dependency review::`{expression}` should be "
            f"{'accepted' if expected else 'refused'} and is not.",
        )
    if wrong:
        return 1
    print(f"The licence reader answers all {len(cases)} cases correctly.")
    return 0


def main() -> int:
    if "--selftest" in sys.argv[1:]:
        return selftest()

    graph = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked"],
            capture_output=True,
            text=True,
            # UTF-8 explicitly, for the reason given in third-party-notices.py. This
            # script runs only on the linux-x86_64 leg today, so it has never hit the
            # fault; it would the day anybody runs it on Windows.
            encoding="utf-8",
            check=True,
        ).stdout
    )
    members = set(graph["workspace_members"])
    problems: list[str] = []
    reviewed = 0

    for package in sorted(graph["packages"], key=lambda pkg: pkg["name"]):
        if package["id"] in members:
            continue
        reviewed += 1
        name, version = package["name"], package["version"]

        source = package.get("source")
        if source is None:
            if name not in ALLOWED_PATHS:
                problems.append(
                    f"{name} {version} comes from a path on the build machine. "
                    f"Only {', '.join(ALLOWED_PATHS)} may."
                )
        elif not source.startswith(CRATES_IO):
            problems.append(
                f"{name} {version} comes from {source}, which is not a published "
                "crates.io release, so nobody can reproduce this build from a public index."
            )

        expression = package.get("license")
        if not expression:
            if package.get("license_file"):
                problems.append(
                    f"{name} {version} carries a licence file and no SPDX expression, so "
                    "somebody has to read that file before this can ship."
                )
            else:
                problems.append(f"{name} {version} states no licence at all.")
        elif not acceptable(expression):
            problems.append(
                f"{name} {version} is {expression}, and no part of that can be satisfied "
                "with the terms this product ships under. Read it and add the term to "
                ".github/dependency-review.py, or take the dependency out."
            )

    print(f"{reviewed} dependencies reviewed.")
    problems = sorted(set(problems))
    for problem in problems:
        print(f"::error title=Dependency review::{problem}")
    if problems:
        print(f"{len(problems)} of them cannot be shipped as they stand.")
        return 1
    print("Every dependency is a crates.io release under a term on the list.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
