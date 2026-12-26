"""Inventory upstream files without claiming test parity from matched filenames."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import tomllib
import json

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("--fetch", action="store_true")
parser.add_argument("--upstream", type=Path, default=root.parent / "upstream")
parser.add_argument("--json", action="store_true")
args = parser.parse_args()


def run(directory, *argv):
    return subprocess.check_output(["git", "-C", directory, *argv], text=True).strip()


def prepare(entry):
    url, revision = entry
    path = args.upstream / url.split("/")[-1]
    if not (path / ".git").exists():
        path = args.upstream / "references" / url.split("/")[-1]
    if args.fetch and not (path / ".git").exists():
        path.mkdir(parents=True, exist_ok=True)
        run(path, "init", "-q")
        run(path, "remote", "add", "origin", url)
    if not (path / ".git").exists():
        return None
    if args.fetch and subprocess.run(["git", "-C", path, "cat-file", "-e", revision],
                                     stderr=subprocess.DEVNULL).returncode:
        run(path, "fetch", "-q", "--depth=1", url, revision)
        if revision.startswith("v"):
            run(path, "fetch", "-q", "--depth=1", url, "tag", revision)
    return path, run(path, "rev-parse", "--verify", revision + "^{commit}")


def inventory(crate, meta, repo):
    if repo is None:
        return {"crate": crate, "missing": True}
    directory, sha = repo
    prefix = meta.get("path", "")
    rev = sha + ":" + prefix if prefix else sha
    files = run(directory, "ls-tree", "-r", "--name-only", rev).splitlines()
    tests = [s for s in files if s.startswith("test/") and s.endswith((".js", ".cjs", ".mjs"))
             and "/fixtures/" not in s]
    sources = [s for s in files if (s.startswith(("lib/", "classes/", "functions/", "ranges/", "internal/")) or s == "index.js") and s.endswith(".js")]
    rust = root / "crates" / crate
    return {"crate": crate, "revision": sha, "upstream_sources": sources,
            "upstream_tests": tests,
            "rust_tests": sorted(str(p.relative_to(rust)) for p in (rust / "tests").rglob("*.rs"))}


metadata = {f.parent.name: tomllib.loads(f.read_text())["package"]["metadata"]["upstream"]
            for f in sorted((root / "crates").glob("*/Cargo.toml"))}
keys = {k: (v["repository"], v["revision"]) for k, v in metadata.items()}
references = sorted(set(keys.values()))
with ThreadPoolExecutor(max_workers=4) as pool:
    paths = dict(zip(references, pool.map(prepare, references)))
rows = [inventory(k, meta, paths[keys[k]]) for k, meta in metadata.items()]
if args.json:
    print(json.dumps(rows, indent=2))
else:
    print("Crate                       JS library files    JS test files   Rust integration files")
    for row in rows:
        if row.get("missing"):
            print(row["crate"], "missing reference (run --fetch)")
        else:
            print(f'{row["crate"]:28} {len(row["upstream_sources"]):16} {len(row["upstream_tests"]):16} {len(row["rust_tests"]):24}')
raise SystemExit(int(any(row.get("missing") for row in rows)))
