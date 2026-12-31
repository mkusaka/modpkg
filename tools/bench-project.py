"""Compare npm and mod ci in fresh directories from pinned projects.

Example: python3 tools/bench-project.py target/release/mod /oracle/bin/npm-cli.js \
    typicode/lowdb /checkout /seed-cache --runs 3

Supply a local checkout and an npm cache previously populated for this lock
and platform. Only the two pinned registry-only input files are copied.
Install scripts are disabled. The seed and checkout are never used as output
directories. --prime-bun explicitly primes a private Bun cache online, then
compares only offline installs with npm and mod. With --baseline, alternate two native clients after the npm
reference in each offline round. With --cold, measured runs use fresh empty caches and permit
registry requests after an offline parity check. Times include command startup and exclude snapshots and staging.
"""
import argparse
import contextlib
import base64
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import runpy
import shutil
import statistics
import stat
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
TREE = runpy.run_path(str(HERE / "tree-parity.py"))
NPM = "12.2.3"
FILES = ("package.json", "package-lock.json")
# Bind the inputs even when the source was unpacked without .git. Changing
# either pin requires reviewing the new lock for non-registry dependencies.
PINS = {
    "11ty/eleventy-navigation": (
        "c0f067b69d7b3c869aa68533a668780ebddeaf88",
        "5270e01a9461628b61964017835daacf3695a4be98659eb1c826780affab629c",
        "17436e5d1ddb25430fa7f413dafe58867d0cfe6972fb5004ce41486337336c3f",
    ),
    "typicode/lowdb": (
        "6a6a4398d6c9ee72459491d89c81b818fc26e949",
        "196edfb7a62aa79fe037ab6468bfe9f7634c07a380d727412e80721585957fa7",
        "6dff9257e8b551d4a48377a964a0bc9098ef58d5e7dd45bf55b2ce11ea40ed10",
    ),
    "actions/checkout": (
        "f548e57e544e1ff5a4c46bf1e1b8685f8e4a348a",
        "8b1127cee8fbd48ed687737f631f6e49a767a8e9484a87a7fb8fe913118d52c4",
        "4f8c64aa3807a20365c0b9c1ef4c4639549146a1ebd9ebe379e8fde1dff7938e",
    ),
}


def inputs(project, checkout):
    revision, *digests = PINS[project]
    lines = (HERE / "projects.txt").read_text(encoding="utf-8").splitlines()
    if [line.split() for line in lines if line.split()[:1] == [project]] != [[project, revision]]:
        raise ValueError(f"Review the benchmark pin for {project}")
    files = {}
    for name, digest in zip(FILES, digests, strict=True):
        path = checkout / name
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Expected a regular {name}")
        files[name] = path.read_bytes()
        if hashlib.sha256(files[name]).hexdigest() != digest:
            raise ValueError(f"{name} does not match {project} at {revision}")
    return files


def isolated(base, seed):
    cache = base / "cache"
    if seed is None:
        cache.mkdir(parents=True)
    else:
        shutil.copytree(seed, cache / "_cacache", symlinks=True)
        if any(p.is_symlink() for p in cache.rglob("*")):
            raise ValueError("Expected a dedicated cache without symlinks")
    home = base / "home"
    home.mkdir()
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "COMSPEC", "PATHEXT")
           if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), TMPDIR=str(home), TEMP=str(home),
               TMP=str(home), npm_config_offline="false" if seed is None else "true", npm_config_ignore_scripts="true",
               npm_config_update_notifier="false", npm_config_fetch_retries="0")
    for key in ("userconfig", "globalconfig"):
        path = home / key
        path.touch()
        env["npm_config_" + key] = str(path)
    return cache, env


def install_timeout(project):
    # Release job 162049824347 took 163 s for a median seeded npm ci
    # and exceeded 180 s cold. Give both clients the same bounded window.
    return 300 if sys.platform == "win32" and project == "actions/checkout" else 180


PHASES = ("npm", "npm:load", "command:ci", "idealTree", "reify", "reify:loadTrees",
          "reify:diffTrees", "reify:createSparse", "reify:unpack", "reify:build", "reify:save")


