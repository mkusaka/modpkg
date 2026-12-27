"""Report audited Rust test mappings against pinned TAP registration sites."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib

tools = Path(__file__).resolve().parent
root = tools.parent
parser = argparse.ArgumentParser()
parser.add_argument("--upstream", type=Path, default=root.parent / "upstream")
parser.add_argument("--json", action="store_true")
args = parser.parse_args()


def sources(row):
    crate = row["crate"]
    meta = tomllib.loads((root / "crates" / crate / "Cargo.toml").read_text())["package"]["metadata"]["upstream"]
    name = meta["repository"].split("/")[-1]
    repo = args.upstream / name
    if not (repo / ".git").exists():
        repo = args.upstream / "references" / name
    prefix = meta.get("path", "").rstrip("/")
    paths = [f"{prefix}/{test}" if prefix else test for test in row["upstream_tests"]]
    data = subprocess.check_output(["git", "-C", repo, "cat-file", "--batch"],
                                   input="".join(f"{row['revision']}:{p}\n" for p in paths).encode())
    cursor = 0
    for test in row["upstream_tests"]:
        end = data.index(b"\n", cursor)
        _, kind, size = data[cursor:end].split()
        if kind != b"blob":
            raise ValueError(test)
        cursor = end + 1
        yield {"crate": crate, "file": test, "revision": row["revision"],
               "source": data[cursor:cursor + int(size)].decode()}
        cursor += int(size) + 1


def validate_target(crate, target):
    path, function = target.split("::")
    text = (root / "crates" / crate / path).read_text()
    if not re.search(r"#\[test\]\s+fn\s+" + re.escape(function) + r"\s*\(", text):
        raise ValueError(f"Missing Rust test: {crate}/{target}")


def dynamic_mappings():
    groups = {}
    for group in json.loads((tools / "dynamic-ports.json").read_text()):
        key = tuple(group[k] for k in ("crate", "file", "line", "expression", "revision"))
        cases = group["cases"]
        if key in groups or not cases or len({c["name"] for c in cases}) != len(cases):
            raise ValueError(f"Duplicate or empty dynamic group: {key}")
        for case in cases:
            validate_target(group["crate"], case["rust"])
        groups[key] = cases
    return groups


def mappings():
    ports = {}
    entries = [entry for path in sorted(tools.glob("test-ports*.json"))
               for entry in json.loads(path.read_text())]
    for entry in entries:
        crate, test, line, title, target = entry
        validate_target(crate, target)
        key = (crate, test, line, title)
        if key in ports:
            raise ValueError(f"Duplicate mapping: {key}")
        ports[key] = target
    return ports


rows = json.loads(subprocess.check_output(
    [sys.executable, tools / "porting.py", "--json", "--upstream", args.upstream]))
files = json.loads(subprocess.check_output(
    ["node", "--expose-internals", tools / "test-ports.cjs"],
    input=json.dumps([source for row in rows for source in sources(row)]).encode()))
ports = mappings()
dynamic = dynamic_mappings()
reviewed_groups = reviewed_cases = 0
summary = {}
for file in files:
    crate = file["crate"]
    counts = summary.setdefault(crate, dict(suites=0, dynamic=0, mapped=0, unmapped=0, no_sites=0))
    if not file["records"]:
        counts["no_sites"] += 1
    for record in file["records"]:
        key = (crate, file["file"], record["line"], record["name"])
        if record["suite"]:
            status = "suites"
        elif record["dynamic"]:
            status = "dynamic"
            cases = dynamic.pop((*key, file["revision"]), None)
            if cases:
                record["cases"] = cases
                reviewed_groups += 1
                reviewed_cases += len(cases)
        elif key in ports:
            record["rust"] = ports.pop(key)
            status = "mapped"
        else:
            status = "unmapped"
        record["status"] = status
        counts[status] += 1
if dynamic:
    raise ValueError(f"Stale dynamic mappings: {list(dynamic)}")
if ports:
    raise ValueError(f"Stale mappings: {ports}")
total = {k: sum(row[k] for row in summary.values()) for k in next(iter(summary.values()))}
if args.json:
    print(json.dumps(dict(total=total, summary=summary, files=files,
                          dynamic_review=dict(sites=reviewed_groups, cases=reviewed_cases)), indent=2))
else:
    print(f"{'crate':28}", *(f"{k:>9}" for k in total))
    print(f"Reviewed dynamic cases: {reviewed_cases} from {reviewed_groups} registration sites")
    for crate, counts in [*summary.items(), ("TOTAL", total)]:
        print(f"{crate:28}", *(f"{n:9}" for n in counts.values()))
