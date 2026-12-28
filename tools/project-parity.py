"""Compare two clean project checkouts including installed files and both locks."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
import tempfile

tree = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))


def install(project, command, *, ignore_scripts=False):
    for path in ("package.json", "package-lock.json"):
        if not (project / path).is_file():
            raise ValueError(f"Missing {path} in {project}")
    if (project / "node_modules").is_symlink() or (project / "node_modules").exists():
        raise ValueError(f"Expected a clean checkout at {project}")
    lifecycle = "--ignore-scripts" if ignore_scripts else "--foreground-scripts"
    subprocess.run([*command, "ci", "--no-fund", "--no-audit", lifecycle],
                   cwd=project, check=True, timeout=360)
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", "package.json", "package-lock.json"],
                   cwd=project, check=True)
    return tree["snapshot"](project)


def project_files(project):
    """Capture lifecycle outputs outside the installation, including ignored files."""
    files = {}

    def fail(error):
        raise error

    for parent, dirs, names in os.walk(project, onerror=fail):
        dirs[:] = [name for name in dirs if name not in {".git", "node_modules"}]
        for name in dirs + names:
            path = Path(parent, name)
            key = path.relative_to(project).as_posix()
            if key == ".git":
                continue
            mode = path.lstat().st_mode
            if stat.S_ISREG(mode):
                with path.open("rb") as source:
                    value = hashlib.file_digest(source, "sha256").hexdigest()
            elif stat.S_ISLNK(mode):
                value = os.readlink(path)
            elif stat.S_ISDIR(mode):
                value = None
            else:
                raise ValueError(f"Unexpected project file type: {key}")
            files[key] = (oct(mode), value)
    return files


# actions/checkout f548e57 uses crypto.randomUUID() for runner-temp entries.
UUID4 = r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"
CHECKOUT_TEMP = re.compile(
    rf"(__test__/_temp/git-auth-helper/[^/]+/runner-temp/)"
    rf"(?:git-credentials-({UUID4})\.config|({UUID4})(_known_hosts)?)"
)


def checkout_include(root, child, parent, files, before):
    """Identify the temporary include written by the checkout test's mock git.config."""
    data = (root / child).read_bytes()
    if hashlib.sha256(data).hexdigest() != files[child][1]:
        raise ValueError("Checkout config changed during comparison")
    includes = list(re.finditer(rb"^include\.path ([^\n]*)", data, re.MULTILINE))
    if len(includes) != 1:
        raise ValueError("Expected exactly one temporary checkout include")
    target = includes[0][1]
    start, end = includes[0].span(1)
    name = Path(os.fsdecode(target)).name
    key = parent + name
    match = CHECKOUT_TEMP.fullmatch(key)
    if (not match or not match[2] or key in before or key not in files
            or not stat.S_ISREG(int(files[key][0], 8))
            or target != os.fsencode(root.resolve() / key)):
        raise ValueError("Unexpected checkout include target")
    # Compare the referenced file in the same bundle. Only its random
    # absolute pathname varies. Everything else stays byte-sensitive.
    return match[2], hashlib.sha256(data[:start] + data[end:]).hexdigest()


def checkout_scratch(files, before, root=None):
    """Compare random filenames as multisets, preserving key/known_hosts pairs."""
    bundles = {}
    # configureGlobalAuth creates a private HOME per invocation. Compare the
    # directory mode and the .gitconfig with its referenced file. Keep links,
    # pre-existing files and all other children in the ordinary path diff.
    for path, (mode, _) in list(files.items()):
        match = CHECKOUT_TEMP.fullmatch(path)
        if not match or not match[3] or match[4] or not stat.S_ISDIR(int(mode, 8)):
            continue
        child = path + "/.gitconfig"
        if path in before or child in before or child not in files:
            continue
        child_mode, digest = files[child]
        if not stat.S_ISREG(int(child_mode, 8)):
            continue
        identity = match[3]
        if root is not None:
            identity, digest = checkout_include(root, child, match[1], files, before)
        bundles.setdefault((match[1], identity), []).extend([
            ("home", mode, None), ("gitconfig", child_mode, digest)])
        del files[path], files[child]
    for path, (mode, digest) in list(files.items()):
        match = CHECKOUT_TEMP.fullmatch(path)
        if not match or path in before or not stat.S_ISREG(int(mode, 8)):
            continue
        parent, config, key, hosts = match.groups()
        role = "config" if config else "hosts" if hosts else "key"
        bundles.setdefault((parent, config or key), []).append((role, mode, digest))
        del files[path]
    groups = {}
    for (parent, _), entries in bundles.items():
        group = (parent, tuple(sorted(entries)))
        groups[group] = groups.get(group, 0) + 1
    return groups


