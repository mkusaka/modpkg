"""Check fetch/extract overlap and the first failed Arborist batch on loopback."""
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time


class Registry(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        server = self.server
        with server.guard:
            first = not server.paths
            server.paths.append(self.path)
        if self.path not in server.data:
            self.send_error(400)
            return
        if first:
            # Hold the first response until a *file*, not a pre-created
            # destination directory, is readable under the staging root.
            end = time.monotonic() + 15
            while time.monotonic() < end:
                for path in server.root.glob(".modpkg-stage-*/node_modules/*/package.json"):
                    if path.read_bytes() == server.manifest[path.parent.name]:
                        server.sibling = path.parent.name
                        break
                if server.sibling:
                    break
                time.sleep(0.01)
            self.send_error(404)
            return
        body = server.data[self.path]
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def probe(binary, root, server):
    origin = f"http://127.0.0.1:{server.server_port}/"
    names = [f"dep-{i:02}" for i in range(24)]
    package = dict(name="pipeline", version="1.0.0",
                   dependencies={name: "1.0.0" for name in names})
    packages = {"": package}
    for name in names:
        raw = server.data[f"/{name}.tgz"]
        sri = base64.b64encode(hashlib.sha512(raw).digest()).decode()
        packages[f"node_modules/{name}"] = dict(version="1.0.0", resolved=origin + name + ".tgz",
                                               integrity="sha512-" + sri)
    lock = json.dumps(dict(lockfileVersion=3, packages=packages)).encode()
    (root / "package.json").write_text(json.dumps(package))
    (root / "package-lock.json").write_bytes(lock)
    env = dict(os.environ, NO_PROXY="127.0.0.1", no_proxy="127.0.0.1", npm_config_registry=origin)
    result = subprocess.run([binary, "ci", "--maxsockets=2", "--fetch-retries=0", "--ignore-scripts",
                             "--no-audit", "--no-fund", "--cache", str(root / "cache")],
                            cwd=root, env=env, capture_output=True, timeout=45)
    if result.returncode == 0 or b"404" not in result.stderr:
        raise RuntimeError(result)
    if not server.sibling or server.paths[0] == f"/{server.sibling}.tgz":
        raise RuntimeError(f"No sibling extracted while the first request was held: {server.paths}")
    # Two workers, eight jobs per worker. Allow early cancellation within
    # the first batch but never admit a request from the next one.
    allowed = {f"/{name}.tgz" for name in names[:16]}
    if len(server.paths) > 16 or not set(server.paths) <= allowed:
        raise RuntimeError(f"Exceeded first batch: {server.paths}")
    if list(root.glob(".modpkg-stage-*")) or (root / "node_modules").exists():
        raise RuntimeError("Failed stage leaked or was published")
    if (root / "package-lock.json").read_bytes() != lock:
        raise RuntimeError("Failed install changed the public lock")
    print(json.dumps(dict(workers=2, held=server.paths[0], extracted=server.sibling,
                          requests=len(server.paths), packages=len(names), rollback=True)))


def main(binary):
    import io
    import tarfile

    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
        server.guard = threading.Lock()
        server.paths = []
        server.sibling = None
        server.root = Path(tmp)
        server.data = {}
        server.manifest = {}
        for i in range(24):
            name = f"dep-{i:02}"
            data = json.dumps(dict(name=name, version="1.0.0")).encode()
            server.manifest[name] = data
            buf = io.BytesIO()
            with tarfile.open(fileobj=buf, mode="w:gz") as archive:
                info = tarfile.TarInfo("package/package.json")
                info.size = len(data)
                info.mtime = i
                archive.addfile(info, io.BytesIO(data))
            server.data[f"/dep-{i:02}.tgz"] = buf.getvalue()
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            probe(binary, server.root, server)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
