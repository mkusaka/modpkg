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
            first = server.hold and not server.held and self.path in server.hold_paths
            if first:
                server.held = self.path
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
                    name = path.parent.name
                    if f"/{name}.tgz" in server.hold_paths and path.read_bytes() == server.manifest[name]:
                        server.sibling = path.parent.name
                        break
                if server.sibling:
                    break
                time.sleep(0.01)
            if server.failure == "404":
                self.send_error(404)
                return
        body = server.data[self.path]
        if first and server.failure == "EINTEGRITY":
            # Preserve the advertised length. Only the pinned SRI should reject it.
            body = bytes([body[0] ^ 1]) + body[1:]
        self.send_response(200)
        if not self.path.endswith(".tgz"):
            self.send_header("Content-Type", "application/json")
        # Deliver a complete, digest-correct .tgz under a longer HTTP
        # Content-Length. Even a valid SRI cannot authorize a short response.
        length = 4 * 1024 * 1024 + 1 if first and server.failure == "EFETCH" else len(body)
        self.send_header("Content-Length", str(length))
        self.end_headers()
        self.wfile.write(body)


def check_failed_cache(server, cache):
    # A later retry must not mask a partial cache publication. The known-good
    # sibling also checks that this probe examines the actual content store.
    def content(path):
        digest = hashlib.sha512(server.data[path]).hexdigest()
        return cache / "_cacache/content-v2/sha512" / digest[:2] / digest[2:4] / digest[4:]

    sibling = f"/{server.sibling}.tgz"
    if content(sibling).read_bytes() != server.data[sibling]:
        raise RuntimeError("Sibling cache entry differs from the delivered archive")
    if os.path.lexists(content(server.held)):
        raise RuntimeError("Failed transfer was published to the content store")


def probe(binary, root, server):
    origin = f"http://127.0.0.1:{server.server_port}/"
    names = [f"dep-{i:02}" for i in range(24)]
    server.hold_paths = {f"/{name}.tgz" for name in names}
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

    def install(*flags):
        return subprocess.run([binary, "ci", "--maxsockets=2", "--fetch-retries=0", "--ignore-scripts",
                               "--no-audit", "--no-fund", "--cache", str(root / "cache"), *flags],
                              cwd=root, env=env, capture_output=True, timeout=45)

    result = install()
    if result.returncode == 0 or server.failure.encode() not in result.stderr:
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
    check_failed_cache(server, root / "cache")
    failed_paths = server.paths
    server.hold = False
    server.paths = []
    result = install()
    if result.returncode:
        raise RuntimeError(result)
    # Only the failed request and jobs never started may need a new GET.
    expected = server.hold_paths.difference(failed_paths) | {server.held}
    if sorted(server.paths) != sorted(expected):
        raise RuntimeError(f"Incorrect retry requests: {server.paths}, expected {expected}")
    if (root / "package-lock.json").read_bytes() != lock:
        raise RuntimeError("Retry changed the public lock")
    before = snapshot(root / "node_modules")
    server.paths = []
    offline = install("--offline")
    if offline.returncode or server.paths or before != snapshot(root / "node_modules"):
        raise RuntimeError(f"Offline replay changed the recovered tree: {offline}, {server.paths}")
    print(json.dumps(dict(workers=2, held=server.held, extracted=server.sibling,
                          requests=len(failed_paths), packages=len(names), rollback=True,
                          failure=server.failure, rejected_uncached=True, retry_requests=len(expected), offline=True)))


def snapshot(root):
    return {
        path.relative_to(root).as_posix(): (path.stat().st_mode, path.read_bytes() if path.is_file() else None)
        for path in root.rglob("*")
    }


def file_identities(root):
    files = {}
    for path in root.rglob("*"):
        if path.is_file():
            info = path.stat()
            files[path.relative_to(root)] = info.st_dev, info.st_ino, info.st_mtime_ns
    return files


def child_blocks():
    if os.name == "posix":
        import resource
        return resource.getrusage(resource.RUSAGE_CHILDREN).ru_oublock
    return None


