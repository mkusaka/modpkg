"""Compare complete npm 12.2.3 strategy transitions for shared workspace peers."""
import argparse
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
from threading import Thread


FIXTURES = runpy.run_path(str(Path(__file__).with_name("workspace-flags.py")))
PACKAGES = {
    "dual": {},
    "holder": {"dependencies": {"plugin": "1.0.0", "dual": "1.0.0"}},
    "other": {"dependencies": {"plugin": "1.0.0", "dual": "1.0.0"}},
    "plugin": {"peerDependencies": {"dual": "1.0.0"}},
}
TRANSITIONS = [("hoisted", "nested"), ("nested", "hoisted"), ("hoisted", "shallow"),
               ("shallow", "nested"), ("linked", "hoisted"), ("hoisted", "linked")]


def run(cmd, args, cwd, env):
    proc = subprocess.run([*cmd, *args], cwd=cwd, env=env, capture_output=True, timeout=60)
    if proc.returncode:
        raise RuntimeError((cmd, args, proc.returncode, proc.stderr.decode(errors="replace")))


def snapshot(project):
    result = FIXTURES["TREE"]["snapshot"](project)
    for workspace in ("a", "b"):
        manifest = workspace + "/package.json"
        result[manifest] = (project / manifest).read_bytes()
    return result


def measure(root, npm, native, origin, env, extended, reverse):
    groups = ["devDependencies", "optionalDependencies"]
    if reverse:
        groups.reverse()
    projects = {
        "": {"name": "root", "version": "1.0.0", "workspaces": ["a", "b"],
             "dependencies": {"dual": "2.0.0"}},
        "a": {"name": "a", "version": "1.0.0", groups[0]: {"holder": "1.0.0"}},
        "b": {"name": "b", "version": "1.0.0", groups[1]: {"other": "1.0.0"}},
    }
    common = ["--no-audit", "--no-fund", "--ignore-scripts", "--registry=" + origin]
    transitions = TRANSITIONS if extended else [("hoisted", "linked")]
    cache = root / "seed-cache"
    for old in sorted({old for old, _ in transitions}):
        source = root / old
        for folder, manifest in projects.items():
            dest = source / folder
            dest.mkdir(parents=True, exist_ok=True)
            (dest / "package.json").write_text(json.dumps(manifest))
        run(npm, ["install", "--install-strategy=" + old, "--cache", cache, *common], source, env)
    differences = []
    count = 0
    for old, new in transitions:
        for action in ("ci", "install"):
            for mode in ([], ["--omit=dev"]):
                snapshots = []
                with tempfile.TemporaryDirectory(dir=root) as temp:
                    for name, command in [("npm", npm), ("native", native)]:
                        project = Path(temp) / name
                        # Both tools replay the exact same npm-authored tree and cache.
                        shutil.copytree(root / old, project, symlinks=True)
                        private_cache = Path(temp) / (name + "-cache")
                        shutil.copytree(cache, private_cache, symlinks=True)
                        run(command, [action, "--install-strategy=" + new, "--offline", "--cache",
                                      private_cache, *common, *mode], project, env)
                        snapshots.append(snapshot(project))
                want, got = snapshots
                changed = sorted(p for p in want.keys() | got.keys() if want.get(p) != got.get(p))
                case = (old, new, action, mode, "optional-first" if reverse else "dev-first")
                if changed:
                    print("DIFF", case, changed, flush=True)
                    differences.append(case)
                count += 1
    return count, differences


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("oracle", type=Path)
    parser.add_argument("--extended", action="store_true", help="test all six strategy transitions")
    parser.add_argument("--both-orders", action="store_true", help="swap dev and optional parents")
    args = parser.parse_args()
    npm = ["node", args.oracle.resolve(strict=True)]
    native = [args.binary.resolve(strict=True)]
    meta = json.loads((npm[-1].parent.parent / "package.json").read_bytes())
    assert (meta["name"], meta["version"]) == ("npm", "12.2.3")
    count, failures = 0, []
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), FIXTURES["Registry"]) as srv:
        root = Path(tmp)
        origin = f"http://127.0.0.1:{srv.server_port}"
        srv.files = FIXTURES["registry"](origin, PACKAGES)
        env = {"PATH": os.environ["PATH"], "HOME": str(root), "npm_config_fetch_retries": "0",
               "npm_config_update_notifier": "false", "npm_config_userconfig": str(root / "user"),
               "npm_config_globalconfig": str(root / "global")}
        thread = Thread(target=srv.serve_forever, daemon=True)
        thread.start()
        try:
            for reverse in ([False, True] if args.both_orders else [False]):
                project = root / str(reverse)
                project.mkdir()
                num, different = measure(project, npm, native, origin, env, args.extended, reverse)
                count += num
                failures.extend(different)
        finally:
            srv.shutdown()
            thread.join()
    print(f"Matched {count - len(failures)}/{count} complete trees, workspace manifests and both locks")
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