def scratch_difference(left, right):
    """Report the first differing fixture without logging config data or hashes."""
    def summary(groups, parent, fields):
        counts = {}
        for (fixture, entries), count in groups.items():
            if fixture == parent:
                key = tuple(entry[:fields] for entry in entries) if fields else ()
                counts[key] = counts.get(key, 0) + count
        return counts

    for parent in sorted({key[0] for key in left.keys() | right.keys()}):
        for fields, reason in enumerate(("bundle counts", "file roles or pairing",
                                         "file modes", "file contents or pairing"), start=0):
            if summary(left, parent, fields) != summary(right, parent, fields):
                return f"{parent} differs in {reason}"
    return None


def compare_projects(reference, native, stage, before=None, *, checkout_test=False):
    expected, actual = project_files(reference), project_files(native)
    if checkout_test:
        left = checkout_scratch(expected, before, reference)
        right = checkout_scratch(actual, before, native)
        if left != right:
            raise SystemExit(f"Checkout test temporary files: {scratch_difference(left, right)}")
        print(json.dumps({"stage": "checkout-scratch", "temporary_entries": sum(
            len(entries) * count for (_, entries), count in left.items())}))
    if expected != actual:
        diff = sorted(k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k))
        raise SystemExit(f"{stage}: {len(diff)} different project entries, first 20: {diff[:20]}")
    changed = [] if before is None else sorted(
        k for k in before.keys() | actual.keys() if before.get(k) != actual.get(k))
    print(json.dumps({"stage": stage, "project_entries": len(actual),
                      "project_sha256": tree["tree_digest"](actual),
                      "changed": len(changed), "first_changes": changed[:20]}))
    return actual


# Pinned actions/labeler 720a7757. The two main.test.ts test.each rows
# deliberately share a title, so compare lists with multiplicity.
LABELER_SUITES = {
    "__tests__/add-labels.test.ts": 6,
    "__tests__/branch.test.ts": 20,
    "__tests__/changedFiles.test.ts": 17,
    "__tests__/labeler.test.ts": 40,
    "__tests__/main.test.ts": 47,
}


def check_labeler(project):
    manifest = json.loads((project / "package.json").read_text())
    scripts = manifest["scripts"]
    if (manifest["name"] != "labeler"
            or scripts["build"] != "tsc && ncc build lib/main.js"
            or scripts["test"] != "node --experimental-vm-modules ./node_modules/jest/bin/jest.js --runInBand"
            or {"prebuild", "postbuild", "pretest", "posttest"} & scripts.keys()):
        raise ValueError("Review the labeler build and test scripts before changing its pin")
    if (project / ".npmrc").exists() or (project / "lib").exists():
        raise ValueError("Expected a clean labeler checkout without local configuration or lib output")
    check_registry_lock(project)


CHECKOUT_SUITES = {
    f"__test__/{name}.test.ts": None for name in (
        "git-auth-helper", "git-directory-helper", "git-command-manager", "ref-helper",
        "input-helper", "unsafe-pr-checkout-helper", "git-version", "url-helper",
        "github-api-helper", "retry-helper",
    )
}


def jest_results(project, report, suites, total):
    """Compare named assertions, ignoring runner timings and absolute checkout paths."""
    root = project.resolve()
    cases = []
    files = set()
    for suite in report["testResults"]:
        name = Path(suite["name"]).resolve().relative_to(root).as_posix()
        if (suite["status"] != "passed" or name in files
                or name not in suites or not suite["assertionResults"]
                or suites[name] not in (None, len(suite["assertionResults"]))):
            raise ValueError(f"Unexpected Jest suite: {name}")
        files.add(name)
        for case in suite["assertionResults"]:
            if case["status"] != "passed" or not case["fullName"]:
                raise ValueError(f"Expected a passing named test in {name}")
            cases.append((name, case["fullName"]))
    if (not report["success"] or files != suites.keys() or len(cases) != total
            or report["numTotalTests"] != len(cases) or report["numPassedTests"] != len(cases)):
        raise ValueError("Incomplete Jest test report")
    return sorted(cases)


def labeler_results(project, report):
    return jest_results(project, report, LABELER_SUITES, sum(LABELER_SUITES.values()))


