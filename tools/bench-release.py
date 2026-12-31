"""PERF-021 release evidence for the same fixture as the debug CI smoke test."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import runpy
import shutil
import statistics
import subprocess
import sys


def validate_trace(row, runs, metadata_count):
    samples = row.get("samples")
    if (row.get("trace") != "%file" or row.get("platform") != "linux"
            or type(row.get("runs")) is not int or row["runs"] != runs
            or not isinstance(samples, list) or len(samples) != runs):
        raise ValueError("missing or mismatched syscall samples")
    if any(key in row for key in ("samples_ms", "median_ms", "resources")):
        raise ValueError("traced measurements cannot establish latency or peak memory")
    for sample in samples:
        counters = sample.get("syscalls") if isinstance(sample, dict) else None
        if not isinstance(counters, dict) or not counters:
            raise ValueError("missing per-syscall counters")
        for values in counters.values():
            if (not isinstance(values, dict) or type(values.get("calls")) is not int
                    or type(values.get("errors")) is not int or values["calls"] < 1
                    or not 0 <= values["errors"] <= values["calls"]):
                raise ValueError("invalid syscall counter")
        for field in ("calls", "errors"):
            total = sum(values[field] for values in counters.values())
            if type(sample.get(field)) is not int or sample[field] != total:
                raise ValueError("inconsistent syscall total")
    # Take the median of per-trial totals. Adding independent syscall
    # medians can report a value that was never observed in any trial.
    for field in ("calls", "errors"):
        totals = statistics.median(s[field] for s in samples)
        metadata = statistics.median(metadata_count(s, field) for s in samples)
        for label, expected in [(f"median_{field}", totals), (f"median_metadata_{field}", metadata)]:
            if type(row.get(label)) not in (int, float) or row[label] != expected:
                raise ValueError(f"inconsistent {label}")


def validate_loopback(row, runs):
    """For the fixed untraced fixture, no loopback connection is accepted offline."""
    if (type(row.get("origins")) is not int or row["origins"] != 1
            or row.get("tls") is not False or row.get("keep_alive") is not False
            or type(row.get("delay_ms")) is not int or row["delay_ms"] != 0):
        raise ValueError("unexpected release registry configuration")
    for total, per in (("requests", "requests_per_origin"), ("connections", "connections_per_origin")):
        totals, counters = row.get(total), row.get(per)
        if (not isinstance(totals, list) or not isinstance(counters, list)
                or len(totals) != runs or len(counters) != runs):
            raise ValueError(f"missing per-trial {total}")
        for count, origin in zip(totals, counters):
            if (type(count) is not int or count < 0 or not isinstance(origin, list) or len(origin) != 1
                    or type(origin[0]) is not int or origin[0] != count
                    or (row["warm"] and count != 0) or (not row["warm"] and count == 0)):
                raise ValueError(f"invalid loopback {total}")


def validate(raw, runs, trace, comparisons=()):
    if trace:
        # Reuse the trace producer's definition of the metadata syscall family.
        metadata_count = runpy.run_path(str(Path(__file__).with_name("bench-syscalls.py")))["metadata_count"]
    labels = ("mod", "mod-serial", *comparisons)
    remaining = {(cli, warm) for cli in labels for warm in (False, True)}
    rows = []
    digests = {}
    first_positions = {}
    for line in raw.splitlines():
        row = json.loads(line)
        key = row["cli"], row["warm"]
        if key not in remaining or not isinstance(row["warm"], bool):
            raise ValueError("unexpected or duplicate measurement")
        remaining.remove(key)
        fixture = tuple(row.get(k) for k in ("packages", "unique", "extra_files", "file_bytes"))
        if fixture != (12, 3, 4, 4096):
            raise ValueError("unexpected release fixture")
        # A previous binary or npm may request an archive per alias. Preserve
        # that difference, but require zero requests in every offline trial.
        low = 0 if row["warm"] else 3
        high = 12 if not row["warm"] and row["cli"] in comparisons else low
        if len(row["requests"]) != runs or any(
                type(n) is not int or not low <= n <= high for n in row["requests"]):
            raise ValueError("unexpected loopback request counts")
        if trace:
            validate_trace(row, runs, metadata_count)
        else:
            validate_loopback(row, runs)
            # Record the actual position, not just the nominal run count.
            # Every binary moves one slot earlier each round; cold and warm
            # use the same order and no two tools may start in the same slot.
            positions = row.get("position_in_round")
            if (not isinstance(positions, list) or len(positions) != runs
                    or any(type(n) is not int or not 0 <= n < len(labels) for n in positions)
                    or any(n != (positions[0] - i) % len(labels) for i, n in enumerate(positions))
                    or first_positions.setdefault(row["cli"], positions[0]) != positions[0]):
                raise ValueError("invalid release run positions")
            # bench.py rotates all binaries through one generated archive corpus.
            # Compare digests within this invocation, not across zlib versions.
            for field in ("archive_corpus_sha256", "payload_tree_sha256"):
                digest = row.get(field)
                if not isinstance(digest, str) or len(digest) != 64 or any(
                        c not in "0123456789abcdef" for c in digest):
                    raise ValueError(f"missing or invalid {field}")
                if digests.setdefault(field, digest) != digest:
                    raise ValueError(f"{field} changed across release measurements")
            times, resources = row.get("samples_ms"), row.get("resources")
            if not isinstance(times, list) or len(times) != runs or any(
                    type(n) not in (int, float) or not math.isfinite(n) or n <= 0 for n in times):
                raise ValueError("invalid elapsed time samples")
            if type(row.get("median_ms")) not in (int, float) or row["median_ms"] != statistics.median(times):
                raise ValueError("inconsistent median time")
            if not isinstance(resources, list) or len(resources) != runs or any(
                    not isinstance(sample, dict) or type(sample.get("max_rss_bytes")) is not int
                    or sample["max_rss_bytes"] <= 0 for sample in resources):
                raise ValueError("invalid peak memory samples")
        rows.append(row)
    if remaining:
        raise ValueError("missing benchmark group")
    if not trace and len(set(first_positions.values())) != len(labels):
        raise ValueError("release run positions overlap")
    return rows


def trace_status(requested):
    if not requested:
        return "disabled"
    if sys.platform != "linux":
        return "unsupported-platform"
    tracer = shutil.which("strace")
    if not tracer:
        return "not-installed"
    if subprocess.run([tracer, "-qq", "-f", "-c", "-e", "trace=%file",
                       "-o", os.devnull, "--", "true"], timeout=10,
                      stderr=subprocess.DEVNULL).returncode:
        return "child-tracing-unavailable"
    return "enabled"


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def npm_cli(path):
    tree = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
    return tree["pinned_npm"](path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    length = parser.add_mutually_exclusive_group()
    length.add_argument("--runs", type=int, choices=(3, 7))
    length.add_argument("--cycles", type=int, choices=(1, 2, 3),
                        help="Complete order rotations; every tool appears in every position once per cycle")
    parser.add_argument("--trace", action="store_true")
    parser.add_argument("--baseline", type=Path, help="Earlier native release binary")
    parser.add_argument("--oracle", type=Path, help="Local npm 12.2.3 bin/npm-cli.js")
    parser.add_argument("--bun", type=Path, help="Local Bun executable importing the same npm lock")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    comparisons = {}
    if args.oracle:
        comparisons["npm"] = npm_cli(args.oracle)
    if args.baseline:
        comparisons["baseline"] = args.baseline.resolve(strict=True)
    if args.bun:
        comparisons["bun"] = args.bun.resolve(strict=True)
    digests = {name: sha256(path) for name, path in {"mod": binary, **comparisons}.items()}
    runs = args.cycles * (2 + len(comparisons)) if args.cycles else (args.runs or 3)
    common = ["--count", "12", "--unique", "3", "--extra-files", "4",
              "--file-bytes", "4096", "--runs", str(runs)]
    status = trace_status(args.trace)
    info = dict(schema=1, commit=os.getenv("GITHUB_SHA"), run_id=os.getenv("GITHUB_RUN_ID"),
                attempt=os.getenv("GITHUB_RUN_ATTEMPT"), os=platform.system(),
                arch=platform.machine(), kernel=platform.release(), python=platform.python_version(),
                tracing=status, runs=runs, requested_order_cycles=args.cycles)
    if args.oracle:
        info.update(npm="12.2.3", node=subprocess.check_output(["node", "--version"],
                                                             text=True, timeout=10).strip())
    if args.bun:
        info["bun"] = subprocess.check_output([str(comparisons["bun"]), "--version"],
                                              text=True, timeout=10).strip()
    rows = []
    # Keep candidate, baseline and oracle in one untraced bench.py invocation:
    # order rotates and complete installation snapshots must agree across tools.
    command = [str(binary)]
    if args.oracle:
        command.append(str(comparisons["npm"]))
    if args.baseline:
        command.extend(["--baseline", str(comparisons["baseline"])])
    if args.bun:
        command.extend(["--bun", str(comparisons["bun"])])
    command.extend(["--compare-serial", "--resources"])
    passes = [("bench.py", "mod", command)]
    if status == "enabled":
        passes.append(("bench-syscalls.py", "mod", [str(binary)]))
        if args.baseline:
            passes.append(("bench-syscalls.py", "baseline", [str(comparisons["baseline"])]))
    for tool, subject, options in passes:
        trace = tool == "bench-syscalls.py"
        cmd = [sys.executable, str(Path(__file__).with_name(tool)), *options, *common]
        data = subprocess.check_output(cmd, text=True, timeout=600)
        for row in validate(data, runs, trace, () if trace else comparisons):
            if subject == "baseline":
                row["cli"] = row["cli"].replace("mod", "baseline", 1)
            label = row["cli"].removesuffix("-serial")
            evidence = dict(**info, tool=tool, measurement=row, sha256=digests[label],
                            digest_kind="npm-cli.js" if label == "npm" else "binary")
            rows.append(json.dumps(evidence, sort_keys=True))
    report = "\n".join(rows)
    print(report)
    if summary := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as out:
            print("### Release I/O profiles\n\n```jsonl", report, "```", sep="\n", file=out)


if __name__ == "__main__":
    main()
