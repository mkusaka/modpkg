#!/usr/bin/env python3
"""Check the complete tap-with-yarn-lock manifest projection against pinned npm/cli."""

import argparse
import io
import json
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
ARBORIST = ROOT / "crates/arborist"
INPUT = ARBORIST / "tests/fixtures/shrinkwrap-extra/tap-input.json"
MANIFEST = re.compile(r"(?:node_modules/(?:@[^/]+/)?[^/]+/)*package\.json")
FIELDS = (
    "name", "version", "dependencies", "optionalDependencies", "peerDependencies",
    "bin", "engines", "bundleDependencies", "funding", "license", "os", "directories", "man",
)


def project(package):
    result = {key: package[key] for key in FIELDS if key in package}
    scripts = {
        key: value for key, value in package.get("scripts", {}).items()
        if key in ("preinstall", "install", "postinstall")
    }
    if scripts:
        result["scripts"] = scripts
    return result


def manifests(repo, revision, prefix):
    # Discover locations independently of the checked-in input and expected lock.
    git = ["git", "-C", repo]
    tree = subprocess.check_output([*git, "ls-tree", "-rz", revision, "--", prefix])
    blobs = {}
    for entry in tree.split(b"\0"):
        if not entry:
            continue
        info, path = entry.split(b"\t", 1)
        relative = path.decode().removeprefix(prefix)
        if not MANIFEST.fullmatch(relative):
            continue
        mode, kind, oid = info.split()
        if kind != b"blob" or mode not in (b"100644", b"100755"):
            raise ValueError(f"Expected a regular manifest at {relative}")
        blobs[relative.rpartition("/")[0]] = oid

    if "" not in blobs or len(blobs) != 393:
        raise ValueError(f"Expected the root and 392 dependencies at {prefix}, found {len(blobs)} manifests")
    batch = io.BytesIO(subprocess.check_output(
        [*git, "cat-file", "--batch"], input=b"".join(oid + b"\n" for oid in blobs.values())
    ))
    packages = {}
    for location, oid in blobs.items():
        header = batch.readline().split()
        if len(header) != 3 or header[:2] != [oid, b"blob"]:
            raise ValueError(f"Missing manifest blob for {location or '<root>'}")
        data = batch.read(int(header[2]))
        if batch.read(1) != b"\n":
            raise ValueError(f"Incomplete manifest blob for {location or '<root>'}")
        packages[location] = project(json.loads(data))
    return dict(sorted(packages.items()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--upstream", type=Path, default=ROOT.parent / "upstream")
    args = parser.parse_args()
    cargo = tomllib.loads((ARBORIST / "Cargo.toml").read_text(encoding="utf-8"))
    meta = cargo["package"]["metadata"]["upstream"]
    name = meta["repository"].split("/")[-1]
    repo = args.upstream / name
    if not (repo / ".git").exists():
        repo = args.upstream / "references" / name
    prefix = f"{meta['path']}/test/fixtures/tap-with-yarn-lock/"
    expected = manifests(repo, meta["revision"], prefix)
    actual = INPUT.read_text(encoding="utf-8")
    if actual != json.dumps(expected, ensure_ascii=False, indent=2) + "\n":
        saved = json.loads(actual)
        for location in sorted(expected.keys() | saved.keys()):
            if expected.get(location) != saved.get(location):
                raise SystemExit(f"{INPUT.name} differs at {location or '<root>'}")
        raise SystemExit(f"{INPUT.name} field order or formatting differs")
    print(f"Verified {len(expected)} tap manifests against {name}@{meta['revision']}")


if __name__ == "__main__":
    main()
