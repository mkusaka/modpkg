"""Compare lock-backed hoisted dedupe or prune trees, both locks and JSON actions."""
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


F = runpy.run_path(str(Path(__file__).with_name("linked-strategy-replay.py")))
GROUPS = ("dev", "optional", "peer")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("oracle", type=Path)
    parser.add_argument("--prune", action="store_true", help="compare prune instead of dedupe")
    parser.add_argument("--lock-only", action="store_true", help="also exercise hidden-only rewrites")
    args = parser.parse_args()
    verb = "prune" if args.prune else "dedupe"
    native, npm = [args.binary.resolve(strict=True)], ["node", args.oracle.resolve(strict=True)]
    pin = json.loads((npm[1].parent.parent / "package.json").read_bytes())
    assert (pin["name"], pin["version"]) == ("npm", "12.2.3")
    fixtures = F["FIXTURES"]
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), fixtures["Registry"]) as srv:
        root = Path(tmp)
        origin = f"http://127.0.0.1:{srv.server_port}"
        srv.files = fixtures["registry"](origin, F["PACKAGES"])
        env = {"PATH": os.environ["PATH"], "HOME": tmp, "npm_config_fetch_retries": "0",
               "npm_config_update_notifier": "false", "npm_config_userconfig": str(root / "user"),
               "npm_config_globalconfig": str(root / "global")}
        common = ["--ignore-scripts", "--no-audit", "--no-fund", "--registry=" + origin]
        projects = {"": {"name": "root", "version": "1.0.0", "workspaces": ["a", "b"],
                         "dependencies": {"dual": "2.0.0"}},
                    "a": {"name": "a", "version": "1.0.0", "devDependencies": {"holder": "1.0.0"}},
                    "b": {"name": "b", "version": "1.0.0", "optionalDependencies": {"other": "1.0.0"}}}
        thread = Thread(target=srv.serve_forever, daemon=True)
        thread.start()
        failures, count = [], 0
        try:
            seedcache = root / "seed-cache"
            for initial in ("full", "dev", "optional"):
                seed = root / initial
                for loc, manifest in projects.items():
                    folder = seed / loc
                    folder.mkdir(parents=True, exist_ok=True)
                    (folder / "package.json").write_text(json.dumps(manifest))
                start = [] if initial == "full" else ["--omit=" + initial]
                F["run"](npm, ["install", *start, *common, "--cache", seedcache], seed, env)
                cases = [[], ["--include=dev"], ["--omit=dev", "--include=dev"]]
                cases.extend(["--omit=" + g] for g in GROUPS)
                cases.extend(["--omit=" + g, "--dry-run"] for g in GROUPS)
                if args.lock_only:
                    cases.extend(["--omit=" + g, "--package-lock-only"] for g in GROUPS)
                for opts in cases:
                    observed = []
                    for cmd in [npm, native]:
                        # Identical absolute paths make the action arrays directly comparable.
                        project, cache = root / "replay", root / "replay-cache"
                        shutil.copytree(seed, project, symlinks=True)
                        shutil.copytree(seedcache, cache, symlinks=True)
                        result = subprocess.run([*cmd, verb, "--json", "--offline", *opts,
                                                 "--cache", cache, *common], cwd=project, env=env,
                                                capture_output=True, timeout=45)
                        parsed = json.loads(result.stdout) if result.returncode == 0 else result.stderr
                        observed.append((result.returncode, parsed, F["snapshot"](project)))
                        shutil.rmtree(project)
                        shutil.rmtree(cache)
                    a, b = observed
                    different = sorted(p for p in a[2].keys() | b[2].keys() if a[2].get(p) != b[2].get(p))
                    if a[0] != 0 or a[:2] != b[:2] or different:
                        print("DIFF", initial, opts, "exit", (a[0], b[0]), "JSON", a[1] == b[1],
                              "paths", different, flush=True)
                        failures.append((initial, opts))
                    count += 1
        finally:
            srv.shutdown()
            thread.join()
    print(f"Matched {count - len(failures)}/{count} {verb} trees, public and hidden locks, JSON results")
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
