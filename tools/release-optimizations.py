"""Compare isolated Linux release builds. Never replace or publish the regular CLI."""
import argparse
import json
import os
from pathlib import Path
import platform
import runpy
import shutil
import subprocess
import sys
import tempfile


HERE = Path(__file__).resolve().parent
PROBE = HERE / "optimization-bench.py"
TOOLS = runpy.run_path(str(PROBE))


def report(**details):
    print(json.dumps(details), flush=True)


def run(*argv, **options):
    subprocess.run(argv, check=True, **options)


def capture(*argv):
    return subprocess.check_output(argv, text=True).strip()


def compiler(work):
    version = capture("rustc", "-vV")
    host = next(line.split()[1] for line in version.splitlines() if line.startswith("host:"))
    target = work / "target"
    rustlib = Path(capture("rustc", "--print", "target-libdir"))
    profdata = (rustlib.parent / "bin" / "llvm-profdata").resolve(strict=True)
    report(rustc=version, profdata=capture(profdata, "--version"))

    def build(name, flags=""):
        # Explicit --target excludes build scripts and host proc macros from
        # both profile phases. Reuse the same target directory for path stability.
        env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_ENCODED_RUSTFLAGS=flags)
        for key in ("RUSTFLAGS", "LLVM_PROFILE_FILE"):
            env.pop(key, None)
        run("cargo", "build", "--release", "--locked", "--bin", "mod",
            "--target", host, env=env, cwd=HERE.parent)
        output = work / name
        shutil.copy2(target / host / "release/mod", output)
        report(build=name, bytes=output.stat().st_size, sha256=TOOLS["digest"](output))
        return output

    return build, profdata


def compare(base, candidate, args):
    report(evaluation=candidate.name)
    run(sys.executable, HERE / "bench-startup.py", base, "--compare", candidate)
    # Two scoped registries and larger, unaliased archives. No evaluation
    # package name or archive was used by the single-registry training set.
    run(sys.executable, PROBE, "compare", base, args.oracle, candidate,
        "--origins", "2", "--count", "48", "--unique", "48",
        "--extra-files", "8", "--file-bytes", "16384", "--runs", str(args.runs))
    if args.projects:
        for binary in (base, candidate):
            project(binary, args, "actions/checkout", args.runs)


def project(binary, args, name, runs):
    inputs = args.projects / name
    run(sys.executable, HERE / "bench-project.py", binary, args.oracle,
        name, inputs, inputs / "cache", "--runs", str(runs))


def pgo(work, base, build, profdata, args):
    train = build("instrumented", f"-Cprofile-generate={work / 'generated'}")
    raw = work / "raw"
    run(sys.executable, PROBE, "train", train, args.oracle, raw,
        "--count", "16", "--unique", "8")
    if args.projects:
        profile = raw / "project-%m-%p.profraw"
        launcher = TOOLS["launcher"](work, "project-training", [
            "env", f"LLVM_PROFILE_FILE={profile}", str(train),
        ])
        project(launcher, args, "typicode/lowdb", 1)
        if not any(p.stat().st_size for p in raw.glob("project-*.profraw")):
            raise RuntimeError("missing project training data")
    merged = work / "merged.profdata"
    run(profdata, "merge", "-o", merged, *sorted(raw.glob("*.profraw")))
    run(profdata, "show", merged)
    candidate = build("pgo", f"-Cprofile-use={merged}")
    compare(base, candidate, args)


def bolt(work, base, build, args):
    if platform.machine() != "x86_64":
        report(skipped="BOLT", reason="only enabled on Linux x86_64")
        return
    for suffix in ["", *(f"-{major}" for major in range(23, 17, -1))]:
        optimizer = shutil.which("llvm-bolt" + suffix)
        merger = shutil.which("merge-fdata" + suffix)
        if optimizer and merger:
            break
    else:
        report(skipped="BOLT", reason="no installed llvm-bolt and merge-fdata pair")
        return
    report(optimizer=capture(optimizer, "--version"))
    relocs = build("relocs", "-Clink-arg=-Wl,--emit-relocs")
    train = work / "bolt-training"
    data = work / "cli.fdata"
    run(optimizer, relocs, "-o", train, "-instrument",
        f"--instrumentation-file={data}", "--instrumentation-file-append-pid")
    run(sys.executable, HERE / "bench.py", train, args.oracle,
        "--count", "16", "--unique", "8", "--runs", "1")
    profiles = sorted(work.glob("cli.fdata*"))
    if not profiles or not all(p.stat().st_size for p in profiles):
        raise RuntimeError("missing BOLT training data")
    merged = work / "merged.fdata"
    with merged.open("wb") as output:
        run(merger, *profiles, stdout=output)
    candidate = work / "bolt"
    run(optimizer, relocs, f"-data={merged}", "-o", candidate,
        "-reorder-blocks=ext-tsp", "-reorder-functions=hfsort+")
    report(build="bolt", bytes=candidate.stat().st_size, sha256=TOOLS["digest"](candidate))
    compare(base, candidate, args)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("oracle", type=Path)
    parser.add_argument("--runs", type=int, choices=range(1, 11), default=5)
    parser.add_argument("--projects", type=Path, help="Pinned offline project and cache root")
    args = parser.parse_args()
    if sys.platform != "linux":
        parser.error("requires a Linux host")
    args.oracle = args.oracle.resolve(strict=True)
    package = json.loads((args.oracle.parent.parent / "package.json").read_text(encoding="utf-8"))
    if args.oracle.name != "npm-cli.js" or (package["name"], package["version"]) != ("npm", "12.2.3"):
        parser.error("expected npm 12.2.3 bin/npm-cli.js")
    with tempfile.TemporaryDirectory(prefix="mod-compiler-") as directory:
        work = Path(directory).resolve()
        build, profdata = compiler(work)
        base = build("base")
        if TOOLS["system_allocator"]():
            for count in (12, 48):
                run(sys.executable, PROBE, "allocator", base, args.oracle,
                    "--count", str(count), "--runs", str(args.runs))
        else:
            report(skipped="jemalloc", reason="system loader or jemalloc unavailable")
        pgo(work, base, build, profdata, args)
        bolt(work, base, build, args)


if __name__ == "__main__":
    main()