def exercise_labeler(pairs, installed):
    results = []
    with tempfile.TemporaryDirectory() as scratch:
        def run(index, root, command, *args):
            home = Path(scratch) / str(index)
            home.mkdir(exist_ok=True)
            env = {"PATH": os.environ["PATH"], "HOME": str(home), "CI": "true",
                   "npm_config_offline": "true", "npm_config_update_notifier": "false"}
            subprocess.run([*command, *args], cwd=root, env=env, check=True, timeout=240)

        for index, (root, command) in enumerate(pairs):
            run(index, root, command, "run", "build")
            for name in ("lib/main.js", "dist/index.js"):
                output = root / name
                if output.is_symlink() or not output.is_file() or not output.stat().st_size:
                    raise ValueError(f"Missing labeler output: {name}")
        built = compare_projects(pairs[0][0], pairs[1][0], "build", installed)
        for index, (root, command) in enumerate(pairs):
            output = Path(scratch) / f"report-{index}.json"
            run(index, root, command, "test", "--", "--json", f"--outputFile={output}")
            results.append(labeler_results(root, json.loads(output.read_text())))
    if results[0] != results[1]:
        raise SystemExit("The passing labeler test names differ")
    print(json.dumps({"stage": "jest", "suites": len(LABELER_SUITES), "passed": len(results[0])}))
    compare_projects(pairs[0][0], pairs[1][0], "test", built)


def lowdb_results(stdout):
    """Validate Node 24.24's spec reporter for lowdb 6a6a4398, ignoring timings."""
    names = re.findall(r"^✔ (.+) \([0-9.]+ms\)$", stdout, re.MULTILINE)
    totals = re.findall(r"^ℹ (tests|suites|pass|fail|cancelled|skipped|todo) (\d+)$", stdout, re.MULTILINE)
    wanted = {"tests": 27, "suites": 0, "pass": 27, "fail": 0, "cancelled": 0, "skipped": 0, "todo": 0}
    if (len(totals) != len(wanted) or {k: int(n) for k, n in totals} != wanted
            or len(names) != 27 or len(set(names)) != 27):
        raise ValueError(f"Incomplete lowdb test run: {totals}, {len(names)} names")
    return sorted(names)


def exercise_project(project, pairs, installed):
    """Run the pinned build and test commands on both installations."""
    if project == "actions/labeler":
        return exercise_labeler(pairs, installed)
    if project == "actions/checkout":
        for root, command in pairs:
            subprocess.run([*command, "run", "build"], cwd=root, check=True, timeout=240)
            for name in ("dist/index.js", "lib/main.js"):
                output = root / name
                if output.is_symlink() or not output.is_file() or not output.stat().st_size:
                    raise ValueError(f"Missing compiler output: {name}")
        built = compare_projects(pairs[0][0], pairs[1][0], "build", installed)
        results = []
        with tempfile.TemporaryDirectory() as scratch:
            for index, (root, command) in enumerate(pairs):
                output = Path(scratch) / f"checkout-{index}.json"
                subprocess.run([*command, "test", "--", "--runInBand", "--json",
                                f"--outputFile={output}"], cwd=root, check=True, timeout=240)
                results.append(jest_results(root, json.loads(output.read_text()), CHECKOUT_SUITES, 128))
        if results[0] != results[1]:
            raise SystemExit("The passing checkout test names differ")
        print(json.dumps({"stage": "jest", "suites": len(CHECKOUT_SUITES), "passed": len(results[0])}))
        compare_projects(pairs[0][0], pairs[1][0], "test", built, checkout_test=True)
        return
    if project != "typicode/lowdb":
        raise ValueError(f"Unreviewed project: {project}")
    results = []
    for root, command in pairs:
        run = subprocess.run([*command, "test"], cwd=root, stdout=subprocess.PIPE,
                             encoding="utf-8", timeout=240)
        print(run.stdout, flush=True)
        run.check_returncode()
        results.append(lowdb_results(run.stdout))
    if results[0] != results[1]:
        raise SystemExit("The passing lowdb test names differ")
    print(json.dumps({"stage": "node-test", "passed": len(results[0])}))
    compare_projects(pairs[0][0], pairs[1][0], "test", installed)


def check_template(project):
    """Require the reviewed local-only scripts and pinned registry dependencies."""
    manifest = json.loads((project / "package.json").read_text())
    scripts = manifest["scripts"]
    if (manifest["name"] != "homebridge-plugin-name"
            or scripts["lint"] != "eslint . --max-warnings=0"
            or scripts["build"] != "rimraf ./dist && tsc"
            or {"prebuild", "postbuild", "prelint", "postlint"} & scripts.keys()):
        raise ValueError("Review the template's scripts before changing its pin")
    if (project / ".npmrc").exists() or (project / "dist").exists():
        raise ValueError("Expected a clean template without project config or build output")
    check_registry_lock(project)


