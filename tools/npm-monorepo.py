"""Compare frozen plans and lock-only installs on the pinned npm CLI workspace manifests."""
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
def copy_manifests(root):
    for path in [checkout / "package.json", checkout / "package-lock.json",
                 *(checkout / folder / "package.json" for folder in ("docs", "smoke-tests", "mock-globals", "mock-registry")),
                 *checkout.glob("workspaces/*/package.json")]:
        dest = root / path.relative_to(checkout)
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, dest)


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    copy_manifests(root)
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

    # npm retains a previously locked optional peer conflict here. Verify
    # offline replay including formatting and the absence of new modules.
    for command in (["node", str(oracle)], [str(binary)]):
        for _ in range(2):
            subprocess.run(command + ["install", "--package-lock-only", "--offline",
                           "--ignore-scripts", "--no-audit", "--no-fund",
                           "--cache", str(root / "empty-cache")], cwd=root, check=True,
                           stdout=subprocess.PIPE, timeout=90)
            assert (root / "package-lock.json").read_bytes() == original
            assert not (root / "node_modules").exists()
    print("Repeated lock-only installs preserved all", len(original), "bytes")

# Dropping peer-only branches rewrites the lock. Compare independent fresh
# installs against npm, then verify that both rewritten locks are stable.
with tempfile.TemporaryDirectory() as tmp:
    projects = [Path(tmp).resolve() / client for client in ("npm", "mod")]
    for project in projects:
        copy_manifests(project)
    previous = original
    for replay in range(2):
        locks = []
        for project, command in zip(projects, (["node", str(oracle)], [str(binary)])):
            subprocess.run(command + ["install", "--package-lock-only", "--legacy-peer-deps",
                           "--offline", "--ignore-scripts", "--no-audit", "--no-fund",
                           "--cache", str(project / "empty-cache")], cwd=project, check=True,
                           stdout=subprocess.PIPE, timeout=90)
            assert not (project / "node_modules").exists()
            locks.append((project / "package-lock.json").read_bytes())
        expected, actual = locks
        assert actual == expected, (replay, len(actual), len(expected))
        if replay:
            assert expected == previous, "Legacy peer lock changed on replay"
        else:
            assert len(json.loads(expected)["packages"]) < len(json.loads(original)["packages"])
        previous = expected
    print("Matched legacy peer lock rewrite and replay across all", len(previous), "bytes")


def pack_workspace(directory, command):
    args = ["pack", "--ignore-scripts", "--offline", "--json"]
    report = json.loads(subprocess.check_output(command + args, cwd=directory, timeout=90))
    name = json.loads((directory / "package.json").read_text())["name"]
    assert list(report) == [name], (directory.name, list(report))
    archives = list(directory.glob("*.tgz"))
    assert len(archives) == 1, (directory.name, archives)
    archive = archives[0]
    assert archive.name == report[name]["filename"]
    data = archive.read_bytes()
    archive.unlink()
    return report[name], data


# A standalone copy avoids workspace inference and leaves the checkout intact.
# Compare both the compressed file and the CLI's metadata for every member.
with tempfile.TemporaryDirectory() as destination:
    members = sorted((checkout / "workspaces").glob("*/package.json"))
    assert len(members) == 12
    for manifest in members:
        with tempfile.TemporaryDirectory(dir=destination) as tmp:
            path = Path(tmp) / manifest.parent.name
            shutil.copytree(manifest.parent, path, symlinks=True,
                            ignore=shutil.ignore_patterns("node_modules"))
            info, expected = pack_workspace(path, ["node", str(oracle)])
            result, actual = pack_workspace(path, [str(binary)])
            assert actual == expected, (path.name, len(actual), len(expected))
            assert result == info, (path.name, [key for key in set(info) | set(result)
                                                if info.get(key) != result.get(key)])
            print("Matched", path.name, "pack metadata and", len(actual), "gzip bytes")
