"""Compare clean frozen install plans on the pinned npm CLI workspace manifests."""
from itertools import combinations
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

binary, oracle, checkout = map(lambda p: Path(p).resolve(), sys.argv[1:])
reference = "7acc37758c66bd6c7fb04d80e21b61c2e886a71a"
assert subprocess.check_output(["git", "-C", checkout, "rev-parse", "HEAD"],
                               text=True).strip() == reference


def plan(command, flags):
    output = subprocess.check_output(command + ["ci", "--dry-run", "--json", "--offline",
                                     "--ignore-scripts", "--no-audit", "--no-fund"] + flags,
                                     cwd=root, text=True, timeout=90)
    report = json.loads(output)
    assert report["changed"] == report["removed"] == 0
    assert report["added"] == len(report["add"])
    assert not (root / "node_modules").exists()
    assert (root / "package-lock.json").read_bytes() == original
    return sorted((item["name"], item.get("version", ""), str(Path(item["path"]).relative_to(root)))
                  for item in report["add"])


# The npm repository tracks a partial node_modules tree for bootstrapping.
# Copy only manifests to measure the plan for a clean checkout.
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    for path in [checkout / "package.json", checkout / "package-lock.json",
                 *(checkout / folder / "package.json" for folder in ("docs", "smoke-tests", "mock-globals", "mock-registry")),
                 *checkout.glob("workspaces/*/package.json")]:
        dest = root / path.relative_to(checkout)
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, dest)
    original = (root / "package-lock.json").read_bytes()
    omit = ("dev", "optional", "peer")
    for group in (items for size in range(len(omit) + 1) for items in combinations(omit, size)):
        flags = [f"--omit={kind}" for kind in group]
        expected = plan(["node", str(oracle)], flags)
        actual = plan([str(binary)], flags)
        assert actual == expected, (flags, len(actual), len(expected),
                                    sorted(set(actual) - set(expected))[:8],
                                    sorted(set(expected) - set(actual))[:8])
        print("Matched", len(actual), "package paths, names and versions", flags)
