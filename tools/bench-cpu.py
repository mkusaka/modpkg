"""Measure offline installation with one and two logical CPUs on Linux."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys

RUNS = 3
COUNT = 16
LABELS = {"npm", "mod", "mod-serial", "mod-workers-2", "mod-workers-4",
          "mod-workers-16", "mod-workers-32"}


def masks(available):
    if len(available) < 2:
        raise RuntimeError("Two available logical CPUs are required for the comparison")
    first, second = sorted(available)[:2]
    return {first}, {first, second}


@contextlib.contextmanager
def affinity(cpus):
    # Change only this single-threaded driver and its future descendants.
    previous = os.sched_getaffinity(0)
    if not cpus or not cpus <= previous:
        raise RuntimeError(f"CPU set {cpus} is outside {previous}")
    try:
        os.sched_setaffinity(0, cpus)
        if os.sched_getaffinity(0) != cpus:
            raise RuntimeError(f"Unable to restrict benchmark to {cpus}")
        yield
    finally:
        os.sched_setaffinity(0, previous)
        if os.sched_getaffinity(0) != previous:
            raise RuntimeError("Unable to restore original CPU affinity")


def summarize(records, cpus):
    expected = {(label, warm) for label in LABELS for warm in (False, True)}
    rows = []
    for record in records:
        key = record["cli"], record["warm"]
        if key not in expected:
            raise RuntimeError(f"Unexpected or duplicate comparison {key}")
        expected.remove(key)
        if (record["packages"], record["unique"], record["extra_files"], record["file_bytes"]) != (
                COUNT, COUNT, 4, 262144):
            raise RuntimeError("Unexpected archive workload")
        if not record["warm"]:
            if record["requests"] != [COUNT] * RUNS:
                raise RuntimeError(f"{key} did not fetch all cold archives")
            continue
        if record["requests"] != [0] * RUNS or record["connections"] != [0] * RUNS:
            raise RuntimeError(f"{key} made offline requests")
        elapsed = record["samples_ms"]
        cpu = [r["user_ms"] + r["system_ms"] for r in record["resources"]]
        rss = [r["max_rss_bytes"] for r in record["resources"]]
        if any(len(values) != RUNS or min(values) <= 0 for values in (elapsed, cpu, rss)):
            raise RuntimeError(f"{key} missing process measurements")
        rows.append(dict(cli=record["cli"], cpus=sorted(cpus), offline=True, packages=COUNT,
                         requests=record["requests"], connections=record["connections"],
                         elapsed_ms=elapsed, cpu_ms=cpu, peak_rss_bytes=rss,
                         median_elapsed_ms=statistics.median(elapsed),
                         median_cpu_ms=statistics.median(cpu),
                         median_peak_rss_bytes=statistics.median(rss)))
    if expected:
        raise RuntimeError(f"Missing comparisons {sorted(expected)}")
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("oracle")
    args = parser.parse_args()
    if not sys.platform.startswith("linux"):
        parser.error("This profile requires Linux CPU affinity")
    command = [sys.executable, str(Path(__file__).with_name("bench.py")),
               args.binary, args.oracle, "--compare-workers", "--resources",
               "--count", str(COUNT), "--runs", str(RUNS),
               "--extra-files", "4", "--file-bytes", "262144"]
    # bench.py primes a separate cache for each CLI, checks cold concurrency,
    # removes node_modules and compares every offline result with npm.
    rows = []
    for cpus in masks(os.sched_getaffinity(0)):
        with affinity(cpus):
            raw = subprocess.check_output(command, text=True, timeout=240)
        rows.extend(summarize(map(json.loads, raw.splitlines()), cpus))
    for row in rows:
        print(json.dumps(row))


if __name__ == "__main__":
    main()
