"""Report audited Rust test mappings against pinned TAP registration sites."""
from collections import Counter
import argparse
import ast
import itertools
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
output = parser.add_mutually_exclusive_group()
output.add_argument("--json", action="store_true")
output.add_argument("--pending", action="store_true",
                    help="List outstanding upstream sites as JSON lines")
output.add_argument("--pending-details", action="store_true",
                    help="Include pins, TAP selectors, reviewed cases and known differences")
output.add_argument("--suite-details", action="store_true",
                    help="List suite-owned TAP calls for review, excluding child registrations")
parser.add_argument("--check-roadmap", action="store_true",
                    help="Check the reviewed counts in ROADMAP.md against the pinned sources")
output.add_argument("--module-details", action="store_true",
                    help="List candidate TAP calls outside registrations, including standalone files")
output.add_argument("--reports-dir", type=Path,
                    help="Write pending, module and suite details as JSON lines with the summary")
args = parser.parse_args()


def dynamic_progress(files):
    groups = [record for file in files for record in file["records"]
              if record["status"] == "dynamic"]
    partial = [r for r in groups if r.get("cases") and r.get("remaining")]
    return dict(unreviewed=sum(not r.get("cases") for r in groups),
                partial=len(partial), known_missing=sum(r["remaining"] for r in partial))


def check_inventory_paragraph(total, sites, cases, progress, roadmap):
    mapped, missing = total["mapped"], total["unmapped"]
    expected = (
        f"literal count is {mapped:,} of {mapped + missing:,}, leaving {missing:,} unmapped. "
        f"{sites:,} dynamic sites have {cases:,} reviewed cases tracked separately. "
        f"Of {total['dynamic']:,} dynamic sites, {progress['unreviewed']:,} are unreviewed "
        f"and {progress['partial']:,} {'is' if progress['partial'] == 1 else 'are'} partial with "
        f"{progress['known_missing']:,} known {'case' if progress['known_missing'] == 1 else 'cases'} outstanding."
    )
    if expected not in " ".join(roadmap.split()):
        raise ValueError(f"Update ROADMAP.md from the current inventory: {expected}")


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
    # End-to-end tests can exercise a library through the CLI.
    if ":" in path:
        crate, path = path.split(":", 1)
        if not re.fullmatch(r"[a-z0-9-]+", crate):
            raise ValueError(f"Invalid test crate: {target}")
    text = (root / "crates" / crate / path).read_text()
    if function.startswith("compile_fail:"):
        name = function.removeprefix("compile_fail:")
        blocks = re.findall(r"^/// ```compile_fail(?:,E\d{4})?\n((?:///[^\n]*\n)+?)^/// ```$",
                            text, re.MULTILINE)
        pattern = r"^/// fn " + re.escape(name) + r"\(\) \{$"
        if not any(re.search(pattern, block, re.MULTILINE) for block in blocks):
            raise ValueError(f"Missing compile-fail doctest: {crate}/{target}")
        return
    if not re.search(r"#\[test\]\s+fn\s+" + re.escape(function) + r"\s*\(", text):
        raise ValueError(f"Missing Rust test: {crate}/{target}")


def semver_map_cases(inventory, key, target):
    # node-semver/test/map.js uses package.json's coverage map and published
    # files. Check both columns of the Rust fixture against the pinned tree.
    row = next(r for r in inventory if r["crate"] == "node-semver")
    expected = ("node-semver", "test/map.js", 41, "f", row["revision"])
    if key != expected:
        raise ValueError(f"Invalid SemVer map registration: {key}")
    package = next(sources({**row, "upstream_tests": ["package.json"]}))
    manifest = json.loads(package["source"])
    paths = [manifest["tap"]["coverage-map"], *manifest["files"]]
    repo = args.upstream / "node-semver"
    if not (repo / ".git").exists():
        repo = args.upstream / "references" / "node-semver"
    files = subprocess.check_output(
        ["git", "-C", repo, "ls-tree", "-r", "--name-only", row["revision"], "--", *paths],
        text=True).splitlines()
    published = sorted(path for path in files if path.endswith(".js"))
    tests = sorted(path for path in row["upstream_tests"]
                   if path.endswith(".js") and Path(path).parent != Path("test/integration"))
    fixture = root / "crates/node-semver/tests/fixtures/map.in"
    pairs = [line.split() for line in fixture.read_text().splitlines()]
    if [(t, s) for t, s, _ in pairs] != list(zip(tests, published, strict=True)):
        raise ValueError("SemVer test or published file inventory changed")
    return [{"name": test.removeprefix("test/"), "rust": target} for test in tests]


