"""Compare one offline direct-leaf edit and its failed reversal with pinned npm."""
import argparse
import hashlib
import json
import runpy
import stat
import subprocess
import tempfile
from pathlib import Path

BENCH = runpy.run_path(str(Path(__file__).resolve().with_name("bench-project.py")))
TREE = BENCH["TREE"]
PROJECT = "typicode/lowdb"
EDIT = "node_modules/tinypool/README.md"
FLAGS = ["--offline", "--ignore-scripts", "--no-audit", "--no-fund"]


def metadata(work, snapshot):
    rows = {}
    for key in snapshot:
        record = (work / key).lstat()
        rows[key] = (record.st_dev, record.st_ino, record.st_mode,
                     record.st_mtime_ns, record.st_ctime_ns)
    return rows


def checked(runner, command, operation, cache, env, work, success):
    result = subprocess.run([*command, operation, *FLAGS, *([] if success else ["--json"]), "--cache", cache],
                            cwd=work, env=env, capture_output=True, timeout=180)
    if (result.returncode == 0) != success:
        raise ValueError(f"{runner} {operation} unexpected exit {result.returncode}: "
                         + result.stderr.decode(errors="replace")[-600:])
    return result


def run_arm(directory, runner, command, files, seed, dirty):
    cache, env = BENCH["isolated"](directory / "state", seed)
    work = directory / "work"
    work.mkdir()
    for name, data in files.items():
        (work / name).write_bytes(data)
    checked(runner, command, "ci", cache, env, work, True)
    initial = TREE["snapshot"](work)
    old = metadata(work, initial)
    if dirty:
        readme = work / EDIT
        readme.write_bytes(readme.read_bytes() + b"\nlocal test note\n")
    package = work / "package.json"
    manifest = json.loads(package.read_bytes())
    del manifest["devDependencies"]["husky"]
    package.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    checked(runner, command, "install", cache, env, work, True)
    after = TREE["snapshot"](work)
    evidence = metadata(work, after)
    survivors = [p for p, info in evidence.items() if p in old and
                 p.startswith("node_modules/") and p != TREE["HIDDEN"] and stat.S_ISREG(info[2])]
    kept = sum(old[p][:2] == evidence[p][:2] for p in survivors)

    # Use the original manifest again. This tarball-only fixture must not have
    # a cached husky packument. Check the public project and every module path
    # before/after the actual failed operation; exclude npm's private HOME.
    package.write_bytes(files["package.json"])
    previous = TREE["snapshot"](work)
    identities = metadata(work, previous)
    failure = checked(runner, command, "install", cache, env, work, False)
    current = TREE["snapshot"](work)
    current_ids = metadata(work, current)
    paths = sorted(p for p in previous.keys() | current.keys()
                   if previous.get(p) != current.get(p) or identities.get(p) != current_ids.get(p))
    return initial, after, current, {
        "retained": kept, "survivors": len(survivors), "remove": TREE["summary"](after),
        "failed_restore_status": failure.returncode, "failed_restore_error": json.loads(failure.stdout)["error"],
        "failed_restore_changed": paths,
        "failed_restore": TREE["summary"](current),
        "failed_restore_stderr": failure.stderr.decode(errors="replace")[-500:],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mod", type=Path, required=True)
    parser.add_argument("--npm-cli", type=Path, required=True)
    parser.add_argument("--checkout", type=Path, required=True)
    parser.add_argument("--seed", type=Path, required=True, help="Dedicated tarball-only _cacache directory")
    parser.add_argument("--scratch", type=Path, help="Temporary directory parent")
    parser.add_argument("--dirty", action="store_true", help="Characterize an edited survivor README separately")
    parser.add_argument("--observe-dirty", action="store_true",
                        help="Allow only the known local README difference; never mark it a match")
    args = parser.parse_args()
    if args.observe_dirty and not args.dirty:
        parser.error("--observe-dirty requires --dirty")
    files = BENCH["inputs"](PROJECT, args.checkout)
    npm = ["node", str(args.npm_cli.resolve())]
    native = [str(args.mod.resolve())]
    with tempfile.TemporaryDirectory(dir=args.scratch) as tmp:
        tmp = Path(tmp)
        check_root = tmp / "version"
        _, clean_env = BENCH["isolated"](check_root, None)
        version = subprocess.check_output([*npm, "--version"], env=clean_env, cwd=check_root, text=True).strip()
        if version != "12.2.3":
            raise ValueError(f"Unexpected npm oracle {version}")
        rows = {}
        for runner, command in (("npm", npm), ("mod", native)):
            with tempfile.TemporaryDirectory(dir=tmp) as arm:
                rows[runner] = run_arm(Path(arm), runner, command, files, args.seed, args.dirty)
    before, reference, failure_reference, reference_data = rows["npm"]
    actual_before, actual, actual_failure, actual_data = rows["mod"]
    def differ(a, b):
        return sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
    issues = []
    if actual_before != before:
        issues.append("starting trees differ")
    removed = differ(reference, actual)
    failed = differ(failure_reference, actual_failure)
    if len(reference) != 810 or reference_data["survivors"] != 749 or reference_data["retained"] != 749:
        issues.append("unexpected pinned npm reference")
    if actual_data["survivors"] != 749:
        issues.append("unexpected native survivor count")
    if reference_data["failed_restore_error"].get("code") != "ENOTCACHED":
        issues.append("unexpected cache-only npm reversal diagnostic")
    if actual_data["failed_restore_error"] != reference_data["failed_restore_error"]:
        issues.append("failed restoration's structured diagnostic differs from npm")
    if reference_data["failed_restore_changed"] or actual_data["failed_restore_changed"]:
        issues.append("at least one failed restoration changed live contents, metadata, or identities")
    if not (args.observe_dirty and removed == [EDIT] and failed == [EDIT]):
        if removed or failed:
            issues.append("native tree differs from npm")
        if actual_data["retained"] != reference_data["retained"]:
            issues.append("native replaced unrelated files")
    ok = not (removed or failed or issues) and actual_data["retained"] == reference_data["retained"]
    result = {"project": PROJECT, "revision": BENCH["PINS"][PROJECT][0], "npm_version": version,
              "mod_sha256": hashlib.sha256(args.mod.read_bytes()).hexdigest(), "dirty": args.dirty,
              "parity": ok, "initial_match": actual_before == before, "remove_differences": removed,
              "failed_restore_differences": failed, "npm": reference_data, "mod": actual_data, "issues": issues}
    print(json.dumps(result, sort_keys=True))
    return int(bool(issues))


if __name__ == "__main__":
    raise SystemExit(main())