def phase_times(directory):
    """Keep aggregate timers only. Timers overlap; missing phases did not report a duration."""
    paths = list(directory.glob("*-timing.json"))
    if len(paths) != 1:
        raise ValueError(f"Expected one command timing report, found {len(paths)}")
    report = json.loads(paths[0].read_bytes())
    timers = report.get("timers") if isinstance(report, dict) else None
    if not isinstance(timers, dict) or "command:ci" not in timers:
        raise ValueError("Missing command:ci timer in timing report")
    selected = {key: timers[key] for key in PHASES if key in timers}
    if any(type(value) is not int or value < 0 for value in selected.values()):
        raise ValueError("Invalid command phase duration")
    return selected


def trial(command, files, state, project, *, timeout=180, bun=False, copy_backend=False,
          log_dir=None):
    cache, env = state
    for name, data in files.items():
        (project / name).write_bytes(data)
    args = [*command, "ci", "--cache", str(cache), "--ignore-scripts", "--no-audit", "--no-fund"]
    if bun:
        args = [*command, "install", "--no-save", "--ignore-scripts", "--cache-dir", str(cache)]
        if copy_backend:
            args.append("--backend=copyfile")
    if log_dir is not None:
        args.extend(["--timing", "--logs-dir", str(log_dir)])
    if env["npm_config_offline"] == "true":
        args.append("--offline")
    helper = [sys.executable, HERE / "measure-command.py"]
    if timeout != 180:
        helper.append(f"--timeout={timeout}")
    # Let the helper kill and reap its child before timing out the helper.
    sample = json.loads(subprocess.check_output(
        [*helper, *args], cwd=project, env=env, timeout=timeout + 15))
    if not isinstance(sample, dict):
        raise ValueError("Expected a project measurement object")
    elapsed = sample.get("elapsed_ms")
    if type(elapsed) not in (int, float) or not math.isfinite(elapsed) or elapsed <= 0:
        raise ValueError("Invalid project elapsed time")
    peak = sample.get("max_rss_bytes")
    if type(peak) is not int or peak <= 0:
        raise ValueError("Invalid project peak memory")
    if log_dir is not None:
        sample["phase_ms"] = phase_times(log_dir)
    # Compare process counters with logical bytes in the completed output.
    # Reuse the snapshot metadata outside the measured command.
    entries = TREE["snapshot"](project, module_totals=sample, allow_missing_hidden=bun)
    if type(sample.get("write_bytes")) is int:
        sample["write_minus_module_bytes"] = sample["write_bytes"] - sample["node_modules_bytes"]
    for name, data in files.items():
        if (project / name).read_bytes() != data:
            raise ValueError(f"Changed benchmark input: {name}")
    if bun and any(os.path.lexists(project / key) for key in ("bun.lock", "bun.lockb")):
        raise ValueError("Bun created a lock in the pinned npm project")
    if not bun and TREE["HIDDEN"] not in entries:
        raise ValueError("Missing hidden lock")
    return sample, entries


def seed_archives(seed, lock, entries):
    """Account for distinct installed pins after timing, including large snapshot candidates."""
    # Match cacache::verified::MEMORY_LIMIT. Count each archive once even
    # when aliases or nested copies reference it from multiple locations.
    limit = 4 * 1024 * 1024
    sizes = {}
    installed = unmatched = 0
    for location, package in json.loads(lock).get("packages", {}).items():
        if not location or location not in entries:
            continue
        installed += 1
        pin = package.get("integrity", "")
        algorithm, _, encoded = pin.partition("-")
        if algorithm not in ("sha1", "sha256", "sha384", "sha512") or len(pin.split()) != 1:
            unmatched += 1
            continue
        digest = base64.b64decode(encoded, validate=True)
        if len(digest) != hashlib.new(algorithm).digest_size:
            raise ValueError(f"Invalid archive pin for {location}")
        if pin in sizes:
            continue
        key = digest.hex()
        path = seed / "content-v2" / algorithm / key[:2] / key[2:4] / key[4:]
        if not path.is_file():
            unmatched += 1
            continue
        with path.open("rb") as source:
            if hashlib.file_digest(source, algorithm).digest() != digest:
                raise ValueError(f"Seed content differs from archive pin for {location}")
            sizes[pin] = os.fstat(source.fileno()).st_size
    large = [size for size in sizes.values() if size > limit]
    return dict(installed=installed, unmatched=unmatched, unique=len(sizes),
                archive_bytes=sum(sizes.values()), memory_limit=limit,
                large_count=len(large), large_bytes=sum(large))


