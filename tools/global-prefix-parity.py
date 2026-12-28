"""Compare global updates against a single edited npm installation per fixture.

Python 3.11+, Unix, Node, pinned npm 12.2.3. Only a loopback registry is used.
Run the whole matrix or select a single graph and command:
    python3 tools/global-prefix-parity.py target/debug/mod "$MODPKG_NPM_ORACLE"
    python3 tools/global-prefix-parity.py target/debug/mod "$MODPKG_NPM_ORACLE" \
        --case scoped-new-owner --mode named

Each engine starts from a fresh copy of the same npm-installed prefix.
The two npmAlternateOrder booleans describe preview and write respectively.
They record only the alternate ordering of the same two direct sibling groups.
The native reports must both use the declared order.
"""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

helpers = runpy.run_path(str(Path(__file__).with_name("bench-global-opens.py")))
registry = helpers["registry"]
snapshot = helpers["snapshot"]


@dataclass(frozen=True)
class Case:
    label: str
    missing: str = ""
    empty: bool = False
    invalid: bool = False
    upgrades: tuple[str, ...] = ()


CASES = {
    scope + case.label: (owner, child, case)
    for scope, owner, child in [
        ("", "keep", "util"),
        ("scoped-", "@scope/keep", "util"),
        ("scoped-child-", "keep", "@scope/util"),
        ("shared-scope-", "@scope/keep", "@scope/util"),
        ("split-scope-", "@owner/keep", "@lib/util"),
    ]
    for case in [
        Case("complete"),
        Case("offers", upgrades=("owner", "private")),
        Case("missing-private", missing="private"),
        Case("empty", missing="private", empty=True),
        Case("new-owner", missing="private", upgrades=("owner",)),
        Case("missing-direct", missing="direct"),
        Case("new-both", missing="direct", upgrades=("owner", "private")),
        Case("invalid", invalid=True),
        Case("invalid-offers", invalid=True, upgrades=("owner", "private")),
    ]
}


def sync_routes(server, name):
    if name.startswith("@"):
        for separator in ("%2f", "%2F"):
            server.payloads["/" + name.replace("/", separator)] = server.payloads["/" + name]


def offer(server, url, name):
    """Add 1.1.0 without displacing the existing direct util@2 tag."""
    doc = json.loads(server.payloads["/" + name])
    pkg = dict(doc["versions"]["1.0.0"], version="1.1.0")
    del pkg["dist"]
    buf = io.BytesIO()
    with tarfile.open(mode="w:gz", fileobj=buf) as archive:
        data = json.dumps(pkg).encode()
        entry = tarfile.TarInfo("package/package.json")
        entry.size = len(data)
        archive.addfile(entry, io.BytesIO(data))
    body = buf.getvalue()
    filename = name + "-1.1.0.tgz"
    server.payloads["/" + filename] = body
    pkg["dist"] = {
        "tarball": url + filename,
        "integrity": "sha512-" + base64.b64encode(hashlib.sha512(body).digest()).decode(),
    }
    doc["versions"][pkg["version"]] = pkg
    if doc["dist-tags"]["latest"] == "1.0.0":
        doc["dist-tags"]["latest"] = pkg["version"]
    server.payloads["/" + name] = json.dumps(doc).encode()
    sync_routes(server, name)


