#!/usr/bin/env python3
"""Write the release's bill of materials, in CycloneDX form, from the locked graph.

It exists for somebody who holds a download and wants to know what is inside it without
asking us: a security team checking whether an advisory touches them, or a buyer's
engineer reading the dependencies before the contract. They should not have to clone the
repository, install Rust and resolve the graph themselves to find out.

Read from `cargo metadata --locked`, so it describes the graph this release was built
from rather than the graph a fresh resolve would give today. It therefore has to run in
the same checkout as the build, with the reader beside it, and not in the publish job.

Usage: sbom.py <version> <output path>
"""
import json
import subprocess
import sys


def locked_graph() -> dict:
    result = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(result.stdout)


def component(package: dict) -> dict:
    entry = {
        "type": "library",
        "name": package["name"],
        "version": package["version"],
        "purl": f"pkg:cargo/{package['name']}@{package['version']}",
        "scope": "required",
    }
    if package.get("license"):
        entry["licenses"] = [{"expression": package["license"]}]
    if package.get("repository"):
        entry["externalReferences"] = [{"type": "vcs", "url": package["repository"]}]
    return entry


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__.strip().splitlines()[-1], file=sys.stderr)
        return 2
    version, out_path = sys.argv[1], sys.argv[2]

    graph = locked_graph()
    members = set(graph["workspace_members"])
    packages = sorted(
        (pkg for pkg in graph["packages"] if pkg["id"] not in members),
        key=lambda pkg: (pkg["name"], pkg["version"]),
    )

    document = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "name": "provaneo-recorder",
                "version": version,
                "purl": f"pkg:cargo/provaneo-recorder@{version}",
            }
        },
        "components": [component(pkg) for pkg in packages],
    }

    with open(out_path, "w", encoding="utf-8") as handle:
        json.dump(document, handle, indent=2, sort_keys=True)
        handle.write("\n")
    print(f"{len(packages)} dependencies written to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
