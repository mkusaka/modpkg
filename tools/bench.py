"""Benchmark fresh and warm cache installs from a reproducible loopback registry."""
import argparse
import contextlib
import base64
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import runpy
import shutil
import ssl
import statistics
import subprocess
import tarfile
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


TREE = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
snapshot = TREE["snapshot"]


def archive(name):
    buffer = io.BytesIO()
    # A wall-clock gzip timestamp would change integrity across benchmark runs.
    with (gzip.GzipFile(fileobj=buffer, mode="wb", mtime=0, compresslevel=9) as compressed,
          tarfile.open(fileobj=compressed, mode="w") as tar):
        for filename, data in [
            ("package.json", json.dumps({"name": name, "version": "1.0.0"}).encode()),
            ("index.js", b"module.exports = 42\n"),
        ] + [(f"lib/part-{i}.js", hashlib.shake_256(f"{name}-{i}".encode()).hexdigest(
            (args.file_bytes + 1) // 2
        )[:args.file_bytes].encode()) for i in range(args.extra_files)]:
            info = tarfile.TarInfo("package/" + filename)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


def loopback_tls(tmp):
    """Use a disposable trust root and a server certificate limited to loopback."""
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=tmp, check=True, capture_output=True, timeout=30)

    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=mod bench CA", "-addext", "basicConstraints=critical,CA:TRUE",
            "-keyout", "ca.key", "-out", "ca.pem")
    openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=127.0.0.1",
            "-keyout", "server.key", "-out", "server.csr")
    (tmp / "extensions").write_text("subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n")
    openssl("x509", "-req", "-days", "1", "-in", "server.csr", "-CA", "ca.pem",
            "-CAkey", "ca.key", "-CAcreateserial", "-extfile", "extensions", "-out", "server.pem")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(tmp / "server.pem", tmp / "server.key")
    context.set_alpn_protocols(["http/1.1"])
    return context


class Server(ThreadingHTTPServer):
    request_queue_size = 128
    requests = 0
    connections = 0
    pending = 0
    peak_pending = 0
    gate = None
    target = 0

    def get_request(self):
        sock, address = super().get_request()
        with self.guard:
            self.connections += 1
        return sock, address

    guard = threading.Lock()


