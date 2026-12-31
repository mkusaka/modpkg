"""Opt-in Linux extraction differential for ordinary archived npm/cli registry fixtures.

Supply a local checkout containing the pinned npm/cli commit, the npm-cli.js oracle,
and the native executable. No downloads or package scripts are required.
"""
import argparse
import base64
from contextlib import contextmanager
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import runpy
import shutil
import subprocess
import tarfile
import tempfile
from threading import Thread
from http.server import ThreadingHTTPServer


TOOLS = Path(__file__).resolve().parent
snapshot = runpy.run_path(str(TOOLS / "tree-parity.py"))["snapshot"]
Registry = runpy.run_path(str(TOOLS / "workspace-flags.py"))["Registry"]
COMMIT = "7acc37758c66bd6c7fb04d80e21b61c2e886a71a"
PREFIX = "workspaces/arborist/test/fixtures/registry-mocks/content"
FIXTURES = {
    "abbrev@1.0.4": "dfd1b55919e2f24febd758561d7640b0c1a7059a",
    "acorn@4.0.4": "c0814543e8397a4b8d05c428cbb558b360a548b3",
    "ansi-regex@5.0.0": "0161402a70f37f7cf380e356265c4113dedd76c6",
    "balanced-match@1.0.0": "baa98a2de5b982528cd34cdb02e1290df803cf96",
    "concat-map@0.0.1": "8d19b25a246dc33dfd15f2940e7f407d9a6801f6",
    "inherits@2.0.4": "412062337e04d44140ce13cc6711701b1df24477",
    "path-is-absolute@1.0.1": "223459b5142d60752a6336018940345be3f2733a",
    "semver@5.7.1": "e8cd193ad8bf5415dfd6c4c11cd303ae345d10ad",
    "wrappy@1.0.2": "d0fb26b999d219ec2015e0d5ad952bed0b33505c",
}


def archive(repository, case):
    name, version = case.rsplit("@", 1)
    spec = f"{COMMIT}:{PREFIX}/{name}/-/{name}-{version}.tgz"
    git = ["git", "-C", repository]
    oid = subprocess.check_output([*git, "rev-parse", spec], text=True).strip()
    if oid != FIXTURES[case]:
        raise ValueError(f"Unexpected Git object for {case}: {oid}")
    body = subprocess.check_output([*git, "cat-file", "blob", oid])
    with tarfile.open(fileobj=io.BytesIO(body), mode="r:gz") as stream:
        members = stream.getmembers()
        for member in members:
            path = PurePosixPath(member.name)
            if (not (member.isfile() or member.isdir()) or path.is_absolute()
                    or ".." in path.parts or member.size > 8 * 1024 * 1024):
                raise ValueError(f"Outside ordinary fixture scope: {case} {path}")
        manifest_entry = next(m for m in members if len(PurePosixPath(m.name).parts) == 2
                              and PurePosixPath(m.name).name == "package.json")
        js = next(m for m in members if m.isfile() and m.name.endswith(".js"))
        anchors = {"/".join(PurePosixPath(m.name).parts[1:]): stream.extractfile(m).read()
                   for m in (manifest_entry, js)}
    manifest = json.loads(anchors["package.json"])
    if ((manifest["name"], manifest["version"]) != (name, version)
            or any(manifest.get(k) for k in ("dependencies", "optionalDependencies", "peerDependencies"))):
        raise ValueError(f"Fixture identity or dependency set changed: {case}")
    return body, manifest, anchors


@contextmanager
def registry():
    with ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server, f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def run(client, args, project, env):
    return subprocess.run([*client, *args], cwd=project, env=env, capture_output=True,
                          timeout=30, umask=0o022, check=False)


def prepare(project, root_manifest, body, lock=None):
    if project.exists():
        shutil.rmtree(project)
    project.mkdir()
    (project / "package.json").write_text(json.dumps(root_manifest), encoding="utf-8")
    (project / "sample.tgz").write_bytes(body)
    if lock is not None:
        (project / "package-lock.json").write_bytes(lock)


