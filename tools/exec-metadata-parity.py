"""Check genuine HTTP cache interchange after cold installs and explicit execs.

Usage: python3 tools/exec-metadata-parity.py /path/to/mod /path/to/npm-cli.js
All registry traffic stays on loopback. Only the disposable _cacache is shared
with each offline consumer; no installed tree, npx cache or credentials are used.
"""
import argparse
import base64
import gzip
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import threading

NAME = "desk-note"
COMPACT = "application/vnd.npm.install-v1+json; q=1.0, application/json; q=0.8, */*"
FULL = "application/json"


def archive(version):
    data = json.dumps({"name": NAME, "version": version}).encode()
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as tar:
        entry = tarfile.TarInfo("package/package.json")
        entry.size = len(data)
        tar.addfile(entry, io.BytesIO(data))
    return gzip.compress(buf.getvalue(), mtime=0)


class Registry(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        spec = self.headers.get("Accept")
        self.server.requests.append((self.path, spec))
        if self.headers.get("Authorization"):
            self.send_error(403)
            return
        if self.path == f"/{NAME}" and spec in (COMPACT, FULL):
            data = self.server.documents[spec]
            mime = FULL if spec == FULL else "application/vnd.npm.install-v1+json"
        elif self.path == f"/{NAME}/-/1.0.0.tgz":
            data = self.server.archives["1.0.0"]
            mime = "application/octet-stream"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "public, max-age=3600")
        self.end_headers()
        self.wfile.write(data)


def check_records(store, url, expected):
    records = []
    for path in (store / "index-v5").glob("*/*/*"):
        for line in path.read_bytes().splitlines():
            if b"\t" not in line:
                continue
            entry = json.loads(line.split(b"\t", 1)[1])
            if entry["key"] != f"make-fetch-happen:request-cache:{url}{NAME}":
                continue
            alg, bits = entry["integrity"].split("-", 1)
            digest = base64.b64decode(bits)
            hx = digest.hex()
            body = (store / "content-v2" / alg / hx[:2] / hx[2:4] / hx[4:]).read_bytes()
            assert hashlib.new(alg, body).digest() == digest and len(body) == entry["size"]
            accept = entry["metadata"]["reqHeaders"]["accept"]
            assert body == expected[accept], (accept, body)
            records.append(accept)
    assert records == list(expected), records


def run(root, cmd, command, offline, registry):
    home, project = root / "home", root / "project"
    home.mkdir(parents=True)
    project.mkdir()
    env = {k: os.environ[k] for k in ("PATH", "SystemRoot", "ComSpec", "PATHEXT") if k in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), npm_config_cache=str(root / "cache"),
               npm_config_registry=registry, npm_config_userconfig=str(home / "user.npmrc"),
               npm_config_globalconfig=str(home / "global.npmrc"), npm_config_update_notifier="false",
               npm_config_fetch_retries="0", NO_PROXY="*", LC_ALL="C", TZ="UTC")
    manifest = {"name": "checkout", "version": "1.0.0"}
    if command == "install":
        manifest["dependencies"] = {NAME: "1.0.0"}
    (project / "package.json").write_text(json.dumps(manifest) + "\n")
    arguments = [command, "--ignore-scripts", "--no-audit", "--no-fund"]
    if offline:
        arguments.append("--offline")
    if command == "exec":
        arguments += ["--yes", f"--package={NAME}@1.0.0", "--call", "node --version"]
    result = subprocess.run([*cmd, *arguments], cwd=project, env=env, capture_output=True, timeout=40)
    if result.returncode == 0 and command == "install":
        installed = json.loads((project / "node_modules" / NAME / "package.json").read_bytes())
        assert installed == {"name": NAME, "version": "1.0.0"}, installed
    if result.returncode == 0 and command == "exec":
        assert subprocess.check_output(["node", "--version"], env=env).strip() in result.stdout.splitlines()
    return result


def check(base, reference, native, old):
    assert json.loads((reference.parents[1] / "package.json").read_bytes())["version"] == "12.2.3"
    npm = ["node", str(reference)]
    with ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
        url = f"http://127.0.0.1:{server.server_port}/"
        server.archives = {version: archive(version) for version in ("1.0.0", "2.0.0")}
        versions = {}
        for version, data in server.archives.items():
            sri = base64.b64encode(hashlib.sha512(data).digest()).decode()
            versions[version] = {"name": NAME, "version": version,
                                 "dist": {"tarball": f"{url}{NAME}/-/{version}.tgz",
                                          "integrity": f"sha512-{sri}"}}
        pack = {"name": NAME, "dist-tags": {"latest": "2.0.0"}, "versions": versions}
        server.documents = {COMPACT: json.dumps(pack).encode(),
                            FULL: json.dumps({**pack, "readme": "Full document only."}).encode()}
        server.requests = []
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            for producer, binary in (("npm", npm), ("mod", [str(native)])):
                for seed in ("install", "exec"):
                    root = base / f"{producer}-{seed}"
                    result = run(root, binary, seed, False, url)
                    assert result.returncode == 0, (producer, seed, result.stderr)
                    has_both = seed == "exec" and not (old and producer == "mod")
                    types = [COMPACT, FULL] if has_both else [FULL]
                    expected = [(f"/{NAME}", kind) for kind in types] + [(f"/{NAME}/-/1.0.0.tgz", "*/*")]
                    assert server.requests == expected, (producer, seed, server.requests)
                    check_records(root / "cache/_cacache", url, {a: server.documents[a] for a in types})
                    server.requests.clear()
                    for replay in ("install", "exec"):
                        consumer = base / f"{producer}-{seed}-offline-{replay}"
                        shutil.copytree(root / "cache/_cacache", consumer / "cache/_cacache")
                        result = run(consumer, npm, replay, True, url)
                        expected_rc = int(replay == "exec" and not has_both)
                        assert result.returncode == expected_rc, (producer, seed, replay, result.stderr)
                        assert (b"ENOTCACHED" in result.stderr) == bool(expected_rc)
                        assert not server.requests, server.requests
                        print(f"{producer} {seed} -> npm offline {replay}: rc {result.returncode}, "
                              f"{len(types)} authentic metadata record(s), zero offline requests")
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mod", type=Path)
    parser.add_argument("npm", type=Path)
    parser.add_argument("--baseline", action="store_true", help="expect the pre-fix mod exec cache")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), options.npm.resolve(), options.mod.resolve(), options.baseline)
