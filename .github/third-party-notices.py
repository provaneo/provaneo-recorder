#!/usr/bin/env python3
"""Write the notices of everything inside the binary, so the archive carries them too.

The archive has always carried our LICENSE and NOTICE and nobody else's. Apache-2.0 asks
that a redistributed work carry the notice text of the Apache-2.0 parts inside it, and MIT
and the BSD family ask for their copyright lines, so an archive with one licence in it is
short of what the parts require.

Where the text comes from, in this order:

1. The crate's own package, unpacked in the cargo registry cache by the build that just
   ran. That is the copy that was compiled in, which is the copy whose terms apply.
2. The reviewed map below, for a crate whose published package carries no text at all
   while its project has one. Each entry was read and quoted by hand, because a notice
   fetched at build time is a notice nobody checked.

A component with neither stops the build. An archive that silently carried fewer notices
than the binary has parts would be worse than one that carries none, because it would look
complete.

It reads the graph for one target rather than the whole workspace, so each archive
carries the notices of the parts in that archive's binary and no others.

Usage: third-party-notices.py <output> [--target <triple>] [--selftest]
"""
import json
import re
import subprocess
import sys
from pathlib import Path

# A crate whose published package carries no licence or notice file, quoted from its
# project. Read before it was added; a line here is a decision, not a formality.
QUOTED = {
    "cedar-policy": (
        "https://github.com/cedar-policy/cedar/blob/main/NOTICE",
        "Copyright Cedar Contributors",
    ),
    "cedar-policy-core": (
        "https://github.com/cedar-policy/cedar/blob/main/NOTICE",
        "Copyright Cedar Contributors",
    ),
    "cedar-policy-formatter": (
        "https://github.com/cedar-policy/cedar/blob/main/NOTICE",
        "Copyright Cedar Contributors",
    ),
}

# Ours. They are in the archive already, under their own names.
OURS = re.compile(r"^(recorder|receipt)(-|$)")

TEXT_NAMES = re.compile(r"^(LICENSE|LICENCE|NOTICE|COPYRIGHT|COPYING|AUTHORS)", re.I)


def registry_roots():
    """Every unpacked crate directory the build left behind."""
    home = Path.home() / ".cargo" / "registry" / "src"
    if not home.is_dir():
        return {}
    found = {}
    for index in home.iterdir():
        if not index.is_dir():
            continue
        for crate in index.iterdir():
            if crate.is_dir():
                found[crate.name] = crate
    return found


def texts_in(directory):
    """The licence and notice files a crate's own package carries, longest name last."""
    out = []
    for path in sorted(directory.iterdir()):
        if path.is_file() and TEXT_NAMES.match(path.name):
            try:
                body = path.read_text(encoding="utf-8").strip()
            except UnicodeDecodeError:
                continue
            if body:
                out.append((path.name, body))
    return out


def graph(target=None):
    """The locked graph, as cargo resolves it, for one target where one is given."""
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    if target:
        command += ["--filter-platform", target]
    answer = subprocess.run(command, capture_output=True, text=True, check=True)
    return json.loads(answer.stdout)


def components(metadata):
    members = set(metadata.get("workspace_members", []))
    for package in metadata.get("packages", []):
        if package.get("id") in members:
            continue
        name, version = package.get("name"), package.get("version")
        if not name or not version:
            continue
        if OURS.match(name):
            continue
        yield name, version, package.get("license") or ""


def build(metadata, roots):
    entries = sorted(set(components(metadata)))
    lines = [
        "Third-party notices",
        "",
        "This binary is built from the parts listed below. Each one's own licence and",
        "notice text follows its entry, taken from the package that was compiled in. Where",
        "a package carries no text of its own, the project's notice is quoted and the",
        "place it was read from is named.",
        "",
        "Provaneo's own licence is in LICENSE and its notice in NOTICE, beside this file.",
        "",
        f"{len(entries)} parts.",
        "",
    ]
    missing = []
    quoted = 0
    carried = 0
    for name, version, terms in entries:
        lines.append("=" * 78)
        lines.append(f"{name} {version}")
        lines.append(f"SPDX: {terms or 'none stated'}")
        lines.append("")
        directory = roots.get(f"{name}-{version}")
        texts = texts_in(directory) if directory else []
        if texts:
            carried += 1
            for filename, body in texts:
                lines.append(f"--- {filename} ---")
                lines.append(body)
                lines.append("")
        elif name in QUOTED:
            where, text = QUOTED[name]
            quoted += 1
            lines.append(f"--- notice quoted from {where} ---")
            lines.append(text)
            lines.append("")
        elif terms:
            lines.append(
                "This package carries no licence or notice file of its own. Its terms are"
            )
            lines.append("the SPDX expression above.")
            lines.append("")
        else:
            missing.append(f"{name} {version}")
    return "\n".join(lines) + "\n", entries, carried, quoted, missing