class Registry(BaseHTTPRequestHandler):
    # Avoid delayed ACKs masking the cost of connection establishment.
    disable_nagle_algorithm = True

    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path not in payload or routes[self.path] != self.server.origin:
            self.send_error(404)
            return
        with self.server.guard:
            self.server.requests += 1
            server.pending += 1
            server.peak_pending = max(server.peak_pending, server.pending)
            gate = server.gate
            if gate is not None:
                # The flat worker fixture has one unique GET per sibling and
                # no retries. Arborist fixes its validation window before it
                # adapts the worker budget for later batches.
                if server.seen % server.window == 0:
                    server.window_peaks.append(0)
                    if server.pending != 1:
                        server.overlap = True
                server.seen += 1
                server.paths.add(self.path)
                server.window_peaks[-1] = max(server.window_peaks[-1], server.pending)
                if server.pending == server.target:
                    gate.set()
        try:
            if gate is not None and not gate.wait(timeout=15):
                gate.set()
                self.send_error(503, "Worker queue did not reach the requested concurrency")
                return
            body = payload[self.path]
            if args.delay_ms and int(self.path.rsplit("-", 1)[-1].removesuffix(".tgz")) % args.delay_every == 0:
                time.sleep(args.delay_ms / 1000)
        finally:
            # Count requests awaiting headers, not lingering response threads
            # or pooled connections. The client can advance after this point.
            with self.server.guard:
                server.pending -= 1
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def trial(command, base, warm, resources):
    cache = base / "cache"
    if not warm and cache.exists():
        shutil.rmtree(cache)
    modules = base / "node_modules"
    if modules.exists():
        shutil.rmtree(modules)
    invocation = command + ["ci", "--cache", str(cache), "--ignore-scripts"]
    if base.name == "bun":
        # Bun imports the npm lock in memory. Keep package-lock.json as
        # the only input on each run, even when reusing the archive cache.
        invocation = command + ["install", "--no-save", "--ignore-scripts",
                          "--cache-dir", str(cache), "--registry", registry]
    if warm:
        invocation.append("--offline")
    inputs = {key: (base / key).read_bytes() for key in ("package.json", "package-lock.json")}
    with server.guard:
        server.peak_pending = 0
        # A cold probe holds headers only until the first wave fills the
        # queue. Never depend on machine speed to observe overlapping GETs.
        server.target = targets_by_label.get(base.name, 0)
        server.gate = threading.Event() if server.target and not warm else None
        server.window = server.target * 8 if server.target > 1 else 1
        server.seen = 0
        server.paths = set()
        server.window_peaks = []
        server.overlap = False
    before = [s.requests for s in servers]
    accepted = [s.connections for s in servers]
    if resources:
        helper = Path(__file__).resolve().with_name("measure-command.py")
        sample = json.loads(subprocess.check_output([sys.executable, helper, *invocation],
                                                    cwd=base, env=env, timeout=190))
        elapsed = sample.pop("elapsed_ms")
    else:
        sample = {}
        start = time.perf_counter_ns()
        subprocess.run(invocation, cwd=base, env=env, stdout=subprocess.PIPE,
                       check=True, timeout=180)
        elapsed = (time.perf_counter_ns() - start) / 1e6
    if any(data != (base / key).read_bytes() for key, data in inputs.items()):
        raise RuntimeError(f"{base.name} changed a benchmark input")
    if any(os.path.lexists(base / name) for name in ("bun.lock", "bun.lockb")):
        raise RuntimeError(f"{base.name} created a Bun lock")
    for name in deps:
        if (modules / name / "index.js").read_bytes() != b"module.exports = 42\n":
            raise RuntimeError(name)
    importing = base.name == "bun"
    tree = snapshot(base, allow_missing_hidden=importing)
    reference = expected.setdefault("installation", tree)
    if importing and TREE["HIDDEN"] not in tree:
        # Bun imports the public lock without writing npm's private lock.
        # All package bytes, modes, links and fixture manifests still count.
        reference = {key: value for key, value in reference.items() if key != TREE["HIDDEN"]}
    if tree != reference:
        changes = [key for key in reference.keys() | tree.keys() if tree.get(key) != reference.get(key)]
        raise RuntimeError(f"{base.name} installation differs at {sorted(changes)[:5]}")
    gets = [s.requests - n for s, n in zip(servers, before)]
    sockets = [s.connections - n for s, n in zip(servers, accepted)]
    if warm and (any(gets) or any(sockets)):
        raise RuntimeError(f"Offline network activity from {base.name}: {gets}, {sockets}")
    if args.keep_alive and base.name == "mod-serial" and not warm and any(n != 1 for n in sockets):
        raise RuntimeError(f"Expected one serial connection per origin: {sockets}")
    if server.overlap:
        raise RuntimeError(f"{base.name} started a new batch with requests still pending")
    if server.gate is not None:
        expected_windows = (unique + server.window - 1) // server.window
        # A repeated route must never stand in for a missing sibling. A
        # short final window cannot have more pending GETs than packages.
        if server.paths != routes.keys() or server.seen != unique:
            raise RuntimeError(f"{base.name} did not request every sibling exactly once")
        if (len(server.window_peaks) != expected_windows or server.window_peaks[0] != server.target
                or any(not 1 <= peak <= min(server.target, unique - i * server.window)
                       for i, peak in enumerate(server.window_peaks))):
            raise RuntimeError(f"{base.name} unexpected request windows: {server.window_peaks}")
    return elapsed, sum(gets), sum(sockets), sample, server.peak_pending, gets, sockets, server.window_peaks


parser = argparse.ArgumentParser()
parser.add_argument("binary", type=Path)
parser.add_argument("oracle", type=Path, nargs="?", help="npm CLI script for parity checks")
parser.add_argument("--bun", type=Path, help="Also compare Bun importing the npm lock")
parser.add_argument("--resources", action="store_true", help="Collect per-child RSS, CPU and platform-specific I/O counters")
parser.add_argument("--tls", action="store_true", help="Use HTTPS and trust only the temporary test CA")
parser.add_argument("--origins", type=int, choices=(1, 2), default=1,
                    help="Split downloads across independently scoped loopback registries")
