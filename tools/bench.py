"""Benchmark fresh and warm cache installs from a reproducible loopback registry."""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tarfile
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def archive(name):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as tar:
        for filename, data in [
            ("package.json", json.dumps({"name": name, "version": "1.0.0"}).encode()),
            ("index.js", b"module.exports = 42\n"),
        ]:
            info = tarfile.TarInfo("package/" + filename)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


class Server(ThreadingHTTPServer):
    request_queue_size = 128


class Registry(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path not in payload:
            self.send_error(404)
            return
        body = payload[self.path]
        if args.delay_ms and int(self.path.removeprefix("/fixture-").removesuffix(".tgz")) % args.delay_every == 0:
            time.sleep(args.delay_ms / 1000)
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def trial(command, base, warm):
    cache = base / "cache"
    if not warm and cache.exists():
        shutil.rmtree(cache)
    modules = base / "node_modules"
    if modules.exists():
        shutil.rmtree(modules)
    args = command + ["ci", "--cache", str(cache), "--ignore-scripts"]
    if base.name == "bun":
        # Bun imports the npm lock in memory. Keep package-lock.json as
        # the only input on each run, even when reusing the archive cache.
        args = command + ["install", "--no-save", "--ignore-scripts",
                          "--cache-dir", str(cache), "--registry", registry]
    if warm:
        args.append("--offline")
    lock = (base / "package-lock.json").read_bytes()
    start = time.perf_counter_ns()
    subprocess.run(args, cwd=base, env=env, stdout=subprocess.DEVNULL,
                   stderr=subprocess.PIPE, check=True, timeout=180)
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if lock != (base / "package-lock.json").read_bytes() or any(
            (base / name).exists() for name in ("bun.lock", "bun.lockb")):
        raise RuntimeError("Benchmark input lock changed")
    for name in deps:
        if (modules / name / "index.js").read_bytes() != b"module.exports = 42\n":
            raise RuntimeError(name)
    return elapsed


parser = argparse.ArgumentParser()
parser.add_argument("binary", type=Path)
parser.add_argument("oracle", type=Path)
parser.add_argument("--bun", type=Path, help="Also compare Bun importing the npm lock")
parser.add_argument("--compare-serial", action="store_true")
parser.add_argument("--count", type=int, default=50)
parser.add_argument("--runs", type=int, default=5)
parser.add_argument("--delay-every", type=int, default=1, help="Delay every Nth fixture, starting with zero")
parser.add_argument("--baseline", type=Path, help="Include an earlier mod binary")
parser.add_argument("--delay-ms", type=int, default=0, help="Loopback response delay per archive")
args = parser.parse_args()
if args.delay_ms < 0:
    parser.error("delay must be nonnegative")
if min(args.count, args.runs, args.delay_every) < 1:
    parser.error("counts must be positive")
deps = {f"fixture-{i}": "1.0.0" for i in range(args.count)}
payload = {f"/{name}.tgz": archive(name) for name in deps}
with tempfile.TemporaryDirectory() as tmp, Server(("127.0.0.1", 0), Registry) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    registry = f"http://127.0.0.1:{server.server_port}"
    env = dict(os.environ, npm_config_registry=registry + "/", npm_config_audit="false",
               npm_config_fund="false", npm_config_update_notifier="false",
               NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
    manifest = {"name": "bench", "version": "1.0.0", "dependencies": deps}
    packages = {"": manifest}
    for name in deps:
        path = "/" + name + ".tgz"
        integrity = base64.b64encode(hashlib.sha512(payload[path]).digest()).decode()
        packages["node_modules/" + name] = dict(version="1.0.0", resolved=registry + path,
                                                integrity="sha512-" + integrity)
    binary = str(args.binary.resolve())
    cases = [("npm", ["node", str(args.oracle.resolve())]), ("mod", [binary])]
    if args.baseline:
        cases.append(("baseline", [str(args.baseline.resolve())]))
    if args.bun:
        cases.append(("bun", [str(args.bun.resolve())]))
    if args.compare_serial:
        cases.insert(1, ("mod-serial", [binary, "--maxsockets=1"]))
    samples = {(label, warm): [] for label, _ in cases for warm in (False, True)}
    for label, _ in cases:
        base = Path(tmp) / label
        base.mkdir()
        (base / "package.json").write_text(json.dumps(manifest))
        (base / "package-lock.json").write_text(json.dumps(dict(lockfileVersion=3, packages=packages)))
    # Rotate tool order between rounds so a change in host load does not
    # systematically favour the last executable. Each tool owns its cache.
    for run in range(args.runs):
        start = run % len(cases)
        for label, cmd in cases[start:] + cases[:start]:
            for warm in (False, True):
                samples[label, warm].append(trial(cmd, Path(tmp) / label, warm))
    for (label, warm), times in samples.items():
        print(json.dumps(dict(cli=label, packages=args.count, warm=warm, delay_ms=args.delay_ms,
                              delay_every=args.delay_every, median_ms=statistics.median(times), samples_ms=times)))
    server.shutdown()
