"""Reject incomplete incremental and lock reuse benchmark reports."""
import argparse
import json
from pathlib import Path


def incremental(rows, runs, count):
    edits = ("omit-one", "restore-one")
    expected = {(cli, phase) for cli in ("npm", "mod", "mod-serial")
                for phase in ("unchanged", "version", *edits)}
    expected.update((cli, prefix + phase) for cli in ("npm", "mod", "mod-restage")
                    for prefix in ("alias-", "shared-") for phase in edits)
    for row in rows:
        case = row["cli"], row["phase"]
        if case not in expected:
            raise ValueError(f"Duplicate or unexpected incremental result: {case}")
        expected.remove(case)
        files = 2 * (max(count, 3) if row["phase"].startswith("shared-") else count)
        if row["runs"] != runs or len(row["samples"]) != runs:
            raise ValueError(f"Incomplete trials: {case}")
        if row["connections"] != 0 or row["retained_files"] != files:
            raise ValueError(f"Unexpected registry connection or payload count: {case}")
        changed = files if row["cli"] == "mod-restage" else 0
        if any(sample["changed_files"] != changed for sample in row["samples"]):
            raise ValueError(f"Expected {changed} files replaced in each trial: {case}")
    if expected:
        raise ValueError(f"Missing incremental results: {sorted(expected)}")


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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(required=True, dest="mode")
    edits = modes.add_parser("incremental")
    edits.add_argument("--runs", required=True, type=int)
    edits.add_argument("--count", required=True, type=int)
    for command in (edits, modes.add_parser("actual")):
        command.add_argument("report", type=Path)
    args = parser.parse_args()
    rows = [json.loads(line) for line in args.report.read_text().splitlines()]
    if args.mode == "actual":
        actual(rows)
    else:
        if min(args.runs, args.count) < 1:
            parser.error("runs and count must be positive")
        incremental(rows, args.runs, args.count)