parser.add_argument("--keep-alive", action="store_true", help="Use persistent HTTP/1.1 registry connections")
parser.add_argument("--compare-serial", action="store_true")
parser.add_argument("--compare-workers", action="store_true",
                    help="Verify saturation and measure cold and offline scaling at 1, 2, 4, 16 and 32 requested workers")
parser.add_argument("--extra-files", type=int, default=0, help="Additional files per package")
parser.add_argument("--file-bytes", type=int, default=4096, help="Bytes per additional file")
parser.add_argument("--count", type=int, default=50)
parser.add_argument("--unique", type=int, help="Number of distinct archives shared by aliases")
parser.add_argument("--mixed-integrity", action="store_true",
                    help="Give alternate aliases an extra SHA-256 digest for the same archive")
parser.add_argument("--runs", type=int, default=5)
parser.add_argument("--delay-every", type=int, default=1, help="Delay every Nth fixture, starting with zero")
parser.add_argument("--baseline", type=Path, help="Include an earlier mod binary")
parser.add_argument("--delay-ms", type=int, default=0, help="Loopback response delay per archive")
args = parser.parse_args()
if args.keep_alive:
    Registry.protocol_version = "HTTP/1.1"
if args.resources and sys.platform not in ("linux", "darwin", "win32"):
    parser.error("--resources requires Linux, macOS or Windows")
if not (args.oracle or args.compare_serial or args.compare_workers):
    parser.error("supply an npm oracle or use --compare-serial or --compare-workers")
if args.extra_files < 0 or args.file_bytes < 1:
    parser.error("extra files must be nonnegative and file size positive")
if args.delay_ms < 0:
    parser.error("delay must be nonnegative")
if min(args.count, args.runs, args.delay_every) < 1:
    parser.error("counts must be positive")
unique = args.count if args.unique is None else args.unique
if not 1 <= unique <= args.count:
    parser.error("unique must be between 1 and count")
if args.compare_workers and (args.count < 16 or unique != args.count):
    parser.error("--compare-workers needs at least 16 distinct, unaliased archives")
if unique < args.origins:
    parser.error("each origin needs at least one distinct archive")
if args.bun and (args.tls or args.origins > 1):
    parser.error("the Bun import trial uses one HTTP registry")


def fixture(index):
    scope = f"@pool{index % args.origins}/" if args.origins > 1 else ""
    return f"{scope}fixture-{index}"


targets = {fixture(i): fixture(i % unique) for i in range(args.count)}
routes = {f"/{fixture(i)}.tgz": i % args.origins for i in range(unique)}
deps = {name: "1.0.0" if name == target else f"npm:{target}@1.0.0"
        for name, target in targets.items()}
payload = {f"/{name}.tgz": archive(name) for name in sorted(set(targets.values()))}
# Exclude ephemeral registry ports from the archive corpus identifier.
corpus = hashlib.sha256()
for body in payload.values():
    corpus.update(hashlib.sha256(body).digest())