def check_clone_inputs(group):
    # Use the native Windows and POSIX test binaries instead of mocking
    # process.platform. A selector shared by both would pass on just one OS.
    regular = group["line"] == 180
    pin = "repoSha" if regular else "submodsRepoSha"
    target = "local_clone_references" if regular else "local_clone_with_authorized_gitlink"
    source = next(sources({**group, "upstream_tests": [group["file"]]}))["source"]
    refs = source.split("const refs = [", 1)[1].split("]", 1)[0]
    names = [line.strip().rstrip(",").strip("'") for line in refs.splitlines() if line.strip()]
    if ("const platforms = [windowsPlatform, posixPlatform]" not in source
            or "const shallows = [true, null]" not in source
            or f"refs.concat({pin})" not in source):
        raise ValueError("Review pinned git clone axes")
    expected = {}
    for platform, shallow, ref in itertools.product(("posix", "win32"), (True, None), names + [pin]):
        suffix = "_windows" if platform == "win32" else ""
        expected[(platform, shallow, ref)] = f"tests/clone.rs::{target}{suffix}"
    actual = {tuple(case["inputs"]): case["rust"] for case in group["cases"]}
    if actual != expected or len(group["cases"]) != len(expected):
        raise ValueError(f"Git clone input mismatch at line {group['line']}")


