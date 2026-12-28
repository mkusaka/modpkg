"""Compare direct URL cache add, listing and locked offline reuse with npm."""
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading


class Tarball(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/sample.tgz" or "Authorization" in self.headers:
            self.send_error(403)
            return
        self.server.hits += 1
        data = self.server.payload
        self.send_response(200)
        self.send_header("Cache-Control", "public, max-age=600")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def check(server, home, mod, npm):
    registry = f"http://127.0.0.1:{server.server_port}/"
    url = registry + "sample.tgz"
    payload = io.BytesIO()
    with tarfile.open(fileobj=payload, mode="w:gz") as tar:
        for name, body in [("package.json", b'{"name":"sample","version":"1.0.0"}'),
                           ("index.js", b"module.exports = 42\n")]:
            info = tarfile.TarInfo("package/" + name)
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
    server.payload = payload.getvalue()
    server.hits = 0
    digest = hashlib.sha512(server.payload).digest()
    sri = "sha512-" + base64.b64encode(digest).decode()
    manifest = {"name": "consumer", "version": "1.0.0", "dependencies": {"sample": url}}
    package = {"version": "1.0.0", "resolved": url, "integrity": sri}
    lock = {"name": "consumer", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
            "packages": {"": manifest, "node_modules/sample": package}}
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    expected = None
    commands = {"npm": npm, "mod": mod}
    for source, command in commands.items():
        root = home / source
        root.mkdir()
        cache = root / "cache"
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_registry=registry, npm_config_cache=str(cache),
                   npm_config_update_notifier="false", npm_config_fetch_retries="0",
                   npm_config_ignore_scripts="true", npm_config_audit="false", npm_config_fund="false")
        local = root / "local"
        local.mkdir()
        (local / "package.json").write_text(json.dumps({
            "name": "local", "version": "1.0.0", "scripts": {"prepare": "echo ran > ran"}}))
        for spec in ("./missing", "file:local", "sample@file:./local"):
            result = subprocess.run([*command, "cache", "add", spec, "--offline",
                                     "--allow-directory=root", "--ignore-scripts=false",
                                     "--logs-max=0"], cwd=root, env=env, timeout=30,
                                    capture_output=True, text=True)
            assert result.returncode == 1 and not result.stdout, (source, spec, result)
            assert "DirFetcher requires either a tree or an Arborist constructor to pack" in result.stderr, result
            assert not (local / "ran").exists()
        before = server.hits
        subprocess.run([*command, "cache", "add", "--allow-remote=root", url], cwd=root,
                       env=env, check=True, timeout=30)
        assert server.hits > before
        hexdigest = digest.hex()
        path = cache / "_cacache/content-v2/sha512" / hexdigest[:2] / hexdigest[2:4] / hexdigest[4:]
        assert path.read_bytes() == server.payload
        assert not (root / "package-lock.json").exists() and not (root / "node_modules").exists()
        before = server.hits
        listing = subprocess.check_output([*command, "cache", "ls", "--offline"], cwd=root,
                                          env=env, text=True, timeout=30)
        assert listing.splitlines() == ["make-fetch-happen:request-cache:" + url], listing
        for spec in (url, "file:./sample.tgz", "./local", "sample@npm:other@1"):
            result = subprocess.run([*command, "cache", "ls", "--offline", spec], cwd=root,
                                    env=env, text=True, capture_output=True, timeout=30)
            assert not result.returncode and not result.stdout and not result.stderr, result
        assert server.hits == before
        for target, consumer in commands.items():
            isolated = shutil.copytree(cache, root / (target + "-cache"))
            project = root / target
            project.mkdir()
            (project / "package.json").write_text(json.dumps(manifest))
            (project / "package-lock.json").write_text(json.dumps(lock))
            subprocess.run([*consumer, "ci", "--offline", "--allow-remote=root"], cwd=project,
                           env={**env, "npm_config_cache": str(isolated)}, check=True, timeout=30)
            current = snapshot(project)
            if expected is None:
                expected = current
            assert current == expected, (source, target)
            assert (project / "node_modules/.package-lock.json").is_file()
            assert (project / "node_modules/sample/index.js").read_bytes() == b"module.exports = 42\n"
            assert server.hits == before
            print(f"{source} cache add -> {target} offline ci matched the complete tree and locks")


if __name__ == "__main__":
    oracle = ["node", str(Path(sys.argv[2]).resolve())]
    if subprocess.check_output([*oracle, "--version"], text=True).strip() != "12.2.3":
        raise RuntimeError("Expected npm 12.2.3")
    with ThreadingHTTPServer(("127.0.0.1", 0), Tarball) as fixture, tempfile.TemporaryDirectory() as d:
        worker = threading.Thread(target=fixture.serve_forever)
        worker.start()
        try:
            check(fixture, Path(d), [str(Path(sys.argv[1]).resolve())], oracle)
        finally:
            fixture.shutdown()
            worker.join()