def selftest():
    """Prove it refuses a component it can say nothing about, and quotes what it must."""
    import tempfile

    failures = []
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        crates = root / "crates"
        (crates / "withtext-1.0.0").mkdir(parents=True)
        (crates / "withtext-1.0.0" / "LICENSE-MIT").write_text("Copyright 2026 Somebody")
        roots = {"withtext-1.0.0": crates / "withtext-1.0.0"}

        def graph_with(parts):
            return {
                "workspace_members": [],
                "packages": [
                    {"id": f"{n} {v}", "name": n, "version": v, "license": e}
                    for n, v, e in parts
                ],
            }

        body, _, carried, _, missing = build(
            graph_with([("withtext", "1.0.0", "MIT")]), roots
        )
        if carried != 1 or "Copyright 2026 Somebody" not in body:
            failures.append("a package's own licence file should be carried and is not")

        body, _, _, quoted, _ = build(
            graph_with([("cedar-policy", "4.16.0", "Apache-2.0")]), roots
        )
        if quoted != 1 or "Copyright Cedar Contributors" not in body:
            failures.append("a package with no text of its own should be quoted and is not")

        _, _, _, _, missing = build(graph_with([("mystery", "1.0.0", None)]), roots)
        if missing != ["mystery 1.0.0"]:
            failures.append("a component with no licence at all should stop the build")

        _, entries, _, _, _ = build(
            graph_with([("recorder-core", "0.1.16", "Apache-2.0")]), roots
        )
        if entries:
            failures.append("our own crates should not be listed as third-party")

    for failure in failures:
        print(f"::error title=Third-party notices::{failure}")
    if failures:
        return 1
    print("The notice writer answers all 4 cases correctly.")
    return 0


def main():
    if "--selftest" in sys.argv[1:]:
        return selftest()
    target = None
    arguments = []
    rest = sys.argv[1:]
    index = 0
    while index < len(rest):
        if rest[index] == "--target":
            # The triple is this flag's value. Read as a positional it would be taken for
            # the output path and the file would be written under a target's name.
            if index + 1 >= len(rest):
                print("--target needs a triple after it", file=sys.stderr)
                return 2
            target = rest[index + 1]
            index += 2
            continue
        if not rest[index].startswith("--"):
            arguments.append(rest[index])
        index += 1
    if len(arguments) != 1:
        print("Usage: third-party-notices.py <output> [--target <triple>]", file=sys.stderr)
        return 2
    output = arguments[0]
    roots = registry_roots()
    if not roots:
        print(
            "::error title=Third-party notices::The cargo registry cache is empty, so no "
            "crate's own licence text can be read. Run this after the build, not before.",
            file=sys.stderr,
        )
        return 1
    try:
        metadata = graph(target)
    except FileNotFoundError:
        print(
            "::error title=Third-party notices::cargo is not on the path, so the graph "
            "cannot be read. This runs in the build job, after the build.",
            file=sys.stderr,
        )
        return 1
    except subprocess.CalledProcessError as failure:
        print(
            "::error title=Third-party notices::cargo metadata refused to read the graph. "
            "With --locked it refuses when Cargo.lock does not match the manifests, which "
            "is the same thing that would fail the build itself.",
            file=sys.stderr,
        )
        print(failure.stderr, file=sys.stderr)
        return 1
    body, entries, carried, quoted, missing = build(metadata, roots)
    for entry in missing:
        print(
            f"::error title=Third-party notices::{entry} has no licence text and no SPDX "
            "expression, so this archive cannot say what its terms are.",
            file=sys.stderr,
        )
    if missing:
        return 1
    Path(output).write_text(body, encoding="utf-8")
    print(
        f"{len(entries)} parts: {carried} carry their own text, {quoted} quoted from the "
        f"project, {len(entries) - carried - quoted} stating only an SPDX expression."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
