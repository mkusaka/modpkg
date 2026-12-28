"""Count Linux pathname syscalls for the native tools/bench.py fixture.

    python3 tools/bench-syscalls.py target/release/mod --count 12 --unique 3 --runs 2
    python3 tools/test-bench-syscalls.py

Only the first command needs Linux, strace and permission to trace a child.
Every run emits one JSON record per mode and cache state. Counts include
process startup and all native threads. The %file set covers pathname
operations such as openat and statx. It excludes descriptor-only reads and
writes. Metadata counts include path-based stat and access families only.
They exclude open and readlink calls. Failed calls include ordinary probes
for absent files, permission errors and other failures. Tracing
distorts timings, so use bench.py separately for latency measurements.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile


# bench.py starts each trial synchronously and deletes its own installation
# directory between trials. Save summaries outside the measured directories.
# Tracing starts at the native binary, after the wrapper has selected a file.
WRAPPER = """#!/bin/sh
set -eu
mode=mod
cache=cold
for arg in "$@"; do
    case "$arg" in
        --maxsockets=1) mode=mod-serial ;;
        --offline) cache=warm ;;
    esac
done
index=0
while [ -e "$TRACE_DIR/$mode.$cache.$index" ]; do
    index=$((index + 1))
done
exec "$TRACER" -qq -f -c -e trace=%file -o "$TRACE_DIR/$mode.$cache.$index" -- "$NATIVE" "$@"
"""


def parse_summary(raw):
    """Validate strace's default C-locale table, including blank error counts."""
    lines = [line.split() for line in raw.splitlines() if line.strip()]
    header = "% time seconds usecs/call calls errors syscall".split()
    if not lines or lines[0] != header:
        raise ValueError("missing strace summary header")
    rows = {}
    total = None
    for fields in lines[1:]:
        if all(set(field) == {"-"} for field in fields):
            continue
        if total is not None or len(fields) not in (4, 5, 6):
            raise ValueError("unexpected strace summary row")
        if not all(re.fullmatch(r"[0-9]+(?:\.[0-9]+)?", x) for x in fields[:2]):
            raise ValueError("invalid strace timing columns")
        name = fields[-1]
        if not all(re.fullmatch("[0-9]+", x) for x in fields[2:-1]):
            raise ValueError("invalid strace counter")
        numbers = list(map(int, fields[2:-1]))
        if name == "total":
            total = numbers
            continue
        if (not re.fullmatch("[A-Za-z_][A-Za-z_0-9]*", name)
                or name in rows or len(numbers) < 2):
            raise ValueError("invalid or duplicate syscall")
        calls = numbers[1]
        errors = numbers[2] if len(numbers) == 3 else 0
        if calls < 1 or errors > calls:
            raise ValueError("inconsistent syscall count")
        rows[name] = {"calls": calls, "errors": errors}

    if not rows or not total:
        raise ValueError("incomplete strace summary")
    calls = sum(row["calls"] for row in rows.values())
    errors = sum(row["errors"] for row in rows.values())
    # Some versions omit the average on the total line. Zero errors
    # can also be blank. Cross-check both columns against the named rows.
    expected = [[calls, errors]]
    if not errors:
        expected.append([calls])
    if total not in expected and total[1:] not in expected:
        raise ValueError("strace total differs from syscall rows")
    return {"calls": calls, "errors": errors, "syscalls": rows}


# Linux libc and kernel versions choose different pathname metadata APIs.
# Descriptor-only fstat and file opens are deliberately outside this group.
METADATA = frozenset({"stat", "stat64", "lstat", "lstat64", "newfstatat",
                      "fstatat64", "statx", "access", "faccessat", "faccessat2"})


def metadata_count(sample, field):
    return sum(values[field] for name, values in sample["syscalls"].items() if name in METADATA)


def collect(report, directory, runs):
    records = []
    remaining = {(cli, warm) for cli in ("mod", "mod-serial") for warm in (False, True)}
    for line in report.splitlines():
        row = json.loads(line)
        key = row["cli"], row["warm"]
        if key not in remaining or len(row["requests"]) != runs:
            raise ValueError("unexpected benchmark group or run count")
        remaining.remove(key)
        cache = "warm" if row["warm"] else "cold"
        samples = []
        for i in range(runs):
            path = directory / f"{row['cli']}.{cache}.{i}"
            samples.append(parse_summary(path.read_text(encoding="ascii")))
        record = {key: row[key] for key in (
            "platform", "cli", "warm", "packages", "unique", "extra_files", "file_bytes", "requests"
        )}
        record.update(
            trace="%file", runs=runs, samples=samples,
            median_calls=statistics.median(s["calls"] for s in samples),
            median_errors=statistics.median(s["errors"] for s in samples),
            median_metadata_calls=statistics.median(metadata_count(s, "calls") for s in samples),
            median_metadata_errors=statistics.median(metadata_count(s, "errors") for s in samples),
        )
        records.append(record)
    if remaining or len(list(directory.iterdir())) != 4 * runs:
        raise ValueError("incomplete or unexpected syscall summaries")
    return records


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Native mod executable")
    parser.add_argument("--count", type=int, default=12)
    parser.add_argument("--unique", type=int)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--extra-files", type=int, default=4)
    parser.add_argument("--file-bytes", type=int, default=4096)
    args = parser.parse_args()
    tracer = shutil.which("strace")
    if sys.platform != "linux" or not tracer:
        parser.error("this optional measurement requires Linux with strace installed")
    binary = args.binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error("provide an executable native mod binary")
    bench = Path(__file__).resolve().with_name("bench.py")
    with tempfile.TemporaryDirectory(prefix="mod-syscalls-") as tmp:
        root = Path(tmp).resolve()
        wrapper = root / "profile"
        wrapper.write_text(WRAPPER, encoding="ascii")
        wrapper.chmod(0o700)
        traces = root / "summaries"
        traces.mkdir()
        # Do not inherit package-manager settings, credentials, or proxies.
        env = dict(PATH=os.defpath, LC_ALL="C", HOME=str(root), TMPDIR=str(root),
                   PREFIX=str(root), TRACE_DIR=str(traces), NATIVE=str(binary),
                   TRACER=str(Path(tracer).resolve()),
                   npm_config_userconfig=str(root / "user.npmrc"),
                   npm_config_globalconfig=str(root / "global.npmrc"))
        cmd = [sys.executable, "-I", str(bench), str(wrapper), "--compare-serial",
               "--runs", str(args.runs), "--count", str(args.count),
               "--extra-files", str(args.extra_files), "--file-bytes", str(args.file_bytes)]
        if args.unique is not None:
            cmd.extend(["--unique", str(args.unique)])
        report = subprocess.check_output(cmd, cwd=root, env=env, text=True)
        for record in collect(report, traces, args.runs):
            print(json.dumps(record, sort_keys=True))


if __name__ == "__main__":
    main()
