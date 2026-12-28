"""Interrupt an actual mod ci during extraction on a private loopback registry.

Extends npm/cli 7acc3775 workspaces/arborist/test/signal-handling.js.
No signal is sent to a shared console, shell or test runner.
"""
import base64
import ctypes
import gzip
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import io
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time


def send_event(child, name):
    if os.name != "nt":
        child.send_signal(getattr(signal, name))
        return
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    ids = (ctypes.c_uint32 * 8)()
    count = kernel.GetConsoleProcessList(ids, len(ids))
    if count != 2 or set(ids[:count]) != {os.getpid(), child.pid}:
        raise RuntimeError(f"Refusing to signal an unexpected console: {list(ids)}")
    # Windows cannot target Ctrl+C at a single process group. This worker
    # has a dedicated console and only the two verified processes above.
    kind = 0 if name == "SIGINT" else 1
    delivered = threading.Event()

    @ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_uint32)
    def handle(event):
        if event != kind:
            return 0
        delivered.set()
        return 1

    if not kernel.SetConsoleCtrlHandler(handle, True):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        if not kernel.GenerateConsoleCtrlEvent(kind, 0):
            raise ctypes.WinError(ctypes.get_last_error())
        if not delivered.wait(10):
            raise TimeoutError(f"No {name} received on isolated console")
        # Delivery on the child's console thread is asynchronous.
        time.sleep(0.25)
    finally:
        if not kernel.SetConsoleCtrlHandler(handle, False):
            raise ctypes.WinError(ctypes.get_last_error())


def trial(binary, name, root):
    data = json.dumps({"name": "sample", "version": "1.0.0"}).encode()
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as tar:
        item = tarfile.TarInfo("package/package.json")
        item.size = len(data)
        tar.addfile(item, io.BytesIO(data))
    payload = gzip.compress(buf.getvalue(), mtime=0)
    ready = threading.Event()
    release = threading.Event()

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != "/sample.tgz":
                self.send_error(404)
                return
            ready.set()
            if not release.wait(20):
                self.send_error(504)
                return
            self.send_response(200)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    with HTTPServer(("127.0.0.1", 0), Fixture) as server:
        url = f"http://127.0.0.1:{server.server_port}/"
        pkg = {"name": "app", "version": "1.0.0", "dependencies": {"sample": "1.0.0"}}
        dep = {"version": "1.0.0", "resolved": url + "sample.tgz",
               "integrity": "sha512-" + base64.b64encode(hashlib.sha512(payload).digest()).decode()}
        lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
                "packages": {"": pkg, "node_modules/sample": dep}}
        modules = root / "node_modules"
        modules.mkdir()
        initial = {root / "package.json": json.dumps(pkg).encode(),
                   root / "package-lock.json": json.dumps(lock).encode(),
                   modules / ".package-lock.json": b'{"lockfileVersion":3,"packages":{}}',
                   modules / "sentinel": b"retained"}
        for path, body in initial.items():
            path.write_bytes(body)
        env = dict(os.environ, HOME=str(root), USERPROFILE=str(root), NO_PROXY="127.0.0.1",
                   no_proxy="127.0.0.1", npm_config_fetch_retries="0")
        command = [binary, "ci", "--ignore-scripts", "--no-audit", "--no-fund",
                   "--cache", str(root / "cache"), "--registry", url]
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            with subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                try:
                    deadline = time.monotonic() + 30
                    while not ready.wait(0.05):
                        if child.poll() is not None:
                            raise RuntimeError(f"Exited before extraction: {child.communicate()}")
                        if time.monotonic() >= deadline:
                            raise TimeoutError("No archive request")
                    stage = root / f".modpkg-stage-{child.pid}"
                    if not (stage / "node_modules").is_dir():
                        raise AssertionError(f"Missing private stage: {list(root.iterdir())}")
                    send_event(child, name)
                    # The guard must keep the process alive until the blocked
                    # read completes and reification can unwind its stage.
                    try:
                        child.wait(timeout=0.2)
                    except subprocess.TimeoutExpired:
                        pass
                    else:
                        raise AssertionError(f"{name} terminated the child before cleanup")
                    release.set()
                    out, err = child.communicate(timeout=30)
                    if os.name == "nt":
                        if child.returncode != 1 or name.encode() not in err or b"process terminated" not in err:
                            raise AssertionError((name, child.returncode, out, err))
                    elif child.returncode != -getattr(signal, name):
                        # Unix Guard::drop restores the prior disposition and
                        # re-raises the original signal after rollback.
                        raise AssertionError((name, child.returncode, out, err))
                finally:
                    release.set()
                    if child.poll() is None:
                        child.kill()
                        child.wait()
        finally:
            server.shutdown()
            worker.join()
    for path, body in initial.items():
        if path.read_bytes() != body:
            raise AssertionError(f"Interrupted ci changed {path}")
    if set(modules.iterdir()) != {modules / "sentinel", modules / ".package-lock.json"}:
        raise AssertionError("Partial package published")
    for pattern in (".modpkg-stage-*", ".modpkg-backup-*", ".modpkg-restore-*"):
        if list(root.glob(pattern)):
            raise AssertionError(f"Transaction residue: {pattern}")
    print(f"{name}: original modules and both locks intact, no staging residue")


if __name__ == "__main__":
    exe = str(Path(sys.argv[1]).resolve())
    if os.name == "nt" and len(sys.argv) == 2:
        for event in ("SIGINT", "SIGBREAK"):
            subprocess.run([sys.executable, __file__, exe, event], check=True,
                           creationflags=subprocess.CREATE_NEW_CONSOLE, timeout=90,
                           stdin=subprocess.DEVNULL, stdout=sys.stdout, stderr=sys.stderr)
    else:
        if os.name == "nt":
            # CI runners can inherit the console's ignore-Ctrl+C flag.
            # Reset it only on this private worker, before spawning mod.
            kernel = ctypes.WinDLL("kernel32", use_last_error=True)
            if not kernel.SetConsoleCtrlHandler(None, False):
                raise ctypes.WinError(ctypes.get_last_error())
        for event in ([sys.argv[2]] if os.name == "nt" else ["SIGINT", "SIGTERM", "SIGHUP"]):
            with tempfile.TemporaryDirectory() as tmp:
                trial(exe, event, Path(tmp))