def dynamic_mappings(inventory):
    groups = {}
    matrices = json.loads((tools / "dynamic-matrices.json").read_text())
    for name, rows in matrices.items():
        fixture = root / "crates/node-semver/tests/fixtures" / f"{name}.in"
        source = fixture.read_text().split("\n", 1)[1]
        if name.endswith("-intersection"):
            source = source.replace(", true, ", ", True, ").replace(", false, ", ", False, ")
        actual = ast.literal_eval(source)
        if [list(row) for row in actual] != [row[:-1] for row in rows]:
            raise ValueError(f"SemVer fixture changed: {name}")
    for group in json.loads((tools / "dynamic-ports.json").read_text()):
        key = tuple(group[k] for k in ("crate", "file", "line", "expression", "revision"))
        if group.get("matrix") == "semver-map":
            if "cases" in group:
                raise ValueError(f"Invalid SemVer map registration: {key}")
            cases = semver_map_cases(inventory, key, group["rust"])
        elif group.get("matrix") == "can-place-dep":
            if key[:3] != ("arborist", "test/can-place-dep.js", 72) or "cases" in group:
                raise ValueError(f"Invalid peer placement matrix: {key}")
            fixture = root / "crates/arborist/tests/fixtures/can-place-dep.json"
            rows = json.loads(fixture.read_text())
            if len(rows) != 50:
                raise ValueError("Unexpected peer placement fixture count")
            cases = [{"name": row["name"], "rust": group["rust"]} for row in rows]
        elif group.get("matrix") == "reify-output":
            if key[:3] != ("cli", "test/lib/utils/reify-output.js", 383) or "cases" in group:
                raise ValueError(f"Invalid change summary registration: {key}")
            rows = json.loads((root / "crates/cli/tests/fixtures/reify-output.json").read_text())
            fields = ("added", "removed", "changed", "audited", "json", "command")
            expected = set(itertools.product(range(3), range(3), range(3), range(3),
                                             [True, False], ["install"]))
            expected.update((0, 0, 0, 2, flag, "audit") for flag in (True, False))
            if {tuple(row[k] for k in fields) for row in rows} != expected:
                raise ValueError("Missing or unexpected reify output snapshots")
            cases = [{"name": "", "inputs": [row[k] for k in fields], "rust": group["rust"]}
                     for row in rows]
        elif group.get("matrix") == "comparator-normalization":
            if key[:2] != ("node-semver", "test/integration/comparator-normalization.js") or "cases" in group:
                raise ValueError(f"Invalid comparator registration: {key}")
            flags = (False, True)
            if key[2] == 51:
                names = ("", "dev", "v", "vv", "1.dev", "dev.1", "beta.1", "preview")
                builds = ("", "+build", "+build.1")
                spaces = (" ", "  ", "\t", "\n", "\u00a0", "\ufeff")
                rows = itertools.product(names, builds, spaces, flags, flags)
            elif key[2] == 114:
                inputs = ("1.2.3-dev= 1", "1.2.3-v= x", "1.2.3-1.dev= 2.0.0",
                          "1.2.3-dev+build= 1", "1.2.3= 1", "1.2.3-beta.1= 1")
                rows = itertools.product(inputs, flags, flags)
            else:
                raise ValueError(f"Unexpected comparator site: {key}")
            cases = [{"name": "", "inputs": list(row), "rust": group["rust"]} for row in rows]
        elif group.get("matrix") in ("valid-versions", "increments"):
            name = group["matrix"]
            line, count = (13, 22) if name == "valid-versions" else (109, 133)
            if key[:3] != ("node-semver", "test/classes/semver.js", line) or "cases" in group:
                raise ValueError(f"Invalid SemVer class registration: {key}")
            fixture = root / "crates/node-semver/tests/fixtures" / f"{name}.in"
            source = fixture.read_text().split("\n", 1)[1].replace("Some(", "(")
            source = source.replace("true", "True").replace("false", "False")
            rows = ast.literal_eval(source)
            if len(rows) != count:
                raise ValueError(f"Unexpected fixture length: {name}")
            cases = []
            for index, row in enumerate(rows):
                if line == 13:
                    title, inputs = row[0], [row[0]]
                else:
                    version, kind, _, loose, identifier, base = row
                    if (version, kind, identifier) in (
                        ("1.0.0-1", "major", "dev"), ("1.0.0-rc.1+build.4", "prerelease", "rc")
                    ):
                        loose, identifier, base = True, "", False
                    title = f"{version} {kind} {identifier}".strip()
                    inputs = [index, version, kind, loose, identifier, base]
                cases.append({"name": title, "inputs": inputs, "rust": group["rust"]})
        elif "matrix" in group:
            if "cases" in group or group["crate"] != "node-semver":
                raise ValueError(f"Invalid matrix registration: {key}")
            cases = [{"name": title, "rust": group["rust"], "inputs": inputs,
                      "also": group.get("also", [])}
                     for *inputs, title in matrices[group["matrix"]]]
        else:
            cases = group["cases"]
        if group["crate"] == "git" and group["file"] == "test/clone.js":
            check_clone_inputs(group)
        identities = {(c["name"], tuple(c.get("inputs", []))) for c in cases}
        if key in groups or not cases or len(identities) != len(cases):
            raise ValueError(f"Duplicate or empty dynamic group: {key}")
        for case in cases:
            validate_target(group["crate"], case["rust"])
            for target in case.get("also", []):
                validate_target(group["crate"], target)
        if "matrix" in group and group.get("reviewedCases") != len(cases):
            raise ValueError(f"Update reviewedCases for {key} to {len(cases)}")
        expected = group.get("expectedCases")
        if expected is not None and (type(expected) is not int or expected < len(cases)):
            raise ValueError(f"Invalid dynamic case count: {key}")
        groups[key] = (cases, expected)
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


def top_level_mappings():
    reviews = {}
    for row in json.loads((tools / "top-level-ports.json").read_text()):
        key = (row["crate"], row["file"])
        kind = "assertions" if row["targets"] else "helper"
        if key in reviews or row["kind"] != kind:
            raise ValueError(f"Invalid top-level review: {key}")
        reviews[key] = row
    return reviews


def call_mappings(paths, fields, *, allow_helpers=False):
    result = {}
    for row in (r for path in paths for r in json.loads(path.read_text())):
        key = tuple(row[k] for k in fields)
        if allow_helpers and not row["targets"] and row.get("kind") == "helper":
            continue
        if key in result or not row["targets"]:
            raise ValueError(f"Duplicate or empty assertion mapping: {key}")
        calls = result[key] = {}
        for group in row["targets"]:
            if not group["calls"] or not group["rust"]:
                raise ValueError(f"Empty assertion group: {key}")
            for target in group["rust"]:
                validate_target(row["crate"], target)
            for line, column, method in group["calls"]:
                selector = line, column, method
                if selector in calls:
                    raise ValueError(f"Duplicate assertion call: {key} {selector}")
                calls[selector] = group["rust"]
    return result


