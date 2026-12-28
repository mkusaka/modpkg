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
        # Balance which native executable runs first on the held-out checkout.
        project(candidate, args, "actions/checkout", args.runs + args.runs % 2, baseline=base)


def seed_projects(work, oracle):
    # Fetch only pinned source revisions. Check both file digests before npm
    # sees the project, and keep the measurement process completely offline.
    harness = runpy.run_path(str(HERE / "bench-project.py"))
    root = work / "projects"
    home = work / "home"
    home.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(home), GIT_TERMINAL_PROMPT="0",
               npm_config_userconfig=str(home / ".npmrc"),
               npm_config_globalconfig=str(home / "global.npmrc"),
               npm_config_update_notifier="false")
    for name in ("typicode/lowdb", "actions/checkout"):
        revision = harness["PINS"][name][0]
        project = root / name
        project.mkdir(parents=True)
        with tempfile.TemporaryDirectory(dir=work) as tmp:
            repo = Path(tmp) / "repo"
            run("git", "init", "--bare", "-q", repo, env=env)
            git = ["git", "-C", repo]
            run(*git, "fetch", "--depth=1", f"https://github.com/{name}.git", revision, env=env)
            head = subprocess.check_output([*git, "rev-parse", "FETCH_HEAD"], env=env, text=True)
            if head.strip() != revision:
                raise ValueError(f"expected {name} at {revision}")
            for filename in harness["FILES"]:
                data = subprocess.check_output([*git, "show", f"{revision}:{filename}"], env=env)
                (project / filename).write_bytes(data)
            for filename, data in harness["inputs"](name, project).items():
                (Path(tmp) / filename).write_bytes(data)
            run("node", oracle, "ci", "--ignore-scripts", "--no-audit", "--no-fund",
                "--cache", project / "cache", cwd=tmp, env=env)
    return root


def project(binary, args, name, runs, *, baseline=None):
    inputs = args.projects / name
    options = ["--baseline", baseline] if baseline is not None else []
    run(sys.executable, HERE / "bench-project.py", binary, args.oracle,
        name, inputs, inputs / "cache", "--runs", str(runs), *options)


def allocator(base, args):
    if not TOOLS["system_allocator"]():
        report(skipped="jemalloc", reason="system loader or jemalloc unavailable")
        return
    for count in (12, 48):
        run(sys.executable, PROBE, "allocator", base, args.oracle,
            "--count", str(count), "--runs", str(args.runs))
    if args.projects:
        for name in ("typicode/lowdb", "actions/checkout"):
            run(sys.executable, PROBE, "allocator-project", base, args.oracle,
                name, args.projects / name, "--runs", str(args.runs + args.runs % 2))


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
    projects = parser.add_mutually_exclusive_group()
    projects.add_argument("--projects", type=Path, help="Pinned offline project and cache root")
    projects.add_argument("--seed-projects", action="store_true",
                          help="Download pinned project inputs and seed npm caches before training")
    args = parser.parse_args()
    if sys.platform != "linux":
        parser.error("requires a Linux host")
    args.oracle = args.oracle.resolve(strict=True)
    package = json.loads((args.oracle.parent.parent / "package.json").read_text(encoding="utf-8"))
    if args.oracle.name != "npm-cli.js" or (package["name"], package["version"]) != ("npm", "12.2.3"):
        parser.error("expected npm 12.2.3 bin/npm-cli.js")
    with tempfile.TemporaryDirectory(prefix="mod-compiler-") as directory:
        work = Path(directory).resolve()
        if args.seed_projects:
            args.projects = seed_projects(work, args.oracle)
        build, profdata = compiler(work)
        base = build("base")
        allocator(base, args)
        pgo(work, base, build, profdata, args)
        bolt(work, base, build, args)


if __name__ == "__main__":
    main()
