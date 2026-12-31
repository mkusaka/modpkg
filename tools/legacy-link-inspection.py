"""Compare npm ls --package-lock-only for declared in-project links, without a registry."""
import argparse
import itertools
import json
import os
from pathlib import Path
import subprocess
import tempfile


def run(cmd, project, env, args):
    result = subprocess.run([*cmd, "ls", "--all", "--offline", "--package-lock-only",
                             "--loglevel=silent", *args], cwd=project, env=env, timeout=30,
                            capture_output=True, check=False)
    output = json.loads(result.stdout) if args == ["--json"] else result.stdout
    return result.returncode, output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native", type=Path)
    parser.add_argument("oracle", type=Path)
    args = parser.parse_args()
    npm = ["node", str(args.oracle.resolve(strict=True))]
    native = [str(args.native.resolve(strict=True))]
    assert subprocess.check_output([*npm, "--version"], text=True).strip() == "12.2.3"
    styles = [(1, k) for k in ("absent", "empty", "same", "other", "older")] + [(3, "modern")]
    failed, total = [], 0
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp)
        env = {**os.environ, "HOME": temp, "npm_config_userconfig": str(base / "user"),
               "npm_config_globalconfig": str(base / "global"), "npm_config_offline": "true",
               "npm_config_update_notifier": "false"}
        for (version, style), kind, installed in itertools.product(
            styles, ("devDependencies", "dependencies"), (False, True)
        ):
            project = base / f"{version}-{style}-{kind}-{installed}"
            directory = project / "library"
            directory.mkdir(parents=True)
            modules = project / "node_modules"
            modules.mkdir()
            root = {"name": "root", "version": "1.0.0", "dependencies": {"alias": "file:./library"}}
            child = {"name": "actual", "version": "1.0.0", kind: {"helper": "^1"}}
            (project / "package.json").write_text(json.dumps(root))
            (directory / "package.json").write_text(json.dumps(child))
            (modules / "alias").symlink_to("../library", target_is_directory=True)
            if installed:
                (modules / "helper").mkdir()
                (modules / "helper/package.json").write_text(json.dumps({"name": "helper", "version": "1.0.0"}))
            lock = {"name": "root", "version": "1.0.0", "lockfileVersion": version, "requires": True}
            record = {"version": "1.0.0", "dev": kind == "devDependencies"}
            if version == 1:
                link = {"version": "file:./library"}
                if style != "absent":
                    link["requires"] = {"empty": {}, "same": {"helper": "^1"},
                                        "other": {"sibling": "1"}, "older": {"helper": "^2"}}[style]
                lock["dependencies"] = {"alias": link}
                if installed:
                    lock["dependencies"]["helper"] = record
            else:
                lock["packages"] = {"": root, "library": child, "node_modules/alias": {"link": True, "resolved": "library"}}
                if installed:
                    lock["packages"]["node_modules/helper"] = record
            lockfile = project / "package-lock.json"
            lockfile.write_text(json.dumps(lock))
            original = lockfile.read_bytes()
            for output in (["--json"], ["--parseable"]):
                a, b = [run(client, project, env, output) for client in (npm, native)]
                assert a[0] == (0 if installed else 1), (style, kind, installed, a)
                assert lockfile.read_bytes() == original
                if a != b:
                    failed.append((version, style, kind, installed, output[0], a[0], b[0]))
                total += 1
    for failure in failed:
        print(failure)
    print(f"Matched {total - len(failed)}/{total} offline ls exit/results with 24 linked project states")
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
