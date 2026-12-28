"""Run publish's injected identity commands in an isolated temporary project."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread

tls = runpy.run_path(str(Path(__file__).with_name("publish-scoped.py")))["tls"]


class Registry(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def serve(self):
        expected = self.server.expected
        valid = bool(expected)
        if valid:
            method, name, token = expected.pop(0)
            route = "-/stage/package/" if method == "POST" else ""
            valid = self.command == method and self.path == self.server.base + route + name.replace("/", "%2f")
            valid &= self.headers.get_all("Authorization") == ["Bearer " + token]
            if self.command in ("PUT", "POST"):
                payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                valid &= payload["name"] == payload["versions"]["1.0.0"]["name"] == name
                valid &= len(payload["_attachments"]) == 1
        self.server.valid &= valid
        self.send_response((404 if self.command == "GET" else 201) if valid else 403)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b"{}")

    do_GET = serve
    do_PUT = serve
    do_POST = serve


def exercise(binary, test, case, root, server):
    project = root / "project"
    project.mkdir()
    server.base = "/" if test.startswith("provider::") else "/team/"
    prefix = f"//127.0.0.1:{server.server_port}{server.base}"
    settings = f"cafile={root}/ca.pem\nfetch-retries=0\nfetch-timeout=3000\n"
    if case not in ("missing", "sequence", "stage") and not case.startswith("custom-"):
        settings += f"{prefix}:_authToken=existing-fallback\n"
    if case == "custom-scope":
        settings += f"@npmcli:registry=https:{prefix}\n"
    if case == "custom-config":
        settings += f"registry=https:{prefix}\n"
    user = root / "user.npmrc"
    user.write_text(settings)

    def package(folder, name, **extra):
        folder.mkdir(exist_ok=True)
        manifest = {"name": name, "version": "1.0.0", **extra}
        (folder / "package.json").write_text(json.dumps(manifest))

    operations = []
    if case == "sequence":
        package(project, "workflow-root")
        for name in ("workflow-one", "workflow-two", "workflow-three"):
            package(project / name, name)
        operations.extend([("workflow-one", "first-exchange"), ("workflow-three", "third-exchange")])
    elif case in ("fallback", "missing"):
        members = ["workspace-a", "workspace-b"]
        package(project, "workspace-root", workspaces=members)
        for member in members:
            package(project / member, member)
        operations.append(("workspace-a", "first-exchange"))
        if case == "fallback":
            operations.append(("workspace-b", "existing-fallback"))
    else:
        manifest = {}
        if case in ("custom-manifest", "dry-run-implicit"):
            manifest["publishConfig"] = {"registry": "https:" + prefix}
        package(project, "@npmcli/test-package", **manifest)
        token = "existing-fallback" if case.startswith("fallback-") else "fixture-exchange"
        operations.append(("@npmcli/test-package", token))
    server.valid = True
    methods = () if case.startswith("dry-run") else ("GET", "POST" if case == "stage" else "PUT")
    server.expected = [(verb, name, token) for name, token in operations for verb in methods]
    env = dict(PATH=os.environ["PATH"], HOME=str(root), npm_config_userconfig=str(user),
               npm_config_globalconfig=str(root / "global.npmrc"), npm_config_update_notifier="false",
               MODPKG_TEST_PUBLISH_REGISTRY=f"https:{prefix}")
    cmd = [binary, "--exact", "commands::publish::exchange_tests::" + test, "--nocapture"]
    result = subprocess.run(cmd, cwd=project, env=env, text=True, capture_output=True, timeout=30)
    assert result.returncode == 0, (result.stdout, result.stderr)
    assert server.valid and not server.expected
    assert user.read_text() == settings
    for name, token in operations:
        assert "+ " + name + "@1.0.0" in result.stdout, result.stdout
        assert token not in result.stderr + result.stdout
    if case.startswith("dry-run"):
        assert "(dry-run)" in result.stderr, result.stderr
        for value in ("existing-fallback", "fixture-request", "fixture-exchange"):
            assert value not in result.stdout + result.stderr
    if case == "missing":
        assert "+ workspace-b@" not in result.stdout
    if case == "sequence":
        assert "+ workflow-two@" not in result.stdout
    if case == "stage":
        assert "+ @npmcli/test-package@1.0.0 (staged)" in result.stdout


with TemporaryDirectory() as tmp, HTTPServer(("127.0.0.1", 0), Registry) as server:
    root = Path(tmp)
    server.socket = tls(root).wrap_socket(server.socket, server_side=True)
    worker = Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        exercise(Path(sys.argv[1]).resolve(strict=True), sys.argv[2], sys.argv[3], root, server)
    finally:
        server.shutdown()
        worker.join()