def check_placement_inputs(file, cases, pending):
    # Each invocation emits one numbered placements or thrown-error snapshot.
    # Count duplicate descriptions as separate invocations.
    paths = ["test/place-dep.js", "tap-snapshots/test/place-dep.js.test.cjs"]
    source, snapshots = (item["source"] for item in sources(
        {"crate": "arborist", "revision": file["revision"], "upstream_tests": paths}))
    exports = re.findall(
        r"^exports\[`test/place-dep\.js TAP placement tests (.+) > (?:placements|thrown error) \d+`\]",
        snapshots, re.M)
    recorded = [case["name"] for case in cases] + pending["titles"]
    if not exports or Counter(exports) != Counter(recorded):
        raise ValueError("Placement inventory differs from pinned TAP snapshots")
    lines = source.splitlines()
    for title, anchors in zip(pending["titles"], pending["sources"], strict=True):
        parts = [lines[n - 1].split("'")[1] for n in anchors]
        if "".join(parts) != title:
            raise ValueError(f"Stale placement source lines: {anchors}")


def check_lock_inputs(file, cases, pending):
    path = "tap-snapshots/test/shrinkwrap.js.test.cjs"
    snapshot = next(sources({"crate": "arborist", "revision": file["revision"],
                             "upstream_tests": [path]}))["source"]
    exports = re.findall(
        r"^exports\[`test/shrinkwrap\.js TAP loadActual tests (.+) > shrinkwrap data \d+`\]",
        snapshot, re.M)
    recorded = [case["name"] for case in cases] + pending
    if not exports or Counter(exports) != Counter(recorded):
        raise ValueError("Lock inventory differs from pinned TAP snapshots")


def check_shim_skips(row):
    # Reconstruct TAP registrations without executing upstream shell probes.
    # A missing shell skips its entire plan. The other two branches describe
    # independent cases for shells that are available.
    source = next(sources({**row, "upstream_tests": [row["file"]]}))["source"]
    programs = source.split("const shells = Object.entries({", 1)[1].split("}).map", 1)[0]
    shells = []
    for line in programs.strip().splitlines():
        key, value = line.split(":", 1)
        name = key.strip().strip("'")
        shells.append(name + " bash" if "bash.exe" in value else name)
    plan = source.split("const tests = [", 1)[1].split("\n  ]", 1)[0]
    commands = [line for line in plan.splitlines() if "{ bin:" in line]
    if not commands or len(commands) != len(plan.strip().splitlines()):
        raise ValueError("Review Windows shim argument matrix")
    if row["line"] == 321:
        if "`${testName} - ${skip.reason}`" not in source:
            raise ValueError("Review Windows shim availability reasons")
        expected = [f"{name} - {{reason}}" for name in shells]
    elif row["line"] == 331:
        cwd = [line for line in commands if re.search(
            r"bin: 'npm', params: \[['`]test|bin: 'npx', params: \[['`]\.", line)]
        expected = [row["name"]] * len(cwd)
    elif row["line"] == 333:
        allowed = source.split("fullPath && ![", 1)[1].split("].includes(name)", 1)[0]
        full_path = re.findall(r"'([^']+)'", allowed)
        expected = [f"{name} runs the shim by name only"
                    for name in shells if name not in full_path
                    for line in commands if "fullPath: true" in line]
    else:
        raise ValueError("Review new Windows shim skip site")
    if expected != row["titles"]:
        raise ValueError(f"Windows shim skip matrix differs at {row['line']}: {expected}")


def pending_dynamic():
    # Preserve repeated TAP skip labels in source order. A shell availability
    # check and its inner skip branches cannot all execute on the same run.
    result = {}
    for row in json.loads((tools / "pending-dynamic.json").read_text(encoding="utf-8")):
        key = tuple(row[k] for k in ("crate", "file", "line", "name", "revision", "kind"))
        titles = row["titles"]
        if (key in result or not isinstance(titles, list) or not titles
                or not all(isinstance(title, str) and title.strip() for title in titles)):
            raise ValueError(f"Invalid pending dynamic record: {key}")
        if row["file"] == "test/bin/windows-shims.js" and row["kind"] == "skip":
            check_shim_skips(row)
        condition = row.get("condition")
        anchors = row.get("sources")
        if anchors is not None:
            if (len(anchors) != len(titles) or any(
                    not lines or not all(type(n) is int and n > 0 for n in lines)
                    for lines in anchors)
                    or len({tuple(lines) for lines in anchors}) != len(titles)):
                raise ValueError(f"Invalid source anchors: {key}")
        elif not condition and len(titles) != len(set(titles)):
            raise ValueError(f"Repeated titles require a branch description: {key}")
        if condition and row["kind"] != "skip":
            raise ValueError(f"Conditional skip attached to active test: {key}")
        result[key] = row
    return result


