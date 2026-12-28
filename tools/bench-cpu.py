"""Measure delayed cold and offline installation with one and two logical CPUs on Linux."""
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
DELAY_MS = 20
LIMITS = {"mod-serial": 1, "mod-workers-2": 2, "mod-workers-4": 4,
          "mod-workers-16": 16, "mod-workers-32": 32}
LABELS = {"npm", "mod", *LIMITS}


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
        if record["delay_ms"] != DELAY_MS or record["delay_every"] != 1:
            raise RuntimeError("Unexpected registry latency policy")
        peaks = record["peak_pending"]
        if record["warm"]:
            if any(record[field] != [0] * RUNS for field in ("requests", "connections", "peak_pending")):
                raise RuntimeError(f"{key} made offline requests")
        elif (record["requests"] != [COUNT] * RUNS or len(peaks) != RUNS
              or not all(1 <= peak <= COUNT for peak in peaks)):
            raise RuntimeError(f"{key} invalid cold request counts")
        requested = LIMITS.get(record["cli"])
        if requested and not record["warm"] and peaks != [min(requested, 16)] * RUNS:
            raise RuntimeError(f"{key} wrong measured worker saturation {peaks}")
        elapsed = record["samples_ms"]
        cpu = [r["user_ms"] + r["system_ms"] for r in record["resources"]]
        rss = [r["max_rss_bytes"] for r in record["resources"]]
        if any(len(values) != RUNS or min(values) <= 0 for values in (elapsed, cpu, rss)):
            raise RuntimeError(f"{key} missing process measurements")
        # Process user and kernel times include all CLI threads. A ratio
        # above one means more than one logical CPU was busy on average.
        cores = [used / wall for used, wall in zip(cpu, elapsed)]
        rows.append(dict(cli=record["cli"], cpus=sorted(cpus), offline=record["warm"], packages=COUNT,
                         requested_workers=requested, average_cores=cores,
                         median_average_cores=statistics.median(cores),
                         delay_ms=0 if record["warm"] else DELAY_MS, peak_pending=peaks,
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
               "--count", str(COUNT), "--runs", str(RUNS), "--delay-ms", str(DELAY_MS),
               "--extra-files", "4", "--file-bytes", "262144"]
    # bench.py primes a separate cache for each CLI, checks cold concurrency,
    # removes node_modules and compares every offline result with npm.
    rows = []
    for cpus in masks(os.sched_getaffinity(0)):
        with affinity(cpus):
            raw = subprocess.check_output(command, text=True, timeout=240)
        rows.extend(summarize(map(json.loads, raw.splitlines()), cpus))
    for row in sorted(rows, key=lambda item: item["offline"]):
        print(json.dumps(row))


if __name__ == "__main__":
    main()