def incremental(binary, root, server):
    # Unlike ci, install should leave the existing tree in place on a failed fetch.
    origin = f"http://127.0.0.1:{server.server_port}/"
    root.mkdir()
    server.root = root
    server.hold = False
    seed = "dep-23"
    added = [f"dep-{i:02}" for i in range(8)]
    for name in [seed, *added]:
        tarball = server.data[f"/{name}.tgz"]
        sri = base64.b64encode(hashlib.sha512(tarball).digest()).decode()
        manifest = json.loads(server.manifest[name])
        manifest["dist"] = dict(tarball=origin + name + ".tgz", integrity="sha512-" + sri)
        server.data["/" + name] = json.dumps({
            "name": name, "dist-tags": {"latest": "1.0.0"}, "versions": {"1.0.0": manifest},
        }).encode()

    def install(names):
        args = [binary, "install", "--maxsockets=2", "--fetch-retries=0", "--ignore-scripts",
                "--no-audit", "--no-fund", "--registry", origin, "--cache", str(root.parent / (root.name + "-cache"))]
        env = dict(os.environ, NO_PROXY="127.0.0.1", no_proxy="127.0.0.1", npm_config_registry=origin)
        return subprocess.run([*args, *(name + "@1.0.0" for name in names)], cwd=root,
                              env=env, capture_output=True, timeout=45)

    def check_installed(names):
        deps = json.loads((root / "package.json").read_bytes())["dependencies"]
        if set(deps) != set(names):
            raise RuntimeError(f"Unexpected saved dependencies: {deps}")
        for lock in ("package-lock.json", "node_modules/.package-lock.json"):
            packages = json.loads((root / lock).read_bytes())["packages"]
            if set(packages) - {""} != {f"node_modules/{name}" for name in names}:
                raise RuntimeError(f"Unexpected {lock} entries: {list(packages)}")
        for name in names:
            if (root / "node_modules" / name / "package.json").read_bytes() != server.manifest[name]:
                raise RuntimeError(f"Incorrect installed package: {name}")

    (root / "package.json").write_text(json.dumps(dict(name="incremental", version="1.0.0")))
    initial = install([seed])
    if initial.returncode:
        raise RuntimeError(initial)
    check_installed([seed])
    # A fresh extraction of the seeded archive cannot reproduce this project-local file.
    (root / "node_modules" / seed / "local.bin").write_bytes(b"\x00\xff")
    before = snapshot(root)
    identities = file_identities(root)
    server.paths = []
    server.held = server.sibling = None
    server.hold_paths = {f"/{name}.tgz" for name in added}
    server.hold = True
    counters = child_blocks()
    result = install(added)
    after_blocks = child_blocks()
    if result.returncode == 0 or server.failure.encode() not in result.stderr:
        raise RuntimeError(result)
    if not server.sibling or server.held not in server.hold_paths:
        raise RuntimeError(f"No incremental fetch/extract overlap: {server.paths}")
    after = snapshot(root)
    if before != after:
        changed = sorted(p for p in before.keys() | after.keys() if before.get(p) != after.get(p))
        raise RuntimeError(f"Failed incremental install changed the project: {changed}")

    if identities != file_identities(root):
        raise RuntimeError("Failed edit replaced or rewrote files despite restoring their contents")
    check_failed_cache(server, root.parent / (root.name + "-cache"))
    failed = set(server.paths) & server.hold_paths
    expected = server.hold_paths.difference(failed) | {server.held}
    server.hold = False
    server.paths = []
    retry = install(added)
    if retry.returncode:
        raise RuntimeError(retry)
    fetched = sorted(path for path in server.paths if path in server.hold_paths)
    if fetched != sorted(expected):
        raise RuntimeError(f"Incorrect incremental retry requests: {fetched}, expected {expected}")
    check_installed([seed, *added])
    print(json.dumps(dict(command="install", held=server.held, extracted=server.sibling,
                          rollback=True, public_lock=True, hidden_lock=True, retry=True,
                          failure=server.failure, rejected_uncached=True, retained_files=len(identities), changed_files=0,
                          retry_requests=len(fetched),
                          failed_block_outputs=None if counters is None else after_blocks - counters)))


def main(binary):
    import io
    import tarfile

    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
        server.guard = threading.Lock()
        server.paths = []
        server.sibling = None
        server.held = None
        server.hold = True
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
            for failure in ("404", "EINTEGRITY", "EFETCH"):
                server.failure = failure
                server.hold = True
                server.paths = []
                server.sibling = server.held = None
                server.root = Path(tmp) / failure
                server.root.mkdir()
                probe(binary, server.root, server)
                incremental(binary, Path(tmp) / ("project-" + failure), server)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
