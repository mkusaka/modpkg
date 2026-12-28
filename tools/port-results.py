"""Join the pinned mapping ledger to a successful Nextest run on one OS."""
from collections import defaultdict
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent


def results(log):
    tests = defaultdict(set)
    total = 0
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    for binary, name in re.findall(r"\bPASS\s+\[[^\]]+\]\s+\(\s*\d+/\d+\)\s+(\S+)\s+(\S+)", log):
        package, _, target = binary.partition("::")
        kind = "src" if not target or target.startswith("bin/") else "tests/" + target
        tests[package, kind, name.split("::")[-1]].add((binary, name))
        total += 1
    summary = re.search(r"Summary\s+\[[^\]]+\]\s+(\d+) tests run:\s+(\d+) passed", log)
    if not total or not summary or total != int(summary[1]) or total != int(summary[2]):
        raise ValueError("Missing, failed or incomplete Nextest log")
    return tests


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
        observed = True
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


def main(path, docs=False):
    log = path.read_text(encoding="utf-8", errors="replace")
    literals = (
        (crate, [target], 1)
        for ledger in sorted(HERE.glob("test-ports*.json"))
        for crate, _, _, _, target in json.loads(ledger.read_text(encoding="utf-8"))
    )
    if docs:
        return check_docs(log, literals)
    tests = results(log)
    report(tests, "Literal", literals)
    dynamic = json.loads((HERE / "dynamic-ports.json").read_text(encoding="utf-8"))
    report(tests, "Dynamic", dynamic_targets(dynamic))
    report(tests, "Parent call", (
        (suite["crate"], group["rust"], len(group["calls"]))
        for suite in json.loads((HERE / "suite-ports.json").read_text(encoding="utf-8"))
        for group in suite["targets"]
    ))


if __name__ == "__main__":
    main(Path(sys.argv[1]), "--doctests" in sys.argv[2:])
