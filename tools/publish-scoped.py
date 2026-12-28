"""Exercise explicitly scoped publish and stage against a private TLS fixture."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import base64
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread

NAME = "@npmcli/test-package"
VERSION = "1.0.0"
PACKAGE = {"name": NAME, "version": VERSION, "description": "npm test package"}
TOKEN = "synthetic-scoped-token"
LOOKUP = "/team/@npmcli%2ftest-package"
STAGE = "/team/-/stage/package/@npmcli%2ftest-package"


class Registry(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def respond(self, code):
        self.server.events.append((self.command, self.path, code))
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b"{}")

    def authorized(self):
        expected = getattr(self.server, "auth", "Bearer " + TOKEN)
        return self.headers.get_all("Authorization") == [expected]

    def do_GET(self):
        if not getattr(self.server, "removing", None):
            self.respond(404 if self.authorized() and self.path == getattr(self.server, "lookup", LOOKUP) else 403)
            return
        if not self.authorized() or self.path != self.server.target + "?write=true":
            self.respond(403)
            return
        self.server.events.append(("GET", self.path, 200))
        name = self.server.removing
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps({
            "name": name, "_id": name, "_rev": "1-original",
            "versions": {VERSION: {"name": name, "version": VERSION}},
            "dist-tags": {"latest": VERSION},
        }).encode())

    def do_DELETE(self):
        valid = (self.authorized() and getattr(self.server, "removing", None)
                 and self.path == self.server.target + "/-rev/1-original")
        self.respond(200 if valid else 403)

    def do_PUT(self):
        valid = self.authorized()
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        version = payload["versions"][VERSION]
        valid &= payload["name"] == version["name"] == NAME
        valid &= version.get("publishConfig") == self.server.config
        valid &= len(payload["_attachments"]) == 1
        self.respond(201 if valid else 403)

    do_POST = do_PUT


def tls(root):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=root, check=True, timeout=15, capture_output=True)

    openssl("req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-days", "1", "-subj", "/CN=Fixture CA",
            "-addext", "basicConstraints=critical,CA:TRUE", "-keyout", "ca.key", "-out", "ca.pem")
    openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-subj", "/CN=localhost", "-keyout", "tls.key", "-out", "tls.csr")
    (root / "ext").write_text("subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n")
    openssl("x509", "-req", "-in", "tls.csr", "-days", "1", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-CAcreateserial", "-extfile", "ext", "-out", "tls.pem")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root / "tls.pem", root / "tls.key")
    return context


def exercise(root, server, binary, case):
    use_user = case.startswith("user-")
    case = case.removeprefix("user-")
    server.events = []
    host = f"//127.0.0.1:{server.server_port}/"
    scope = host + "team/"
    url = "https:" + scope
    server.config = {"registry": url}
    if case != "prepare":
        server.config["other"] = "unknown-key"
    user = root / "user.npmrc"
    settings = f"cafile={root}/ca.pem\nfetch-retries=0\nfetch-timeout=3000\n"
    env = dict(PATH=os.environ["PATH"], HOME=str(root), npm_config_userconfig=str(user),
               npm_config_globalconfig=str(root / "global.npmrc"), npm_config_update_notifier="false")
    project = root / "project"
    project.mkdir()
    flag = "--@npmcli:registry=" + url

    def invoke(args, package, credentials=scope, project_config=""):
        server.events.clear()
        token = f"{credentials}:_authToken={TOKEN}\n" if credentials else ""
        user.write_text(settings + token)
        (project / ".npmrc").write_text(project_config)
        (project / "package.json").write_text(json.dumps(package))
        options = [] if args[0] == "unpublish" else ["--foreground-scripts=false"]
        result = subprocess.run([binary, *args, *options], cwd=project, env=env,
                                capture_output=True, text=True, timeout=20)
        assert TOKEN not in result.stdout + result.stderr
        return result

    if case == "default-basic":
        # Keep the default root path, replacing only the transport origin.
        basic = base64.b64encode(b"test-user:test-password").decode()
        server.auth = f"Basic {basic}"
        server.lookup = "/@npmcli%2ftest-package"
        server.config = None
        settings += f"{host}:_auth={basic}\n"
        result = invoke(["publish", "--registry", "https:" + host], PACKAGE, None)
        assert basic not in result.stdout + result.stderr
        assert result.returncode == 0, (result.returncode, result.stderr)
        assert result.stdout == "+ @npmcli/test-package@1.0.0\n"
        assert server.events == [("GET", server.lookup, 404), ("PUT", server.lookup, 201)]
        return

    if case.startswith("unpublish-"):
        scoped = case == "unpublish-scope"
        target = "@npm/test-package" if scoped else "test-package"
        server.removing = target
        server.target = "/team/" + target.replace("/", "%2f")
        settings += f"@npm:registry={url}\n" if scoped else ""
        config = {"registry": url}
        if case == "unpublish-local":
            config["other"] = "unknown-key"
        package = {"name": "test-package", "version": VERSION, "publishConfig": config}
        args = ["unpublish", "--force"]
        if case != "unpublish-local":
            args.append(target)
        rejected = invoke(args, package)
        assert rejected.returncode and not server.events
        if scoped:
            rejected = invoke([*args, "--registry", url + "other/"], package)
            assert rejected.returncode and not server.events
        if use_user:
            settings += f"registry={url}\n"
            rejected = invoke(args, package, host)
            assert rejected.returncode and not server.events
        result = invoke(args if use_user else [*args, "--registry", url], package)
        assert result.returncode == 0, (result.stderr, server.events)
        assert result.stdout == f"- {target}\n"
        assert server.events == [
            ("GET", server.target + "?write=true", 200),
            ("GET", server.target + "?write=true", 200),
            ("DELETE", server.target + "/-rev/1-original", 200),
        ], server.events
        warnings = [line for line in result.stderr.splitlines() if line.startswith("mod warn ")]
        expected = ["mod warn using --force Recommended protections disabled."]
        if case == "unpublish-local":
            expected.append('mod warn unpublish Unknown publishConfig config "other". This will stop '
                            'working in the next major version of npm. See `npm help npmrc` for '
                            'supported config options.')
        assert warnings == expected, result.stderr
        assert (project / "package.json").read_text() == json.dumps(package)
        return

    stage = case == "stage"
    command = ["stage", "publish"] if stage else ["publish"]
    package = dict(PACKAGE, publishConfig=server.config)
    if case == "reject":
        wrong = "https:" + host + "different/"
        for args, credentials, config in [
            (["--@other:registry=" + url], scope, ""),
            ([flag], host, ""),
            ([flag], None, ""),
            ([flag], None, f"{scope}:_authToken={TOKEN}\n"),
            ([flag], scope, f"{scope}@npmcli%2ftest-package:_authToken=shadow\n"),
            ([flag, "--registry", url], scope, ""),
            ([], scope, "@npmcli:registry=" + url + "\n"),
            (["--@npmcli:registry=" + wrong], scope, ""),
        ]:
            rejected = invoke([*command, *args], package, credentials, config)
            assert rejected.returncode and not server.events, (args, server.events)
        package["scripts"] = {"prepare": "echo ran >> hooks; cp next.json package.json"}
        for edit in [dict(name="@other/test-package"), dict(name="@npmcli/renamed"),
                     dict(publishConfig={"registry": wrong})]:
            (project / "next.json").write_text(json.dumps(dict(package, **edit)))
            result = invoke([*command, flag], package)
            assert result.returncode and not server.events, (edit, server.events)
        assert (project / "hooks").read_text().splitlines() == ["ran"] * 3
        return

    if case == "prepare":
        package["scripts"] = {"prepare": "cp next.json package.json"}
        (project / "next.json").write_text(json.dumps(package))
        del package["publishConfig"]
    if case == "publish":
        package["scripts"] = {hook: f"echo {hook} >> hooks" for hook in
                              ("prepublishOnly", "prepublish", "publish", "postpublish")}
    flags = ["--@npmcli:registry", url] if stage else [flag]
    if use_user:
        settings += f"registry={url}\n"
        for credentials, override in [(host, ""), (None, ""), (scope, f"registry={url}\n")]:
            rejected = invoke(command, package, credentials, override)
            assert rejected.returncode and not server.events
        flags = []
    result = invoke([*command, *flags], package)
    assert result.returncode == 0, (result.stderr, server.events)
    assert server.events == [("GET", LOOKUP, 404),
                             ("POST" if stage else "PUT", STAGE if stage else LOOKUP, 201)]
    assert result.stdout == f"+ {NAME}@{VERSION}" + (" (staged)" if stage else "") + "\n"
    warning = ('Unknown publishConfig config "other". This will stop working in the next major '
               'version of npm. See `npm help npmrc` for supported config options.')
    assert result.stderr.count(warning) == int(case != "prepare"), result.stderr
    assert "unknown-key" not in result.stderr
    if case == "publish":
        assert (project / "hooks").read_text().splitlines() == ["prepublishOnly", "publish", "postpublish"]


if __name__ == "__main__":
    with TemporaryDirectory() as tmp, HTTPServer(("127.0.0.1", 0), Registry) as server:
        root = Path(tmp)
        server.socket = tls(root).wrap_socket(server.socket, server_side=True)
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            exercise(root, server, Path(sys.argv[1]).resolve(strict=True), sys.argv[2])
        finally:
            server.shutdown()
            worker.join()