def paired_changes(samples, runs, reference, candidate="mod"):
    """Subtract the reference in each round before taking the median."""
    by_pair = {(row["pair"], row["runner"]): row for row in samples}
    keys = ["elapsed_ms", "max_rss_bytes"]
    # Windows process I/O includes non-file handles. Unix block counters
    # have different units. Only compare complete sets within one job.
    for counters in (("read_operations", "write_operations", "read_bytes", "write_bytes"),
                     ("block_inputs", "block_outputs")):
        if any(key in row for key in counters for row in samples):
            for key in counters:
                if any(type(row.get(key)) is not int or row[key] < 0 for row in samples):
                    raise ValueError(f"Missing or invalid project I/O counter: {key}")
            keys.extend(counters)
    return {
        key: statistics.median(by_pair[i, candidate][key] - by_pair[i, reference][key]
                               for i in range(1, runs + 1))
        for key in keys
    }


def cache_links(cache, project, entries):
    """Count shared regular-file identities after timing, without following cache links."""
    ids = set()
    pending = [cache]
    while pending:
        with os.scandir(pending.pop()) as children:
            for child in children:
                if child.is_dir(follow_symlinks=False):
                    pending.append(child.path)
                elif child.is_file(follow_symlinks=False):
                    info = child.stat(follow_symlinks=False)
                    ids.add((info.st_dev, info.st_ino))
    files = linked = size = shared = 0
    for key, (mode, _) in entries.items():
        if (not key.startswith("node_modules/") or key == TREE["HIDDEN"]
                or not stat.S_ISREG(int(mode, 8))):
            continue
        info = (project / key).lstat()
        files += 1
        size += info.st_size
        if (info.st_dev, info.st_ino) in ids:
            linked += 1
            shared += info.st_size
    return dict(files=files, bytes=size, shared_files=linked, shared_bytes=shared)


def compare_entries(name, pair, expected, entries):
    reference = expected
    if name in ("bun", "bun-copy") and TREE["HIDDEN"] not in entries:
        reference = {key: value for key, value in expected.items() if key != TREE["HIDDEN"]}
    if entries != reference:
        changed = sorted(key for key in entries.keys() | reference.keys()
                         if entries.get(key) != reference.get(key))
        raise ValueError(f"{name} pair {pair}: {len(changed)} mismatches: {changed[:10]}")


class NativeExecutable:
    """Reject a concurrent rebuild rather than label early samples with the last build."""

    def __init__(self, path):
        self.path = path
        with path.open("rb") as source:
            self.stamp = self.identity(os.fstat(source.fileno()))
            self.digest = hashlib.file_digest(source, "sha256").hexdigest()
            self.require_stamp(source)
        self.check()

    @staticmethod
    def identity(info):
        if not stat.S_ISREG(info.st_mode) or not info.st_ino:
            raise ValueError("Benchmark executable file identity unavailable")
        return info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns

    def require_stamp(self, source):
        if self.identity(os.fstat(source.fileno())) != self.stamp:
            raise ValueError(f"Benchmark executable changed during replay: {self.path}")

    def check(self, *, contents=False):
        # Resolve the path afresh, but compare handle metadata throughout.
        # CPython 3.12 on Windows exposes different ctime and mode semantics
        # through pathname stat and fstat for the very same file. Do not
        # discard either field from the identity or hash a different file.
        # Handles are closed before the measured child starts.
        with self.path.open("rb") as source:
            self.require_stamp(source)
            if contents:
                if hashlib.file_digest(source, "sha256").hexdigest() != self.digest:
                    raise ValueError(f"Benchmark executable changed during replay: {self.path}")
                self.require_stamp(source)
        if contents:
            # Reopen after hashing so an atomic replacement of the path
            # cannot be hidden by the still-open descriptor of the old file.
            self.check()