def compare(root, server, url, npm, mod, owner, child, case, modes, ignore):
    prefix = root / "prefix"
    outer = prefix / "lib/node_modules/outer"
    retained = outer / "node_modules" / owner
    paths = {
        "outer": outer, "direct": outer / "node_modules" / child,
        "owner": retained, "private": retained / "node_modules" / child,
    }
    names = {"outer": "outer", "owner": owner, "direct": child, "private": child}
    initial = {key: "1.0.0" for key in paths}
    initial["direct"] = "2.0.0"
    wanted = {**initial, **dict.fromkeys(case.upgrades, "1.1.0")}

    def call(command, cache, *args):
        child = subprocess.run(
            [*command, *args, "--global", "--prefix", prefix, "--registry", url,
             "--cache", root / cache, "--no-audit", "--no-fund", "--fetch-retries=0",
             "--json", "--long", *ignore],
            cwd=root, timeout=180, capture_output=True,
            env={"HOME": str(root), "TMPDIR": str(root), "PATH": os.environ["PATH"],
                 "NO_PROXY": "*", "npm_config_update_notifier": "false"},
        )
        if child.returncode:
            raise RuntimeError(f"{child.args}: {child.stdout!r} {child.stderr!r}")
        return json.loads(child.stdout)

    def verify(versions, edited):
        for key, path in paths.items():
            if key not in versions:
                if os.path.lexists(path):
                    raise RuntimeError(f"Unexpected installed package {path}")
                continue
            pkg = json.loads((path / "package.json").read_bytes())
            if (pkg["name"], pkg["version"]) != (names[key], versions[key]):
                raise RuntimeError(f"Unexpected manifest at {path}: {pkg}")
            edit = path / "local"
            content = edit.read_bytes() if edit.exists() else None
            if content != (key.encode() if key in edited else None):
                raise RuntimeError(f"Unexpected edit at {path}")

    call(npm, "seed-cache", "install", "outer")
    verify(initial, set())
    if case.missing:
        path = paths[case.missing]
        shutil.rmtree(path)
        if child.startswith("@") and not any(path.parent.iterdir()):
            path.parent.rmdir()
        if case.missing == "private" and not case.empty:
            (retained / "node_modules").rmdir()
        del initial[case.missing]
    if case.invalid:
        file = paths["direct"] / "package.json"
        initial["direct"] = "0.9.0"
        file.write_text(json.dumps(dict(json.loads(file.read_bytes()), version=initial["direct"])))
    for key in initial:
        (paths[key] / "local").write_text(key)
    for key in case.upgrades:
        offer(server, url, names[key])
    before = snapshot(prefix)
    seed = root / "seed"
    prefix.rename(seed)

    def entry(key, versions):
        return {"name": names[key], "path": str(paths[key]), "version": versions[key]}

    groups = [["direct"], ["owner", "private"]]
    groups.sort(key=lambda group: names[group[0]], reverse=True)

    def sequence(order):
        return ["outer"] + [key for group in order for key in group if key in initial]

    for mode in modes:
        changes = sequence(groups) if mode == "all" else ["outer"] + (["direct"] if case.invalid else [])
        added = [entry(key, wanted) for key in paths if key not in initial]
        final = {key: initial[key] if key in initial and key not in changes else wanted[key]
                 for key in paths}

        def report(order):
            return {
                "changed": len(order), "added": len(added), "add": added,
                "removed": 0, "remove": [], "audited": 0, "funding": 0,
                "change": [{"from": entry(key, initial), "to": entry(key, final)} for key in order],
            }

        expected = report(changes)
        accepted = [expected]
        # npm can visit either direct sibling first. A private child
        # always follows its owner. No other reordering is accepted.
        if mode == "all" and "direct" in changes:
            accepted.append(report(sequence(reversed(groups))))
        results = []
        for engine, command in [("npm", npm), ("mod", mod)]:
            shutil.copytree(seed, prefix, symlinks=True)
            orders = []
            for phase, flags in [("preview", ["--dry-run"]), ("write", [])]:
                args = ["update", *(["outer"] if mode == "named" else []), *flags]
                got = call(command, engine + "-" + mode, *args)
                if got not in (accepted if engine == "npm" else [expected]):
                    raise RuntimeError(f"{engine} {mode} {phase}: expected {expected}, got {got}")
                if flags and snapshot(prefix) != before:
                    raise RuntimeError(f"{engine} {mode} modified the preview prefix")
                orders.append(accepted.index(got))
            verify(final, set(initial) - set(changes))
            results.append(snapshot(prefix))
            shutil.rmtree(prefix)
            if engine == "npm":
                npm_orders = orders
        if results[0] != results[1]:
            paths_seen = results[0].keys() | results[1].keys()
            diff = sorted(str(p) for p in paths_seen if results[0].get(p) != results[1].get(p))
            raise RuntimeError(f"{mode}: prefix differs at {diff}")
        yield {"mode": mode, "entries": len(results[0]), "npmAlternateOrder": [bool(i) for i in npm_orders]}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("mod", type=Path)
    parser.add_argument("npm_cli", type=Path)
    parser.add_argument("--jobs", type=int, choices=(1, 2), default=1,
                        help="Independent prefixes to compare at once (default 1)")
    parser.add_argument("--case", choices=CASES, action="append")
    parser.add_argument("--mode", choices=["named", "all"], action="append")
    parser.add_argument("--ignore-scripts", action="store_true")
    args = parser.parse_args()
    mod = [args.mod.resolve(strict=True)]
    npm = ["node", args.npm_cli.resolve(strict=True)]
    with TemporaryDirectory() as tmp:
        version = subprocess.check_output(
            [*npm, "--version"], cwd=tmp, text=True, timeout=30,
            env={"HOME": tmp, "PATH": os.environ["PATH"], "npm_config_update_notifier": "false"},
        ).strip()
    if version != "12.2.3":
        parser.error(f"Expected npm 12.2.3, got {version}")

    def replay(label):
        print(f"Comparing {label}", file=sys.stderr, flush=True)
        owner, child, case = CASES[label]
        edges = {"outer": {owner: "1", child: "2"}, owner: {child: "1"}}
        with registry(["outer", owner, child], 30, shared_edges=edges) as (server, url):
            helpers["add_direct_version"](server, url, child)
            sync_routes(server, child)
            with TemporaryDirectory() as tmp:
                rows = compare(Path(tmp).resolve(), server, url, npm, mod, owner, child, case,
                               args.mode or ["named", "all"],
                               ["--ignore-scripts"] if args.ignore_scripts else [])
                return list(rows)

    # Each case owns its registry, prefix and cache. Preserve sequential
    # preview/write pairs and emit JSON in the requested order.
    labels = args.case or CASES
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        for label, rows in zip(labels, pool.map(replay, labels), strict=True):
            for row in rows:
                print(json.dumps({"case": label, "ignoreScripts": args.ignore_scripts, **row}), flush=True)


if __name__ == "__main__":
    main()
