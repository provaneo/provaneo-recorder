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

A component with neither stops the build, and so does a component whose package carries no
text while its SPDX expression does. An archive that silently carried fewer notices than the
binary has parts would be worse than one that carries none, because it would look complete.
Naming a licence is not carrying it: a reader who has only the name has to go and find the
text somewhere else, which is the thing the licences ask us to spare them.

It walks out from the published binary's own package rather than over the whole workspace,
following the dependencies it is built from and leaving the dev-dependencies and the other
members' dependencies alone, so each archive names the parts in that archive's binary and no
others. Run it after the build, which is what unpacks the sources it reads.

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

# The package the release builds: `cargo build -p recorder`. The graph is walked out from
# here, so what the file names and what the binary is made of are the same list.
BINARY = "recorder"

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
    # UTF-8 explicitly. `text=True` alone decodes with the platform's preferred
    # encoding, which on Windows is cp1252: byte 0x81 appears in the locked graph,
    # cp1252 has no character for it, the reader thread dies, stdout arrives as None,
    # and it surfaces as a TypeError about None rather than as an encoding problem.
    # That is what killed both Windows legs of the v0.1.17 release, which therefore
    # published nothing. cargo emits UTF-8 on every platform.
    answer = subprocess.run(
        command, capture_output=True, text=True, encoding="utf-8", check=True
    )
    return json.loads(answer.stdout)


def built_into(metadata, root=BINARY):
    """The packages the binary is built from: its own, and what it reaches that is not a
    dev-dependency. Walked rather than taken whole, because the workspace holds members
    this archive does not carry and tests that are never shipped."""
    nodes = {node["id"]: node for node in (metadata.get("resolve") or {}).get("nodes", [])}
    starts = [
        package["id"]
        for package in metadata.get("packages", [])
        if package.get("name") == root
    ]
    if not starts:
        raise LookupError(root)
    seen = set()
    pending = list(starts)
    while pending:
        identifier = pending.pop()
        if identifier in seen:
            continue
        seen.add(identifier)
        for dependency in nodes.get(identifier, {}).get("deps", []):
            kinds = dependency.get("dep_kinds") or [{"kind": None}]
            # A dependency reached only as a dev-dependency builds the tests and is in no
            # archive. One reached any other way is either in the binary or made it.
            if all(kind.get("kind") == "dev" for kind in kinds):
                continue
            pending.append(dependency["pkg"])
    return seen


def components(metadata):
    members = set(metadata.get("workspace_members", []))
    inside = built_into(metadata)
    for package in metadata.get("packages", []):
        if package.get("id") not in inside:
            continue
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

        def graph_with(parts, dev=(), root=BINARY):
            """A graph whose binary depends on every part given, and on `dev` only for its
            tests. The walk is the thing under test, so the resolve nodes are real."""
            packages = [{"id": f"{root} 0.0.0", "name": root, "version": "0.0.0"}]
            packages += [
                {"id": f"{n} {v}", "name": n, "version": v, "license": e}
                for n, v, e in list(parts) + list(dev)
            ]
            deps = [
                {"pkg": f"{n} {v}", "dep_kinds": [{"kind": None}]} for n, v, _ in parts
            ]
            deps += [
                {"pkg": f"{n} {v}", "dep_kinds": [{"kind": "dev"}]} for n, v, _ in dev
            ]
            return {
                "workspace_members": [f"{root} 0.0.0"],
                "packages": packages,
                "resolve": {"nodes": [{"id": f"{root} 0.0.0", "deps": deps}]},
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

        # The floor. A package that states MIT and ships no text used to be written out as
        # a line naming the licence, which reads as complete and is not.
        _, _, _, _, missing = build(graph_with([("named", "1.0.0", "MIT")]), roots)
        if missing != ["named 1.0.0"]:
            failures.append("a licence named but not carried should stop the build")

        _, entries, _, _, _ = build(
            graph_with([("recorder-core", "0.1.16", "Apache-2.0")]), roots
        )
        if entries:
            failures.append("our own crates should not be listed as third-party")

        # The narrowing. A dev-dependency builds the tests and is in no archive.
        _, entries, _, _, _ = build(
            graph_with(
                [("withtext", "1.0.0", "MIT")], dev=[("onlyfortests", "2.0.0", "MIT")]
            ),
            roots,
        )
        if [name for name, _, _ in entries] != ["withtext"]:
            failures.append("a dev-dependency should not be in the archive's notices")

        try:
            build({"workspace_members": [], "packages": [], "resolve": {"nodes": []}}, roots)
        except LookupError:
            pass
        else:
            failures.append("a graph with no binary to walk out from should be refused")

    for failure in failures:
        print(f"::error title=Third-party notices::{failure}")
    if failures:
        return 1
    print("The notice writer answers all 7 cases correctly.")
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
    # The graph first, then the cache it left behind: reading the graph is itself what
    # unpacks a crate cargo has only downloaded, so asking about the cache before cargo
    # has resolved anything would refuse a run that was going to work.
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
    roots = registry_roots()
    if not roots:
        print(
            "::error title=Third-party notices::The cargo registry cache holds no unpacked "
            "crate, so no package's own licence text can be read. This runs after the "
            "build, which is what unpacks them.",
            file=sys.stderr,
        )
        return 1
    try:
        body, entries, carried, quoted, missing = build(metadata, roots)
    except LookupError:
        print(
            f"::error title=Third-party notices::No package named {BINARY} is in the graph, "
            "so there is no binary to walk out from. If the package has been renamed, "
            "BINARY in this script has to be renamed with it.",
            file=sys.stderr,
        )
        return 1
    for entry in missing:
        print(
            f"::error title=Third-party notices::{entry} carries no licence or notice text "
            "in its own package, so this archive would name its terms without carrying "
            "them. Read the project's notice, then add it to QUOTED in this script with "
            "the address it was read from. If the cache has no source for it, the build "
            "did not compile it and this file should not be naming it.",
            file=sys.stderr,
        )
    if missing:
        return 1
    Path(output).write_text(body, encoding="utf-8")
    print(
        f"{len(entries)} parts in the binary: {carried} carry their own text, "
        f"{quoted} quoted from the project."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
