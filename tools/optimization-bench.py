"""Opt-in local experiments for allocator and compiler choices, using bench.py."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
SYSTEM = {
    "x86_64": ("/lib64/ld-linux-x86-64.so.2", "/usr/lib/x86_64-linux-gnu/libjemalloc.so.2"),
    "aarch64": ("/lib/ld-linux-aarch64.so.1", "/usr/lib/aarch64-linux-gnu/libjemalloc.so.2"),
}


def system_allocator():
    paths = SYSTEM.get(platform.machine()) if sys.platform == "linux" else None
    if not paths or not all(Path(p).is_file() for p in paths):
        return None
    return paths


def doctor():
    rustc = shutil.which("rustc")
    report = {"rustc": rustc, "allocator_paths": system_allocator()}
    major = ""
    if rustc:
        info = subprocess.check_output([rustc, "-vV"], text=True)
        report["rustc_version"] = info.strip()
        match = re.search(r"LLVM version: (\d+)", info)
        major = match.group(1) if match else ""
        target = Path(subprocess.check_output([rustc, "--print", "target-libdir"], text=True).strip())
        report["profiler_runtime"] = any(target.glob("libprofiler_builtins-*.rlib"))
        report["llvm-profdata"] = shutil.which(str(target.parent / "bin" / "llvm-profdata"))
    for tool in ("llvm-profdata", "llvm-bolt", "merge-fdata", "perf2bolt"):
        report[tool] = report.get(tool) or shutil.which(f"{tool}-{major}") or shutil.which(tool)
    print(json.dumps(report, indent=2))


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def launcher(directory, name, command):
    path = directory / name
    path.write_text('#!/bin/sh\nexec ' + shlex.join(command) + ' "$@"\n')
    path.chmod(0o700)
    return path


def run(args, root):
    binary = args.binary.resolve(strict=True)
    oracle = args.oracle.resolve(strict=True)
    # Explicit environment keeps project configuration, credentials and
    # allocator selection out of the parent and the npm control process.
    env = {"PATH": os.environ["PATH"], "HOME": str(root), "TMPDIR": str(root),
           "NPM_CONFIG_USERCONFIG": str(root / "user.npmrc"),
           "NPM_CONFIG_GLOBALCONFIG": str(root / "global.npmrc")}
    info = {"experiment": args.mode, "machine": platform.machine(),
            "binary_sha256": digest(binary), "oracle_sha256": digest(oracle)}
    baseline = binary
    candidate = binary
    if args.mode in ("allocator", "allocator-project"):
        paths = system_allocator()
        if not paths:
            raise SystemExit("Requires glibc and the system jemalloc library on Linux x86_64 or aarch64")
        loader, jemalloc = paths
        # Apply the alternate library to this executable only. No preload
        # environment variable is exported or inherited by child commands.
        for label, options in (("baseline", []), ("candidate", ["--preload", jemalloc])):
            command = [loader, *options]
            mapped = subprocess.check_output([*command, "--list", binary], text=True, env=env)
            if "libc.so.6" not in mapped or ("libjemalloc.so" in mapped) != bool(options):
                raise SystemExit(f"Could not verify allocator libraries for {label}")
            wrapper = launcher(root, label, [*command, str(binary)])
            if options:
                candidate = wrapper
            else:
                baseline = wrapper
        info.update(loader=loader, jemalloc=jemalloc, jemalloc_sha256=digest(Path(jemalloc)))
        if args.mode == "allocator-project":
            # Keep npm outside both dynamic loader wrappers. The replay
            # validates pinned inputs, both locks and every installed entry.
            print(json.dumps(info), flush=True)
            subprocess.run([sys.executable, HERE / "bench-project.py", candidate, oracle,
                            args.project, args.inputs, args.inputs / "cache", "--runs",
                            str(args.runs), "--baseline", baseline], env=env, check=True)
            if digest(binary) != info["binary_sha256"] or digest(Path(jemalloc)) != info["jemalloc_sha256"]:
                raise SystemExit("Allocator binary or library changed during replay")
            return
    elif args.mode == "compare":
        candidate = args.candidate.resolve(strict=True)
        info["candidate_sha256"] = digest(candidate)
    elif args.mode == "train":
        try:
            args.profiles.mkdir(parents=True, exist_ok=False)
        except FileExistsError:
            raise SystemExit("Use a new profile directory to avoid mixing training runs.") from None
        # Only the instrumented binary receives a profile output location.
        profile = args.profiles.resolve() / "mod-%m-%p.profraw"
        candidate = launcher(root, "training", ["env", f"LLVM_PROFILE_FILE={profile}", str(binary)])
    command = [sys.executable, HERE / "bench.py", candidate, oracle, "--resources",
               "--count", str(args.count), "--runs", str(args.runs), "--origins", str(args.origins),
               "--extra-files", str(args.extra_files), "--file-bytes", str(args.file_bytes)]
    if args.unique is not None:
        command.extend(["--unique", str(args.unique)])
    if args.mode != "train":
        command.extend(["--baseline", baseline])
    print(json.dumps(info), flush=True)
    output = subprocess.check_output(command, env=env, text=True)
    for line in output.splitlines():
        result = json.loads(line)
        expected = 0 if result["warm"] else result["unique"]
        if result["cli"] == "baseline" and any(n != expected for n in result["requests"]):
            raise SystemExit("Baseline archive request count differs from the fixture")
        print(line)
    if args.mode == "train":
        profiles = list(args.profiles.glob("mod-*.profraw"))
        if not profiles or any(p.stat().st_size == 0 for p in profiles):
            raise SystemExit("No usable raw profiles. Check the instrumented binary and profile runtime.")
        print(json.dumps({"raw_profiles": len(profiles)}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="mode", required=True)
    commands.add_parser("doctor", help="Report local LLVM tools and allocator paths")
    for mode in ("allocator", "allocator-project", "train", "compare"):
        sub = commands.add_parser(mode)
        sub.add_argument("binary", type=Path)
        sub.add_argument("oracle", type=Path)
        if mode == "allocator-project":
            sub.add_argument("project", choices=("typicode/lowdb", "actions/checkout"))
            sub.add_argument("inputs", type=Path, help="Pinned files and dedicated cache/ directory")
            sub.add_argument("--runs", type=int, choices=range(2, 11, 2), default=6)
            continue
        if mode == "compare":
            sub.add_argument("candidate", type=Path)
        if mode == "train":
            sub.add_argument("profiles", type=Path, help="New directory for raw profiles")
        sub.add_argument("--count", type=int, default=32 if mode == "train" else 64)
        sub.add_argument("--unique", type=int)
        sub.add_argument("--origins", type=int, choices=(1, 2), default=1)
        sub.add_argument("--extra-files", type=int, default=2 if mode == "train" else 4)
        sub.add_argument("--file-bytes", type=int, default=1024 if mode == "train" else 4096)
        sub.add_argument("--runs", type=int, default=1 if mode == "train" else 3)
    args = parser.parse_args()
    if args.mode == "doctor":
        doctor()
    else:
        with tempfile.TemporaryDirectory(prefix="mod-experiment-") as directory:
            run(args, Path(directory))


if __name__ == "__main__":
    main()