def outcome(client, verb, common, project, cache, env, name, anchors):
    if cache.exists():
        shutil.rmtree(cache)
    result = run(client, [verb, *common, "--cache", cache], project, env)
    if result.returncode:
        raise ValueError(f"exit {result.returncode}: {result.stderr.decode(errors='replace')[:1200]}")
    output = json.loads(result.stdout)
    if not isinstance(output, dict):
        raise ValueError("CLI did not return an action report")
    for rel, expected in anchors.items():
        if (project / "node_modules" / name / rel).read_bytes() != expected:
            raise ValueError(f"Original archive content differs: {name}/{rel}")
    return output, snapshot(project)


def compare(case, route, clients, repository, home, server, origin, env):
    name, version = case.rsplit("@", 1)
    body, manifest, anchors = archive(repository, case)
    distpath = f"/{name}/-/{name}-{version}.tgz"
    integrity = "sha512-" + base64.b64encode(hashlib.sha512(body).digest()).decode()
    pack = dict(manifest, dist={"integrity": integrity, "tarball": origin + distpath})
    server.files = {"/" + name: json.dumps({"name": name, "versions": {version: pack},
                                            "dist-tags": {"latest": version}}).encode(), distpath: body}
    root_manifest = {"name": "demo", "version": "1.0.0",
                     "dependencies": {name: "file:sample.tgz" if route == "file" else version}}
    common = ["--json", "--ignore-scripts", "--no-fund", "--no-audit", "--loglevel=error",
              "--registry=" + origin, *(["--offline"] if route == "file" else [])]
    project = home / "project"
    for verb in ("install", "ci"):
        row = {"fixture": case, "blob": FIXTURES[case], "route": route, "command": verb, "match": False}
        try:
            lock = None
            if verb == "ci":
                prepare(project, root_manifest, body)
                seed = run(clients["npm"], ["install", "--package-lock-only", *common,
                                           "--cache", home / "seed-cache"], project, env)
                if seed.returncode:
                    raise ValueError("npm lock seed failed: " + seed.stderr.decode(errors="replace")[:1200])
                lock = (project / "package-lock.json").read_bytes()
            observations = {}
            for label, client in clients.items():
                prepare(project, root_manifest, body, lock)
                try:
                    observations[label] = outcome(client, verb, common, project, home / "cache", env, name, anchors)
                except (OSError, ValueError, subprocess.TimeoutExpired) as error:
                    row[label + "_error"] = str(error)
            if len(observations) == 2:
                npm_action, npm_tree = observations["npm"]
                native_action, native_tree = observations["native"]
                row["entries"] = len(npm_tree)
                if npm_action != native_action:
                    row["actions"] = {"npm": npm_action, "native": native_action}
                changes = {p: {"npm": npm_tree.get(p), "native": native_tree.get(p)}
                           for p in sorted(set(npm_tree) | set(native_tree)) if npm_tree.get(p) != native_tree.get(p)}
                if changes:
                    row["differences"] = changes
                row["match"] = "actions" not in row and "differences" not in row
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            row["setup_error"] = str(error)
        yield row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native", type=Path)
    parser.add_argument("npm_cli", type=Path)
    parser.add_argument("npm_source", type=Path)
    parser.add_argument("--fixture", action="append", choices=sorted(FIXTURES))
    args = parser.parse_args()
    clients = {"npm": ["node", str(args.npm_cli.resolve(strict=True))],
               "native": [str(args.native.resolve(strict=True))]}
    if subprocess.check_output([*clients["npm"], "--version"], text=True).strip() != "12.2.3":
        parser.error("The oracle must be npm 12.2.3")
    cases = args.fixture or list(FIXTURES)
    rows = []
    with tempfile.TemporaryDirectory(prefix="modpkg-archives-") as temp, registry() as (server, origin):
        home = Path(temp)
        env = {"PATH": os.environ["PATH"], "HOME": temp, "LC_ALL": "C.UTF-8",
               "npm_config_fetch_retries": "0", "npm_config_update_notifier": "false",
               "npm_config_userconfig": str(home / "user"), "npm_config_globalconfig": str(home / "global")}
        for case in cases:
            for route in ("file", "registry"):
                for row in compare(case, route, clients, args.npm_source, home, server, origin, env):
                    print(json.dumps(row, sort_keys=True), flush=True)
                    rows.append(row)
    matches = sum(row["match"] for row in rows)
    print(f"Matched {matches}/{len(rows)} genuine leaf archive installations")
    return 0 if len(rows) == 4 * len(cases) and matches == len(rows) else 1


if __name__ == "__main__":
    raise SystemExit(main())
