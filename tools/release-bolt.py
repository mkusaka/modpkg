"""Run the distro BOLT experiment on disposable Linux x86-64 release builds."""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import runpy
import shutil
import sys
import tempfile


HERE = Path(__file__).resolve().parent
driver = runpy.run_path(str(HERE / "release-optimizations.py"))
run = driver["run"]
capture = driver["capture"]
report = driver["report"]
digest = driver["TOOLS"]["digest"]


def compare(work, args):
    def build(name, flag=None):
        # Relink the CLI alone. Both executables use identical dependencies.
        command = ["cargo", "rustc", "--release", "--locked", "--target-dir", work / "target",
                   "-p", "modpkg-cli", "--bin", "mod"]
        if flag:
            command.extend(["--", flag, "-Cstrip=none"])
        run(*command, cwd=HERE.parent)
        output = work / name
        shutil.copy2(work / "target/release/mod", output)
        report(build=name, bytes=output.stat().st_size, sha256=digest(output))
        if flag:
            sections = capture("readelf", "-SW", output)
            if not re.search(r"\.rela?\.text\s", sections) or ".symtab " not in sections:
                raise RuntimeError("missing .text relocations or symbols")
            run(sys.executable, driver["PROBE"], "compare", work / "base", args.oracle, output,
                "--count", "5", "--unique", "2", "--runs", "1")
        return output

    report(rustc=capture("rustc", "-vV"))
    base = build("base")
    if args.seed_projects:
        args.projects = driver["seed_projects"](work, args.oracle)
        # Check the seed independently with the stock binary. Keep this
        # project and the checkout oracle out of the instrumentation run.
        driver["project"](base, args, "typicode/lowdb", 1)
    driver["bolt"](work, base, build, args)
    profiles = sorted(work.glob("cli.fdata*"))
    merged = (work / "merged.fdata").stat().st_size
    candidate = work / "bolt"
    if len(profiles) < 2 or not merged or digest(candidate) == digest(work / "relocs"):
        raise RuntimeError("expected cold and offline profiles and a rewritten ELF")
    report(raw_profiles=len(profiles), merged_bytes=merged,
           release_bytes=base.stat().st_size, rewritten_bytes=candidate.stat().st_size)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="Packaged /usr/lib/llvm-N directory")
    parser.add_argument("oracle", type=Path)
    projects = parser.add_mutually_exclusive_group()
    projects.add_argument("--projects", type=Path, help="Optional pre-seeded offline projects")
    projects.add_argument("--seed-projects", action="store_true",
                          help="Seed pinned project caches before offline evaluation")
    parser.add_argument("--runs", type=int, choices=range(1, 11), default=5)
    args = parser.parse_args()
    if sys.platform != "linux" or platform.machine() != "x86_64":
        parser.error("requires a Linux x86-64 runner")
    args.oracle = args.oracle.resolve(strict=True)
    metadata = json.loads((args.oracle.parent.parent / "package.json").read_text(encoding="utf-8"))
    if args.oracle.name != "npm-cli.js" or (metadata["name"], metadata["version"]) != ("npm", "12.2.3"):
        parser.error("expected npm 12.2.3 bin/npm-cli.js")
    root = args.root.resolve(strict=True)
    for tool in ("llvm-bolt", "merge-fdata"):
        if not os.access(root / "bin" / tool, os.X_OK):
            parser.error(f"missing executable {tool}")
    if not (root / "lib/libbolt_rt_instr.a").is_file():
        parser.error("missing BOLT instrumentation runtime")
    os.environ["PATH"] = str(root / "bin") + os.pathsep + os.environ["PATH"]
    with tempfile.TemporaryDirectory(prefix="mod-bolt-") as directory:
        compare(Path(directory).resolve(), args)


if __name__ == "__main__":
    main()
