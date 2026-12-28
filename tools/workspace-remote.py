"""Compare a workspace URL install and its independent offline replay with npm 12.2.3."""
import base64
import difflib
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
from threading import Thread


TREE = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
MEMBER = "packages/member/package.json"
LOCK = "package-lock.json"
HIDDEN = TREE["HIDDEN"]
PATH = "/demo.tgz"
FILES = {
    "package.json": b'{"name":"demo","version":"1.0.0"}\n',
    "index.js": b"module.exports = 1\n",
    "lib/data.json": b'{"source":"fixture"}\n',
}


def archive():
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w:gz") as tar:
        for name, contents in FILES.items():
            entry = tarfile.TarInfo("package/" + name)
            entry.size = len(contents)
            tar.addfile(entry, io.BytesIO(contents))
    return stream.getvalue()


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != PATH or self.headers.get("Authorization") or self.server.offline:
            self.server.refused.append(self.path)
            self.send_error(403)
            return
        self.server.requests += 1
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Cache-Control", "public, max-age=3600")
        self.send_header("Content-Length", str(len(self.server.payload)))
        self.end_headers()
        self.wfile.write(self.server.payload)

    def log_message(self, *_):
        pass


def snapshot(project, url, digest):
    entries = TREE["snapshot"](project)
    data = {name: (project / name).read_bytes()
            for name in ("package.json", MEMBER, LOCK, HIDDEN)}
    member = project / MEMBER
    assert member.is_file() and not member.is_symlink()
    entries[MEMBER] = (oct(member.lstat().st_mode), hashlib.sha256(data[MEMBER]).hexdigest())
    assert "dependencies" not in json.loads(data["package.json"])
    assert json.loads(data[MEMBER])["dependencies"] == {"demo": url}
    packages = json.loads(data[LOCK])["packages"]
    assert "dependencies" not in packages[""]
    assert packages["packages/member"]["dependencies"] == {"demo": url}
    for key in (LOCK, HIDDEN):
        node = json.loads(data[key])["packages"]["node_modules/demo"]
        assert (node["resolved"], node["integrity"]) == (url, digest), node
    modules = project / "node_modules"
    assert (modules / "member").samefile(member.parent)
    for name, contents in FILES.items():
        assert (modules / "demo" / name).read_bytes() == contents
    return entries, data


def trial(root, server, label, command):
    # Use the same project path for both managers, including absolute junction
    # targets on Windows. Each manager starts with its own empty home and cache.
    home = root / label
    home.mkdir()
    project = root / "project"
    (project / MEMBER).parent.mkdir(parents=True)
    (project / "package.json").write_bytes(
        b'{"name":"app","version":"1.0.0","workspaces":["packages/*"]}\n'
    )
    (project / MEMBER).write_bytes(b'{\n  "name": "member",\n  "version": "1.0.0"\n}\n')
    origin = f"http://127.0.0.1:{server.server_port}"
    url = origin + PATH
    digest = "sha512-" + base64.b64encode(hashlib.sha512(server.payload).digest()).decode()
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "COMSPEC", "PATHEXT",
                                            "TMPDIR", "TEMP", "TMP") if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), npm_config_update_notifier="false",
               npm_config_userconfig=str(home / "user.npmrc"),
               npm_config_globalconfig=str(home / "global.npmrc"),
               npm_config_fetch_retries="0", npm_config_fetch_timeout="5000")
    common = ["--cache", home / "cache", "--registry=" + origin + "/registry/",
              "--no-fund", "--no-audit", "--ignore-scripts"]
    results = {}
    for action, args in (("install", ["--allow-remote=all", "-w", "member", url]), ("ci", ["--allow-remote=root", "--offline"])):
        server.offline = action == "ci"
        before = server.requests
        if server.offline:
            shutil.rmtree(project / "node_modules")
        result = subprocess.run([*command, action, *common, *args], cwd=project,
                                env=env, timeout=30, capture_output=True)
        if result.returncode:
            raise RuntimeError(f"{label} {action}: {result.stderr[:1500]!r}")
        assert not server.refused, (label, action, server.refused)
        assert (server.requests == before) == server.offline, (label, action)
        results[action] = snapshot(project, url, digest)
        if server.offline:
            for name in ("package.json", MEMBER, LOCK):
                assert results[action][1][name] == results["install"][1][name], (label, name)
    shutil.rmtree(project)
    return results


def main():
    binary, oracle = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
    metadata = json.loads((oracle.parent.parent / "package.json").read_bytes())
    assert (metadata["name"], metadata["version"]) == ("npm", "12.2.3")
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.payload = archive()
        server.requests = 0
        server.refused = []
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            npm = trial(Path(tmp), server, "npm", ["node", oracle])
            native = trial(Path(tmp), server, "mod", [binary])
        finally:
            server.shutdown()
            thread.join()
    differences = []
    for action in ("install", "ci"):
        expected, left = npm[action]
        actual, right = native[action]
        changed = sorted(key for key in expected.keys() | actual.keys()
                         if expected.get(key) != actual.get(key))
        for key in left:
            if left[key] != right[key]:
                differences.extend(difflib.unified_diff(
                    left[key].decode().splitlines(keepends=True),
                    right[key].decode().splitlines(keepends=True),
                    f"npm/{action}/{key}", f"mod/{action}/{key}"))
        if changed:
            differences.append(f"{action} differing paths: {changed}\n")
        else:
            print(f"Workspace URL {action}: {len(actual)} entries match including both locks")
    if differences:
        raise SystemExit("".join(differences))


if __name__ == "__main__":
    main()
