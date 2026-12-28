"""Join the pinned mapping ledger to a successful Nextest run on one OS."""
from collections import defaultdict
import hashlib
import json
import os
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent


def results(log):
    tests = defaultdict(set)
    total = 0
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    indexes = set()
    sizes = set()
    identities = set()
    pattern = r"(?m)^\s*PASS\s+\[[^\]]+\]\s+\(\s*(\d+)/(\d+)\)\s+(\S+)\s+(\S+)"
    for index, size, binary, name in re.findall(pattern, log):
        indexes.add(int(index))
        sizes.add(int(size))
        identities.add((binary, name))
        package, _, target = binary.partition("::")
        kind = "src" if not target or target.startswith("bin/") else "tests/" + target
        tests[package, kind, name.split("::")[-1]].add((binary, name))
        total += 1
    summaries = re.findall(r"(?m)^\s*Summary\s+\[[^\]]+\]\s+([^\r\n]*)", log)
    summary = re.fullmatch(r"(\d+) tests? run:\s+(\d+) passed(?: \(\d+ slow\))?(?:, \d+ skipped)?\s*", summaries[0]) if len(summaries) == 1 else None
    if (not total or summary is None or tuple(map(int, summary.groups())) != (total, total)
            or sizes != {total} or indexes != set(range(1, total + 1)) or len(identities) != total):
        raise ValueError("Missing, failed or incomplete Nextest log")
    return tests


def local_shards(logs):
    """Combine disjoint local runs only after validating every individual run."""
    combined = defaultdict(set)
    seen = set()
    for log in logs:
        for key, entries in results(log).items():
            if seen.intersection(entries):
                raise ValueError("Overlapping Nextest shards")
            combined[key].update(entries)
            seen.update(entries)
    if not seen:
        raise ValueError("No Nextest shards")
    return combined


def status(tests, crate, selector):
    path, name = selector.split("::", maxsplit=1)
    if path.startswith("../"):
        _, crate, path = path.split("/", 2)
    if ":" in path:
        crate, path = path.split(":", maxsplit=1)
    if name.startswith("compile_fail:"):
        return "doctest"
    parts = Path(path).with_suffix("").parts
    kind = "tests/" + parts[1] if parts[0] == "tests" else "src"
    matches = tests.get(("modpkg-" + crate, kind, name), set())
    if not matches:
        return "unobserved"
    # Functions compiled via include! or #[path] can live in a different
    # module. Do not attribute them to a similarly named test automatically.
    module = parts[1:] if kind == "src" else parts[2:]
    if module and module[-1] in {"lib", "main", "mod"}:
        module = module[:-1]
    if crate == "cli":
        if module[:2] == ("utils", "error_report"):
            module = module[1:]
        module = {
            "src/cli/npm.rs": ("npm",),
            "src/utils/cli_only_flag.rs": ("cli_only_flag",),
            "src/commands/ci/registry_resolved.rs": ("commands", "ci", "registry_tests"),
            "src/commands/doctor/checks_upstream.rs": ("commands", "doctor", "checks", "upstream"),
            "src/commands/patch_diff.rs": ("commands", "patch", "patch_diff"),
        }.get(path, module)
    if module:
        prefix = "::".join(module) + "::"
        matches = {(binary, full) for binary, full in matches if full.startswith(prefix)}
        if not matches:
            return "module mismatch"
    return "passed" if len(matches) == 1 else "ambiguous"


def report(tests, label, groups):
    passed = total = 0
    missing = set()
    for crate, targets, count in groups:
        total += count
        observed = bool(targets)
        for target in targets:
            outcome = status(tests, crate, target)
            if outcome != "passed":
                missing.add((crate, target, outcome))
                observed = False
        if observed:
            passed += count
    print(f"{label}: {passed}/{total} mapped entries matched passing test names on {sys.platform}")
    for row in sorted(missing):
        print(json.dumps([label, *row]))
    return passed, total


def dynamic_targets(groups):
    # Matrix expansion lives in test-ports.py. Its pinned-source check
    # validates reviewedCases and every target against the actual fixtures.
    for group in groups:
        if "matrix" in group:
            yield group["crate"], [group["rust"], *group.get("also", [])], group["reviewedCases"]
        else:
            for case in group["cases"]:
                yield group["crate"], [case["rust"], *case.get("also", [])], 1


def doctest_line(source, function):
    fence = None
    marker = "/// ```"
    for line, text in enumerate(source.splitlines(), 1):
        if text.startswith(marker):
            fence = line if "compile_fail" in text else None
        elif fence and text == "/// fn " + function + "() {":
            return fence
    raise ValueError(f"Missing compile-fail example: {function}")


def check_docs(log, groups):
    passed = set(re.findall(
        r"test (crates/\S+\.rs) - .*? \(line (\d+)\) - compile fail \.\.\. ok",
        log.replace("\\", "/")))
    count = 0
    for crate, targets, _ in groups:
        for target in targets:
            if "::compile_fail:" not in target:
                continue
            source, function = target.split("::compile_fail:")
            if ":" in source:
                crate, source = source.split(":", 1)
            file = Path("crates", crate, source)
            line = doctest_line((HERE.parent / file).read_text(encoding="utf-8"), function)
            if (file.as_posix(), str(line)) not in passed:
                raise ValueError(f"No passing doctest for {target} at {file}:{line}")
            count += 1
    print(f"Literal: {count} mapped compile-fail entries matched passing doctests on {sys.platform}")


