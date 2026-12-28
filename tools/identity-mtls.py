"""Test registry identity with ephemeral, verified, loopback-only mutual TLS."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import base64
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
import tempfile
import threading


def credentials(root):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=root, check=True, timeout=30,
                       capture_output=True)

    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=Fixture CA", "-addext", "basicConstraints=critical,CA:TRUE",
            "-keyout", "ca.key", "-out", "ca.pem")
    for name, usages in [
        ("server", "extendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1"),
        ("client", "extendedKeyUsage=clientAuth"),
    ]:
        openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", f"/CN={name}",
                "-keyout", f"{name}.key", "-out", f"{name}.csr")
        (root / "extensions").write_text(usages + "\n")
        openssl("x509", "-req", "-days", "1", "-in", f"{name}.csr", "-CA", "ca.pem",
                "-CAkey", "ca.key", "-CAcreateserial", "-extfile", "extensions",
                "-out", f"{name}.pem")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root / "server.pem", root / "server.key")
    context.load_verify_locations(root / "ca.pem")
    context.verify_mode = ssl.CERT_REQUIRED
    return context


class Identity(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def authorized(self):
        peer = self.connection.getpeercert(binary_form=True)
        if self.server.expected is None:
            return peer == self.server.client and "Authorization" not in self.headers
        return not peer and self.headers.get_all("Authorization") == [self.server.expected]

    def do_PUT(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.server.login:
            valid = (self.path == "/team/-/user/org.couchdb.user:fixture-user"
                     and "Authorization" not in self.headers
                     and payload["name"] == "fixture-user"
                     and payload["_id"] == "org.couchdb.user:fixture-user"
                     and payload["type"] == "user" and payload["roles"] == []
                     and payload["date"].endswith("Z")
                     and payload["password"] == "fixture-password")
            self.server.events.append(("PUT", valid))
            self.send_response(201 if valid else 400)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"token":"fixture-result"}')
            return
        valid = (self.authorized()
                 and payload["name"] == self.server.package
                 and payload["versions"]["1.0.0"]["name"] == self.server.package
                 and len(payload["_attachments"]) == 1)
        if self.server.config is not None:
            valid = valid and payload["versions"]["1.0.0"].get("publishConfig") == self.server.config
        self.server.events.append((self.command, self.path, valid))
        self.send_response(201 if valid else 403)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{}')

    def do_POST(self):
        if self.server.migrate and self.path == "/team/-/npm/v1/tokens":
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            valid = (self.authorized() and body == {
                "password": "bar", "readonly": False, "cidr_whitelist": []})
            self.server.events.append(("UPGRADE", valid))
            self.send_response(201 if valid else 400)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            if sys.argv[2] == "profile-basic-upgrade":
                self.server.expected = "Bearer fixture-upgrade"
                self.wfile.write(b'{"token":"fixture-upgrade"}')
            else:
                self.wfile.write(b'{}')
            return
        if self.server.create_token:
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            valid = (self.path == "/team/-/npm/v1/tokens" and self.authorized()
                     and body == {"name": "fixture-token", "password": "fixture-secret",
                                  "packages_and_scopes_permission": "read-only"})
            self.server.events.append(("POST", valid))
            self.send_response(201 if valid else 400)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"token":"fixture-new","password":"fixture-secret","key":"private-key"}')
            return
        if self.server.profile:
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            valid = (self.path == "/team/-/npm/v1/user" and self.authorized()
                     and body == {"email": "person@example.invalid",
                                  "password": {"old": "fixture-old", "new": "fixture-new"}})
            if self.server.challenge:
                first = not any(verb == "POST" for verb, _ in self.server.events)
                valid = (self.path == "/team/-/npm/v1/user" and self.authorized()
                         and self.headers.get_all("npm-otp") == (None if first else ["123456"])
                         and body == {"tfa": {"mode": "auth-only", "password": "fixture-old"}})
                self.server.events.append(("POST", valid))
                self.send_response((401 if first else 200) if valid else 400)
                if first:
                    self.send_header("WWW-Authenticate", "OTP")
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b'{}' if first else b'{"tfa":{"mode":"auth-only"}}')
                return
            if self.server.factor:
                valid = (self.path == "/team/-/npm/v1/user" and self.authorized()
                         and self.headers.get_all("npm-otp") == ["123456"]
                         and body == {"tfa": {"mode": "disable", "password": "fixture-old"}})
            self.server.events.append(("POST", valid))
            self.send_response(200 if valid else 400)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"tfa":false}' if self.server.factor else b'{"password":"fixture-response"}')
            return
        if not self.server.login:
            return self.do_PUT()
        self.rfile.read(int(self.headers["Content-Length"]))
        self.server.events.append(("POST", self.path == "/team/-/v1/login"
                                   and "Authorization" not in self.headers))
        self.send_error(404)

    def do_GET(self):
        if self.server.inflight:
            owner = self.path == "/owner/pkg.tgz"
            scope = "owner" if owner else "waiter"
            valid = (self.path == f"/{scope}/pkg.tgz"
                     and self.headers.get_all("Authorization") == [f"Bearer fixture-{scope}"])
            self.server.events.append((scope, valid))
            if owner:
                self.server.pending.set()
                valid = valid and self.server.release.wait(15)
            status = (401 if owner else 200) if valid else 403
            data = self.server.archive if status == 200 else b""
            self.send_response(status)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if self.server.profile:
            valid = self.path == "/team/-/npm/v1/user" and self.authorized()
            self.server.events.append(("GET", valid))
            self.send_response(200 if valid else 403)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"tfa":{"mode":"auth-and-writes","pending":false}}' if self.server.factor
                             else b'{"email":"person@example.invalid","token":"not-forwarded"}')
            return
        if self.path == "/team/hello":
            peer = self.connection.getpeercert(binary_form=True)
            valid = (self.headers.get_all("Authorization") == [self.server.expected]
                     and (peer == self.server.client if self.server.mutual else not peer))
            self.server.events.append((self.path, valid))
            self.send_response(200 if valid else 403)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'"success"')
            return
        valid = self.authorized()
        self.server.events.append((self.path, valid))
        if valid and self.path.lower() == self.server.lookup:
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{}')
        elif not valid or self.path != "/team/-/whoami":
            self.send_error(403)
        elif self.server.redirect:
            self.send_response(302)
            self.send_header("Location", "/unexpected")
            self.end_headers()
        else:
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"username":"fixture"}')


def login_case(binary, project, env, user, scope, trust, server):
    import pty
    import select
    import termios

    mode = sys.argv[2]
    scoped = mode in ("login-scoped", "login-custom")
    fallback = mode == "login-web"
    registry = f"https:{scope}"
    settings = f"cafile={trust}\n{scope}:_authToken=old-fixture\n{scope}:email=user@example.invalid\n"
    args = [binary, "login", "--auth-type", "web" if fallback else "legacy"]
    if scoped:
        args.extend(["--scope", "@npmcli"])
    if mode == "login-custom":
        settings += f"@npmcli:registry={registry}\n"
    else:
        args.extend(["--registry", registry])
    if server.profile:
        args = [binary, "profile", "set", "password", "--registry", registry]
    if server.factor:
        action = "disable-2fa" if mode == "profile-disable" else "enable-2fa"
        args = [binary, "profile", action, "--otp=123456", "--registry", registry]
    if server.migrate:
        encoded = base64.b64encode(b"foo:bar").decode()
        server.expected = "Basic " + encoded
        settings = f"cafile={trust}\n"
        if mode == "profile-basic-fields":
            settings += f"{scope}:username=foo\n{scope}:_password=YmFy\n"
        else:
            settings += f"{scope}:_auth={encoded}\n"
    if server.challenge:
        args = [binary, "profile", "enable-2fa", "auth-only", "--registry", registry]
    if server.create_token:
        args = [binary, "token", "create", "--name", "fixture-token",
                "--packages-and-scopes-permission=read-only", "--registry", registry]
    user.write_text(settings)
    master, slave = pty.openpty()
    transcript = bytearray()

    def wait_for(marker):
        start = len(transcript)
        while marker not in transcript[start:]:
            if not select.select([master], [], [], 8)[0]:
                raise RuntimeError("Timed out waiting for login prompt")
            transcript.extend(os.read(master, 4096))

    try:
        with subprocess.Popen(args, cwd=project, env=env, stdin=slave, stdout=slave, stderr=slave) as proc:
            try:
                if server.create_token:
                    wait_for(b"Password: ")
                    assert not termios.tcgetattr(slave)[3] & termios.ECHO
                    os.write(master, b"fixture-secret\n")
                    wait_for(b"Created token fixture-new")
                    assert proc.wait(timeout=5) == 0
                    assert termios.tcgetattr(slave)[3] & termios.ECHO
                    assert all(value not in transcript for value in
                               (b"fixture-secret", b"private-key", b"old-fixture"))
                    assert user.read_text() == settings
                    assert server.events == [("POST", True)]
                    return
                if server.factor:
                    if server.migrate:
                        wait_for(b"Confirm password to switch to bearer login: ")
                        assert not termios.tcgetattr(slave)[3] & termios.ECHO
                        os.write(master, b"bar\n")
                        if mode != "profile-basic-upgrade":
                            wait_for(b"Bearer tokens are required for two-factor authentication")
                            assert proc.wait(timeout=5) != 0
                            assert user.read_text() == settings
                            assert server.events == [("GET", True), ("UPGRADE", True)]
                            return
                    if server.challenge:
                        wait_for(b"Password: ")
                        assert not termios.tcgetattr(slave)[3] & termios.ECHO
                        os.write(master, b"fixture-old\n")
                        wait_for(b"Enter OTP:")
                        assert not termios.tcgetattr(slave)[3] & termios.ECHO
                        os.write(master, b"123456\n")
                        wait_for(b"Two factor authentication mode changed to: auth-only")
                        expected = [("GET", True)]
                        if server.migrate:
                            expected.append(("UPGRADE", True))
                        assert server.events == expected + [("POST", True), ("POST", True)]
                    elif mode == "profile-disable":
                        wait_for(b"Password: ")
                        assert not termios.tcgetattr(slave)[3] & termios.ECHO
                        os.write(master, b"fixture-old\n")
                        wait_for(b"Two factor authentication disabled.")
                        assert server.events == [("GET", True), ("POST", True)]
                    else:
                        wait_for(b"Two factor authentication is already enabled and set to auth-and-writes")
                        assert server.events == [("GET", True)]
                    assert proc.wait(timeout=5) == 0
                    assert b"fixture-" not in transcript and b"123456" not in transcript
                    if server.migrate:
                        assert f"{scope}:_authToken=fixture-upgrade" in user.read_text()
                        assert ":_auth=" not in user.read_text()
                    else:
                        assert user.read_text() == settings
                    return
                if server.profile:
                    for label, value in [(b"Current password: ", b"fixture-old"),
                                         (b"New password: ", b"fixture-typo"),
                                         (b"Again:     ", b"fixture-new"),
                                         (b"New password: ", b"fixture-new"),
                                         (b"Again:     ", b"fixture-new")]:
                        wait_for(label)
                        assert not termios.tcgetattr(slave)[3] & termios.ECHO
                        os.write(master, value + b"\n")
                    wait_for(b"Set password")
                    assert proc.wait(timeout=5) == 0
                    assert termios.tcgetattr(slave)[3] & termios.ECHO
                    assert transcript.count(b"Passwords do not match") == 1
                    assert b"fixture-" not in transcript
                    assert user.read_text() == settings
                    assert server.events == [("GET", True), ("POST", True)]
                    return
                wait_for(b"Username: ")
                os.write(master, b"fixture-user\n")
                wait_for(b"Password: ")
                assert not termios.tcgetattr(slave)[3] & termios.ECHO
                os.write(master, b"fixture-password\n")
                wait_for(b"Logged in successfully.")
                assert proc.wait(timeout=5) == 0
                assert termios.tcgetattr(slave)[3] & termios.ECHO
            finally:
                if proc.poll() is None:
                    proc.kill()
    finally:
        os.close(master)
        os.close(slave)
    assert b"fixture-password" not in transcript and b"fixture-result" not in transcript
    saved = user.read_text()
    assert f"{scope}:_authToken=fixture-result" in saved
    assert "old-fixture" not in saved and "fixture-password" not in saved
    assert f"{scope}:email=user@example.invalid" in saved
    if scoped:
        assert f"@npmcli:registry={registry}" in saved
    assert server.events == ([("POST", True)] if fallback else []) + [("PUT", True)]


def compare(root, server, binary):
    project = root / "project"
    project.mkdir()
    (project / "package.json").write_text('{"name":"private-fixture","private":true}')
    user = root / ".npmrc"
    scope = f"//127.0.0.1:{server.server_port}/team/"
    common = f"registry=https:{scope}\nfetch-retries=0\nfetch-timeout=3000\n"
    pair = f"{scope}:certfile={root}/client.pem\n{scope}:keyfile={root}/client.key\n"
    trust = f"cafile={root}/ca.pem\n"
    user.write_text(common + pair + trust)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), npm_config_userconfig=str(user),
               npm_config_globalconfig=str(root / "global.npmrc"), npm_config_update_notifier="false")

    def run(*args, success=True, received=True):
        server.events.clear()
        proc = subprocess.run([binary, "whoami", *args], cwd=project, env=env,
                              capture_output=True, text=True, timeout=15)
        assert (proc.returncode == 0) == success, (args, proc.returncode, proc.stderr)
        assert server.events == ([("/team/-/whoami", True)] if received else []), server.events
        return proc

    if server.login or server.profile or server.create_token:
        return login_case(binary, project, env, user, scope, root / "ca.pem", server)
    if len(sys.argv) > 2:
        case = sys.argv[2]
        stage = case in ("stage", "stage-basic", "stage-config")
        with_config = case in ("publish-config", "stage-config", "prepare-config")
        basic = base64.b64encode(b"test-user:test-password").decode()
        if case in ("basic", "basic-scoped", "token", "stage-basic"):
            if case == "token":
                settings = f"{scope}:_authToken=fixture-token\n"
                server.expected = "Bearer fixture-token"
            else:
                settings = f"{scope}:_auth={basic}\n"
                server.expected = f"Basic {basic}"
                if stage:
                    password = base64.b64encode(b"test-password").decode()
                    settings = f"{scope}:username=test-user\n{scope}:_password={password}\n"
            if case in ("token", "basic-scoped"):
                settings += "scope=@npm\n"
            user.write_text(common + trust + settings)
        server.package = "@npmcli/test-package" if stage else "@npm/test-package"
        server.lookup = "/team/" + server.package.replace("/", "%2f")
        manifest = {"name": server.package, "version": "1.0.0"}
        if with_config:
            server.config = {"registry": f"https:{scope}"}
            if case == "prepare-config":
                manifest["scripts"] = {"prepare": "cp next.json package.json"}
                (project / "next.json").write_text(json.dumps(dict(manifest, publishConfig=server.config)))
            else:
                server.config["other"] = "unknown-value"
                manifest["publishConfig"] = server.config
                if not stage:
                    manifest["scripts"] = {hook: f"echo {hook} >> hooks" for hook in
                                           ("prepublishOnly", "prepublish", "publish", "postpublish")}
        (project / "package.json").write_text(json.dumps(manifest))
        args = ["stage", "publish"] if stage else ["publish"]
        args.extend(["--registry", f"https:{scope}"])
        args.append("--foreground-scripts=false" if with_config else "--ignore-scripts")
        result = subprocess.run([binary, *args], cwd=project, env=env, text=True,
                                capture_output=True, timeout=30)
        assert result.returncode == 0, (result.returncode, result.stderr)
        if with_config:
            warning = 'Unknown publishConfig config "other"'
            assert result.stderr.count(warning) == int(case != "prepare-config"), result.stderr
            assert "unknown-value" not in result.stderr
            if case == "publish-config":
                assert (project / "hooks").read_text().splitlines() == ["prepublishOnly", "publish", "postpublish"]
        print(json.dumps([result.stdout, server.events]))
        return

    assert run().stdout == "fixture\n"
    assert json.loads(run("--json").stdout) == "fixture"
    server.redirect = True
    assert "denied registry redirect" in run(success=False).stderr
    server.redirect = False
    # A checkout must not install a trust anchor for the user's identity.
    user.write_text(common + pair)
    (project / ".npmrc").write_text(trust)
    run(success=False, received=False)
    # Nor may a checkout select the user's client key and certificate.
    user.write_text(common + trust)
    (project / ".npmrc").write_text(pair)
    assert "ENEEDAUTH" in run(success=False, received=False).stderr
    print("Verified two mutual TLS identity responses, denied redirects and project overrides")


with tempfile.TemporaryDirectory() as directory, HTTPServer(("127.0.0.1", 0), Identity) as server:
    root = Path(directory)
    context = credentials(root)
    server.expected = None
    server.login = len(sys.argv) > 2 and sys.argv[2].startswith("login-")
    server.create_token = sys.argv[2:] == ["token-create"]
    server.migrate = bool(sys.argv[2:] and sys.argv[2].startswith("profile-basic-"))
    server.challenge = server.migrate or sys.argv[2:] == ["profile-otp"]
    server.factor = server.challenge or sys.argv[2:] in (["profile-disable"], ["profile-active"])
    server.profile = server.factor or sys.argv[2:] == ["profile-password"]
    if server.profile or server.create_token:
        server.expected = "Bearer old-fixture"
    server.inflight = sys.argv[1:] == ["inflight"]
    if server.login or server.profile or server.create_token or server.inflight:
        context.verify_mode = ssl.CERT_OPTIONAL
    publishing = sys.argv[1] in ("oidc-fallback", "oidc-missing", "oidc-stage")
    if publishing:
        context.verify_mode = ssl.CERT_OPTIONAL
        server.timeout = 20
        server.socket.settimeout(20)
    if sys.argv[2:] and sys.argv[2] in ("basic", "basic-scoped", "token", "stage-basic"):
        context.verify_mode = ssl.CERT_OPTIONAL
    fixture = sys.argv[1] in ("force-basic", "force-token", "always-auth", "scope-auth")
    if fixture:
        server.mutual = sys.argv[1] in ("force-basic", "scope-auth")
        server.expected = "Basic dXNlcjpwYXNz" if server.mutual else "Bearer cafebad"
        if sys.argv[1] == "always-auth":
            server.expected = "Bearer deadbeef"
        if sys.argv[1] == "scope-auth":
            server.expected = "Bearer c0ffee"
        if not server.mutual:
            context.verify_mode = ssl.CERT_OPTIONAL
        server.timeout = 20
        server.socket.settimeout(20)
    server.client = ssl.PEM_cert_to_DER_cert((root / "client.pem").read_text())
    server.config = None
    server.lookup = None
    server.events = []
    server.redirect = False
    server.socket = context.wrap_socket(server.socket, server_side=True)
    if server.inflight:
        server.archive = (Path(__file__).resolve().parents[1]
                          / "crates/pacote/tests/fixtures/abbrev-1.1.1.tgz").read_bytes()
        server.pending = threading.Event()
        server.release = threading.Event()
        thread = threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True)
        thread.start()
        try:
            print(root, flush=True)
            print(f"127.0.0.1:{server.server_port}", flush=True)
            if not server.pending.wait(15):
                raise RuntimeError("owner request timed out")
            print("pending", flush=True)
            if input() != "release":
                raise RuntimeError("missing owner release")
            server.release.set()
            if input() != "warm":
                raise RuntimeError("missing cold boundary")
            cold = len(server.events)
            if input() != "done":
                raise RuntimeError("missing warm boundary")
        finally:
            server.release.set()
            server.shutdown()
            thread.join()
        if server.events != [("owner", True), ("waiter", True)]:
            raise RuntimeError(f"unexpected request identities: {server.events}")
        print(f"cold_gets={cold} warm_gets={len(server.events) - cold}", flush=True)
        sys.exit(0)
    if publishing:
        scope = f"//127.0.0.1:{server.server_port}/team/"
        fallback = sys.argv[1] == "oidc-fallback"
        stage = sys.argv[1] == "oidc-stage"
        settings = f"cafile={root}/ca.pem\nfetch-retries=0\nfetch-timeout=5000\n"
        if fallback:
            settings += f"{scope}:_authToken=existing-fallback\n"
        (root / "user.npmrc").write_text(settings)
        print(root, flush=True)
        print(f"https:{scope}", flush=True)
        operations = [("workflow-one", "first-exchange")]
        if fallback:
            operations.append(("workflow-two", "existing-fallback"))
        if not stage:
            operations.append(("workflow-three", "third-exchange"))
        for name, identity in operations:
            server.package = name
            server.expected = f"Bearer {identity}"
            server.lookup = f"/team/{name}"
            server.events.clear()
            server.handle_request()
            assert server.events == [(server.lookup, True)], server.events
            server.handle_request()
            target = f"/team/-/stage/package/{name}" if stage else server.lookup
            assert server.events[1:] == [("POST" if stage else "PUT", target, True)], server.events
            assert (root / "user.npmrc").read_text() == settings
        assert sys.stdin.read(1) == ""
        assert (root / "user.npmrc").read_text() == settings
        sys.exit(0)
    if fixture:
        scope = f"//127.0.0.1:{server.server_port}/team/"
        (root / "user.npmrc").write_text(
            f"registry=https:{scope}\n{scope}:_authToken=c0ffee\n"
            f"{scope}:certfile={root}/other.pem\n{scope}:keyfile={root}/other.key\n"
            f"cafile={root}/ca.pem\nfetch-retries=0\nfetch-timeout=5000\n")
        if sys.argv[1] == "scope-auth":
            (root / "user.npmrc").write_text(
                f"{scope}:_authToken=c0ffee\n{scope}:certfile={root}/client.pem\n"
                f"{scope}:keyfile={root}/client.key\ncafile={root}/ca.pem\n"
                "fetch-retries=0\nfetch-timeout=5000\n")
        if sys.argv[1] == "always-auth":
            (root / "user.npmrc").write_text(
                "registry=https://registry.example/here/\nalways-auth=true\n"
                f"//registry.example/here/:_authToken=c0ffee\n{scope}:_authToken=deadbeef\n"
                f"cafile={root}/ca.pem\nfetch-retries=0\nfetch-timeout=5000\n")
        print(root, flush=True)
        print(f"https:{scope}", flush=True)
        count = 2 if sys.argv[1] == "scope-auth" else 1
        for _ in range(count):
            server.handle_request()
        assert server.events == [("/team/hello", True)] * count
        sys.exit(0)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        compare(root, server, Path(sys.argv[1]).resolve())
    finally:
        server.shutdown()
        thread.join()