def check_registry_lock(project):
    packages = json.loads((project / "package-lock.json").read_text())["packages"]
    for location, pkg in packages.items():
        if location and (not pkg.get("resolved", "").startswith("https://registry.npmjs.org/")
                         or not pkg.get("integrity", "").startswith("sha512-")):
            raise ValueError(f"Expected a pinned registry dependency: {location}")


# Exercise the compiled public entry without constructing a platform or
# connecting to Homebridge, accessory devices, or an external service.
REGISTER = """
import assert from 'node:assert/strict'
import register from './dist/index.js'
import { ExampleHomebridgePlatform } from './dist/platform.js'
const calls = []
register({ registerPlatform: (...args) => calls.push(args) })
assert.equal(typeof ExampleHomebridgePlatform, 'function')
assert.deepEqual(calls, [['ExampleHomebridgePlugin', ExampleHomebridgePlatform]])
"""


def build_template(project, command, label):
    with tempfile.TemporaryDirectory() as home:
        env = {"PATH": os.environ["PATH"], "HOME": home, "npm_config_offline": "true"}
        for script in ("lint", "build"):
            subprocess.run([*command, "run", script], cwd=project, env=env, check=True, timeout=120)
        subprocess.run(["node", "--input-type=module", "-e", REGISTER],
                       cwd=project, env=env, check=True, timeout=30)
    subprocess.run(["git", "diff", "--exit-code", "HEAD", "--", "package.json", "package-lock.json"],
                   cwd=project, check=True)
    dist = project / "dist"
    outputs = {}
    for path in sorted(dist.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"Unexpected output link: {path}")
        if path.is_file():
            data = path.read_bytes()
            if not data:
                raise ValueError(f"Empty output: {path}")
            outputs[path.relative_to(dist).as_posix()] = hashlib.sha256(data).hexdigest()
    required = {"index.js", "index.js.map", "index.d.ts", "platform.js", "platformAccessory.js"}
    if not required.issubset(outputs):
        raise ValueError(f"Missing compiler outputs: {sorted(required - outputs.keys())}")
    print(json.dumps({"runner": label, "lint": "passed", "build": "passed",
                      "synthetic_registration": "passed", "dist_sha256": outputs}))
    return outputs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "oracle", "reference", "native"):
        parser.add_argument(name, type=Path)
    exercise = parser.add_mutually_exclusive_group()
    exercise.add_argument("--homebridge", action="store_true",
                          help="Use the pinned template with install scripts disabled and compare builds")
    exercise.add_argument("--test-project", choices=["actions/checkout", "actions/labeler", "typicode/lowdb"])
    args = parser.parse_args()
    if args.reference.samefile(args.native):
        parser.error("Use distinct checkouts")
    heads = [subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=p).strip()
             for p in (args.reference, args.native)]
    if heads[0] != heads[1]:
        parser.error("Checkouts have different revisions")
    if args.test_project:
        pins = Path(__file__).with_name("projects.txt").read_text().splitlines()
        if not any(line.split()[:2] == [args.test_project, heads[0].decode()] for line in pins):
            parser.error("Unexpected revision for project tests")
    before = compare_projects(args.reference, args.native, "clean")
    if args.homebridge:
        check_template(args.reference)
        check_template(args.native)
    npm = ["node", args.oracle.resolve()]
    mod = [args.binary.resolve()]
    if args.test_project == "actions/labeler":
        check_labeler(args.reference)
        check_labeler(args.native)
    ignore_scripts = args.homebridge or args.test_project == "actions/labeler"
    expected = install(args.reference, npm, ignore_scripts=ignore_scripts)
    actual = install(args.native, mod, ignore_scripts=ignore_scripts)
    print(json.dumps({"revision": heads[0].decode(), "npm": tree["summary"](expected),
                      "mod": tree["summary"](actual)}))
    if expected != actual:
        differences = sorted(k for k in expected.keys() | actual.keys()
                             if expected.get(k) != actual.get(k))
        raise SystemExit(f"{len(differences)} different entries, first 20: {differences[:20]}")
    installed = compare_projects(args.reference, args.native, "ci", before)
    if args.test_project:
        exercise_project(args.test_project, [(args.reference, npm), (args.native, mod)], installed)
    if args.homebridge:
        reference = build_template(args.reference, npm, "npm")
        candidate = build_template(args.native, mod, "mod")
        if reference != candidate:
            raise SystemExit("The emitted TypeScript files differ")


if __name__ == "__main__":
    main()