def ledgers():
    literal = [
        (crate, [target], 1)
        for ledger in sorted(HERE.glob("test-ports*.json"))
        for crate, _, _, _, target in json.loads(ledger.read_text(encoding="utf-8"))
    ]
    dynamic = json.loads((HERE / "dynamic-ports.json").read_text(encoding="utf-8"))
    parents = [
        (suite["crate"], group["rust"], len(group["calls"]))
        for suite in json.loads((HERE / "suite-ports.json").read_text(encoding="utf-8"))
        for group in suite["targets"]
    ]
    outside = [
        (row["crate"], group["rust"], len(group["calls"]))
        for path in sorted(HERE.glob("module-ports-*.json"))
        for row in json.loads(path.read_text(encoding="utf-8"))
        for group in row["targets"]
    ]
    # A passing regression for a documented divergence is not a passing npm case.
    regressions = json.loads((HERE / "port-differences.json").read_text(encoding="utf-8"))
    differences = [
        (row["crate"], row["rust"], 1)
        for row in regressions if row["kind"] == "test"
    ]
    # Keep these separate from executable npm assertions and parity counts.
    inactive = [
        (row["crate"], row["rust"], 1)
        for row in regressions if row["kind"] == "skip"
    ]
    standalone = [
        (row["crate"], group["rust"], len(group["calls"]))
        for row in json.loads((HERE / "top-level-ports.json").read_text(encoding="utf-8"))
        for group in row["targets"]
    ]
    return {"Literal": literal, "Dynamic": list(dynamic_targets(dynamic)),
            "Parent call": parents, "Outside call": outside,
            "Standalone call": standalone, "Known difference regression": differences,
            "Upstream skip regression": inactive}


def test_groups(ledgers):
    # The doctest step independently checks the exact source line of each
    # compile-fail literal. Never give it credit from a Nextest name.
    return [(label, crate, targets, count)
            for label, rows in ledgers.items()
            for crate, targets, count in rows
            if not (label == "Literal" and len(targets) == 1 and "::compile_fail:" in targets[0])]


def fingerprint(groups):
    return hashlib.sha256(json.dumps(groups, separators=(",", ":")).encode()).hexdigest()


def evidence(tests, groups):
    # Emit only indexes, keeping job outputs small. A group is observed only
    # if every required target passed together on this specific runner.
    missing = [i for i, (_, crate, targets, _) in enumerate(groups)
               if not targets or any(status(tests, crate, target) != "passed" for target in targets)]
    return {"ledger": fingerprint(groups), "missing": missing}


def verify_matrix(groups, outputs):
    expected = fingerprint(groups)
    missing = set(range(len(groups)))
    for platform in ("linux", "darwin", "win32"):
        if not outputs.get(platform):
            raise ValueError(f"No Nextest evidence for {platform}")
        data = json.loads(outputs[platform])
        if data.get("ledger") != expected:
            raise ValueError(f"Different mapping ledger on {platform}")
        indexes = data.get("missing")
        if not isinstance(indexes, list) or any(
                type(i) is not int or not 0 <= i < len(groups) for i in indexes):
            raise ValueError(f"Invalid mapping indexes on {platform}")
        missing.intersection_update(indexes)
    if missing:
        for i in sorted(missing):
            print(json.dumps(groups[i]))
        raise ValueError(f"{len(missing)} mapped groups lack a complete passing run on any OS")
    for label in dict.fromkeys(group[0] for group in groups):
        count = sum(n for kind, _, _, n in groups if kind == label)
        print(f"{label}: {count} mapped entries backed by Nextest across the OS matrix")


def main(path, docs=False, output=None):
    log = path.read_text(encoding="utf-8", errors="replace")
    mappings = ledgers()
    if docs:
        return check_docs(log, mappings["Literal"])
    tests = results(log)
    for label, rows in mappings.items():
        report(tests, label, rows)
    if output is not None:
        result = evidence(tests, test_groups(mappings))
        with output.open("a", encoding="utf-8") as stream:
            print(f"{sys.platform}={json.dumps(result, separators=(',', ':'))}", file=stream)


if __name__ == "__main__":
    if sys.argv[1] == "--local-shards":
        # Diagnostic only. Local runs must never supply a platform job output.
        tests = local_shards(Path(path).read_text(encoding="utf-8", errors="replace")
                             for path in sys.argv[2:])
        for label, rows in ledgers().items():
            report(tests, label, rows)
    elif sys.argv[1] == "--verify-matrix":
        verify_matrix(test_groups(ledgers()), json.loads(os.environ["PORT_RESULTS"]))
    else:
        destination = Path(os.environ["GITHUB_OUTPUT"]) if "--job-output" in sys.argv else None
        main(Path(sys.argv[1]), "--doctests" in sys.argv[2:], destination)