def known_differences():
    result = {}
    for row in json.loads((tools / "port-differences.json").read_text()):
        key = tuple(row[k] for k in ("crate", "file", "line", "name", "revision", "kind"))
        if key in result or not row["difference"].strip() or not row["rust"]:
            raise ValueError(f"Invalid difference record: {key}")
        for target in row["rust"]:
            validate_target(row["crate"], target)
        result[key] = {"reason": row["difference"], "related_tests": row["rust"]}
    return result


rows = json.loads(subprocess.check_output(
    [sys.executable, tools / "porting.py", "--json", "--upstream", args.upstream]))
files = json.loads(subprocess.check_output(
    ["node", "--expose-internals", tools / "test-ports.cjs"],
    input=json.dumps([source for row in rows for source in sources(row)]).encode()))
suite_ports = call_mappings([tools / "suite-ports.json"],
                            ("crate", "file", "revision", "line", "name"))
differences = known_differences()
pending = pending_dynamic()
top_level = top_level_mappings()
standalone = call_mappings([tools / "top-level-ports.json"], ("crate", "file", "revision"),
                           allow_helpers=True)
standalone_count = 0
ports = mappings()
dynamic = dynamic_mappings(rows)
reviewed_groups = reviewed_cases = 0
upstream_inactive = {kind: dict(sites=0, reviewed=0) for kind in ('skip', 'todo')}
summary = {}
for file in files:
    crate = file["crate"]
    counts = summary.setdefault(crate, dict(suites=0, dynamic=0, mapped=0, unmapped=0, no_sites=0))
    if not file["records"]:
        counts["no_sites"] += 1
        review = top_level.pop((crate, file["file"]), None)
        if not review or review["revision"] != file["revision"]:
            raise ValueError(f"Missing or stale standalone review: {crate} {file['file']}")
        targets = standalone.pop((crate, file["file"], file["revision"]), {})
        for call in file.get("outside_calls", []):
            selected = targets.pop((call["line"], call["column"], call["method"]), None)
            if not selected:
                raise ValueError(f"Unmapped standalone call: {crate} {file['file']} {call}")
            call["rust"] = selected
            standalone_count += 1
        if targets:
            raise ValueError(f"Stale standalone calls: {crate} {file['file']} {list(targets)}")
        file["top_level"] = review
    for record in file["records"]:
        key = (crate, file["file"], record["line"], record["name"])
        if record["suite"]:
            status = "suites"
            suite_key = (crate, file["file"], file["revision"], record["line"], record["name"])
            targets = suite_ports.pop(suite_key, {})
            for call in record.get("calls", []):
                target = targets.pop((call["line"], call["column"], call["method"]), None)
                if target:
                    call["rust"] = target
            if targets:
                raise ValueError(f"Stale suite calls: {suite_key} {list(targets)}")
        elif record["dynamic"]:
            status = "dynamic"
            cases, expected = dynamic.pop((*key, file["revision"]), (None, None))
            if expected is not None:
                record["remaining"] = expected - len(cases)
            if cases:
                record["cases"] = cases
                reviewed_groups += 1
                reviewed_cases += len(cases)
            if not cases or record.get("remaining"):
                site = (*key, file["revision"], record["kind"])
                row = pending.pop(site, None)
                if not row:
                    raise ValueError(f"Inventory pending inputs for {site}")
                titles = row["titles"]
                if cases and (len(titles) != record["remaining"]
                              or set(titles).intersection(c["name"] for c in cases)):
                    raise ValueError(f"Pending inputs disagree with partial mapping: {site}")
                if "sources" in row:
                    record["pending_sources"] = row["sources"]
                record["pending_titles"] = titles
                if "condition" in row:
                    record["skip_condition"] = row["condition"]
            if key == ("arborist", "test/place-dep.js", 87, "desc"):
                check_placement_inputs(file, cases or [], {
                    "titles": record.get("pending_titles", []),
                    "sources": record.get("pending_sources", []),
                })
            if key == ("arborist", "test/shrinkwrap.js", 1367, "root"):
                check_lock_inputs(file, cases or [], record.get("pending_titles", []))
        elif key in ports:
            record["rust"] = ports.pop(key)
            status = "mapped"
        else:
            status = "unmapped"
        # Preserve the denominator and pending output. A direct t.skip or
        # t.todo registration is not evidence of an executed upstream test.
        if not record["suite"] and record["kind"] in upstream_inactive:
            inactive = upstream_inactive[record["kind"]]
            inactive["sites"] += 1
            if "rust" in record or "cases" in record:
                inactive["reviewed"] += 1
        # Partially mapped loops can still have a documented incompatibility.
        # Remove the evidence when the last pending input obtains a port.
        if status == "unmapped" or (status == "dynamic" and "pending_titles" in record):
            evidence = differences.pop((*key, file["revision"], record["kind"]), None)
            if evidence:
                record["difference"] = evidence
        record["status"] = status
        counts[status] += 1