def replay(mod, npm, project, checkout, cache, runs, *, cold=False, baseline=None, prime_bun=None,
           bun_copy_control=False, phase_timing=False):
    if not 1 <= runs <= 10:
        raise ValueError("Expected 1 to 10 measured pairs")
    TREE["pinned_npm"](npm)
    if prime_bun is not None and (baseline is not None or cold):
        raise ValueError("Bun comparison needs offline measured rounds without a native baseline")
    if bun_copy_control and (prime_bun is None or sys.platform != "linux"):
        raise ValueError("The cache inode control requires Linux and --prime-bun")
    if phase_timing and (prime_bun is not None or cold):
        raise ValueError("Phase timing requires offline npm-compatible commands")
    files = inputs(project, checkout)
    seed = cache / "_cacache"
    if seed.is_symlink() or not seed.is_dir():
        raise ValueError("Expected a prepopulated npm cache containing _cacache")
    commands = {"npm": ["node", npm], "mod": [mod]}
    if baseline is not None:
        if cold:
            raise ValueError("The native comparison requires offline mode")
        if baseline.samefile(mod):
            raise ValueError("Expected a separate baseline executable")
        commands["baseline"] = [baseline]
    native = {"mod": NativeExecutable(mod)}
    if baseline is not None:
        native["baseline"] = NativeExecutable(baseline)
    if prime_bun is not None:
        native["bun"] = NativeExecutable(prime_bun)
    timeout = install_timeout(project)
    expected = None
    samples = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        states = {name: isolated(root / name, seed) for name in commands}
        seeded_bun = None
        if prime_bun is not None:
            # An explicitly requested online prime creates a private Bun cache
            # here. Never mutate a caller's cache or import its absolute links.
            commands["bun"] = [prime_bun]
            cache_dir, offline_env = isolated(root / "bun", None)
            online_env = dict(offline_env)
            for key, value in os.environ.items():
                if key.lower() in ("http_proxy", "https_proxy", "all_proxy", "no_proxy",
                                   "ssl_cert_file", "node_extra_ca_certs"):
                    online_env[key] = value
            with tempfile.TemporaryDirectory(dir=root) as directory:
                native["bun"].check()
                _, seeded_bun = trial(commands["bun"], files, (cache_dir, online_env),
                                      Path(directory), timeout=timeout, bun=True)
                native["bun"].check()
            offline_env["npm_config_offline"] = "true"
            states["bun"] = cache_dir, offline_env
            if bun_copy_control:
                commands["bun-copy"] = commands["bun"]
                states["bun-copy"] = states["bun"]
        for pair in range(runs + 1):
            # Warm up every client against the same offline npm reference.
            # Keep native candidates adjacent, alternating which runs first.
            if prime_bun is not None:
                labels = tuple(commands)
                start = (max(1, pair) - 1) % len(labels)
                order = labels[start:] + labels[:start]
            elif baseline is None:
                order = ("mod", "npm") if pair and pair % 2 == 0 else ("npm", "mod")
            else:
                order = ("npm", "baseline", "mod") if pair % 2 else ("npm", "mod", "baseline")
            for name in order:
                with tempfile.TemporaryDirectory(dir=root) as directory:
                    # Establish the same offline reference in both modes. For
                    # measured cold pairs do not reuse any home, cache or install.
                    state = isolated(root / f"{name}-{pair}", None) if cold and pair else states[name]
                    logs = (tempfile.TemporaryDirectory(dir=root) if phase_timing
                            else contextlib.nullcontext(None))
                    program = native.get("bun" if name == "bun-copy" else name)
                    if program is not None:
                        program.check()
                    with logs as name_of_log_dir:
                        sample, entries = trial(commands[name], files, state, Path(directory), timeout=timeout,
                                                bun=name in ("bun", "bun-copy"), copy_backend=name == "bun-copy",
                                                log_dir=Path(name_of_log_dir) if name_of_log_dir else None)
                    if program is not None:
                        program.check()
                    if bun_copy_control:
                        sample["cache_links"] = cache_links(state[0], Path(directory), entries)
                if expected is None:
                    expected = entries
                    if seeded_bun is not None:
                        compare_entries("bun", "online-prime", expected, seeded_bun)
                compare_entries(name, pair, expected, entries)
                if pair:
                    sample["npm_hidden_lock"] = TREE["HIDDEN"] in entries
                    samples.append(dict(runner=name, pair=pair, **sample))
    medians = {name: statistics.median(row["elapsed_ms"] for row in samples
                                       if row["runner"] == name) for name in commands}
    result = dict(project=project, revision=PINS[project][0], platform=sys.platform,
                  arch=platform.machine(), kernel=platform.release(), logical_cpus=os.cpu_count(),
                  python=platform.python_version(), command="ci", offline=not cold, ignore_scripts=True,
                  cache_state="empty" if cold else "seeded", validation_offline=True,
                  npm_version=NPM, mod_sha256=native["mod"].digest, runs=runs, warmup_pairs=1,
                  tree=TREE["summary"](expected), median_ms=medians, samples=samples,
                  seed_archives=seed_archives(seed, files["package-lock.json"], expected),
                  command_timeout_seconds=timeout,
                  median_mod_minus_npm=paired_changes(samples, runs, "npm"))
    if phase_timing:
        result["phase_timing"] = "instrumented; overlapping inclusive wall milliseconds"
        result["median_phase_ms"] = {}
        for runner in commands:
            phases = [row["phase_ms"] for row in samples if row["runner"] == runner]
            result["median_phase_ms"][runner] = {
                key: statistics.median(row[key] for row in phases)
                for key in PHASES if all(key in row for row in phases)
            }
    if baseline is not None:
        result["baseline_sha256"] = native["baseline"].digest
        result["median_mod_minus_baseline"] = paired_changes(samples, runs, "baseline")
    if prime_bun is not None:
        result["bun_sha256"] = native["bun"].digest
        result["bun_version"] = subprocess.check_output(
            [prime_bun, "--version"], text=True, timeout=10).strip()
        result["bun_unmeasured_registry_primes"] = 1
        payload = {key: v for key, v in expected.items()
                   if key.startswith("node_modules/") and key != TREE["HIDDEN"]}
        result["common_payload_entries"] = len(payload)
        result["common_payload_sha256"] = TREE["tree_digest"](payload)
        result["median_mod_minus_bun"] = paired_changes(samples, runs, "bun")
        if bun_copy_control:
            result["median_bun_default_minus_copy"] = paired_changes(samples, runs, "bun-copy", "bun")
    for program in native.values():
        program.check(contents=True)
    return result


