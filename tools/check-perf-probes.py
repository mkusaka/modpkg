"""Reject incomplete incremental and lock reuse benchmark reports."""
import argparse
import json
import math
import statistics
from pathlib import Path


def check_samples(row, case, changed):
    # Verify the raw measurements before trusting the summary. The forced
    # restage control must replace nonempty files in every trial.
    required = ("elapsed_ms", "max_rss_bytes", "user_ms", "system_ms", "block_inputs",
                "block_outputs", "changed_files", "changed_bytes", "replaced_directories",
                "public_lock_replaced", "hidden_lock_replaced")
    for sample in row["samples"]:
        for key in required:
            value = sample.get(key)
            if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
                raise ValueError(f"Missing or invalid {key}: {case}")
        if not sample["elapsed_ms"] or not sample["max_rss_bytes"]:
            raise ValueError(f"Missing time or peak RSS: {case}")
        if type(sample["replaced_directories"]) is not int or sample["replaced_directories"] != changed // 2:
            raise ValueError(f"Inconsistent directory replacements: {case}")
        if sample["changed_files"] != changed or bool(sample["changed_bytes"]) != bool(changed):
            raise ValueError(f"Inconsistent replacement counts: {case}")
        if any(sample[k] not in (0, 1) for k in ("public_lock_replaced", "hidden_lock_replaced")):
            raise ValueError(f"Invalid lock replacement flag: {case}")
    for key in required:
        median = statistics.median(sample[key] for sample in row["samples"])
        if row.get("median", {}).get(key) != median:
            raise ValueError(f"Incorrect median for {key}: {case}")


def incremental(rows, runs, count, chain=None, dev_parent=False):
    edits = ("omit-one", "restore-one")
    expected = {(cli, phase) for cli in ("npm", "mod", "mod-serial")
                for phase in ("unchanged", "version", *edits)}
    expected.update((cli, prefix + phase) for cli in ("npm", "mod", "mod-restage")
                    for prefix in ("alias-", "shared-", "hoisted-", "2-leaves-hoisted-", "cycle-hoisted-") for phase in edits)
    if dev_parent:
        expected = {(cli, prefix + phase) for cli in ("npm", "mod", "mod-restage")
                    for prefix in ("dev-parent-shared-", "dev-parent-nested-") for phase in edits}
        expected.update((cli, prefix + phase)
                        for cli in ("npm", "mod", "mod-restage")
                        for prefix in ("dev-parent-batch-", "dev-parent-mixed-", "dev-parent-combined-")
                        for phase in ("omit-two", "restore-two"))
    elif chain is not None:
        if chain < 2:
            raise ValueError("Chain depth must be at least two")
        expected = {(cli, f"{chain}-chain-hoisted-{phase}")
                    for cli in ("npm", "mod", "mod-restage") for phase in edits}
    for row in rows:
        case = row["cli"], row["phase"]
        if case not in expected:
            raise ValueError(f"Duplicate or unexpected incremental result: {case}")
        expected.remove(case)
        minimum = chain + 2 if chain is not None else 1
        if row["phase"].startswith(("2-leaves-hoisted-", "cycle-hoisted-")):
            minimum = 4
        elif row["phase"].startswith(("shared-", "hoisted-", "dev-parent-")):
            minimum = 3
        files = 2 * max(count, minimum)
        if row["runs"] != runs or len(row["samples"]) != runs:
            raise ValueError(f"Incomplete trials: {case}")
        if row["connections"] != 0 or row["retained_files"] != files:
            raise ValueError(f"Unexpected registry connection or payload count: {case}")
        changed = files if row["cli"] == "mod-restage" else 0
        check_samples(row, case, changed)
    if expected:
        raise ValueError(f"Missing incremental results: {sorted(expected)}")


def locations(rows):
    cases = {row["case"]: row for row in rows}
    if len(rows) != 2 or cases.keys() != {"formatted-location", "borrowed-location"}:
        raise ValueError("Expected one formatted and one borrowed location sample")
    for row in rows:
        if row["nodes"] != 10000 or row["distinct_names"] != 10000:
            raise ValueError("Incomplete location comparisons")
        for field in ("allocations", "reallocations", "requested_bytes", "retained_bytes"):
            if type(row[field]) is not int or row[field] < 0:
                raise ValueError(f"Invalid location measurement: {field}")
            if row["case"] == "borrowed-location" and row[field]:
                raise ValueError(f"Borrowed location comparison allocated: {field}")
    baseline = cases["formatted-location"]
    if baseline["allocations"] < baseline["nodes"] or not baseline["requested_bytes"]:
        raise ValueError("Missing per-location formatted allocation")


def actual(rows):
    cases = {row["case"]: row for row in rows}
    expected = {"actual_fresh", "actual_reuse", "actual_stale", "actual_late_stale"}
    if cases.keys() != expected or len(rows) != len(cases):
        raise ValueError(f"Unexpected lock reuse results: {list(cases)}")
    # Rust checks the resolved metadata, including both same-length edits.
    # A correct but disabled reference fast path would pass those checks.
    fresh, reuse = cases["actual_fresh"], cases["actual_reuse"]
    if fresh["nodes"] <= 1 or any(row["nodes"] != fresh["nodes"] for row in rows):
        raise ValueError("Lock reuse cases must measure the same nonempty inventory")
    for key in ("allocations", "requested_bytes"):
        if not 0 < reuse[key] < fresh[key]:
            raise ValueError(f"Byte-identical reuse did not reduce {key}")


def hidden(rows):
    cases = {row["case"]: row for row in rows}
    expected = {"actual_hidden", "hidden_validation", "hidden_membership", "actual_hidden_stale"}
    if cases.keys() != expected or len(rows) != len(cases):
        raise ValueError("Incomplete or duplicate hidden cache result")
    pair = cases["hidden_membership"]
    count = pair.get("packages")
    if type(count) is not int or count < 1 or pair.get("passes_per_sample") != 32:
        raise ValueError("Invalid hidden cache workload")
    for name in expected - {"hidden_membership"}:
        if cases[name].get("nodes") != count + 1:
            raise ValueError("Hidden cache inventory size changed")
    for key in ("original_ns", "single_lookup_ns"):
        samples = pair.get(key)
        if not isinstance(samples, list) or len(samples) != 8 or any(
                type(n) is not int or n <= 0 for n in samples):
            raise ValueError(f"Missing or invalid hidden membership samples: {key}")
    return {key: statistics.median(pair[key]) / pair["passes_per_sample"]
            for key in ("original_ns", "single_lookup_ns")}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(required=True, dest="mode")
    edits = modes.add_parser("incremental")
    edits.add_argument("--runs", required=True, type=int)
    edits.add_argument("--count", required=True, type=int)
    shape = edits.add_mutually_exclusive_group()
    shape.add_argument("--dev-parent", action="store_true")
    shape.add_argument("--chain", type=int, metavar="DEPTH")
    for command in (edits, modes.add_parser("actual"), modes.add_parser("locations"), modes.add_parser("hidden")):
        command.add_argument("report", type=Path)
    args = parser.parse_args()
    rows = [json.loads(line) for line in args.report.read_text().splitlines()]
    if args.mode == "actual":
        actual(rows)
    elif args.mode == "hidden":
        print("Hidden membership median ns per inventory:", json.dumps(hidden(rows)))
    elif args.mode == "locations":
        locations(rows)
    else:
        if min(args.runs, args.count) < 1:
            parser.error("runs and count must be positive")
        incremental(rows, args.runs, args.count, args.chain, args.dev_parent)