expected = {}
with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as stack:
    tls = loopback_tls(Path(tmp)) if args.tls else None
    servers = [stack.enter_context(Server(("127.0.0.1", 0), Registry)) for _ in range(args.origins)]
    server = servers[0]  # The first listener also holds the aggregate concurrency counter.
    origins = []
    for i, listener in enumerate(servers):
        listener.origin = i
        if tls:
            listener.socket = tls.wrap_socket(listener.socket, server_side=True)
        threading.Thread(target=listener.serve_forever, daemon=True).start()
        stack.callback(listener.shutdown)
        origins.append(f"{'https' if tls else 'http'}://127.0.0.1:{listener.server_port}")
    registry = origins[0]
    env = dict(os.environ, npm_config_registry=registry + "/", npm_config_audit="false",
               npm_config_fund="false", npm_config_update_notifier="false",
               NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
    if args.compare_workers:
        env["npm_config_fetch_retries"] = "0"
    if tls:
        env["npm_config_cafile"] = str(Path(tmp) / "ca.pem")
    manifest = {"name": "bench", "version": "1.0.0", "dependencies": deps}
    packages = {"": manifest}
    for index, name in enumerate(deps):
        path = "/" + targets[name] + ".tgz"
        integrity = "sha512-" + base64.b64encode(hashlib.sha512(payload[path]).digest()).decode()
        if args.mixed_integrity and index // unique % 2:
            weaker = base64.b64encode(hashlib.sha256(payload[path]).digest()).decode()
            integrity = f"sha256-{weaker} {integrity}"
        packages["node_modules/" + name] = dict(version="1.0.0", resolved=origins[routes[path]] + path,
                                                integrity=integrity)
        if targets[name] != name:
            packages["node_modules/" + name]["name"] = targets[name]
    binary = str(args.binary.resolve())
    cases = [("mod", [binary])]
    if args.oracle:
        cases.insert(0, ("npm", ["node", str(args.oracle.resolve())]))
    if args.baseline:
        cases.append(("baseline", [str(args.baseline.resolve())]))
    if args.bun:
        cases.append(("bun", [str(args.bun.resolve())]))
    targets_by_label = {}
    if args.compare_serial or args.compare_workers:
        cases.insert(1, ("mod-serial", [binary, "--maxsockets=1"]))
    if args.compare_workers:
        targets_by_label["mod-serial"] = 1
        for limit in (2, 4, 16, 32):
            label = f"mod-workers-{limit}"
            targets_by_label[label] = min(limit, 16)
            cases.append((label, [binary, f"--maxsockets={limit}"]))
    samples = {(label, warm): [] for label, _ in cases for warm in (False, True)}
    for label, _ in cases:
        base = Path(tmp) / label
        base.mkdir()
        if args.origins > 1:
            (base / ".npmrc").write_text("".join(
                f"@pool{i}:registry={url}/\n" for i, url in enumerate(origins)))
        (base / "package.json").write_text(json.dumps(manifest))
        (base / "package-lock.json").write_text(json.dumps(dict(lockfileVersion=3, packages=packages)))
    positions = {label: [] for label, _ in cases}
    # Rotate tool order between rounds so a change in host load does not
    # systematically favour the last executable. Each tool owns its cache.
    for run in range(args.runs):
        start = run % len(cases)
        for position, (label, cmd) in enumerate(cases[start:] + cases[:start]):
            positions[label].append(position)
            for warm in (False, True):
                samples[label, warm].append(trial(cmd, Path(tmp) / label, warm, args.resources))
    # Public and hidden locks contain the ephemeral loopback origin; keep
    # checking both in trial(), but identify the portable installed payload
    # separately from the generated archive corpus and per-run lock bytes.
    payload_tree = TREE["tree_digest"]({
        key: value for key, value in expected["installation"].items()
        if key.startswith("node_modules/") and key != TREE["HIDDEN"]
    })
    for (label, warm), observations in samples.items():
        times, requests, connections, resources, peaks, gets, sockets, windows = zip(*observations)
        native = label in ("mod", "mod-serial") or label in targets_by_label
        if native:
            bound = targets_by_label.get(label, 1 if label == "mod-serial" else 16)
            if label in targets_by_label and not warm and any(n != bound for n in peaks):
                raise RuntimeError(f"{label} expected {bound} concurrent requests: {peaks}")
            if any(n > bound for n in peaks):
                raise RuntimeError(f"{label} more than {bound} concurrent requests: {peaks}")
        if native and any(n != (0 if warm else unique) for n in requests):
            raise RuntimeError(f"{label} unexpected archive requests {requests}")
        print(json.dumps(dict(platform=sys.platform, machine=platform.machine(),
                              logical_cpus=os.cpu_count(), python=platform.python_version(),
                              archive_corpus_sha256=corpus.hexdigest(), payload_tree_sha256=payload_tree,
                              cli=label, position_in_round=positions[label],
                              packages=args.count, warm=warm, delay_ms=args.delay_ms,
                              tls=args.tls, origins=args.origins, requests_per_origin=gets,
                              connections_per_origin=sockets,
                              archive_bytes=sum(map(len, payload.values())),
                              extra_files=args.extra_files, file_bytes=args.file_bytes,
                              connections=connections, peak_pending=peaks, keep_alive=args.keep_alive,
                              window_peaks=windows if label in targets_by_label else None,
                              unique=unique, mixed_integrity=args.mixed_integrity,
                              requests=requests, delay_every=args.delay_every,
                              resources=resources if args.resources else None,
                              median_ms=statistics.median(times), samples_ms=times)))
