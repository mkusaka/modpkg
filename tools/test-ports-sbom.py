"""Check the complete SBOM snapshots against npm's pinned JSON schemas."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tomllib

from jsonschema import Draft7Validator
from referencing import Registry, Resource

root = Path(__file__).resolve().parents[1]
cli = root / "crates/cli"
revision = tomllib.loads((cli / "Cargo.toml").read_text())["package"]["metadata"]["upstream"]["revision"]
parser = argparse.ArgumentParser()
parser.add_argument("--upstream", type=Path, default=root.parent / "upstream")
parser.add_argument("--reference", type=Path, help="Path to the pinned npm/cli checkout")
parser.add_argument("--rendered", choices=["spdx", "cyclonedx"],
                    help="Validate all rendered Rust reports of this format from stdin")
args = parser.parse_args()
repo = args.reference or args.upstream / "cli"
if not args.reference and not (repo / ".git").exists():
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
    if args.rendered and args.rendered != kind:
        continue
    validator = Draft7Validator(schema(path), registry=registry,
                                format_checker=Draft7Validator.FORMAT_CHECKER)
    cases = json.loads((cli / f"tests/fixtures/{kind}.json").read_text())
    # The raw Git qualifier test only asserts the encoded purl.
    cases = [case for case in cases if not case["name"].startswith("git url with special chars")]
    reports = json.load(sys.stdin) if args.rendered else [case["expected"] for case in cases]
    if not cases or not isinstance(reports, list) or len(reports) != len(cases):
        raise ValueError(f"Expected {len(cases)} complete {kind} snapshots")
    for case, report in zip(cases, reports, strict=True):
        try:
            validator.validate(report)
        except Exception as error:
            raise ValueError(f"{kind} line {case['line']}: {case['name']}") from error
    # A malformed report must be rejected, including in the native-output path.
    invalid = reports[0].copy()
    del invalid["bomFormat" if kind == "cyclonedx" else "spdxVersion"]
    if validator.is_valid(invalid):
        raise ValueError(f"{kind} schema accepted a report without its required format")
    print(f"{kind}: {len(reports)} valid snapshots")
