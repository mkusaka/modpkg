"""Measure fresh mod processes on an isolated, empty, offline project.

Run with a release binary, optionally passing --compare path/to/another/mod
from the same CLI version. Alternatively, pass an installed native binary
and --installed-launcher /path/to/node_modules/.bin/mod to measure its
packaged entry point. Pass --runtime-probe to isolate the cost of probing
Node during script listing, excluding launcher startup. Paired targets
must emit byte-identical output.
"""
import argparse
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
from statistics import median
import subprocess
import tempfile
from time import perf_counter_ns


CASES = {
    "version": ["--version"],
    "help": ["--help"],
    "help_install": ["help", "install"],
    "empty_install": [
        "install", "--offline", "--ignore-scripts", "--json",
    ],
}


def binary_path(value):
    path = Path(value).resolve(strict=True)
    if not path.is_file():
        raise argparse.ArgumentTypeError("expected a mod binary")
    if (path.parent.parent / "share/mod/man").is_dir():
        raise argparse.ArgumentTypeError("use an unpackaged build without an external manual viewer")
    return path


def environment(home):
    keep = {"PATH", "PATHEXT", "SYSTEMROOT", "WINDIR", "COMSPEC", "LANG", "LC_ALL"}
    env = {k: v for k, v in os.environ.items() if k.upper() in keep}
    env.update({
        key: str(home) for key in (
            "HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "TMPDIR", "TEMP", "TMP",
        )
    })
    env.update({
        "COLUMNS": "80",
        "npm_config_cache": str(home / "cache"),
        "npm_config_userconfig": str(home / ".npmrc"),
        "npm_config_globalconfig": str(home / "global.npmrc"),
        "npm_config_offline": "true",
        "npm_config_update_notifier": "false",
    })
    return env


def launch(binary, case, home, env, runtime=None):
    # Keep project and home paths stable without carrying state across runs.
    if home.exists():
        shutil.rmtree(home)
    project = home / "project"
    project.mkdir(parents=True)
    if runtime is not None:
        # Listing calls the same devEngines check as running a lifecycle
        # command, but no script or extra shell is executed in either arm.
        manifest = {
            "name": "fixture", "version": "1.0.0",
            "devEngines": {"runtime": {"name": "node", "version": runtime}},
            "scripts": {"test": "echo listed"},
        }
        (project / "package.json").write_text(json.dumps(manifest))
        command = [binary, "run", "--json"]
    else:
        (project / "package.json").write_bytes(b'{"name":"fixture","version":"1.0.0"}\n')
        command = [binary, *CASES[case]]
    start = perf_counter_ns()
    child = subprocess.run(
        command, cwd=project, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
    )
    elapsed = perf_counter_ns() - start
    if child.returncode or not child.stdout.strip():
        raise RuntimeError(f"{case} failed with status {child.returncode}: {child.stderr[:512]!r}")
    if case == "version" and not re.fullmatch(rb"\d+\.\d+\.\d+(?:[-+]\S+)?", child.stdout.strip()):
        raise RuntimeError("invalid mod version")
    if runtime is not None and (json.loads(child.stdout) != manifest["scripts"] or child.stderr):
        raise RuntimeError(f"{case} unexpected script listing")
    if case == "empty_install":
        result = json.loads(child.stdout)
        if any(result.get(field) != 0 for field in ("added", "removed", "changed")):
            raise RuntimeError("unexpected empty install summary")
    return elapsed, (child.stdout, child.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=binary_path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--compare", type=binary_path)
    mode.add_argument("--installed-launcher", type=Path)
    mode.add_argument("--runtime-probe", action="store_true")
    parser.add_argument("--runs", type=int, default=31)
    parser.add_argument("--warmups", type=int, default=2)
    args = parser.parse_args()
    if args.runs < 1 or args.warmups < 0:
        parser.error("runs must be positive and warmups nonnegative")
    targets = [("primary", args.binary)]
    if args.compare:
        targets.append(("comparison", args.compare))

    if args.installed_launcher:
        # Keep the actual .bin symlink on the command line. The distribution
        # smoke test separately checks which native package the shim resolves.
        shim = args.installed_launcher.absolute()
        expected = shim.parent.parent / "@modpkg" / "cli" / "bin" / "mod.cjs"
        if not shim.is_symlink() or not shim.is_file() or not expected.is_file() or not shim.samefile(expected):
            parser.error("expected the installed @modpkg/cli .bin/mod symlink")
        targets = [("installed-native", args.binary), ("installed-launcher", shim)]

    with tempfile.TemporaryDirectory() as temp:
        home = Path(temp) / "home"
        env = environment(home)
        runtime = None
        cases = CASES
        if args.runtime_probe:
            home.mkdir()
            runtime = subprocess.check_output(
                ["node", "--version"], env=env, cwd=home, text=True, timeout=10,
            ).strip()
            if not re.fullmatch(r"v\d+\.\d+\.\d+(?:[-+]\S+)?", runtime):
                parser.error("expected a Node.js version string from node --version")
            targets = [("node-probe", args.binary), ("launcher-version", args.binary)]
            cases = ["run_dev_engines"]
        for case in cases:
            if args.installed_launcher and case == "help_install":
                # Keep manual lookup and the external viewer out of this profile.
                continue
            samples = {label: [] for label, _ in targets}
            reference = None
            for trial in range(-args.warmups, args.runs):
                order = reversed(targets) if trial % 2 else targets
                for label, path in order:
                    process_env = env
                    if label == "launcher-version":
                        process_env = dict(env, MODPKG_LAUNCHER_NODE_VERSION=runtime)
                    elapsed, output = launch(path, case, home, process_env, runtime)
                    if reference is None:
                        reference = output
                    if output != reference:
                        raise RuntimeError(f"{case} stdout or stderr mismatch for {label}")
                    if trial >= 0:
                        samples[label].append(elapsed)
            for label, path in targets:
                values = sorted(samples[label])
                print(json.dumps({
                    "case": case, "target": label, "binary_bytes": path.stat().st_size,
                    "os": platform.system(), "arch": platform.machine(),
                    "warmups": args.warmups, "runs": len(values),
                    "median_ns": median(values), "p95_ns": values[math.ceil(0.95 * len(values)) - 1],
                    "stdout_bytes": len(reference[0]), "stderr_bytes": len(reference[1]),
                    "samples_ns": samples[label],
                    **({"node_version": runtime} if runtime else {}),
                }))


if __name__ == "__main__":
    main()
