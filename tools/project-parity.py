"""Compare two clean project checkouts with lifecycle scripts enabled."""
import argparse
import json
from pathlib import Path
import runpy
import subprocess

tree = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))


def install(project, command):
    for path in ("package.json", "package-lock.json"):
        if not (project / path).is_file():
            raise ValueError(f"Missing {path} in {project}")
    if (project / "node_modules").is_symlink() or (project / "node_modules").exists():
        raise ValueError(f"Expected a clean checkout at {project}")
    subprocess.run([*command, "ci", "--no-fund", "--no-audit", "--foreground-scripts"],
                   cwd=project, check=True, timeout=360)
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", "package.json", "package-lock.json"],
                   cwd=project, check=True)
    return tree["snapshot"](project)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "oracle", "reference", "native"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    if args.reference.samefile(args.native):
        parser.error("Use distinct checkouts")
    heads = [subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=p).strip()
             for p in (args.reference, args.native)]
    if heads[0] != heads[1]:
        parser.error("Checkouts have different revisions")
    expected = install(args.reference, ["node", args.oracle.resolve()])
    actual = install(args.native, [args.binary.resolve()])
    print(json.dumps({"revision": heads[0].decode(), "npm": tree["summary"](expected),
                      "mod": tree["summary"](actual)}))
    if expected != actual:
        differences = sorted(k for k in expected.keys() | actual.keys()
                             if expected.get(k) != actual.get(k))
        raise SystemExit(f"{len(differences)} different entries, first 20: {differences[:20]}")


if __name__ == "__main__":
    main()