if pending:
    raise ValueError(f"Stale or newly mapped pending inputs: {list(pending)}")
if suite_ports:
    raise ValueError(f"Stale suite mappings: {list(suite_ports)}")
if differences:
    raise ValueError(f"Stale or newly mapped differences: {list(differences)}")
if standalone:
    raise ValueError(f"Stale standalone selectors: {list(standalone)}")
if top_level:
    raise ValueError(f"Stale top-level mappings: {list(top_level)}")
if dynamic:
    raise ValueError(f"Stale dynamic mappings: {list(dynamic)}")
if ports:
    raise ValueError(f"Stale mappings: {ports}")
total = {k: sum(row[k] for row in summary.values()) for k in next(iter(summary.values()))}
progress = dynamic_progress(files)
pending_inputs = sum(len(record.get("pending_titles", [])) for file in files
                     for record in file["records"] if record["kind"] == "test")
if args.check_roadmap:
    subprocess.run([sys.executable, tools / "check-tap-input.py", "--upstream", args.upstream],
                   check=True, stdout=sys.stderr)
    roadmap = (root / "ROADMAP.md").read_text(encoding="utf-8")
    if f"tracks {standalone_count:,} standalone calls" not in " ".join(roadmap.split()):
        raise ValueError("Update standalone call count in ROADMAP.md")
    check_inventory_paragraph(total, reviewed_groups, reviewed_cases, progress, roadmap)
    if f"identifies {pending_inputs} test inputs" not in " ".join(roadmap.split()):
        raise ValueError("Update pending dynamic input count in ROADMAP.md")
suite_calls = [{"crate": file["crate"], "file": file["file"],
                "revision": file["revision"], **record}
               for file in files for record in file["records"]
               if record["suite"] and record.get("calls")]
call_total = sum(len(s["calls"]) for s in suite_calls)
call_mapped = sum("rust" in c for s in suite_calls for c in s["calls"])
if args.check_roadmap:
    expected = (f"Excluding fixture creation leaves {call_total:,} candidate calls in "
                f"{len(suite_calls):,} parent suites. "
                f"[Suite mappings](tools/suite-ports.json) link {call_mapped:,} calls to Rust tests.")
    if expected not in " ".join((root / "ROADMAP.md").read_text().split()):
        raise ValueError(f"Update ROADMAP.md from the current suite inventory: {expected}")
# A top-level assertion in a file with tests is neither a registration
# nor a parent-suite call. Do not inflate the mapped leaf or suite totals.
mixed_files = [file for file in files if file["records"] and file.get("outside_calls")]
outside = Counter(call["scope"] for file in mixed_files for call in file["outside_calls"])
module_ports = call_mappings(sorted(tools.glob("module-ports-*.json")),
                             ("crate", "file", "revision"))
outside_mapped = Counter()
for file in mixed_files:
    key = file["crate"], file["file"], file["revision"]
    targets = module_ports.pop(key, {})
    for call in file["outside_calls"]:
        selected = targets.pop((call["line"], call["column"], call["method"]), None)
        if selected:
            call["rust"] = selected
            outside_mapped[call["scope"]] += 1
    if targets:
        raise ValueError(f"Stale outside calls: {key} {list(targets)}")
if module_ports:
    raise ValueError(f"Stale outside mappings: {list(module_ports)}")
