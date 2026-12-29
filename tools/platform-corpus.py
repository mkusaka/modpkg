"""Replay a registry-only subset of the Linux corpus with the same strict comparator."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import platform
import re
import runpy
import sys
import tempfile
import time
from types import SimpleNamespace


HERE = Path(__file__).resolve().parent
PROJECTS = ("typicode/lowdb", "actions/checkout", "jquery/jquery")
compare = runpy.run_path(str(HERE / "tree-parity.py"))["compare"]


def selected(lines):
    pins = {}
    for line in lines:
        if not line.strip():
            continue
        name, revision = line.split()
        if name in PROJECTS:
            if name in pins or not re.fullmatch("[0-9a-f]{40}", revision):
                raise ValueError(f"Invalid or duplicate pin for {name}")
            pins[name] = revision
    if set(pins) != set(PROJECTS):
        raise ValueError("Missing platform corpus project")
    return [f"{name} {pins[name]}" for name in PROJECTS]


def replay(mod, npm, projects, base):
    archives = base / "archives"
    archives.mkdir()
    for project in projects:
        for mode in ("ci", "install", "production"):
            args = SimpleNamespace(mod=mod, npm=npm, cache=base / "cache", archives=archives,
                                   diffs=None, timings={}, install=mode == "install",
                                   production=mode == "production")
            row = dict(commit=os.getenv("GITHUB_SHA"), run_id=os.getenv("GITHUB_RUN_ID"),
                       platform=sys.platform, arch=platform.machine(), project=project,
                       command="install" if args.install else "ci",
                       omit=["dev"] if args.production else [], ignore_scripts=True, npm="12.2.3")
            started = time.monotonic()
            try:
                row.update(compare(args, project))
            except Exception as error:
                row["error"] = str(error)
            # Keep runner timings out of the reproducible comparison records.
            args.timings["total"] = time.monotonic() - started
            elapsed = " ".join(f"{key}={value:.3f}s" for key, value in args.timings.items())
            sys.stderr.write(f"Platform timing {project.split()[0]} {mode}: {elapsed}\n")
            sys.stderr.flush()
            yield row


def parallel_replay(mod, npm, projects, base):
    # Keep the three modes for each pin serial so they reuse the same
    # archive and cache. Each worker owns a separate project directory.
    def check(item):
        index, project = item
        root = base / str(index)
        root.mkdir()
        return list(replay(mod, npm, [project], root))

    # Start jQuery (over 20,000 files) first while the other worker handles
    # lowdb and checkout. Keep the original cache indices and report order.
    order = sorted(enumerate(projects), key=lambda item: not item[1].startswith("jquery/jquery "))
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = {index: pool.submit(check, (index, project)) for index, project in order}
        for index in range(len(projects)):
            yield from results[index].result()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mod", type=Path)
    parser.add_argument("npm", type=Path, help="Path to npm 12.2.3 bin/npm-cli.js")
    parser.add_argument("--jobs", type=int, choices=(1, 2), default=1)
    args = parser.parse_args()
    mod = args.mod.resolve(strict=True)
    npm = args.npm.resolve(strict=True)
    pkg = json.loads((npm.parent.parent / "package.json").read_text(encoding="utf-8"))
    if npm.name != "npm-cli.js" or pkg.get("name") != "npm" or pkg.get("version") != "12.2.3":
        parser.error("Expected npm 12.2.3 bin/npm-cli.js")
    projects = selected((HERE / "projects.txt").read_text(encoding="utf-8").splitlines())
    records = []
    started = time.monotonic()
    with tempfile.TemporaryDirectory() as tmp:
        run = parallel_replay if args.jobs == 2 else replay
        for row in run(mod, npm, projects, Path(tmp)):
            records.append(row)
            print(json.dumps(row, sort_keys=True), flush=True)
    elapsed = time.monotonic() - started
    print(f"Platform replay: {len(records)} rows, {args.jobs} worker(s), {elapsed:.1f}s", file=sys.stderr)
    if summary := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as output:
            print("### Platform installation comparison\n\n```jsonl", file=output)
            for row in records:
                print(json.dumps(row, sort_keys=True), file=output)
            print("```", file=output)
    return int(any("error" in row for row in records))


if __name__ == "__main__":
    raise SystemExit(main())
