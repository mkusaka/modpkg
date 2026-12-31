"""Replay npm/cli 7acc3775 Arborist reify.js:424-461 using its unmodified fixture data.

Usage: python3 tools/upstream-omission-parity.py MOD NPM_CLI_JS ARBORIST_TEST_FIXTURES
Compares eight real CLI transitions, not upstream TAP serialization or JS object identity.
"""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
from threading import Thread
from urllib.parse import unquote, urlsplit


SNAPSHOT = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
FIRST = "testing-dev-optional-flags"
SECOND = FIRST + "-2"
FAMILIES = ("abbrev", "once", "own-or", "wrappy", "isaacs/" + FIRST)
# Includes both generated case definitions and source project manifests, both
# packument representations and all ten recorded tarballs in these families.
FIXTURE_DIGEST = "495ff6bd76428d2e2d5c86e987bf207aa501910989d69bcac4320bf8bad67ed3"


def inputs(fixtures):
    files = {}
    def read(path):
        files[path] = (fixtures / path).read_bytes()
    for name in (FIRST, SECOND):
        read(f"{name}/package.json")
        read(f"reify-cases/{name}.js")
    for name in FAMILIES:
        prefix = "registry-mocks/content/" + name
        for suffix in (".json", ".min.json"):
            read(prefix + suffix)
        for path in sorted((fixtures / prefix).glob("-/*.tgz")):
            read(path.relative_to(fixtures).as_posix())
    digest = hashlib.sha256()
    for path, data in sorted(files.items()):
        digest.update((path + "\0" + hashlib.sha256(data).hexdigest() + "\n").encode())
    assert digest.hexdigest() == FIXTURE_DIGEST, "Use the fixtures from npm/cli at 7acc3775"
    return files


class Registry(BaseHTTPRequestHandler):
    def do_GET(self):
        key = unquote(urlsplit(self.path).path).lstrip("/").removeprefix("@")
        is_archive = key.endswith(".tgz")
        if not is_archive:
            key += ".min.json" if "install-v1" in self.headers.get("Accept", "") else ".json"
        body = self.server.files.get("registry-mocks/content/" + key)
        if body is None:
            self.server.unrecorded.append(self.path)
            self.send_error(404)
            return
        if not is_archive:
            manifest = json.loads(body)
            for version in manifest["versions"].values():
                dist = version.get("dist", {})
                if dist.get("tarball"):
                    # Replace only the transport origin, never the tarball bytes.
                    dist["tarball"] = self.server.origin + urlsplit(dist["tarball"]).path
            body = json.dumps(manifest, ensure_ascii=False, separators=(",", ":")).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream" if is_archive else "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def capture(project, cache, cmd, manifest, sequence, env, server):
    if project.exists():
        shutil.rmtree(project)
    if cache.exists():
        shutil.rmtree(cache)
    project.mkdir()
    # reify-cases/<name>.js creates this file via JSON.stringify(manifest).
    data = json.dumps(json.loads(manifest), separators=(",", ":")).encode()
    (project / "package.json").write_bytes(data)
    states = []
    for omit in sequence:
        server.unrecorded.clear()
        args = ["install", *("--omit=" + item for item in omit), "--json",
                "--ignore-scripts", "--no-audit", "--no-fund", "--loglevel=error",
                "--registry=" + server.origin, "--cache", str(cache)]
        result = subprocess.run([*cmd, *args], cwd=project, env=env, timeout=45, capture_output=True)
        assert result.returncode == 0, (cmd, omit, result.stderr.decode(errors="replace"))
        assert not server.unrecorded, server.unrecorded
        assert (project / "package.json").read_bytes() == data
        states.append((json.loads(result.stdout), SNAPSHOT(project)))
    return states


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("npm_cli", type=Path)
    parser.add_argument("fixtures", type=Path)
    args = parser.parse_args()
    npm = ["node", str(args.npm_cli.resolve(strict=True))]
    mod = [str(args.binary.resolve(strict=True))]
    assert subprocess.check_output([*npm, "--version"], text=True).strip() == "12.2.3"
    fail, count = [], 0
    groups = [(FIRST, [["dev"]]), (FIRST, [["dev", "optional"]]), (FIRST, [["optional"]]),
              (FIRST, [["dev"], ["dev"], []]), (SECOND, [["dev"]]), (SECOND, [["optional"]])]
    with tempfile.TemporaryDirectory() as temp, ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
        root = Path(temp)
        server.files, server.unrecorded = inputs(args.fixtures), []
        server.origin = f"http://127.0.0.1:{server.server_port}"
        env = {"PATH": os.environ["PATH"], "HOME": temp, "LC_ALL": "C.UTF-8",
               "npm_config_fetch_retries": "0", "npm_config_update_notifier": "false",
               "npm_config_userconfig": str(root / "user"), "npm_config_globalconfig": str(root / "global")}
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            for name, sequence in groups:
                records = [capture(root / "project", root / "cache", cmd, server.files[name + "/package.json"],
                                   sequence, env, server) for cmd in (npm, mod)]
                for i, ((a, first), (b, second)) in enumerate(zip(*records)):
                    if len(sequence) > 1:
                        # Original upstream asserts once absent twice, then present;
                        # first install changes inventory, repeated omission does not.
                        for report, fs in ((a, first), (b, second)):
                            changed = any(report[key] for key in ("added", "removed", "changed"))
                            assert ("node_modules/once" in fs, changed) == [(False, True), (False, False), (True, True)][i]
                    paths = sorted(k for k in first.keys() | second.keys() if first.get(k) != second.get(k))
                    if a != b or paths:
                        fail.append((name, sequence, i, "json equal", a == b, "changed paths", paths))
                    count += 1
        finally:
            server.shutdown()
            thread.join()
    for failure in fail:
        print(failure)
    print(f"Matched {count - len(fail)}/{count} upstream omission CLI states (full trees, JSON, both locks)")
    if fail:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