if args.check_roadmap:
    expected = (f"Outside registered tests, {outside_mapped['module']:,} of {outside['module']:,} "
                f"module calls and {outside_mapped['helper']:,} of {outside['helper']:,} helper "
                f"calls have Rust selectors across {len(mixed_files):,} mixed files.")
    if expected not in " ".join(roadmap.split()):
        raise ValueError(f"Update ROADMAP.md from the current module inventory: {expected}")


def pending_records():
    for file in files:
        if "top_level" in file:
            continue
        for record in file["records"] or [dict(status="no_sites")]:
            if record["status"] not in ("unmapped", "dynamic", "no_sites"):
                continue
            if "cases" in record and not record.get("remaining"):
                continue
            yield {"crate": file["crate"], "file": file["file"], "revision": file["revision"], **record}


def module_records():
    for file in files:
        if file.get("outside_calls"):
            yield {"crate": file["crate"], "file": file["file"],
                   "revision": file["revision"], "calls": file["outside_calls"]}


def write_records(records, stream):
    for record in records:
        print(json.dumps(record), file=stream)


if args.check_roadmap:
    # Totals alone cannot distinguish a legitimate new difference from a
    # missing selector. Every pending site must retain review evidence tied
    # to the exact upstream revision, line and registration kind.
    for record in pending_records():
        if not record.get("difference"):
            raise ValueError(f"Unreviewed registration: {record['crate']} {record['file']}:{record.get('line')}")
    if call_mapped != call_total or any(outside_mapped[k] != v for k, v in outside.items()):
        raise ValueError("Unmapped suite, module or helper assertion")


if args.reports_dir:
    args.reports_dir.mkdir(parents=True, exist_ok=True)
    for name, records in [("pending", pending_records()), ("module", module_records()), ("suite", suite_calls)]:
        with (args.reports_dir / f"{name}.jsonl").open("w", encoding="utf-8") as stream:
            write_records(records, stream)

if args.module_details:
    write_records(module_records(), sys.stdout)
elif args.suite_details:
    write_records(suite_calls, sys.stdout)
elif args.pending_details:
    write_records(pending_records(), sys.stdout)
elif args.pending:
    for record in pending_records():
        print(json.dumps([record["crate"], record["file"], record.get("line"),
                          record.get("name"), record["status"]]))
elif args.json:
    print(json.dumps(dict(total=total, summary=summary, files=files,
                          upstream_inactive=upstream_inactive,
                          outside_registrations=dict(mapped=dict(outside_mapped), files=len(mixed_files), module=outside["module"],
                                                     helper=outside["helper"]),
                          suite_review=dict(suites=len(suite_calls), calls=call_total,
                                            mapped=call_mapped, unmapped=call_total - call_mapped),
                          dynamic_review=dict(sites=reviewed_groups, cases=reviewed_cases,
                                              pending_inputs=pending_inputs, **progress)), indent=2))
else:
    print(f"{'crate':28}", *(f"{k:>9}" for k in total))
    print(f"Suite call review: {len(suite_calls)} suites with "
          f"{call_total} candidate calls, {call_mapped} with mappings")
    print(f"Standalone TAP calls: {standalone_count}")
    print(f"Outside registrations in {len(mixed_files)} mixed files: "
          f"{outside['module']} module and {outside['helper']} helper call sites")
    print(f"Outside calls mapped: {outside_mapped['module']} module and "
          f"{outside_mapped['helper']} helper call sites")
    print(f"Reviewed dynamic cases: {reviewed_cases} from {reviewed_groups} registration sites")
    print(f"Dynamic sites: {progress['unreviewed']} unreviewed, {progress['partial']} partial "
          f"({progress['known_missing']} known cases outstanding in partial sites)")
    print(f"Pending dynamic test inputs: {pending_inputs} (excluding explicit skips)")
    for kind, info in upstream_inactive.items():
        print(f"Upstream explicit {kind}: {info['sites']} leaf sites, "
              f"{info['reviewed']} with mappings (included in totals)")
    for kind in ("assertions", "helper"):
        count = sum(f.get("top_level", {}).get("kind") == kind for f in files)
        print(f"Reviewed top-level {kind} files: {count}")
    for crate, counts in [*summary.items(), ("TOTAL", total)]:
        print(f"{crate:28}", *(f"{n:9}" for n in counts.values()))
