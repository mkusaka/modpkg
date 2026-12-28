"""Sample release CLI memory and anonymous spool sizes during two concurrent GETs.

Linux only. Hold the last byte of each response until sampling completes.
Neither archive can be accepted by SRI or extracted while a byte is missing.
"""
import hashlib
import json
import os
from pathlib import Path
import runpy
import stat
import subprocess
import sys
import tempfile
import threading
import time

fixture = runpy.run_path(str(Path(__file__).with_name("bench-incremental.py")))
MIB = 1024 * 1024


class HeldArchive(fixture["Registry"]):
    def do_GET(self):
        server = self.server
        if not self.path.endswith(".tgz") or self.path not in server.payloads:
            self.send_error(400)
            return
        body = server.payloads[self.path]
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(memoryview(body)[:-1])
        with server.lock:
            server.sent.append(self.path)
            if len(server.sent) == 2:
                server.held.set()
        if server.release.wait(30):
            self.wfile.write(body[-1:])


def anonymous_files(proc):
    sizes = []
    for path in (proc / "fd").iterdir():
        try:
            meta = path.stat()
        except FileNotFoundError:
            continue
        if stat.S_ISREG(meta.st_mode) and meta.st_nlink == 0 and meta.st_size:
            sizes.append(meta.st_size)
    return sorted(sizes)


def observe(proc, sizes, disk):
    # Allow a small transport tail. write() on the server can finish before
    # the child has read the last kernel buffer.
    end = time.monotonic() + 10
    while True:
        spools = anonymous_files(proc)
        if not disk or len(spools) == 2 and all(a >= b - 128 * 1024 for a, b in zip(spools, sizes)):
            break
        if time.monotonic() >= end:
            raise RuntimeError(f"Private spools {spools}, expected nearly {sizes}")
        time.sleep(0.01)
    if not disk and spools:
        raise RuntimeError(f"Small archives unexpectedly spooled: {spools}")
    memory = {}
    for line in (proc / "status").read_text().splitlines():
        key, _, value = line.partition(":")
        if key in ("VmRSS", "VmHWM"):
            memory[key] = int(value.split()[0]) * 1024
    return dict(spool_bytes=spools, rss_bytes=memory["VmRSS"], peak_bytes=memory["VmHWM"])


def trial(binary, payload_mib):
    names = ["first", "second"]
    size = payload_mib * MIB
    with tempfile.TemporaryDirectory() as tmp, fixture["registry"](names, size) as (server, url):
        root = Path(tmp)
        server.RequestHandlerClass = HeldArchive
        server.held = threading.Event()
        server.release = threading.Event()
        server.lock = threading.Lock()
        server.sent = []
        package = dict(name="buffering", version="1.0.0", dependencies=dict.fromkeys(names, "1.0.0"))
        packages = {"": package}
        paths = [f"/{name}.tgz" for name in names]
        sizes = sorted(len(server.payloads[path]) - 1 for path in paths)
        for name in names:
            dist = json.loads(server.payloads["/" + name])["versions"]["1.0.0"]["dist"]
            packages[f"node_modules/{name}"] = dict(version="1.0.0", resolved=dist["tarball"],
                                                   integrity=dist["integrity"])
        lock = json.dumps(dict(lockfileVersion=3, packages=packages))
        (root / "package.json").write_text(json.dumps(package))
        (root / "package-lock.json").write_text(lock)
        env = dict(HOME=tmp, TMPDIR=tmp, PATH=os.environ["PATH"], NO_PROXY="127.0.0.1",
                   npm_config_registry=url, npm_config_fetch_retries="0")
        command = [binary, "ci", "--maxsockets=2", "--ignore-scripts", "--no-fund",
                   "--no-audit", "--cache", root / "cache"]
        with subprocess.Popen(command, cwd=root, env=env, stdout=subprocess.DEVNULL) as child:
            try:
                end = time.monotonic() + 30
                while not server.held.wait(0.05):
                    if child.poll() is not None or time.monotonic() >= end:
                        raise RuntimeError(f"Did not observe two concurrent responses: {server.sent}")
                metrics = observe(Path(f"/proc/{child.pid}"), sizes, payload_mib > 4)
                if list(root.glob(".modpkg-stage-*/node_modules/*/package.json")):
                    raise RuntimeError("An incomplete response reached extraction")
                server.release.set()
                if child.wait(timeout=30):
                    raise RuntimeError("Installation failed after releasing the held responses")
            finally:
                server.release.set()
                if child.poll() is None:
                    child.kill()
        if sorted(server.sent) != paths or (root / "package-lock.json").read_text() != lock:
            raise RuntimeError("Unexpected requests or lock change")
        for name in names:
            actual = root / "node_modules" / name / "asset.bin"
            if actual.read_bytes() != hashlib.shake_256(name.encode()).digest(size):
                raise RuntimeError("Extracted payload differs")
        print(json.dumps(dict(workers=2, payload_mib=payload_mib, sent_bytes=sizes, **metrics)))


if __name__ == "__main__":
    for mib in (3, 8, 24):
        trial(Path(sys.argv[1]).resolve(), mib)