def paired_cache_reports(mod, npm, project, checkout, cache, runs, baseline=None):
    """Reject cross-mode drift even if each mode separately matches its own oracle."""
    args = mod, npm, project, checkout, cache, runs
    seeded = replay(*args, baseline=baseline)
    empty = replay(*args, cold=True)
    for field in ("mod_sha256", "revision", "npm_version", "tree"):
        if seeded[field] != empty[field]:
            raise ValueError(f"{project}: seeded and empty-cache {field} differ")
    return seeded, empty


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mod", type=Path, help="Release mod executable")
    parser.add_argument("npm", type=Path, help="Pinned npm bin/npm-cli.js")
    parser.add_argument("project", choices=PINS)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("cache", type=Path, help="Dedicated warm npm cache")
    parser.add_argument("--runs", type=int, choices=range(1, 11), default=3)
    mode = parser.add_mutually_exclusive_group()
    parser.add_argument("--baseline", type=Path, help="Second native binary for paired offline trials")
    parser.add_argument("--prime-bun", type=Path,
                        help="Seed this Bun executable once online, then compare offline output and resources")
    parser.add_argument("--phase-timing", action="store_true",
                        help="Record npm/mod aggregate --timing stages in private per-command logs")
    parser.add_argument("--bun-copy-control", action="store_true",
                        help="Linux: add Bun copyfile on the same cache and count shared payload inodes")
    mode.add_argument("--cold", action="store_true",
                        help="Allow registry requests with an empty cache per measured command")
    mode.add_argument("--both", action="store_true",
                      help="Measure both states and require the same executable, tree and locks")
    args = parser.parse_args()
    if args.phase_timing and (args.both or args.cold or args.prime_bun):
        parser.error("--phase-timing requires offline npm-compatible commands")
    if args.bun_copy_control and (not args.prime_bun or sys.platform != "linux"):
        parser.error("--bun-copy-control requires Linux and --prime-bun")
    if args.prime_bun and (args.both or args.cold or args.baseline):
        parser.error("--prime-bun requires offline trials without --both, --cold or --baseline")
    if args.cold and args.baseline:
        parser.error("--baseline requires offline trials")
    if args.both:
        reports = paired_cache_reports(
            args.mod.resolve(strict=True), args.npm.resolve(strict=True),
            args.project, args.checkout, args.cache, args.runs,
            args.baseline.resolve(strict=True) if args.baseline else None)
        for result in reports:
            print(json.dumps(result, sort_keys=True))
        return
    result = replay(args.mod.resolve(strict=True), args.npm.resolve(strict=True),
                    args.project, args.checkout, args.cache, args.runs, cold=args.cold,
                    baseline=args.baseline.resolve(strict=True) if args.baseline else None,
                    prime_bun=args.prime_bun.resolve(strict=True) if args.prime_bun else None,
                    bun_copy_control=args.bun_copy_control, phase_timing=args.phase_timing)
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
