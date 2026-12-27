"""Check the complete SBOM snapshots against npm's pinned JSON schemas."""
import argparse
import json
from pathlib import Path
import subprocess
import tomllib

from jsonschema import Draft7Validator
from referencing import Registry, Resource

root = Path(__file__).resolve().parents[1]
cli = root / "crates/cli"
revision = tomllib.loads((cli / "Cargo.toml").read_text())["package"]["metadata"]["upstream"]["revision"]
parser = argparse.ArgumentParser()
parser.add_argument("--upstream", type=Path, default=root.parent / "upstream")
args = parser.parse_args()
repo = args.upstream / "cli"
if not (repo / ".git").exists():
    repo = args.upstream / "references/cli"


def schema(path):
    return json.loads(subprocess.check_output([
        "git", "-C", repo, "show", f"{revision}:test/schemas/{path}.schema.json"
    ]))


# Resolve every external reference locally, even when a schema declares HTTP IDs.
registry = Registry()
for dependency in ("cyclonedx/jsf-0.82", "cyclonedx/spdx"):
    document = schema(dependency)
    registry = registry.with_resource(document["$id"], Resource.from_contents(document))

for kind, path in [("cyclonedx", "cyclonedx/bom-1.5"), ("spdx", "spdx/spdx-2.3")]:
    validator = Draft7Validator(schema(path), registry=registry,
                                format_checker=Draft7Validator.FORMAT_CHECKER)
    cases = json.loads((cli / f"tests/fixtures/{kind}.json").read_text())
    count = 0
    for case in cases:
        # The raw Git qualifier test only asserts the encoded purl.
        if case["name"].startswith("git url with special chars"):
            continue
        try:
            validator.validate(case["expected"])
        except Exception as error:
            raise ValueError(f"{kind} line {case['line']}: {case['name']}") from error
        count += 1
    if not count:
        raise ValueError(f"Missing {kind} snapshots")
    print(f"{kind}: {count} valid snapshots")
