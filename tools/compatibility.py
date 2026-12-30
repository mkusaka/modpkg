"""Exercise the Rust CLI against a real npm release and a local HTTP registry."""
import base64
import gzip
import hashlib
import io
import json
import math
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

binary = str(Path(sys.argv[1]).resolve())
oracle = ["node", str(Path(sys.argv[2]).resolve())]
if subprocess.check_output(oracle + ["--version"], text=True).strip() != "12.2.3":
    raise RuntimeError("Expected npm 12.2.3")


def archive(package="demo", version="1.0.0", source=b"module.exports = 42;", files=(), **fields):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tgz:
        for name, data in [
            ("package.json", json.dumps({"name": package, "version": version, **fields}).encode()),
            ("lib/index.js", source),
            *files,
        ]:
            entry = tarfile.TarInfo("package/" + name)
            entry.size = len(data)
            tgz.addfile(entry, io.BytesIO(data))
    return buf.getvalue()


data = archive()
exec_bins = {
    "exec-tool": {"example": "lib/index.js"},
    "exec-pair": {"other": "lib/other.js", "exec-pair": "lib/index.js"},
    "exec-alias": {"zebra": "lib/index.js", "alpha": "lib/index.js"},
    "exec-ambiguous": {"one": "lib/index.js", "two": "lib/other.js"},
    "exec-empty": {},
}
exec_archives = {
    f"/{name}.tgz": archive(
        name, bin=bins,
        source=b"#!/usr/bin/env node\nconsole.log(JSON.stringify(process.argv.slice(2)))\n",
        files=[("lib/other.js", b"#!/usr/bin/env node\nconsole.log(JSON.stringify(['other', ...process.argv.slice(2)]))\n")],
    )
    for name, bins in exec_bins.items()
}
peer_ranges = {"peer-consumer": "^1.0.0", "peer-compatible": "~1.0.0",
               "peer-broad": "1 || 2", "peer-pin": "1.0.0"}
consumers = {name: archive(name, peerDependencies={"multi": spec})
             for name, spec in peer_ranges.items()}
multi = {version: archive("multi", version) for version in ("1.0.0", "2.0.0")}


# The old parent version owns a private chain. Both versions consume demo,
# which is also required independently by the surviving consumer.
prune_specs = {
    "prune-consumer": {"1.0.0": {"demo": "1", "prune-parent": "^1.0.0"}},
    "prune-parent": {
        "1.0.0": {"demo": "1", "prune-branch": "1"},
        "1.0.1": {"demo": "1"},
    },
    "prune-branch": {"1.0.0": {"demo": "1", "prune-leaf": "1"}},
    "prune-leaf": {"1.0.0": {}},
}
prune_archives = {
    f"/{name}-{version}.tgz": archive(name, version, **({"dependencies": deps} if deps else {}))
    for name, releases in prune_specs.items() for version, deps in releases.items()
}


def prune_entry(registry, name, version):
    filename = f"/{name}-{version}.tgz"
    blob = prune_archives[filename]
    entry = {"version": version, "resolved": registry.rstrip("/") + filename,
             "integrity": "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode()}
    deps = prune_specs[name][version]
    if deps:
        entry["dependencies"] = deps
    return entry


class Registry(BaseHTTPRequestHandler):
    requests = []

    def do_POST(self):
        self.requests.append(self.path)
        if self.path != "/-/npm/v1/security/advisories/bulk":
            self.send_error(404)
            return
        body = self.rfile.read(int(self.headers["Content-Length"]))
        if self.headers.get("Content-Encoding") == "gzip":
            body = gzip.decompress(body)
        report = {}
        if "1.0.0" in json.loads(body).get("multi", []):
            report["multi"] = [{"id": 1, "severity": "high", "title": "Synthetic",
                                "url": "https://example.invalid/advisory",
                                "vulnerable_versions": "<1.0.1"}]
        payload = json.dumps(report).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        self.requests.append(self.path)
        name = self.path.removeprefix("/")
        if self.path.startswith("/-/v1/search?"):
            query = parse_qs(urlsplit(self.path).query)
            if query.get("text") != ["demo"]:
                self.send_error(400)
                return
            package = {"name": "demo", "description": "Local example", "version": "1.0.0",
                       "date": "2020-01-02T00:00:00.000Z", "maintainers": [], "keywords": ["demo"]}
            payload = json.dumps({"objects": [{"package": package}], "total": 1}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        if name in exec_bins:
            exec_data = exec_archives[f"/{name}.tgz"]
            dist = {"tarball": f"http://127.0.0.1:{self.server.server_port}/{name}.tgz",
                    "integrity": "sha512-" + base64.b64encode(hashlib.sha512(exec_data).digest()).decode()}
            info = {"name": name, "version": "1.0.0", "dist": dist, "bin": exec_bins[name]}
            payload = json.dumps({"name": name, "versions": {"1.0.0": info},
                                  "dist-tags": {"latest": "1.0.0"}}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Cache-Control", "public, max-age=600")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        if name in prune_specs:
            registry = url.rsplit("/", 1)[0]
            versions = {}
            for version in prune_specs[name]:
                entry = prune_entry(registry, name, version)
                dist = {"tarball": entry.pop("resolved"), "integrity": entry.pop("integrity")}
                versions[version] = {"name": name, **entry, "dist": dist}
            payload = json.dumps({"name": name, "versions": versions,
                                  "dist-tags": {"latest": max(versions)}}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        if self.path == "/multi":
            versions = {v: {"name": "multi", "version": v, "dist": {
                "tarball": f"{url.rsplit('/', 1)[0]}/multi-{v}.tgz",
                "integrity": "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode()}}
                for v, blob in multi.items()}
            payload = json.dumps({"name": "multi", "versions": versions,
                                  "dist-tags": {"latest": "2.0.0"}}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Cache-Control", "public, max-age=600")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        if self.path == "/demo":
            payload = json.dumps({"name": "demo", "dist-tags": {"latest": "1.0.0"},
                "versions": {"1.0.0": {"name": "demo", "version": "1.0.0",
                    "dist": {"tarball": url, "integrity": "sha512-" +
                        base64.b64encode(hashlib.sha512(data).digest()).decode()}}}}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Cache-Control", "public, max-age=600")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        archives = {f"/multi-{v}.tgz": blob for v, blob in multi.items()}
        archives["/demo.tgz"] = data
        archives.update(exec_archives)
        archives.update(prune_archives)
        archives.update({f"/{name}.tgz": blob for name, blob in consumers.items()})
        if self.path not in archives:
            self.send_error(404)
            return
        blob = archives[self.path]
        self.send_response(200)
        self.send_header("Content-Length", str(len(blob)))
        self.end_headers()
        self.wfile.write(blob)


def offline_cache_interop(base, registry):
    """Replay independent npm and mod caches against clean project directories."""
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    manifest = json.dumps({"name": "application", "version": "1.0.0",
                           "dependencies": {"demo": "^1.0.0", "multi": "^1.0.0"}}).encode()

    def inventory(cache):
        return {file.relative_to(cache): (file.stat().st_mode, hashlib.sha256(file.read_bytes()).digest())
                for file in cache.rglob("*") if file.is_file()}

    def install(label, cmd, clone=None, lock=None, content_only=False, stale=False, miss=False):
        home = base / label
        app = home / "application"
        app.mkdir(parents=True)
        (app / "package.json").write_bytes(manifest)
        cache = home / "cache"
        if clone is not None:
            if content_only:
                content = Path("_cacache/content-v2")
                shutil.copytree(clone / content, cache / content)
            else:
                shutil.copytree(clone, cache)
            if stale:
                # The npm cache has the requested metadata, but a stale mod
                # pointer still names the digest of a previously removed body.
                folder = cache / "_cacache/mod-packuments-v1"
                folder.mkdir(exist_ok=True)
                key = hashlib.sha256((registry + "multi").encode()).hexdigest()
                digest = hashlib.sha512(b"pruned response").digest()
                (folder / key).write_text("sha512-" + base64.b64encode(digest).decode())
        if lock is not None:
            (app / "package-lock.json").write_bytes(lock)
        else:
            assert not (app / "package-lock.json").exists()
        assert not (app / "node_modules").exists()
        for rc in ("user.npmrc", "global.npmrc"):
            (home / rc).write_text("")
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_userconfig=str(home / "user.npmrc"),
                   npm_config_globalconfig=str(home / "global.npmrc"),
                   NO_PROXY="127.0.0.1", no_proxy="127.0.0.1", npm_config_update_notifier="false")
        flags = ["ci" if lock is not None else "install", "--ignore-scripts", "--no-audit",
                 "--no-fund", "--registry", registry, "--cache", str(cache)]
        if clone is not None:
            flags.append("--offline")
        result = subprocess.run(cmd + flags, cwd=app, env=env, capture_output=True,
                                text=True, timeout=40)
        if miss:
            assert result.returncode != 0 and "ENOTCACHED" in result.stderr, (label, result.stderr)
            return
        assert result.returncode == 0, (label, result.stderr)
        record = (app / "package-lock.json").read_bytes()
        if lock is not None:
            assert record == lock, label
        assert json.loads(record)["packages"]["node_modules/multi"]["version"] == "1.0.0"
        return cache, record, snapshot(app)

    npm_cache, npm_lock, expected = install("npm-seed", oracle)
    mod_cache, mod_lock, actual = install("mod-seed", [binary])
    assert expected == actual and npm_lock == mod_lock, (expected, actual)
    before = inventory(npm_cache), inventory(mod_cache)
    requests = len(Registry.requests)
    for label, cmd, clone, lock, stale in [
        ("npm-unlocked", oracle, npm_cache, None, False),
        ("mod-unlocked", [binary], npm_cache, None, False),
        ("mod-pruned", [binary], npm_cache, None, True),
        ("mod-locked", [binary], npm_cache, npm_lock, False),
        ("npm-locked", oracle, mod_cache, mod_lock, False),
    ]:
        _, _, contents = install(label, cmd, clone, lock, stale=stale)
        assert contents == expected, (label, expected, contents)

    # ci builds an ideal inventory before comparing a stale lock.
    # An absent index entry fails before the missing-version diagnostics.
    for state in ("uncached", "missing", "invalid"):
        app = base / ("stale-" + state)
        kept = app / "node_modules/kept"
        kept.parent.mkdir(parents=True)
        kept.write_text("kept")
        pkg = {"name":"app", "version":"1.0.0", "dependencies":{"demo":"^1.0.0"}}
        (app / "package.json").write_text(json.dumps(pkg))
        packages = {"": {"name":"app", "version":"1.0.0"}}
        if state == "invalid":
            packages[""]["dependencies"] = {"demo":"0.1.0"}
            packages["node_modules/demo"] = {"version":"0.1.0"}
        lock = app / "package-lock.json"
        content = json.dumps({"name":"app", "lockfileVersion":3, "packages":packages})
        lock.write_text(content)
        reports = []
        for tool, cmd in (("npm", oracle), ("mod", [binary])):
            cache = app / tool
            if state != "uncached":
                shutil.copytree(npm_cache, cache)
            env = dict(PATH=os.environ["PATH"], HOME=str(app), USERPROFILE=str(app),
                       npm_config_update_notifier="false")
            args = ["ci", "--offline", "--ignore-scripts", "--no-audit", "--no-fund",
                    "--registry", registry, "--cache", str(cache), "--logs-max=0", "--json"]
            result = subprocess.run([*cmd, *args], cwd=app, env=env, capture_output=True, timeout=30, text=True)
            assert result.returncode == 1, (state, result)
            assert json.loads(result.stdout)["error"]["code"] == ("ENOTCACHED" if state == "uncached" else "EUSAGE")
            assert lock.read_text() == content and kept.read_text() == "kept"
            def normalize(text):
                return (text.replace("npm error", "mod error").replace("`npm ", "`mod ")
                        .replace("npm ci", "mod ci").replace("npm help ci", "mod help ci"))
            reports.append((normalize(result.stdout), normalize(result.stderr)) if tool == "npm"
                           else (result.stdout, result.stderr))
        assert reports[0] == reports[1], (state, reports)

    # A content digest alone is enough for ci. Resolving ranges without a
    # lock requires metadata. Do not require npm to understand private indexes.
    _, _, contents = install("npm-digests", oracle, mod_cache, mod_lock, content_only=True)
    assert contents == expected, (expected, contents)
    install("npm-no-index", oracle, mod_cache, content_only=True, miss=True)
    assert Registry.requests[requests:] == [], Registry.requests[requests:]
    assert (inventory(npm_cache), inventory(mod_cache)) == before, "seed cache modified"


def registry_read_headers():
    """Compare canonical commands and package identity without session details."""
    fields = ("user-agent", "npm-command", "pacote-version", "pacote-pkg-id",
              "pacote-req-type", "accept")
    seen = []

    class Endpoint(Registry):
        requests = []

        def do_GET(self):
            seen.append({k: self.headers.get_all(k, []) for k in fields})
            if self.path.startswith("/-/ping"):
                self.send_response(200)
                self.send_header("Content-Length", "2")
                self.end_headers()
                self.wfile.write(b"{}")
            else:
                super().do_GET()

    with tempfile.TemporaryDirectory() as d, ThreadingHTTPServer(("127.0.0.1", 0), Endpoint) as srv:
        registry = f"http://127.0.0.1:{srv.server_port}/"
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            version = subprocess.check_output(["node", "--version"], text=True).strip()
            for args in (["info", "demo", "version"], ["ping"], ["search", "demo", "--json"]):
                results = []
                for label, command in (("npm", oracle), ("mod", [binary])):
                    seen.clear()
                    home = Path(d) / label
                    home.mkdir(exist_ok=True)
                    env = {k: v for k, v in os.environ.items()
                           if not k.lower().startswith("npm_config_")}
                    env.update(HOME=str(home), NO_PROXY="127.0.0.1", no_proxy="127.0.0.1",
                               npm_config_update_notifier="false", npm_config_cache=str(home / ".npm"))
                    env["MODPKG_LAUNCHER_NODE_VERSION"] = version
                    agent = "fixture/{node-version}-{npm-version}-{workspaces}"
                    run = subprocess.run(command + args + ["--user-agent=" + agent,
                                         "--registry=" + registry, "--fetch-retries=0"],
                                         cwd=home, env=env, capture_output=True, timeout=30)
                    assert run.returncode == 0, (args, label, run.stderr)
                    assert len(seen) == 1, (args, label, seen)
                    results.append(seen[0])
                assert results[0] == results[1], (args, results)
        finally:
            srv.shutdown()
    print("Registry read headers matched npm for info, ping and search")


def exercise(root, command, url):
    root.mkdir()
    manifest = {"name": "fixture", "version": "1.0.0", "dependencies": {"demo": "^1.0.0"}}
    meta = {"version": "1.0.0", "resolved": url,
            "integrity": "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode()}
    lock = {"name": "fixture", "version": "1.0.0", "lockfileVersion": 3,
            "requires": True, "packages": {"": manifest, "node_modules/demo": meta}}
    files = {"package.json": json.dumps(manifest), "package-lock.json": json.dumps(lock)}
    for name, content in files.items():
        (root / name).write_text(content)
    env = dict(os.environ, npm_config_registry=url.rsplit("/", 1)[0] + "/", npm_config_audit="false", npm_config_fund="false",
               npm_config_update_notifier="false", NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")

    def run(*args, ok=True):
        result = subprocess.run(command + list(args), cwd=root, env=env, capture_output=True,
                                text=True, timeout=40)
        if (result.returncode == 0) != ok:
            raise AssertionError((args, result.returncode, result.stderr))
        return result.stdout

    result = [run("pkg", "get", *fields) for fields in
              [[], ["version"], ["--json", "dependencies.demo"], ["--json", "absent"],
               ["--loglevel", "silent", "name"], ["-s", "version"]]]
    for args in (["view", "demo", "version", "--json", "false"],
                 ["--json", "true", "show", "demo", "version"],
                 ["info", "demo", "version", "--json", "--no-json"]):
        output = run(*args, "--cache", str(root / "view-cache"))
        result.append(json.loads(output) if args[0] == "--json" else output)
    for args in (["view", "demo", "version", "--no-update-notifier"],
                 ["--no-update-notifier", "true", "show", "demo", "version"],
                 ["info", "--update-notifier", "false", "demo", "version"],
                 ["view", "demo", "version", "--no-fund", "--no-audit"],
                 ["show", "--audit", "false", "--no-fund=false", "demo", "version"]):
        output = run(*args, "--cache", str(root / "view-cache"))
        assert output == result[-1], (args, output, result[-1])
    cache = root / "test-cache"
    marker = cache / "_cacache" / "marker"
    marker.parent.mkdir(parents=True)
    marker.write_bytes(b"retained")
    run("cache", "clean", "--force", "false", "--cache", str(cache), ok=False)
    assert marker.read_bytes() == b"retained"
    for args in (["search", "demo", "--description", "false"],
                 ["--no-description", "true", "se", "demo"],
                 ["--desc", "true", "find", "demo"],
                 ["--searchlimit", "10", "--searchexclude", "run", "search", "demo"],
                 ["search", "demo", "--no-description=false"]):
        line = run(*args, "--parseable", "--cache", str(root / "search-cache"))
        assert "Local example" in line, (args, line)
        result.append(line)
    for args in (["-q", "c", "get", "loglevel"],
                 ["-s", "config", "get", "loglevel"],
                 ["-d", "c", "get", "loglevel"],
                 ["--dd", "c", "get", "loglevel"],
                 ["--ddd", "config", "get", "loglevel"],
                 ["--verbose", "config", "get", "loglevel"],
                 ["config", "--verbose", "get", "loglevel"],
                 ["config", "-d", "get", "loglevel"],
                 ["config", "--ddd", "get", "loglevel"],
                 ["config", "get", "loglevel", "--quiet"],
                 ["--global", "false", "config", "get", "global"],
                 ["--no-global", "false", "c", "get", "global"],
                 ["--local", "true", "config", "get", "global"],
                 ["config", "--local", "false", "get", "global"],
                 ["--long", "false", "config", "get", "long"],
                 ["--no-fund", "false", "c", "get", "fund"],
                 ["--offline", "true", "config", "get", "offline"],
                 ["config", "get", "json", "--json", "--no-json"],
                 ["--json", "false", "config", "get", "json"],
                 ["--location", "project", "config", "get", "location"],
                 ["--global", "false", "pkg", "get", "name"],
                 ["pkg", "--global", "--local", "get", "version"],
                 ["pkg", "get", "version", "--no-global", "true"],
                 ["--location", "project", "pkg", "get", "name"],
                 ["pkg", "--location", "user", "get", "version"]):
        result.append(run(*args))
    for args in (["pkg", "--location", "global"], ["--no-global", "false", "pkg"],
                 ["pkg", "--local", "--global"], ["pkg", "--location=global", "--global=false"]):
        run(*args, "set", "name=wrong", ok=False)
        assert (root / "package.json").read_text() == files["package.json"]
    for alias in ("list", "la", "why", "query"):
        args = ["--unknown-first", alias, "--unknown-second=private-value",
                "--silent", "--json", "--", "--literal"]
        out = subprocess.run([*command, *args], cwd=root, env=env, capture_output=True, timeout=30)
        assert out.returncode == 1 and not out.stderr, (args, out)
        report = json.loads(out.stdout)
        assert report["error"]["code"] == "EUNKNOWNCONFIG", report
        assert b"private-value" not in out.stdout and b"--literal" not in out.stdout
        result.append(report)
    for operands in ([], ["unknown"], ["set"], ["set", "missing"], ["delete"]):
        report = json.loads(run("pkg", *operands, "--silent", "--json", ok=False))
        error = report["error"]
        assert error["code"] == "EUSAGE" and error["detail"] == ""
        # Only executable names in rendered usage differ between CLIs.
        error["summary"] = error["summary"].replace("\nmod pkg ", "\nnpm pkg ").replace(
            'Run "mod help pkg"', 'Run "npm help pkg"')
        result.append(report)
        assert (root / "package.json").read_text() == files["package.json"]
    modules = root / "node_modules"
    for args in (["rm"], ["rm", "demo@1"], ["up", "demo@1"], ["rm", "./local"], ["up", "./local"]):
        failed = json.loads(run(*args, "--json", "--silent", "--offline", ok=False))
        summary = failed["error"]["summary"]
        failed["error"]["summary"] = summary.replace("\n    mod ", "\n    npm ")
        result.append(failed)
        assert all((root / name).read_text() == content for name, content in files.items())
    for depth in ("1", "0"):
        failed = subprocess.run(command + ["--depth", depth, "up", "demo@1", "--offline"],
                                cwd=root, env=env, text=True, capture_output=True, timeout=40)
        assert failed.returncode == 1 and "EUPDATEARGS" in failed.stderr, failed
        assert ("See RFC0019." in failed.stderr) == (depth == "1"), failed
    for cmd in ("install", "ci"):
        for opts in (["--save-prefix", "--dry-run"], ["--dry-run", "--save-prefix"]):
            run(cmd, "--offline", *opts)
            assert not modules.exists()
        conflict = subprocess.run(command + [cmd, "--offline", "-D", "--no-save-optional"],
                                  cwd=root, env=env, text=True, capture_output=True, timeout=40)
        assert conflict.returncode != 0 and not modules.exists(), conflict
        assert "--save-optional cannot be provided when using --save-dev" in conflict.stderr, conflict
        assert all((root / name).read_text() == content for name, content in files.items())
    preview = json.loads(run("ci", "--offline", "--dry-run", "--json"))
    assert not modules.exists()
    for change in preview["add"]:
        change["path"] = str(Path(change["path"]).relative_to(root))
    result.append(preview)
    for args in [("ci",), ("ci", "--offline"),
                 ("--install-strategy", "nested", "clean-install", "--offline")]:
        modules.mkdir(exist_ok=True)
        (modules / "old").touch()
        run(*args, "--cache", str(root / "cache"))
        assert not (modules / "old").exists()
        assert all((root / name).read_text() == content for name, content in files.items())
        result.append({str(p.relative_to(modules)): p.read_bytes()
                       for p in modules.rglob("*") if p.is_file()})
    manifest["dependencies"]["demo"] = "^2.0.0"
    (root / "package.json").write_text(json.dumps(manifest))
    run("ci", "--offline", ok=False)
    assert (modules / "demo/lib/index.js").exists()
    (root / "package-lock.json").unlink()
    del manifest["dependencies"]
    (root / "package.json").write_text(json.dumps(manifest))
    for args in [("install", "demo@1.0.0"), ("install", "--offline"),
                 ("--install-strategy", "hoisted", "i", "--offline"), ("uninstall", "demo"),
                 ("install", "demo@1", "--save-prefix"),
                 ("install", "demo@1", "--save-prefix", "~"),
                 ("install", "demo@~1.0.0"), ("install", "alias@npm:demo@1")]:
        run(*args, "--cache", str(root / "cache"))
        result.append(json.loads((root / "package.json").read_text()))
        result.append(json.loads((root / "package-lock.json").read_text()))
        result.append((modules / "demo/lib/index.js").exists())
    for version in [2, 3, 1]:
        run("install", "--package-lock-only", "--offline", f"--lockfile-version={version}",
            "--cache", str(root / "cache"))
        saved = json.loads((root / "package-lock.json").read_text())
        assert saved["lockfileVersion"] == version
        result.append(saved)
    return result


def workspace_commands(root, command):
    """Compare workspace URL output and exec working directories offline."""
    for folder, name in (("", "root"), ("p/a", "a"), ("p/b", "b")):
        path = root / folder
        path.mkdir(parents=True)
        (path / "name.cjs").write_text("console.log(require('./package.json').name)")
        (path / "where.cjs").write_text(
            "const p = require('node:path'), e = process.env; "
            "console.log(JSON.stringify([require('./package.json').name,e.npm_package_name,"
            "p.relative(process.cwd(),e.npm_package_json),p.relative(process.cwd(),e.npm_config_local_prefix),"
            "p.relative(e.INIT_CWD,process.cwd())]))"
        )
        pkg = {"name": name, "version": "1.0.0", "homepage": f"https://example.invalid/{name}/",
               "bugs": {"url": f"https://example.invalid/{name}/issues"}}
        if not folder:
            pkg["workspaces"] = ["p/*"]
        (path / "package.json").write_text(json.dumps(pkg))
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    reports = {}
    for cwd, args in (("", ("--ws", "true", "home")),
                      ("", ("docs", "--workspaces", "false")),
                      ("", ("--no-workspaces", "false", "issues", "--iwr", "true")),
                      ("p/b", ("docs", "--iwr", "true")),
                      ("p/b", ("--ws", "false", "bugs"))):
        out = subprocess.run([*command, *args, "--browser=false"], cwd=root / cwd,
                             env=env, timeout=30, capture_output=True, check=True)
        reports[args] = (out.stdout, out.stderr)
    for args in (("--ws", "true", "x"), ("exec", "--workspaces", "false"),
                 ("-w", "b", "x", "--iwr", "true"),
                 ("exec", "--no-workspaces", "false", "--iwr", "true")):
        out = subprocess.run([*command, *args, "--call", "node name.cjs"], cwd=root,
                             env=env, timeout=30, capture_output=True, check=True)
        stderr = out.stderr.replace(b"npm notice run ", b"mod notice run ")
        reports[args] = (out.stdout, stderr)
    for cwd, args in (("", ("--prefix", "p/a", "x")),
                      ("p/a", ("exec", "--prefix", "../b")),
                      ("p/b", ("--prefix", "../..", "exec", "-w", "a")),
                      ("", ("exec", "--workspaces", "null", "-w", "a"))):
        out = subprocess.run([*command, *args, "--call", "node where.cjs"], cwd=root / cwd,
                             env=env, timeout=30, capture_output=True, check=True)
        reports[args] = (out.stdout, out.stderr.replace(b"npm notice run ", b"mod notice run "))
    return reports


def run_workspace_scripts(root, command, registry):
    """Check lifecycle ordering, missing events and verbatim forwarded arguments."""
    root.mkdir()
    (root / "package.json").write_text(json.dumps({"name": "root", "workspaces": ["p/*"]}))
    (root / "probe.cjs").write_text(
        "console.log(JSON.stringify([process.env.npm_package_name,"
        "process.env.npm_lifecycle_event,...process.argv.slice(2)]))\n")
    for folder, name in [("a", "@org/a"), ("b", "b"), ("c", "c")]:
        member = root / "p" / folder
        member.mkdir(parents=True)
        package = {"name": name, "version": "1.0.0"}
        if folder != "b":
            package["scripts"] = {event: "node ../../probe.cjs" for event in
                                  ("preverify-argv", "verify-argv", "postverify-argv")}
        (member / "package.json").write_text(json.dumps(package))
    env = {**os.environ, "HOME": str(root), "USERPROFILE": str(root),
           "npm_config_ignore_scripts": "false", "npm_config_offline": "true", "npm_config_registry": registry}
    forwarded = ["--", "--workspace=elsewhere", "--if-present", "a b", "a'b", "", "--"]
    runs = [
        (["-w", "@org/a", "-w", "b"], 0),
        (["--workspaces", "--parseable"], 0),
        (["--workspaces", "--json"], 0),
        (["verify-argv", "--workspaces", "--silent", *forwarded], 1),
        (["verify-argv", "--workspaces", "--silent", "--if-present", *forwarded], 0),
        (["verify-argv", "-w", "@org/a", "--silent", "--ignore-scripts", *forwarded], 0),
        (["verify-argv", "-w", "b"], 1),
        (["verify-argv", "-w", "b", "--if-present"], 0),
    ]
    results = []
    for args, status in runs:
        result = subprocess.run(command + ["run", "--loglevel=error", *args],
                                cwd=root, env=env, capture_output=True, text=True, timeout=30)
        assert result.returncode == status, (args, result)
        def normalize(text):
            return (text.replace(str(root.resolve()), "<root>")
                    .replace("npm error", "mod error").replace("npm run", "mod run"))
        results.append((args, normalize(result.stdout), normalize(result.stderr)))
    return results


def offline_argv(root, command, registry):
    """Command-like operands must not consume or rewrite the child's arguments."""
    member = root / "member"
    member.mkdir(parents=True)
    (root / "package.json").write_text(json.dumps({
        "name": "argv-root", "workspaces": ["member"], "dependencies": {"run": "1.0.0"},
    }))
    (member / "package.json").write_text(json.dumps({
        "name": "exec", "version": "1.0.0", "scripts": {"check": "argv-probe"},
    }))
    package = root / "node_modules/run"
    package.mkdir(parents=True)
    (package / "package.json").write_text(json.dumps({
        "name": "run", "version": "1.0.0", "bin": {"argv-probe": "probe.cjs"},
    }))
    probe = package / "probe.cjs"
    probe.write_text("#!/usr/bin/env node\nconsole.log(JSON.stringify(process.argv.slice(2)))\n")
    probe.chmod(0o755)
    shim = root / "node_modules/.bin/argv-probe"
    shim.parent.mkdir()
    shim.symlink_to("../run/probe.cjs")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_registry=registry, npm_config_update_notifier="false")
    child = ["--unknown-cli-demo=child", "-glp", "--ws", "run", "--package", "init", "--help", "-C", "a b", "", "--"]
    outputs = []
    for args in (["--workspace", "exec", "run", "--silent", "check", "--"],
                 ["-sw", "exec", "rum", "check", "--"],
                 ["run-script", "-sw=exec", "check", "--"],
                 ["-q", "run", "-w", "exec", "--loglevel", "silent", "check", "--"],
                 ["exec", "--", "argv-probe"],
                 ["--", "x", "argv-probe"],
                 ["--package", "run", "--", "exec", "argv-probe"],
                 ["-sw", "exec", "--", "rum", "check"],
                 ["--workspace", "exec", "--silent", "--", "runScript", "check"],
                 ["--package", "run", "x", "--", "argv-probe"],
                 ["--loglevel", "silent", "x", "--package", "run", "--", "argv-probe"],
                 ["exec", "--yes", "false", "--quiet", "--package", "run", "--", "argv-probe"]):
        result = subprocess.run(command + args + child, cwd=root, env=env,
                                timeout=30, text=True, capture_output=True)
        assert result.returncode == 0, result
        actual = json.loads(result.stdout)
        assert actual == child, (args, actual)
        stderr = result.stderr.replace("npm notice run ", "mod notice run ")
        outputs.append((actual, stderr))
    paths = [f"src/module {i}/file.ts" for i in range(1024)]
    result = subprocess.run(command + ["x", "--silent", "--", "argv-probe", *paths], cwd=root,
                            env=env, timeout=30, text=True, capture_output=True)
    assert result.returncode == 0 and json.loads(result.stdout) == paths, result
    outputs.append(result.stderr.replace("npm notice run ", "mod notice run "))
    boundaries = {}
    forwarded = ["--offline", "false", "--", "-p"]
    switches = [
        ("-p",), ("--parseable",), ("--offline", "false"),
        ("--offline=true",), ("--no-offline", "false"),
        ("--ignore-scripts", "false"), ("--json", "false"),
        ("--dry-run", "false"), ("--no-save", "false"),
        ("--prefer-offline", "false"), ("--no-yes", "false"),
        ("-n", "false"), ("--no", "true"), ("-y=false",),
        ("--porcelain", "false"),
    ]
    commands = [["x", *options, "--", "argv-probe", *forwarded] for options in switches]
    commands.extend([
        ["-y", "false", "x", "--", "argv-probe", *forwarded],
        ["--no-yes", "x", "--", "argv-probe", *forwarded],
        ["x", "---", "argv-probe", *forwarded],
        ["exec", "----", "argv-probe", *forwarded],
        ["--json", "false", "x", "--", "argv-probe", *forwarded],
        ["x", "-c=argv-probe " + " ".join(forwarded)],
        ["-c=argv-probe " + " ".join(forwarded), "x"],
    ])
    for args in commands:
        result = subprocess.run(command + args, cwd=root, env=env,
                                timeout=20, text=True, capture_output=True)
        if command == oracle:
            assert result.returncode == 0 and json.loads(result.stdout) == forwarded, result
        boundaries[tuple(args)] = (result.returncode, result.stdout,
                                   result.stderr.replace("npm notice run ", "mod notice run "))
    # npm x parses its own options up to the first --. npx inserts that
    # separator automatically before the first positional.
    for option in (["--offline", "false"], ["--json", "false"], ["-p"],
                   ["--prefer-offline"], ["--loglevel", "silent"]):
        for separator in ([], ["--"]):
            args = ["x", *separator, "argv-probe", "before", *option,
                    "after", "--", *forwarded]
            result = subprocess.run(command + args, cwd=root, env=env,
                                    timeout=20, text=True, capture_output=True)
            if command == oracle:
                expected = ["before", "after", *forwarded]
                if separator:
                    expected = ["before", *option, "after", "--", *forwarded]
                assert result.returncode == 0 and json.loads(result.stdout) == expected, result
            boundaries[tuple(args)] = (result.returncode, result.stdout,
                                       result.stderr.replace("npm notice run ", "mod notice run "))
    # Help must not execute a local command unless the option is forwarded.
    for flag in ("--help", "--usage", "-?"):
        args = ["x", "argv-probe", flag]
        result = subprocess.run(command + args, cwd=root, env=env,
                                timeout=20, text=True, capture_output=True)
        assert result.returncode == 0, result
        output = result.stdout
        if command == oracle:
            assert "npm exec" in output, result
            output = output.replace("\nnpm ", "\nmod ").replace('"npm ', '"mod ').replace("`npm ", "`mod ")
        boundaries[tuple(args)] = (output, result.stderr)
    # Restrict the probe to known options. Never print unrelated config.
    (root / "show.cjs").write_text("""
        const keys = ['yes', 'dry_run', 'save', 'package_lock_only', 'offline',
                      'parseable', 'json', 'ignore_scripts', 'prefer_offline']
        console.log(JSON.stringify(keys.map(key => process.env['npm_config_' + key])))
    """)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_registry=registry,
               npm_config_update_notifier="false")
    for switches in (["--yes=false", "--dry-run", "--no-save", "--package-lock-only"],
                     ["--yes", "-p", "--json", "--ignore-scripts", "--prefer-offline"],
                     ["--offline", "false", "--no-yes", "false", "--no-save", "false"]):
        args = ["x", *switches, "--call", "node show.cjs"]
        result = subprocess.run(command + args, cwd=root, env=env,
                                timeout=20, text=True, capture_output=True)
        assert result.returncode == 0, result
        assert not (root / "package-lock.json").exists()
        boundaries[tuple(args)] = (json.loads(result.stdout),
                                   result.stderr.replace("npm notice run ", "mod notice run "))
    return outputs, boundaries


def compare_offline_argv(expected, found):
    assert expected[0] == found[0], (found[0], expected[0])
    differences = [(args, expected[1][args], found[1][args]) for args in expected[1]
                   if expected[1][args] != found[1][args]]
    assert not differences, differences


def registry_exec(root, registry):
    """Compare freshly fetched and offline bin notices without project writes."""
    forwarded = ["a b", "--json"]
    commands = [
        (["--", "exec-tool@1.0.0"], forwarded),
        (["--package=exec-tool@1.0.0", "--", "example"], forwarded),
        (["--", "exec-pair@1.0.0"], forwarded),
        (["--package=exec-pair@1.0.0", "--", "other"], ["other", *forwarded]),
        (["--", "exec-alias@1.0.0"], forwarded),
    ]
    results = {}
    snapshots = {}
    for label, command in (("npm", oracle), ("mod", [binary])):
        home = root / label
        cwd = home / "project"
        cwd.mkdir(parents=True)
        manifest = '{"name":"app","version":"1.0.0"}'
        (cwd / "package.json").write_text(manifest)
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_audit="false", npm_config_update_notifier="false",
                   npm_config_fund="false", npm_config_fetch_retries="0")
        flags = ["exec", "--yes", "--registry", registry, "--cache", str(home / "cache")]
        results[label] = []
        for extra in ([], ["--offline"]):
            before = len(Registry.requests)
            for args, expected in commands:
                proc = subprocess.run(command + flags + extra + args + forwarded,
                                      cwd=cwd, env=env, timeout=30, capture_output=True, text=True)
                assert proc.returncode == 0 and json.loads(proc.stdout) == expected, proc
                if "exec-alias@1.0.0" in args:
                    files = list((home / "cache/_npx").glob("*/node_modules/exec-alias/package.json"))
                    assert len(files) == 1, files
                    modules = files[0].parents[1]
                    installed = json.loads(files[0].read_text())["bin"]
                    hidden = json.loads((modules / ".package-lock.json").read_text())
                    locked = hidden["packages"]["node_modules/exec-alias"]["bin"]
                    assert list(installed) == ["zebra", "alpha"], installed
                    assert list(locked) == ["alpha", "zebra"], locked
                    selected = next(iter(locked if extra else installed))
                    assert f"'{selected}' a b --json" in proc.stderr, proc
                assert (cwd / "package.json").read_text() == manifest
                assert not (cwd / "node_modules").exists() and not (cwd / "package-lock.json").exists()
                results[label].append((proc.stdout, proc.stderr.replace("npm notice run ", "mod notice run ")))
            for name in ("exec-ambiguous", "exec-empty"):
                args = ["--silent", "--json", "--", name + "@1.0.0"]
                start = len(Registry.requests)
                proc = subprocess.run(command + flags + extra + args, cwd=cwd, env=env,
                                      timeout=30, capture_output=True, text=True)
                assert proc.returncode == 1, proc
                assert not (cwd / "node_modules").exists() and not (cwd / "package-lock.json").exists()
                fetched = f"/{name}.tgz" in Registry.requests[start:]
                results[label].append((name, json.loads(proc.stdout), proc.stderr, fetched))
            cache = home / "cache/_npx"
            snapshots[label, bool(extra)] = {
                path.relative_to(cache).as_posix(): path.read_bytes()
                for pattern in ("*/package.json", "*/package-lock.json", "*/node_modules/.package-lock.json")
                for path in cache.glob(pattern)
            }
            if extra:
                assert not Registry.requests[before:], Registry.requests[before:]
            else:
                for name in ("exec-tool", "exec-pair", "exec-alias"):
                    assert f"/{name}.tgz" in Registry.requests[before:], Registry.requests[before:]
    differences = [(a, b) for a, b in zip(results["npm"], results["mod"], strict=True) if a != b]
    for replay in (False, True):
        expected = snapshots["npm", replay]
        actual = snapshots["mod", replay]
        assert expected, replay
        for key in sorted(set(expected) | set(actual)):
            if expected.get(key) != actual.get(key):
                differences.append((replay, key, expected.get(key), actual.get(key)))
    assert not differences, differences
    registry_exec_prefixes(root / "save", registry)


def workspace_save_booleans(root):
    """Check nopt boolean values after the user layer has flattened save-prefix."""
    cases = [
        (False, ["--save-exact", "false"], "^1.2.3"),
        (False, ["-E", "--no-save-exact"], "^1.2.3"),
        (True, ["--save-exact", "false"], "1.2.3"),
        (True, ["-E", "--no-save-exact"], "1.2.3"),
        (True, ["--no-save-exact", "--save-prefix=^"], "^1.2.3"),
        (False, ["--save-exact=false", "--no-save-exact=false"], "1.2.3"),
        (False, ["--no-save-exact", "-E", "true"], "1.2.3"),
    ]
    for index, (exact, flags, expected) in enumerate(cases):
        for label, command in (("npm", oracle), ("mod", [binary])):
            cwd = root / str(index) / label
            cwd.mkdir(parents=True)
            (cwd / "package.json").write_text('{"name":"root","workspaces":["packages/*"]}')
            settings = f"save-exact={str(exact).lower()}\nsave-prefix=^\n"
            (cwd / ".npmrc").write_text(settings)
            for name in ("app", "shared"):
                package = cwd / "packages" / name
                package.mkdir(parents=True)
                (package / "package.json").write_text(json.dumps({"name": name, "version": "1.2.3"}))
            env = dict(PATH=os.environ["PATH"], HOME=str(cwd), USERPROFILE=str(cwd),
                       npm_config_offline="true", npm_config_cache=str(cwd / "cache"),
                       npm_config_audit="false", npm_config_update_notifier="false")
            args = ["-S", "false", "i", "shared", "-w", "app", "--offline", "--ignore-scripts",
                    "--no-save", "--save", "true", "--package-lock-only", "true", *flags]
            out = subprocess.run([*command, *args], cwd=cwd, env=env, timeout=20,
                                 text=True, capture_output=True)
            assert out.returncode == 0, out
            deps = json.loads((cwd / "packages/app/package.json").read_text())["dependencies"]
            lock = json.loads((cwd / "package-lock.json").read_text())
            assert deps == {"shared": expected}, (label, exact, flags, deps)
            assert lock["packages"]["packages/app"]["dependencies"] == deps, (label, exact, flags)
            assert not (cwd / "node_modules").exists()
    print("Matched seven workspace save boolean cases and lock entries", flush=True)


def compact_project_locks(root):
    """npm/cli 7acc3775 Shrinkwrap.save: compact public output and formatted hidden lock."""
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    actions = (["install"], ["install", "--no-format-package-lock"],
               ["ci", "--no-format-package-lock"], ["update", "--format-package-lock", "false"],
               ["install", "--format-package-lock=true"],
               ["install", "--package-lock-only", "--no-format-package-lock"],
               ["install", "--package-lock-only", "--format-package-lock=true"],
               ["uninstall", "lib", "--no-format-package-lock"])
    results = []
    for label, command in (("npm", oracle), ("mod", [binary])):
        home = root / label
        project = home / "app"
        (project / "lib").mkdir(parents=True)
        (project / "package.json").write_text(
            '{"name":"app","version":"1.0.0","dependencies":{"lib":"file:lib"}}\n')
        (project / "lib/package.json").write_text('{"name":"lib","version":"1.0.0"}')
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_cache=str(home / "cache"), npm_config_update_notifier="false")
        states = []
        for index, args in enumerate(actions):
            result = subprocess.run([*command, *args, "--offline", "--ignore-scripts", "--no-fund", "--no-audit"],
                                    cwd=project, env=env, timeout=30, capture_output=True)
            assert result.returncode == 0, (args, result)
            data = (project / "package-lock.json").read_bytes()
            compact = index > 0 and "--format-package-lock=true" not in args
            assert (b"\n" not in data) == compact, (args, data)
            hidden = (project / "node_modules/.package-lock.json").read_bytes()
            assert hidden.endswith(b"\n"), (args, hidden)
            state = snapshot(project)
            if "--package-lock-only" in args:
                previous = states[-1]
                assert previous["package-lock.json"] != state["package-lock.json"], args
                assert {k for k in previous.keys() | state.keys() if previous.get(k) != state.get(k)} == {
                    "package-lock.json"
                }, args
            states.append(state)
        results.append(states)
    for args, expected, actual in zip(actions, *results, strict=True):
        delta = sorted(k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k))
        assert not delta, (args, delta)


def prefixed_directory_requests(root):
    """npm/cli 7acc3775 build-ideal-tree.js #add resolves the spec at the caller."""
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    for index, spec in enumerate(("./vendor", "file:./vendor", "alias@file:./vendor")):
        results = []
        for label, command in (("npm", oracle), ("mod", [binary])):
            home = root / str(index) / label
            project = home / "project"
            caller = project / "caller"
            for path, name in ((project / "vendor", "wrong"), (caller / "vendor", "wanted")):
                path.mkdir(parents=True)
                (path / "package.json").write_text(json.dumps(dict(name=name, version="1.0.0")))
            manifest = project / "package.json"
            manifest.write_text('{"name":"root","version":"1.0.0"}\n')
            env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                       npm_config_cache=str(home / "cache"), npm_config_update_notifier="false")
            result = subprocess.run([*command, "install", "--prefix", "..", "--offline", "--ignore-scripts",
                                     "--no-audit", "--no-fund", spec], cwd=caller, env=env,
                                    timeout=30, capture_output=True)
            assert result.returncode == 0, (spec, result)
            slot = "alias" if spec.startswith("alias@") else "wanted"
            assert json.loads(manifest.read_bytes())["dependencies"] == {slot: "file:caller/vendor"}
            assert (project / "node_modules" / slot).resolve(strict=True) == (caller / "vendor").resolve()
            assert not (caller / "package-lock.json").exists()
            assert not (caller / "node_modules").exists()
            tree = snapshot(project)
            assert "package-lock.json" in tree and "node_modules/.package-lock.json" in tree
            results.append(tree)
        expected, actual = results
        delta = sorted(k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k))
        assert not delta, (spec, delta)


def registry_install_prefixes(root, registry):
    """Verify project saves separately from npm exec's private cache."""
    cases = [
        ([], {}, "^1.0.0"),
        (["--save-prefix=~"], {}, "~1.0.0"),
        (["--save-prefix=~"], {"npm_config_save_exact": "true"}, "1.0.0"),
        (["--no-save-exact"], {"npm_config_save_exact": "true"}, "1.0.0"),
        (["--save-prefix=~", "--save-exact", "false"],
         {"npm_config_save_exact": "true"}, "~1.0.0"),
        (["-E"], {"npm_config_save_prefix": "~"}, "1.0.0"),
    ]
    for action in ("install", "update"):
        for index, (options, settings, expected) in enumerate(cases):
            case = root / action / str(index)
            compare_project_save(case, registry, action, options, settings, expected)
        print(f"Matched six {action} save-prefix manifests and both lockfiles", flush=True)


def compare_project_save(root, registry, action, options, settings, expected):
    files = ("package.json", "package-lock.json", "node_modules/.package-lock.json")
    snapshots = []
    for label, command in (("npm", oracle), ("mod", [binary])):
        home = root / label
        cwd = home / "project"
        cwd.mkdir(parents=True)
        manifest = {"name": "prefix-check", "version": "1.0.0"}
        args = ["install", "exec-tool@1"]
        if action == "update":
            manifest["dependencies"] = {"exec-tool": "1"}
            args = ["update", "--save"]
        (cwd / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_update_notifier="false", npm_config_fetch_retries="0", **settings)
        args += ["--no-audit", "--no-fund", "--ignore-scripts",
                 "--registry", registry, "--cache", str(home / "cache"), *options]
        out = subprocess.run([*command, *args], cwd=cwd, env=env, timeout=30,
                             capture_output=True, text=True)
        assert out.returncode == 0 and not out.stderr, out
        snapshot = {name: (cwd / name).read_bytes() for name in files}
        spec = json.loads(snapshot["package.json"])["dependencies"]["exec-tool"]
        assert spec == expected, (action, label, options, settings, spec)
        snapshots.append(snapshot)
    for name in files:
        assert snapshots[0][name] == snapshots[1][name], (
            action, options, settings, name, snapshots[0][name], snapshots[1][name])


def registry_exec_prefixes(root, registry):
    """Compare save controls for a fresh npm exec cache, not the host project."""
    custom = {"npm_config_save_prefix": "~"}
    cases = [
        (["--save-prefix", "~"], {}),
        (["--save-prefix="], {}),
        (["--save-exact"], custom),
        (["--save-exact", "false"], custom),
        (["-E"], {}),
        ([], custom),
        (["--no-save-exact"], {"npm_config_save_exact": "true"}),
        (["--save-prefix=~"], {"npm_config_save_exact": "true"}),
        (["--save-prefix=~", "--no-save-exact"], {"npm_config_save_exact": "true"}),
    ]
    differences = []
    ranges = {}
    for index, (options, settings) in enumerate(cases):
        outputs = []
        for label, command in (("npm", oracle), ("mod", [binary])):
            home = root / str(index) / label
            cwd = home / "project"
            cwd.mkdir(parents=True)
            (cwd / "package.json").write_text("{}")
            env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                       npm_config_audit="false", npm_config_update_notifier="false",
                       npm_config_fund="false", npm_config_fetch_retries="0", **settings)
            cache = home / "cache"
            args = ["exec", "--yes", "--registry", registry, "--cache", str(cache),
                    *options, "--", "exec-tool@1.0.0", "--save-exact"]
            proc = subprocess.run(command + args, cwd=cwd, env=env,
                                  timeout=30, capture_output=True, text=True)
            files = {file.relative_to(cache).as_posix(): file.read_bytes()
                     for pattern in ("_npx/*/package.json", "_npx/*/package-lock.json",
                                     "_npx/*/node_modules/.package-lock.json")
                     for file in cache.glob(pattern)}
            assert (cwd / "package.json").read_text() == "{}"
            assert not (cwd / "node_modules").exists() and not (cwd / "package-lock.json").exists()
            if label == "npm":
                assert proc.returncode == 0 and json.loads(proc.stdout) == ["--save-exact"], proc
                assert len(files) == 3, files
            outputs.append((proc.returncode, proc.stdout,
                            proc.stderr.replace("npm notice run ", "mod notice run "), files))
            if index == 0 and proc.returncode == 0:
                # A changed save setting should not rewrite an installed exact version.
                before = len(Registry.requests)
                args = ["exec", "--yes", "--offline", "--registry", registry, "--cache", str(cache),
                        "--save-exact", "--", "exec-tool@1.0.0", "--save-prefix"]
                replay = subprocess.run(command + args, cwd=cwd, env=env,
                                        timeout=30, capture_output=True, text=True)
                assert replay.returncode == 0 and json.loads(replay.stdout) == ["--save-prefix"], replay
                assert not Registry.requests[before:], Registry.requests[before:]
                changed = [name for name, data in files.items() if (cache / name).read_bytes() != data]
                if changed:
                    differences.append((label, "save prefix changed on cache hit", changed))
                ranges[label] = []
                for extra in (["--save-prefix=~"], ["--offline", "--save-exact"]):
                    args = ["exec", "--yes", "--registry", registry, "--cache", str(cache),
                            *extra, "--", "exec-alias@1", "range"]
                    proc = subprocess.run(command + args, cwd=cwd, env=env,
                                          timeout=30, capture_output=True, text=True)
                    assert proc.returncode == 0 and json.loads(proc.stdout) == ["range"], proc
                    path, = (cache / "_npx").glob("*/node_modules/exec-alias/package.json")
                    deps = json.loads((path.parents[2] / "package.json").read_text())["dependencies"]
                    ranges[label].append((proc.stderr.replace("npm notice run ", "mod notice run "), deps))
        reference, native = outputs
        if reference != native:
            keys = sorted(set(reference[3]) | set(native[3]))
            diff = [key for key in keys if reference[3].get(key) != native[3].get(key)]
            values = [next((json.loads(blob)["dependencies"] for path, blob in output[3].items()
                            if path.endswith("/package.json")), None) for output in outputs]
            differences.append((options, settings, reference[:3], native[:3], diff, values))
    if ranges.get("npm") != ranges.get("mod"):
        differences.append(("repeated range", ranges))
    assert not differences, differences


def directory_exec(root, oracle, binary):
    """Compare live directory caching with the same absolute source for both clients."""
    project = root / "project"
    source = root / "local tool"
    project.mkdir(parents=True)
    source.mkdir()
    (project / "package.json").write_text('{"name":"app","version":"1.0.0"}')
    (source / "package.json").write_text(json.dumps({
        "name": "@scope/tool", "version": "1.0.0", "bin": {"say": "one.js"}
    }))
    entry = source / "one.js"
    entry.write_text("#!/usr/bin/env node\nconsole.log(JSON.stringify(process.argv.slice(2)))\n")
    entry.chmod(0o755)
    cases = [
        (["--", "file:../local tool", "one two"], ["one two"]),
        (["--package=../local tool", "--", "say", "--json"], ["--json"]),
        (["--package", str(source), "--call", "say hello"], ["hello"]),
    ]
    results = {}
    for label, command in (("npm", oracle), ("mod", [binary])):
        home = root / label
        home.mkdir()
        cache = home / "cache"
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_audit="false", npm_config_update_notifier="false",
                   npm_config_offline="true", npm_config_registry="http://127.0.0.1:9/")
        results[label] = {}
        for index, (args, expected) in enumerate(cases):
            proc = subprocess.run(command + ["exec", "--yes", "--cache", str(cache), *args],
                                  cwd=project, env=env, timeout=20, capture_output=True, text=True)
            assert proc.returncode == 0 and json.loads(proc.stdout) == expected, proc
            results[label][index] = (proc.stdout, proc.stderr.replace("npm notice run ", "mod notice run "))
            assert not (project / "node_modules").exists() and not (project / "package-lock.json").exists()
            assert not (source / "node_modules").exists()
        dirs = list((cache / "_npx").iterdir())
        assert len(dirs) == 1, dirs
        install, = dirs
        results[label]["hash"] = install.name
        for rel in ("package.json", "package-lock.json", "node_modules/.package-lock.json",
                    "node_modules/@scope/tool", "node_modules/.bin/say"):
            file = install / rel
            if file.is_symlink():
                results[label][rel] = ("link", os.readlink(file))
            elif file.is_file():
                results[label][rel] = file.read_bytes()
    expected, actual = results["npm"], results["mod"]
    differences = [(key, expected.get(key), actual.get(key))
                   for key in expected.keys() | actual.keys() if expected.get(key) != actual.get(key)]
    assert not differences, differences


def unknown_cli_options(root, oracle, binary):
    """Compare unknown flag routing without contacting a public registry."""
    root.mkdir()
    cases = [
        ["pkg", "get", "name"], ["rum", "missing"], ["x", "--call", "node --version"],
        ["ci", "--dry-run"], ["add", "--dry-run"], ["home", "--browser=false"],
        ["fund"], ["prefix"], ["root"], ["search", "demo"], ["view", "demo"],
        ["cache", "ls", "demo"], ["init", "-y"], ["create", "-y"],
        ["help-search"], ["explore", "demo"], ["diff"], ["help", "absent-topic"],
        ["outdated"], ["pack", "--dry-run"], ["prune", "--dry-run"], ["ddp", "--dry-run"],
        ["find-dupes"], ["audit"], ["ping"], ["sbom", "--sbom-format=spdx"], ["patch"],
        ["author"], ["team"], ["org"], ["access"], ["dist-tag"], ["rb"],
        ["up", "--dry-run"], ["rm", "demo", "--dry-run"], ["it", "--dry-run"],
        ["cit", "--dry-run"], ["repo", "--browser=false"], ["issues", "--browser=false"],
    ]
    failures = []
    flag = "--unknown-cli-demo=private-value"
    commands = [["--silent", "--json", *([flag, *case] if i % 2 else [*case, flag])]
                for i, case in enumerate(cases)]
    commands += [["--silent", "--json", "--unknown-cli-demo", *case] for case in cases]
    commands += [["homepage", "--browser=false"], ["home", "--browser=false"]]
    for i, args in enumerate(commands):
        outputs = []
        for label, command in (("npm", oracle), ("mod", [binary])):
            home = root / label / str(i)
            home.mkdir(parents=True)
            (home / "package.json").write_text(json.dumps({
                "name": "demo", "version": "1.0.0", "homepage": "https://example.test/"
            }))
            env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                       npm_config_offline="true", npm_config_registry="http://127.0.0.1:9/",
                       npm_config_update_notifier="false", npm_config_cache=str(home / "cache"),
                       npm_config_browser="false", npm_config_ignore_scripts="true",
                       npm_config_audit="false", npm_config_fund="false")
            original = (home / "package.json").read_bytes()
            result = subprocess.run(command + args, cwd=home, env=env, timeout=15,
                                    text=True, capture_output=True)
            if "init" in args or "create" in args:
                assert result.returncode == 1 and (home / "package.json").read_bytes() == original
            try:
                out = json.loads(result.stdout)
            except json.JSONDecodeError:
                out = result.stdout
                if label == "npm" and args[0] == "homepage":
                    out = out.replace("supported npm commands", "supported mod commands")
                    out = out.replace("\n  npm help\n", "\n  mod help\n")
            outputs.append((result.returncode, out, result.stderr))
        if outputs[0] != outputs[1]:
            failures.append((args, *outputs))
    assert not failures, failures


def config_switches(root):
    """Check the parser fixture with npm's bundled types, shorthands and nopt."""
    fixture = Path(__file__).resolve().parents[1] / "crates/cli/tests/fixtures/config-switches.json"
    expected = json.loads(fixture.read_text())
    script = """
        const req = require('node:module').createRequire(process.argv[1])
        const {definitions, shorthands} = req('@npmcli/config/lib/definitions')
        const nopt = req('nopt')
        const deprecated = Object.fromEntries(Object.entries(definitions)
          .filter(([, d]) => d.deprecated)
          .map(([k, d]) => [k, d.deprecated]))
        const types = Object.fromEntries(Object.entries(definitions).map(([k, d]) => [k, d.type]))
        const booleans = Object.keys(types).filter(k => [].concat(types[k]).includes(Boolean)).sort()
        const assert = require('node:assert/strict')
        const path = require('node:path')
        const paths = Object.keys(types).filter(k => [].concat(types[k]).includes(path)).sort()
        for (const key of paths) {
          const parsed = nopt(types, shorthands, ['--' + key, './missing/../demo', 'get'], 0)
          assert.equal(parsed[key], path.resolve('demo'), key)
          assert.deepEqual(parsed.argv.remain, ['get'])
        }
        const arrays = Object.keys(types).filter(k => [].concat(types[k]).includes(Array)).sort()
        for (const key of arrays) {
          const parsed = nopt(types, shorthands, ['--' + key + '=dev', '--' + key, 'optional', 'get'], 0)
          assert.deepEqual(parsed[key], ['dev', 'optional'], key)
          assert.deepEqual(parsed.argv.remain, ['get'])
        }
        const choices = {}
        for (const [key, type] of Object.entries(types)) {
          if (!Array.isArray(type) || key === 'local-address' ||
              !type.every(x => x === null || typeof x === 'string')) continue
          choices[key] = type.map(String)
          for (const text of choices[key]) {
            const parsed = nopt(types, shorthands, ['--' + key, text, 'get'], 0)
            assert.equal(String(parsed[key]), text, key)
            assert.deepEqual(parsed.argv.remain, ['get'])
          }
        }
        const nullableStrings = Object.keys(types).filter(k => Array.isArray(types[k]) &&
          types[k].length === 2 && types[k].includes(null) && types[k].includes(String)).sort()
        for (const key of nullableStrings) {
          for (const [text, expected] of [['demo', 'demo'], ['null', null], ['false', null]]) {
            const parsed = nopt(types, shorthands, ['--' + key, text, 'get'], 0)
            assert.equal(parsed[key], expected, key)
            assert.deepEqual(parsed.argv.remain, ['get'])
          }
        }
        const numbers = Object.keys(types).filter(k => [].concat(types[k]).includes(Number)).sort()
        for (const key of numbers) {
          for (const [text, expected] of [['0x11', 17], ['1e2', 100], ['-2', -2]]) {
            const parsed = nopt(types, shorthands, ['--' + key, text, 'get'], 0)
            assert.equal(parsed[key], expected, key)
            assert.deepEqual(parsed.argv.remain, ['get'])
          }
        }
        const strings = Object.keys(types).filter(k => types[k] === String).sort()
        for (const key of strings) {
          const parsed = nopt(types, shorthands, ['--' + key, '--version'], 0)
          assert.equal(parsed[key], '', key)
          assert.equal(parsed.version, true, key)
        }
        const special = JSON.parse(process.argv[2])
        const inventory = [...arrays, ...booleans, ...Object.keys(choices), ...nullableStrings,
          ...numbers, ...paths, ...strings, ...Object.keys(special)]
        assert.deepEqual(inventory.sort(), Object.keys(types).sort())
        for (const [key, [raw, expected]] of Object.entries(special)) {
          const parsed = nopt(types, shorthands, ['--' + key, raw, 'get'], 0)
          const value = parsed[key]
          assert.equal(value instanceof Date ? value.toISOString() : String(value), expected, key)
          assert.deepEqual(parsed.argv.remain, ['get'])
        }
        let combinations = 0
        for (const key of booleans) {
          for (const prefix of ['', 'no-', 'No-', 'no-no-', 'NO-no-NO-']) {
            const flag = '--' + prefix + key
            const positive = prefix === '' || prefix === 'no-no-'
            for (const [args, value] of [
              [[flag], positive], [[flag, 'true'], positive], [[flag, 'false'], !positive],
              [[flag + '=true'], positive], [[flag + '=false'], !positive],
            ]) {
              const parsed = nopt(types, shorthands, args, 0)
              assert.equal(parsed[key], value, key + ': ' + JSON.stringify(args))
              assert.deepEqual(parsed.argv.remain, [])
              combinations++
            }
          }
        }
        const prefixes = new Set()
        for (const key of [...Object.keys(types), ...Object.keys(shorthands)]) {
          for (let i = 1; i <= key.length; i++) prefixes.add(key.slice(0, i))
        }
        const abbreviations = {}
        nopt.abbrevHandler = (short, long) => {
          assert(long.startsWith(short))
          ;(abbreviations[long] ??= []).push(short.length)
        }
        for (const prefix of [...prefixes].sort()) {
          nopt(types, shorthands, ['--' + prefix], 0)
        }
        console.log(JSON.stringify({arrays, booleans, choices, nullableStrings, numbers, paths, strings, shorthands, special,
                                    abbreviations, deprecated, count: prefixes.size, combinations}))
    """
    actual = json.loads(subprocess.check_output(
        ["node", "-e", script, oracle[1], json.dumps(expected["special"])], text=True, timeout=20))
    expected["abbreviations"] = json.loads(fixture.with_name("config-abbreviations.json").read_text())
    descriptions = fixture.parents[2] / "src/commands/config/deprecated.json"
    raw_messages = json.loads(descriptions.read_text())
    assert actual.pop("deprecated") == raw_messages
    messages = {k: v.strip().replace("\n      ", "\n", 1) for k, v in raw_messages.items()}
    count = actual.pop("count")
    combinations = actual.pop("combinations")
    assert actual == expected, (actual, expected)
    total = sum(len(keys) for group, keys in actual.items()
                if group not in ("abbreviations", "shorthands"))
    print(f"Matched {total} option definitions and {count} prefixes against npm's nopt", flush=True)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_update_notifier="false", npm_config_registry="http://127.0.0.1:1/")
    pairs = 0

    def compare(*args, expected=None):
        nonlocal pairs
        outputs = []
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, *args], cwd=root, env=env, timeout=15,
                                  text=True, capture_output=True)
            assert proc.returncode == 0, proc
            outputs.append((proc.stdout, proc.stderr))
        assert outputs[0] == outputs[1], (args, outputs)
        if expected is not None:
            assert outputs[0] == (expected + "\n", ""), (args, expected, outputs)
        pairs += 1
        return outputs[0][0]

    for command in (["config", "get"], ["get"]):
        compare(*command, "--", "-g", "-l", "--workspace", "tag",
                expected="-g=undefined\n-l=undefined\n--workspace=undefined\ntag=latest")

    # The second option is the offending key, regardless of definition
    # order. Explicitly false options still select an exclusive sibling.
    for group in ({"expect-results": "false", "expect-result-count": "2"},
                  {"provenance": "false", "provenance-file": "sample.intoto"},
                  {f"save-{k}": "false" for k in ("dev", "peer", "optional", "prod")}):
        for first in group:
            for second in group:
                if first == second:
                    continue
                args = ["config", "get", "tag", f"--{first}={group[first]}", f"--{second}={group[second]}"]
                reason = f"--{second} cannot be provided when using --{first}"
                expected_stderr = f"Exit prior to config file resolving\ncause\n{reason}\n"
                for command in (oracle, [binary]):
                    proc = subprocess.run([*command, *args], cwd=root, env=env, timeout=15,
                                          capture_output=True, text=True)
                    assert (proc.returncode, proc.stdout, proc.stderr) == (1, "", expected_stderr), proc
                pairs += 1

    # Config.set checks deprecated keys before the empty-value deletion path.
    # Config.save must never persist a previous assignment on failure.
    rc = root / "isolated-config"
    original = b"tag=original\n"
    rc.write_bytes(original)
    invalid = [([key + "="], f"The `{key}` option is deprecated, and cannot be set in this way{message.rstrip()}")
               for key, message in raw_messages.items()]
    invalid.extend(([key, "sample"], f"`{key}` is not a valid npm option")
                   for key in ("nonexistentconfigoption", "bad-option"))
    for changes, summary in invalid:
        args = ["--userconfig", str(rc), "--silent", "--json", "config", "set",
                "tag=changed", *changes]
        expected_error = {"summary": summary, "detail": ""}
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, *args], cwd=root, env=env, timeout=15,
                                  capture_output=True, text=True)
            assert proc.returncode == 1 and not proc.stderr, proc
            assert json.loads(proc.stdout) == {"error": expected_error}, proc
            assert rc.read_bytes() == original, (changes, command)
        pairs += 1
    rc.unlink()

    # npm logs the key once and prefixes every line, including blank lines.
    samples = {
        "also": "dev", "cache-max": "17", "cache-min": "17", "dev": "true",
        "global-style": "true", "init.author.email": "dev@example.test",
        "init.author.name": "Example", "init.author.url": "https://example.test/",
        "init.license": "MIT", "init.module": "./template.js", "init.version": "1.2.3",
        "legacy-bundling": "true", "only": "prod", "optional": "true", "production": "true",
    }
    assert set(samples) == set(messages) - {"cert", "key"}
    for key, value in samples.items():
        args = ["config", "get", key, "--" + key, value]
        lines = (key + " " + messages[key]).splitlines()
        outputs = []
        for label, command in (("npm", oracle), ("mod", [binary])):
            proc = subprocess.run([*command, *args], cwd=root, env=env, timeout=15,
                                  text=True, capture_output=True)
            expected_stderr = "".join(label + " warn config" + (" " + line if line else "") + "\n"
                                      for line in lines)
            assert proc.returncode == 0 and proc.stderr == expected_stderr, (proc, expected_stderr)
            outputs.append(proc.stdout)
        assert outputs[0] == outputs[1], (key, outputs)
        pairs += 1
    for level in ("silent", "error"):
        compare("config", "get", "production", "--production", "--loglevel", level, expected="true")
    for key in ("engine-strict", "strict-peer-deps", "legacy-peer-deps", "install-links",
                "save-peer", "ignore-patch-failures", "provenance", "include-attestations"):
        for value in ("true", "false"):
            compare("config", "get", key, "--no-" + key, value)
    for options, key in ((["-m", "run"], "message"), (["-c", "test"], "call"),
                         (["--include-attestations", "false"], "include-attestations"),
                         (["--no-strict-ssl", "false"], "strict-ssl"),
                         (["--tag-version-prefix", "run"], "tag-version-prefix"),
                         (["--preid", "test"], "preid"),
                         (["--no-browser", "run"], "browser"), (["-l", "false"], "long"),
                         (["--No-engine-strict", "true"], "engine-strict"),
                         (["--expect-results", "null"], "expect-results"),
                         (["-n", "null"], "yes"),
                         (["-n", "false"], "yes"), (["--readonly"], "read-only"),
                         (["--color", "always"], "color"), (["--yes", "false"], "yes")):
        compare(*options, "c", "get", key)
    for key, target in (("B", "save-bundle"), ("D", "save-dev"), ("E", "save-exact"),
                        ("O", "save-optional"), ("P", "save-prod"), ("S", "save"),
                        ("p", "parseable"), ("l", "long"), ("a", "all"), ("y", "yes")):
        for dash in ("-", "--"):
            compare(dash + key, "c", "get", target, expected="true")
    for key, (raw, value) in actual["special"].items():
        if key in ("before", "init.version", "init.author.url"):
            continue  # Host-local Date output and deprecated init aliases have separate diagnostics.
        compare("config", "get", key, "--" + key, raw, expected=value)
    for key in ("omit", "include", "noproxy", "package", "packages", "scopes", "orgs",
                "diff", "min-release-age-exclude"):
        compare("config", "get", key, "--" + key + "=dev", "--" + key, "optional",
                expected="dev,optional")
    for key, operand in (("depth", []), ("depth", ["false"]), ("depth", ["3"]),
                         ("fetch-retries", []), ("fetch-retries", ["false"]),
                         ("message", []), ("cpu", []), ("cpu", ["x64"]),
                         ("access", []), ("access", ["public"])):
        compare("config", "get", key, "--no-" + key, *operand)
    for key, value in (("access", "public"), ("auth-type", "legacy"),
                       ("audit-level", "high"), ("install-strategy", "nested"),
                       ("allow-file", "none"), ("allow-directory", "root"),
                       ("allow-remote", "none"), ("allow-git", "root"),
                       ("loglevel", "warn"), ("location", "user"),
                       ("sbom-format", "spdx"), ("sbom-type", "application"),
                       ("orgs-permission", "read-only"),
                       ("packages-and-scopes-permission", "read-write-stage-only")):
        compare("--" + key, value, "c", "get", key, expected=value)
    for key, value in (("cpu", "x64"), ("libc", "glibc"), ("name", "demo"), ("os", "linux"),
                       ("script-shell", "sh"), ("to", "demo"), ("node-options", "--no-warnings")):
        for text, result in [(value, value), ("false", "null")]:
            compare("config", "get", key, "--" + key, text, expected=result)
    for key in actual["numbers"]:
        if key in ("cache-max", "cache-min"):
            continue  # Deprecated keys also emit a separate configuration warning.
        compare("--" + key, "17", "c", "get", key, expected="17")
    for key in ("message", "call", "tag-version-prefix", "heading", "preid"):
        for value in (["run"], []):
            compare("config", "get", key, "--" + key, *value)
    for key, flag in (("strict-ssl", "--strict-ssl"), ("engine-strict", "--no-engine-strict"),
                      ("save-dev", "-D")):
        for operand in ("0", "unused-key"):
            output = compare("config", "get", key, flag + "=" + operand)
            assert operand + "=undefined" in output, (flag, operand, output)
    for key, literal in (("cpu", "--version"), ("name", "--versions"), ("libc", "--help"),
                         ("os", "--json"), ("node-options", "--version"),
                         ("package", "--version"), ("diff", "--usage")):
        compare("config", "get", key, "--" + key, literal, expected=literal)
    for key, flag, value, expected_value in (
        ("browser", "--browser", "firefox", "true"),
        ("browser", "--no-browser", "run", "true"),
        ("browser", "--no-browser", "--which=2", "true"),
        ("browser", "--browser", "0", "false"),
        ("browser", "--no-browser", "null", "null"),
        ("color", "--no-color", "always", "always"),
        ("expect-results", "--expect-results", "null", "null"),
        ("yes", "--no-yes", "null", "null"),
        ("engine-strict", "--No-engine-strict", "true", "false"),
        ("install-links", "--NO-no-NO-install-links", "false", "true"),
    ):
        compare("config", "get", key, flag, value, expected=expected_value)
    print(f"Matched {len(actual['shorthands'])} shorthands and "
          f"{combinations} nopt boolean combinations, plus {pairs} config command pairs", flush=True)


def command_aliases(root):
    """Verify executable routing against npm's own command and prefix resolver."""
    cmd_list = Path(oracle[1]).parents[1] / "lib/utils/cmd-list.js"
    script = """
        const {commands, aliases, deref} = require(process.argv[1])
        const names = new Set()
        for (const key of [...commands, ...Object.keys(aliases)]) {
          for (let i = 1; i <= key.length; ++i) {
            const prefix = key.slice(0, i)
            names.add(prefix)
            names.add(prefix.replace(/-([a-z])/g, (_, letter) => letter.toUpperCase()))
          }
        }
        const cases = [...names].map(name => [name, deref(name) ?? null])
        console.log(JSON.stringify({commands, aliases, cases}))
    """
    data = json.loads(subprocess.check_output(["node", "-e", script, str(cmd_list)],
                                              text=True, timeout=15))
    (root / "package.json").write_text('{"name":"command-aliases","private":true}')
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               npm_config_registry="http://127.0.0.1:1/", npm_config_cache=str(root / ".cache"))

    def usage(name):
        proc = subprocess.run([binary, name, "--usage"], cwd=root, env=env,
                              capture_output=True, text=True, timeout=10)
        return proc.returncode, proc.stdout, proc.stderr

    canonical = {name: usage(name) for name in data["commands"]}
    for name, (code, out, err) in canonical.items():
        assert code == 0 and "mod " + name in out, (name, code, out, err)
    differences = []
    ambiguous = 0
    for name, expected in data["cases"]:
        if name in canonical:
            assert expected == name, (name, expected)
            continue
        actual = usage(name)
        if expected is None:
            ambiguous += 1
            if actual[0] != 1 or not actual[1].startswith(f'Unknown command: "{name}"'):
                differences.append((name, None, actual))
        elif actual != canonical[expected]:
            differences.append((name, expected, actual, canonical[expected]))
    assert not differences, differences
    print(f"Matched npm routing for {len(data['cases'])} spellings "
          f"({len(canonical)} commands, {len(data['aliases'])} aliases, "
          f"{ambiguous} ambiguous)", flush=True)


def init_config_paths(root):
    """Compare layered init defaults, stdout and exact manifest bytes without a registry."""
    root.mkdir()
    home = root.parent / "init-home"
    home.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    (root / "start").write_text("init-version=1.2.3\ninit-license=ISC\ninit-type=module\n")
    (root / "stop").write_text("init-license=MIT\ninit-version=2.0.0\n")
    for name in ("tests", "test", "examples", "lib", "man", "doc"):
        (root / name).mkdir()
    (root / "docs").touch()
    (root / "main.js").touch()
    (root / "main.d.ts").touch()
    (root / "binding.gyp").write_text("{}")
    (root / ".git").mkdir()
    (root / ".git/config").write_text('[remote "origin"]\n\turl = git@github.com:npm/cli.git\n')
    manifest = root / "package.json"
    existing = json.dumps({
        "directories": {"custom": "src"}, "main": "",
        "name": "@scope/app", "_from": "stale", "overrides": {}, "gypfile": False,
        "scripts": {"test": "./node_modules/.bin/tester --mode ci", "invalid": 42},
        "bin": "./bin/cli.js", "funding": "https://example.org/sponsor",
        "repository": {"url": "https://github.com/npm/cli.git", "directory": "workspaces/cli"},
        "bugs": "https://example.org/tickets", "homepage": "https://example.org/docs",
        "keywords": "alpha,beta, gamma,  delta",
        "author": "  A. Writer (https://example.org) <writer@example.org>",
        "contributors": ["Coder <coder@example.org>"],
        "maintainers": [{"name": "Maintainer", "web": "https://example.org"}],
    }).encode()
    for rc, args, version, source in (
        ("", ["init", "--loglevel", "error"], "2.0.0", None),
        ("init-version=3.0.0\n", ["create", "--silent"], "3.0.0", None),
        ("init-version=3.0.0\n", ["innit", "--init-version=4.0.0", "-q"], "4.0.0", existing),
    ):
        (root / ".npmrc").write_text(rc)
        results = []
        for command in (oracle, [binary]):
            manifest.unlink(missing_ok=True)
            if source:
                manifest.write_bytes(source)
            argv = [*command, "--userconfig", "stop", *args, "-y", "--globalconfig=start"]
            out = subprocess.run(argv, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                 capture_output=True, timeout=20)
            assert out.returncode == 0 and manifest.exists(), (args, out)
            data = manifest.read_bytes()
            package = json.loads(data)
            assert package["version"] == version, (argv, package)
            assert package["main"] == "main.js", (args, package)
            assert package["types"] == "./main.d.ts", (argv, package)
            assert package["gypfile"] is (source is None), (argv, package)
            expected_install = "node-gyp rebuild" if source is None else None
            assert package["scripts"].get("install") == expected_install, (argv, package)
            assert not (root / "build").exists(), (argv, package)
            assert list(package["directories"].values()) == ["docs", "examples", "lib", "man", "tests"]
            assert package["license"] == "MIT" and package["type"] == "module", (argv, package)
            assert not (root / "node_modules").exists() and not (root / "package-lock.json").exists()
            results.append((data, out.stdout, out.stderr))
        assert results[0] == results[1], (args, results)
    print("Matched layered init defaults, previews and package.json bytes")


def init_nested_config(root):
    """A child inherits the outer project only until it has a manifest of its own."""
    child = root / "child"
    child.mkdir(parents=True)
    home = root / "home"
    home.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    parent = root / "package.json"
    parent.write_bytes(b'{"name":"root"}')
    (root / ".npmrc").write_text("init-version=3.4.5\n")
    (child / ".npmrc").write_text("init-version=5.4.3\n")
    (child / "start").write_text("init-license=MIT\n")
    (child / "stop").write_text("init-type=module\n")
    manifest = child / "package.json"
    for source, version in ((None, "3.4.5"), (b"{}", "5.4.3")):
        results = []
        for command in (oracle, [binary]):
            manifest.unlink(missing_ok=True)
            if source:
                manifest.write_bytes(source)
            argv = [*command, "--userconfig", "start", "init", "-y", "--globalconfig=stop"]
            out = subprocess.run(argv, cwd=child, env=env, stdin=subprocess.DEVNULL,
                                 capture_output=True, timeout=20)
            assert out.returncode == 0 and manifest.is_file(), (argv, out)
            data = manifest.read_bytes()
            package = json.loads(data)
            assert package["version"] == version, (argv, package)
            assert package["license"] == "MIT" and package["type"] == "module", (argv, package)
            assert parent.read_bytes() == b'{"name":"root"}'
            results.append((data, out.stdout, out.stderr))
        assert results[0] == results[1], (source, results)
    print("Matched init nested project discovery and relative user and global paths")


def init_force(root):
    """Force accepts template defaults without a prompt and warns only when effective."""
    root.mkdir()
    home = root / "home"
    home.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    manifest = root / "package.json"
    for rc, args, warn in (("", ["-f"], True), ("", ["--force", "--silent"], False),
                           ("force=true\n", ["--no-force", "-y"], False)):
        (root / ".npmrc").write_text(rc)
        results = []
        for name, command in (("npm", oracle), ("mod", [binary])):
            manifest.unlink(missing_ok=True)
            out = subprocess.run([*command, "init", *args], cwd=root, env=env,
                                 stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
            assert out.returncode == 0 and manifest.exists(), (args, out)
            expected = f"{name} warn using --force Recommended protections disabled.\n" if warn else ""
            assert out.stderr == expected.encode(), (args, out)
            assert out.stdout.startswith(b"Wrote to "), (args, out)
            results.append((manifest.read_bytes(), out.stdout))
        assert results[0] == results[1], (args, results)
    print("Matched init force prompts, manifests and protection warnings")


def init_forwarded_options(root):
    """Unknown flags after -- belong to the installed initializer."""
    package = root / "node_modules/create-fixture"
    package.mkdir(parents=True)
    manifest = root / "package.json"
    original = b'{"name":"host","version":"1.0.0","dependencies":{"create-fixture":"1.0.0"}}'
    manifest.write_bytes(original)
    (package / "package.json").write_text(
        '{"name":"create-fixture","version":"1.0.0","bin":{"create-fixture":"main.cjs"}}')
    script = package / "main.cjs"
    script.write_text("#!/usr/bin/env node\nconsole.log(JSON.stringify(process.argv.slice(2)))\n")
    script.chmod(0o755)
    shim = root / "node_modules/.bin/create-fixture"
    shim.parent.mkdir()
    shim.symlink_to("../create-fixture/main.cjs")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               npm_config_registry="http://127.0.0.1:9/")
    tail = ["--unknown-cli-demo", "space here", "--json", "--version"]
    for flags in (["--silent"], []):
        results = []
        for command in (oracle, [binary]):
            argv = [*command, "create", *flags, "fixture@1", "--", *tail]
            out = subprocess.run(argv, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                 capture_output=True, timeout=20)
            assert out.returncode == 0 and json.loads(out.stdout) == tail, (argv, out)
            assert manifest.read_bytes() == original
            assert bool(out.stderr) == (not flags), (argv, out)
            results.append((out.stdout, out.stderr.replace(b"npm notice run ", b"mod notice run ")))
        assert results[0] == results[1], (flags, results)
    print("Matched installed initializer arguments after --")


def init_workspace_options(base):
    """Check the actual reify triggered by init -w, including hidden lock bytes."""
    for index, (flags, public, linked, binary_link) in enumerate((
        (["--no-package-lock", "--bin-links=false"], False, True, False),
        (["--package-lock-only", "true"], True, False, False),
        (["--lockfile-version", "2"], True, True, True),
    )):
        results = []
        for label, command in (("npm", oracle), ("mod", [binary])):
            root = base / str(index) / label
            member = root / "member"
            member.mkdir(parents=True)
            (root / "package.json").write_text('{"name":"root"}')
            (member / "package.json").write_text(
                '{"name":"member","version":"1.0.0","bin":{"demo":"cli.js"}}')
            (member / "cli.js").write_text("#!/usr/bin/env node\n")
            env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                       npm_config_offline="true", npm_config_update_notifier="false")
            argv = [*command, "init", "-y", "-w", "member", "--ignore-scripts",
                    "--no-audit", "--fund", "false", *flags]
            out = subprocess.run(argv, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                 capture_output=True, timeout=20)
            assert out.returncode == 0, (flags, out)
            modules = root / "node_modules"
            assert (root / "package-lock.json").is_file() == public, (flags, out)
            assert (modules / "member").exists() == linked, (flags, out)
            if linked:
                assert (modules / "member").resolve() == member.resolve(), (flags, out)
            assert (modules / ".bin/demo").exists() == binary_link, (flags, out)
            paths = ("package.json", "member/package.json", "package-lock.json",
                     "node_modules/.package-lock.json")
            results.append({p: (root / p).read_bytes() for p in paths if (root / p).is_file()})
        assert results[0] == results[1], (flags, results)
    print("Matched init workspace manifests, binary links and public and hidden lock bytes")


def init_workspace_root(base):
    """User config may include the root template, but CLI negation takes precedence."""
    for include in (True, False):
        root = base / str(include)
        root.mkdir(parents=True)
        (root / "start").write_text(
            "include-workspace-root=true\ninit-version=2.3.4\nworkspaces-update=false\n")
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false")
        results = []
        for command in (oracle, [binary]):
            manifest = root / "package.json"
            manifest.write_text('{"name":"root"}')
            child = root / "child"
            if child.exists():
                shutil.rmtree(child)
            argv = [*command, "--userconfig=start", "init", "-y", "-w", "child"]
            if not include:
                argv.append("--no-include-workspace-root")
            out = subprocess.run(argv, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                 capture_output=True, timeout=20)
            assert out.returncode == 0, (argv, out)
            assert json.loads(manifest.read_bytes()).get("version") == ("2.3.4" if include else None)
            assert not (root / "node_modules").exists() and not (root / "package-lock.json").exists()
            results.append((manifest.read_bytes(), (child / "package.json").read_bytes(),
                            out.stdout, out.stderr))
        assert results[0] == results[1], (include, results)
    print("Matched init root and member templates under layered workspace configuration")


def init_workspace_switches(root):
    """Without -w paths npm init validates the root but never walks existing members."""
    child = root / "child"
    child.mkdir(parents=True)
    home = root / "home"
    home.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    project = b'{"name":"root","workspaces":["child"]}'
    original = b'{"name":"child"}'
    manifest = root / "package.json"
    for flags, writes in ((["--workspaces"], False), (["--ws", "--iwr"], True),
                          (["--workspaces", "false"], True)):
        results = []
        for command in (oracle, [binary]):
            manifest.write_bytes(project)
            (child / "package.json").write_bytes(original)
            argv = [*command, "init", "-y", *flags]
            out = subprocess.run(argv, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                 capture_output=True, timeout=20)
            assert out.returncode == 0, (argv, out)
            assert (manifest.read_bytes() != project) == writes, (argv, out)
            assert (child / "package.json").read_bytes() == original
            assert not (root / "node_modules").exists() and not (root / "package-lock.json").exists()
            results.append((manifest.read_bytes(), out.stdout, out.stderr))
        assert results[0] == results[1], (flags, results)
    print("Matched init workspace switch handling without explicit member paths")


def lifecycle_init_and_lock_defaults(root):
    """npm/cli 7acc3775 config/set-envs.js: absent, inherited and explicitly reset options."""
    root.mkdir()
    (root / "package.json").write_text(json.dumps({"name": "demo", "scripts": {"show": "node env.js"}}))
    (root / "env.js").write_text("""
        const env = process.env
        console.log(JSON.stringify([env.npm_config_init_private, env.npm_config_lockfile_version,
          process.argv.slice(2)]))
    """)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    project = "init-private=true\nlockfile-version=3\n"
    forwarded = ["--init-private", "--lockfile-version=2"]
    for config, opts, private, version in (
        ("", [], None, None),
        ("", ["--init-private", "--lockfile-version=2"], "true", "2"),
        (project, [], "true", "3"),
        (project, ["--no-init-private", "--lockfile-version=null"], "", ""),
        (project, ["--init-private=false", "--lockfile-version", "1"], "", "1"),
    ):
        (root / ".npmrc").write_text(config)
        wanted = json.dumps([private, version, forwarded], separators=(",", ":")).encode() + b"\n"
        for command in (oracle, [binary]):
            result = subprocess.run([*command, "run", "show", "--silent", *opts, "--", *forwarded],
                                    cwd=root, env=env, timeout=20, capture_output=True)
            assert (result.returncode, result.stdout, result.stderr) == (0, wanted, b""), result
            assert (root / ".npmrc").read_text() == config
            assert not (root / "package-lock.json").exists()


def lifecycle_default_resets(root):
    """Reset project defaults in each hook without exporting if-present."""
    home = root / "home"
    home.mkdir(parents=True)
    (root / ".npmrc").write_text("ignore-scripts=true\nsave-exact=true\nfund=false\n")
    events = ("pretest", "test", "posttest", "premissing", "postmissing")
    (root / "package.json").write_text(json.dumps({
        "name": "project", "scripts": dict.fromkeys(events, "node hook.cjs"),
    }))
    (root / "hook.cjs").write_text("""
        const e = process.env
        console.log(JSON.stringify([e.npm_lifecycle_event, e.npm_config_ignore_scripts,
          e.npm_config_save_exact, e.npm_config_fund, e.npm_config_if_present]))
    """)
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    for command in (oracle, [binary]):
        for event in ("test", "missing"):
            out = subprocess.run([*command, "run", event, "--if-present", "--silent",
                                  "--no-ignore-scripts", "--no-save-exact", "--fund"],
                                 cwd=root, env=env, timeout=20, capture_output=True)
            assert out.returncode == 0 and not out.stderr, out
            expected = events[:3] if event == "test" else ()
            assert out.stdout == b"".join(
                f'["{name}","","","true",null]\n'.encode() for name in expected
            ), out


def lifecycle_config_paths(root):
    """Resolve CLI config operands from cwd, independently of the target package."""
    app = root / "app"
    app.mkdir(parents=True)
    home = root / "home"
    home.mkdir()
    events = ["pretest", "test", "posttest"]
    source = json.dumps({"name": "project", "scripts": {key: "node hook.cjs" for key in events}})
    (app / "package.json").write_text(source)
    (app / "hook.cjs").write_text("""
        const e = process.env
        const record = [e.npm_lifecycle_event, e.npm_config_userconfig, e.npm_config_globalconfig,
                        e.npm_config_cache, process.argv.slice(2)]
        require('node:fs').appendFileSync('hooks', JSON.stringify(record) + '\\n')
    """)
    (root / "start").write_text("ignore-scripts=true\nif-present=true\n")
    (root / "stop").write_text("ignore-scripts=false\nif-present=false\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    marker = app / "hooks"
    tail = ["--cache", "literal", "--userconfig=literal", "--ignore-scripts"]
    for rc, args, expected, status in (
        ("", ["test"], ["test"], 0),
        ("", ["run", "test", "--no-ignore-scripts"], events, 0),
        ("ignore-scripts=false\n", ["t"], events, 0),
        ("ignore-scripts=false\n", ["tst", "--ignore-scripts"], ["test"], 0),
        ("", ["run", "missing"], [], 0),
        ("", ["run", "missing", "--if-present=false"], [], 1),
        ("if-present=false\n", ["run", "missing"], [], 1),
        ("if-present=false\n", ["run", "missing", "--if-present"], [], 0),
    ):
        (app / ".npmrc").write_text(rc)
        results = []
        for command in (oracle, [binary]):
            marker.unlink(missing_ok=True)
            argv = [*command, "--userconfig", "start", "--prefix", "app", *args,
                    "--globalconfig=stop", "--cache", "cache", "--silent", "--", *tail]
            out = subprocess.run(argv, cwd=root, env=env, capture_output=True, timeout=20)
            assert out.returncode == status, (args, out)
            data = marker.read_bytes() if marker.exists() else b""
            rows = [json.loads(line) for line in data.splitlines()]
            assert [row[0] for row in rows] == expected, (args, rows)
            paths = [str(root / name) for name in ("start", "stop", "cache")]
            assert all(row[1:4] == paths for row in rows), (command, args, rows)
            assert all(row[-1] == (tail if row[0] == "test" else []) for row in rows), rows
            assert (app / "package.json").read_text() == source and not (app / "package-lock.json").exists()
            results.append((out.stdout, out.stderr, data))
        assert results[0] == results[1], (args, results)
    print("Matched eight layered run config and lifecycle file checks", flush=True)


def lifecycle_omit_options(root):
    """Compare build artifacts from hooks, including repeated dependency selectors."""
    root.mkdir()
    events = ("prebuild", "build", "postbuild")
    manifest = root / "package.json"
    source = json.dumps({"name": "modes", "scripts": {key: "node build.cjs" for key in events}})
    manifest.write_text(source)
    marker = root / "build.jsonl"
    (root / "build.cjs").write_text("""
        const e = process.env
        const record = [e.npm_lifecycle_event, e.NODE_ENV, e.npm_config_omit,
                        e.npm_config_include, e.npm_config_install_strategy, process.argv.slice(2)]
        require('node:fs').appendFileSync('build.jsonl', JSON.stringify(record) + '\\n')
    """)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               NODE_ENV="development", npm_config_offline="true", npm_config_update_notifier="false")
    for rc, args, mode in (
        ("", ["--omit", "dev", "run", "build", "--omit=peer"], "production"),
        ("", ["run", "build", "--omit=optional", "--omit=dev"], "production"),
        ("", ["rum", "build", "--include=dev", "--omit=dev"], "development"),
        ("", ["run-script", "--omit=dev", "build", "--include", "dev"], "development"),
        ("", ["run", "build", "--omit=optional", "--include=prod"], "development"),
        ("omit[]=dev\n", ["run", "build"], "production"),
        ("omit[]=dev\n", ["run", "build", "--omit=prod"], "production"),
        ("install-strategy=nested\n", ["run", "build", "--install-strategy=shallow", "--install-strategy=bad"], "development"),
        ("omit[]=dev\n", ["run", "build", "--include=dev"], "production"),
        ("omit[]=dev\n", ["run", "build", "--omit=peer"], "production"),
        ("include[]=dev\n", ["run", "build", "--omit=dev"], "development"),
        ("include[]=dev\n", ["run", "build", "--include=optional", "--omit=dev"], "production"),
    ):
        (root / ".npmrc").write_text(rc)
        results = []
        for command in (oracle, [binary]):
            marker.unlink(missing_ok=True)
            out = subprocess.run([*command, *args, "--silent", "--", "--omit=dev"], cwd=root,
                                 env=env, timeout=20, capture_output=True)
            assert out.returncode == 0 and marker.exists(), (args, out)
            rows = [json.loads(line) for line in marker.read_bytes().splitlines()]
            assert [row[0] for row in rows] == list(events), (args, rows)
            assert all(row[1] == mode for row in rows), (command, args, rows)
            assert all(row[-1] == (["--omit=dev"] if row[0] == "build" else []) for row in rows), rows
            assert manifest.read_text() == source and not (root / "package-lock.json").exists()
            results.append((out.stdout, out.stderr, marker.read_bytes()))
        assert results[0] == results[1], (args, results)
    print("Matched npm build artifacts under twelve run dependency selectors", flush=True)

    (root / ".npmrc").unlink()
    for flags in (["--omit=prod"], ["--include", "unknown"], ["--omit=dev", "--omit=unknown"],
                  ["--only=prod", "--only=bad"], ["--also=bad", "--also=dev"],
                  ["--install-strategy=bad", "--install-strategy=linked"],
                  ["--include"], ["--omit=invalid", "--silent"]):
        results = []
        for command in (oracle, [binary]):
            marker.unlink(missing_ok=True)
            out = subprocess.run([*command, "run", "build", "--loglevel=warn", *flags], cwd=root,
                                 env=env, timeout=20, capture_output=True, text=True)
            assert out.returncode == 0 and marker.exists(), (flags, out)
            err = out.stderr.replace("npm warn", "mod warn") if command == oracle else out.stderr
            results.append((out.stdout, err, marker.read_bytes()))
        assert results[0] == results[1], (flags, results)
    print("Matched invalid run dependency selectors and preserved valid hook values", flush=True)

    for args, mode in (
        (["--production", "run", "build"], "production"),
        (["--production", "false", "run", "build", "--omit=dev"], "development"),
        (["run", "build", "--only=prod"], "production"),
        (["--only", "production", "run", "build", "--also=development"], "development"),
        (["run", "build", "--omit=dev", "--dev"], "development"),
        (["run", "build", "--no-optional", "--production=false"], "development"),
        (["run", "build", "--production", "--no-production"], "development"),
    ):
        results = []
        for command in (oracle, [binary]):
            marker.unlink(missing_ok=True)
            out = subprocess.run([*command, *args, "--loglevel=warn"], cwd=root,
                                 env=env, timeout=20, capture_output=True, text=True)
            assert out.returncode == 0 and marker.exists(), (args, out)
            rows = [json.loads(line) for line in marker.read_bytes().splitlines()]
            assert [row[1] for row in rows] == [mode] * 3, (command, args, rows)
            err = out.stderr.replace("npm warn", "mod warn") if command == oracle else out.stderr
            results.append((out.stdout, err, marker.read_bytes()))
        assert results[0] == results[1], (args, results)
    print("Matched seven legacy npm production selectors, warnings and build artifacts", flush=True)


def lifecycle_implicit_restart(root):
    """Check implicit stop/start and detect accidental native fallback to npm."""
    bins = root / "node_modules" / ".bin"
    bins.mkdir(parents=True)
    home = root / "home"
    home.mkdir()
    (root / "package.json").write_text(json.dumps({"scripts": {"stop": "echo stopped"}}))
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false",
               PINNED_NPM=oracle[1])
    calls = root / "calls"
    if os.name == "nt":
        shim = bins / "npm.cmd"
        shim.write_text('@echo off\necho %1>>calls\nif not defined PINNED_NPM exit /b 83\nnode "%PINNED_NPM%" %*\n')
    else:
        shim = bins / "npm"
        shim.write_text('#!/bin/sh\necho "$1" >> calls\n[ -n "$PINNED_NPM" ] || exit 83\nexec node "$PINNED_NPM" "$@"\n')
        shim.chmod(0o755)
    for setting, flag, code in (("", "--if-present", 1), ("if-present=true", "--no-if-present", 0)):
        (root / ".npmrc").write_text(setting)
        results = []
        for command in (oracle, [binary]):
            calls.unlink(missing_ok=True)
            case_env = env if command is oracle else dict(env, PINNED_NPM="")
            out = subprocess.run([*command, "restart", "--silent", flag], cwd=root, env=case_env,
                                 timeout=20, capture_output=True)
            assert out.returncode == code, out
            assert out.stdout.splitlines() == [b"stopped"] and not out.stderr, out
            if command is oracle:
                assert calls.read_text().splitlines() == ["stop", "start"]
            else:
                assert not calls.exists(), "native restart invoked the npm executable"
            results.append((out.returncode, out.stdout, out.stderr))
        assert results[0] == results[1], (flag, results)
    (root / ".npmrc").write_text("")
    (root / "package.json").write_text(json.dumps({"scripts": {"start": "node level.cjs"}}))
    (root / "level.cjs").write_text("""
        const result = [process.env.npm_config_loglevel, ...process.argv.slice(2)]
        require('fs').writeFileSync('level.json', JSON.stringify(result))
    """)
    probe = root / "level.json"
    for flag, level in (("-d", "info"), ("--verbose", "verbose"), ("--ddd", "silly")):
        for command in (oracle, [binary]):
            calls.unlink(missing_ok=True)
            probe.unlink(missing_ok=True)
            case_env = env if command is oracle else dict(env, PINNED_NPM="")
            out = subprocess.run([*command, "restart", "--silent", "--", flag, "--", flag],
                                 cwd=root, env=case_env, timeout=20, capture_output=True)
            assert out.returncode == 0, out
            assert json.loads(probe.read_bytes()) == [level, flag], (flag, out)
            if command is oracle:
                assert calls.read_text().splitlines() == ["stop", "start"]
            else:
                assert not calls.exists(), "native restart invoked the npm executable"
    (root / "update.cjs").write_text("""
        const fs = require('fs')
        const pkg = JSON.parse(fs.readFileSync('package.json'))
        const event = process.env.npm_lifecycle_event
        console.log(event + ':' + process.env.npm_command)
        if (event === 'prerestart') pkg.scripts.stop = 'node update.cjs'
        if (event === 'stop') pkg.scripts.start = 'node update.cjs'
        pkg.scripts.postrestart = 'exit 9'
        fs.writeFileSync('package.json', JSON.stringify(pkg))
    """)
    for command in (oracle, [binary]):
        calls.unlink(missing_ok=True)
        (root / "package.json").write_text(json.dumps({"scripts": {
            "prerestart": "node update.cjs", "stop": "exit 7", "start": "exit 8",
            "postrestart": "node update.cjs",
        }}))
        case_env = env if command is oracle else dict(env, PINNED_NPM="")
        out = subprocess.run([*command, "restart", "--silent"], cwd=root, env=case_env,
                             timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stderr, out
        assert out.stdout == b"prerestart:restart\nstop:stop\nstart:start\npostrestart:restart\n", out
        if command is oracle:
            assert calls.read_text().splitlines() == ["stop", "start"]
        else:
            assert not calls.exists(), "native restart invoked the npm executable"
    (root / "cwd.cjs").write_text("""
        const cwd = require('path').relative(process.cwd(), process.env.INIT_CWD)
        console.log(process.env.npm_lifecycle_event + ':' + cwd)
    """)
    events = ("prerestart", "stop", "start", "postrestart")
    (root / "package.json").write_text(json.dumps({"scripts": dict.fromkeys(events, "node cwd.cjs")}))
    for command in (oracle, [binary]):
        calls.unlink(missing_ok=True)
        case_env = env if command is oracle else dict(env, PINNED_NPM="")
        out = subprocess.run([*command, "--prefix", root.name, "restart", "--silent"],
                             cwd=root.parent, env=case_env, timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stderr, out
        assert out.stdout == b"prerestart:..\nstop:\nstart:\npostrestart:..\n", out
        if command is oracle:
            assert calls.read_text().splitlines() == ["stop", "start"]
        else:
            assert not calls.exists(), "native restart invoked the npm executable"
    (root / "policy.cjs").write_text("require('fs').writeFileSync('.npmrc', 'if-present=true\\n')\n")
    scripts = {event: f"echo {event}" for event in (
        "prerestart", "prestop", "stop", "poststop", "prestart", "start", "poststart", "postrestart"
    )}
    for initial, hooks, expected in (
        ("ignore-scripts=true\n", scripts, b"prerestart\nstop\nstart\npostrestart\n"),
        ("", {"stop": "node policy.cjs", "postrestart": "echo done"}, b"done\n"),
    ):
        for command in (oracle, [binary]):
            calls.unlink(missing_ok=True)
            (root / ".npmrc").write_text(initial)
            (root / "package.json").write_text(json.dumps({"scripts": hooks}))
            case_env = env if command is oracle else dict(env, PINNED_NPM="")
            out = subprocess.run([*command, "restart", "--silent", "--no-ignore-scripts"],
                                 cwd=root, env=case_env, timeout=20, capture_output=True)
            assert out.returncode == 0 and not out.stderr and out.stdout == expected, out
            if command is oracle:
                assert calls.read_text().splitlines() == ["stop", "start"]
            else:
                assert not calls.exists(), "native restart invoked the npm executable"
    (root / ".npmrc").write_text("")
    (root / "package.json").write_text(json.dumps({
        "name": "demo", "version": "1.2.3",
        "scripts": {"stop": "echo shared", "start": "echo shared"},
    }))
    for command, label in ((oracle, "npm"), ([binary], "mod")):
        calls.unlink(missing_ok=True)
        case_env = env if command is oracle else dict(env, PINNED_NPM="")
        out = subprocess.run([*command, "restart", "--no-color"], cwd=root, env=case_env,
                             timeout=20, capture_output=True)
        expected = (f"{label} notice run demo@1.2.3 restart\n"
                    f"{label} notice run {label} stop --if-present && {label} start\n"
                    f"{label} notice run demo@1.2.3 stop\n{label} notice run echo shared\n"
                    f"{label} notice run demo@1.2.3 start\n{label} notice run echo shared\n")
        assert out.returncode == 0 and out.stderr == expected.encode(), out
        assert out.stdout == b"shared\nshared\n", out
        if command is oracle:
            assert calls.read_text().splitlines() == ["stop", "start"]
        else:
            assert not calls.exists(), "native restart invoked the npm executable"
    print("Matched implicit restart config, manifests, notices, cwd and native stop/start")


def lifecycle_engine_scope(root):
    """Only a local invocation checks development engines before the main event."""
    root.mkdir()
    (root / "package.json").write_text(json.dumps({
        "name": "project", "version": "1.0.0",
        "devEngines": {"packageManager": {"name": "npm", "version": "<1.0.0"}},
        "scripts": {"test": "node hook.cjs"},
    }))
    (root / "hook.cjs").write_text("require('fs').writeFileSync('marker', 'ran')")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    marker = root / "marker"
    for args, runs in ((["test"], False), (["-g", "t"], True),
                       (["tst", "--location=global"], True),
                       (["--global", "test", "--local"], False),
                       (["-L", "global", "run", "test", "-L=project"], False)):
        results = []
        for cmd in (oracle, [binary]):
            marker.unlink(missing_ok=True)
            out = subprocess.run([*cmd, "--silent", *args], cwd=root, env=env,
                                 timeout=20, capture_output=True)
            assert out.returncode == (0 if runs else 1), out
            assert (marker.read_bytes() if marker.exists() else None) == (b"ran" if runs else None), out
            results.append((out.returncode, out.stdout, out.stderr))
        assert results[0] == results[1], (args, results)
    for options in (["--json", "--silent"], ["--loglevel=warn"], ["--loglevel=warn", "--force"]):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "run", "--logs-max=0", *options], cwd=root, env=env,
                                 timeout=20, capture_output=True)
            assert out.returncode == (0 if "--force" in options else 1), out
            lines = out.stderr.splitlines(keepends=True)
            if command is oracle and options == ["--loglevel=warn"]:
                assert lines[-1] == b"npm error Log files were not written due to the config logs-max=0\n"
            if command is oracle:
                lines = [b"mod " + line[4:] if line.startswith((b"npm error ", b"npm warn "))
                         else line for line in lines]
            results.append((out.stdout, b"".join(lines)))
        assert results[0] == results[1], (options, results)
    (root / "package.json").write_text(json.dumps({"devEngines": {
        "packageManager": {"name": "npm", "version": "<1"},
        "runtime": {"name": "other", "onFail": "warn"},
    }}))
    results = []
    for command in (oracle, [binary]):
        out = subprocess.run([*command, "run", "--force", "--loglevel=warn"], cwd=root,
                             env=env, timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stdout, out
        assert out.stderr.count(b"The developer of this package") == 1, out
        assert out.stderr.index(b"devEngines.runtime") < out.stderr.index(b"devEngines.packageManager")
        lines = out.stderr.splitlines(keepends=True)
        if command is oracle:
            lines = [b"mod " + line[4:] if line.startswith(b"npm warn ") else line for line in lines]
        results.append(b"".join(lines))
    assert results[0] == results[1], results
    print("Matched lifecycle devEngines enforcement, JSON errors and forced warnings")


def lifecycle_alias_options(root):
    """Compare the environment and argv of all three lifecycle stages."""
    root.mkdir()
    events = ["pretest", "test", "posttest"]
    manifest = json.dumps({"name": "project", "version": "1.0.0",
                           "scripts": {event: "node hooks.cjs" for event in events}})
    (root / "package.json").write_text(manifest)
    (root / "hooks.cjs").write_text("""
        const e = process.env
        const keys = ['dry_run', 'package_lock_only', 'save', 'save_exact', 'save_dev',
                      'save_prod', 'save_optional', 'save_bundle', 'long', 'prefer_dedupe', 'yes',
                      'tag', 'save_prefix', 'global', 'location', 'local_prefix',
                      'all', 'format_package_lock', 'omit_lockfile_registry_resolved',
                      'unicode', 'progress', 'install_strategy', 'audit_level', 'maxsockets',
                      'fetch_retries', 'fetch_retry_factor', 'fetch_retry_maxtimeout',
                      'fetch_retry_mintimeout', 'fetch_timeout', 'registry']
        console.log(JSON.stringify([e.npm_lifecycle_event, e.npm_command,
          keys.map(key => e['npm_config_' + key]), process.argv.slice(2)]))
    """)
    child = ["--global", "--save", "true", "--ignore-scripts", "a b", "", "--tag", "child", "--save-prefix="]
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               npm_config_registry="http://127.0.0.1:1/")
    for leading in (["--dry-run", "true", "t", "-E", "--no-save", "--package-lock-only"],
                    ["tst", "--dry-run=false", "-D", "--save-exact", "true"],
                    ["--no-save", "rum", "test", "-S", "-P", "--prefer-dedupe"],
                    ["runScript", "test", "-O", "-B", "--ignore-scripts=true"],
                    ["urn", "test", "-l", "--no-save-exact"],
                    ["--registry", "https://registry.example.invalid/", "t", "--audit=false"],
                    ["tst", "--registry=http://127.0.0.1:43210/"],
                    ["--maxsockets", "4", "t", "--fetch-retries=0", "--fetch-timeout", "12000"],
                    ["--fetch-retries", "1", "run", "test", "--fetch-retry-factor", "3",
                     "--fetch-retry-mintimeout=100", "--fetch-retry-maxtimeout", "333"],
                    ["--audit-level", "info", "t", "--install-strategy=nested", "--audit-level=high"],
                    ["--install-strategy", "shallow", "run", "test", "--audit-level", "none"],
                    ["--progress", "true", "t", "--no-unicode", "-a"],
                    ["--no-format-package-lock", "true", "run", "test", "--all=false",
                     "--omit-lockfile-registry-resolved", "true"],
                    ["-a", "false", "tst", "--unicode", "--progress=false"],
                    ["-L", "global", "t"], ["t", "--location", "project"],
                    ["--location=global", "run", "test", "-L=user"],
                    ["-g", "t"], ["--global", "true", "tst", "--local"],
                    ["--local", "run", "test", "--global"], ["test", "--no-global"],
                    ["run", "test", "-g", "false"], ["--global=false", "t"],
                    ["--tag", "start", "tst", "--save-prefix=~"],
                    ["--save-prefix", "~", "run", "test", "--tag=next", "--tag", "stop"],
                    ["runScript", "test", "--save-prefix=", "--tag=beta"],
                    ["-y", "false", "t"], ["--no", "false", "tst"],
                    ["test", "--yes", "true"], ["-n", "true", "test"]):
        results = []
        for command in (oracle, [binary]):
            args = [*command, *leading, "--silent", "--", *child]
            out = subprocess.run(args, cwd=root, env=env, timeout=20,
                                 capture_output=True, text=True)
            assert out.returncode == 0, out
            rows = [json.loads(line) for line in out.stdout.splitlines()]
            assert [row[0] for row in rows] == (["test"] if "--ignore-scripts=true" in leading else events), out
            assert all(row[-1] == (child if row[0] == "test" else []) for row in rows), out
            assert (root / "package.json").read_text() == manifest
            assert not (root / "package-lock.json").exists()
            results.append((rows, out.stderr))
        assert results[0] == results[1], (leading, results)
    print("Matched npm lifecycle alias environments and argument forwarding", flush=True)


def lifecycle_unknown_options(root):
    """Check the same option on both sides of the lifecycle argument separator."""
    root.mkdir()
    events = ("test", "start", "stop", "restart")
    (root / "package.json").write_text(json.dumps({
        "name": "fixture", "scripts": {event: "node hook.cjs" for event in events},
    }))
    (root / "hook.cjs").write_text("""
        const data = [process.env.npm_lifecycle_event, ...process.argv.slice(2)]
        require('node:fs').writeFileSync('marker', JSON.stringify(data))
    """)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    flag = "--unknown-cli-demo=opaque"
    marker = root / "marker"
    for alias in (*events, "t", "tst"):
        event = "test" if alias in ("t", "tst") else alias
        for args in ([flag, alias], [alias, flag], [alias, "--", flag]):
            results = []
            for command in (oracle, [binary]):
                marker.unlink(missing_ok=True)
                argv = [*command, "--silent", "--json", *args]
                out = subprocess.run(argv, cwd=root, env=env, timeout=20, capture_output=True)
                if "--" in args:
                    assert out.returncode == 0 and json.loads(marker.read_bytes()) == [event, flag], out
                else:
                    assert out.returncode == 1 and not marker.exists(), out
                    assert b"opaque" not in out.stdout + out.stderr, out
                results.append((out.returncode, out.stdout, out.stderr))
            assert results[0] == results[1], (args, results)
    print("Matched lifecycle command unknown flags, exit status and forwarded operands")


def lifecycle_workspace_filters(root):
    """npm includes the configured root before deciding if a filter matched."""
    child = root / "child"
    child.mkdir(parents=True)
    home = root / "home"
    home.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    (root / "package.json").write_text(json.dumps({
        "name": "project", "workspaces": ["child"], "scripts": {"build": "root-build"}
    }))
    (child / "package.json").write_text(json.dumps({
        "name": "child", "scripts": {"build": "member-build"}
    }))
    (root / ".npmrc").write_text("include-workspace-root=true\n")
    for flags, names in ((["-w", "missing"], ["project"]),
                         (["-g", "-w", "child"], []),
                         (["-L", "global", "--local", "-w", "child"], []),
                         (["-L=global", "--location=project", "-w", "child"], ["project", "child"]),
                         (["-w", "missing", "-w", "child"], ["project", "child"]),
                         (["-w", "missing", "--no-include-workspace-root"], []),
                         (["--workspace=missing", "-w", "other", "--iwr=false"], []),
                         (["--no-include-workspace-root", "-w"], []),
                         (["--no-include-workspace-root", "-w", "--if-present"], []),
                         (["--no-include-workspace-root", "--workspace="], [])):
        results = []
        for command in (oracle, [binary]):
            argv = [*command, "rum", "--silent" if not names else "--loglevel=error", "--json", *flags]
            out = subprocess.run(argv, cwd=root, env=env, timeout=20, capture_output=True)
            assert out.returncode == (0 if names else 1), (argv, out)
            data = json.loads(out.stdout)
            assert list(data) == (names or ["error"]), (argv, data)
            results.append((out.stdout, out.stderr))
        assert results[0] == results[1], (flags, results)

    # An explicit prefix is a workspace boundary even when the prefix
    # itself is a member of the invoking project.
    sibling = root / "sibling"
    sibling.mkdir()
    manifest = json.loads((root / "package.json").read_text())
    manifest["workspaces"].append("sibling")
    (root / "package.json").write_text(json.dumps(manifest))
    for folder in (child, sibling):
        (folder / "package.json").write_text(json.dumps({
            "name": folder.name, "scripts": {"check": "node probe.cjs"}
        }))
        (folder / "probe.cjs").write_text("console.log(require('./package.json').name)")
    for subcommand in (["run", "check"], ["exec", "--call", "node probe.cjs"], ["pkg", "get", "name"]):
        for flags, status in ((["--workspaces"], 1), (["-w", "sibling"], 1),
                              (["--workspaces", "--include-workspace-root"], 0)):
            results = []
            for command in (oracle, [binary]):
                argv = [*command, "--prefix", "child", "--silent", "--json", *subcommand, *flags]
                out = subprocess.run(argv, cwd=root, env=env, timeout=30, capture_output=True)
                assert out.returncode == status and not out.stderr, (argv, out)
                results.append(out.stdout)
            assert results[0] == results[1], (subcommand, flags, results)

    (root / ".npmrc").unlink()
    for subcommand in (["run", "check"], ["exec", "--call", "node probe.cjs"], ["pkg", "get", "name"]):
        for selector, status in ((".", 0), ("../sibling", 0), ("./sibling", 1)):
            results = []
            for command in (oracle, [binary]):
                argv = [*command, "--prefix", "..", "--silent", "--json", *subcommand, "-w", selector]
                out = subprocess.run(argv, cwd=child, env=env, timeout=30, capture_output=True)
                assert out.returncode == status and not out.stderr, (argv, out)
                results.append(out.stdout)
            assert results[0] == results[1], (subcommand, selector, results)

    # Null is a reset, distinct from both true and false. Preserve the
    # inherited process variable even as the CLI changes target selection.
    for folder in (root, child):
        manifest = folder / "package.json"
        data = json.loads(manifest.read_text())
        data["scripts"]["check"] = "node probe.cjs"
        manifest.write_text(json.dumps(data))
        (folder / "probe.cjs").write_text(
            "console.log(JSON.stringify([process.env.npm_package_name,process.env.npm_config_workspaces]))"
        )
    for inherited in ("true", "false"):
        for cwd, args, target in (
            (root, ["run", "check", "--workspaces=null"], "project"),
            (root, ["--workspaces", "null", "run", "check", "-w", "child"], "child"),
            (child, ["run", "check", "--no-workspaces=null"], "child"),
            (root, ["run", "check", "--workspaces=false", "--workspaces=null"], "project"),
        ):
            results = []
            for command in (oracle, [binary]):
                out = subprocess.run([*command, "--silent", *args], cwd=cwd, timeout=30,
                                     env=dict(env, npm_config_workspaces=inherited), capture_output=True)
                assert out.returncode == 0 and not out.stderr, (args, out)
                assert json.loads(out.stdout) == [target, inherited], (args, out)
                results.append(out.stdout)
            assert results[0] == results[1], (args, results)
    (child / ".npmrc").write_text("color=false\n")
    for action in (["run", "check"], ["exec", "--call", "node probe.cjs"]):
        for flags in (["-w", "sibling"], ["--prefix", "..", "-w", "child"]):
            results = []
            for command in (oracle, [binary]):
                argv = [*command, *action, "--loglevel=warn", *flags]
                out = subprocess.run(argv, cwd=child, env=env, timeout=30, capture_output=True, check=True)
                results.append((out.stdout, out.stderr.replace(b"npm warn config ", b"mod warn config ")))
            assert results[0] == results[1], (argv, results)
    print("Matched npm run workspace root inclusion, filter diagnostics, nullable selection and npmrc warnings")


def lifecycle_package_config_order(root):
    """Numeric properties in nested config must precede string properties."""
    root.mkdir()
    config = {}
    for name in ("0", "01", "4294967294", "4294967295"):
        config[name + "_mode"] = "flat"
        config[name] = {"mode": "nested"}
    config["other"] = {"1_0": False, "1": ["nested"]}
    (root / "package.json").write_text(json.dumps({
        "name": "app", "scripts": {"test": "node hook.cjs"}, "config": config,
    }))
    (root / "hook.cjs").write_text("""
        const keys = ['0_mode', '01_mode', '4294967294_mode', '4294967295_mode', 'other_1_0']
        console.log(JSON.stringify(keys.map(k => process.env['npm_package_config_' + k])))
    """)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), npm_config_offline="true",
               npm_config_update_notifier="false")
    for command in (oracle, [binary]):
        out = subprocess.run([*command, "test", "--silent"], cwd=root, env=env,
                             timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stderr, out
        assert out.stdout == b'["flat","nested","flat","nested",""]\n', out


def lifecycle_node_path(root):
    """NODE should match the executable Node actually resolved from PATH."""
    if os.name != "posix":
        return
    blocked = root / "blocked"
    linked = root / "linked"
    blocked.mkdir(parents=True)
    linked.mkdir()
    node = Path(shutil.which("node")).resolve()
    (blocked / "node").write_bytes(b"")
    (linked / "node").symlink_to(node)
    (root / "package.json").write_text(json.dumps({"name": "app", "scripts": {"test": "node hook.cjs"}}))
    (root / "hook.cjs").write_text("""
        const e = process.env
        console.log(JSON.stringify([e.NODE === process.execPath, e.npm_node_execpath === process.execPath,
          e.PATH.endsWith(e.ORIGINAL_PATH)]))
    """)
    search = os.pathsep.join([str(blocked), str(linked), os.environ["PATH"]])
    env = dict(PATH=search, ORIGINAL_PATH=search, HOME=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for command in (oracle, [binary]):
        out = subprocess.run([*command, "test", "--silent"], cwd=root, env=env,
                             timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stderr, out
        assert out.stdout == b"[true,true,true]\n", out


def lifecycle_editor_defaults(root):
    """Exercise set-envs.js defaults without starting any editor process."""
    if os.name != "posix":
        return
    root.mkdir()
    (root / "package.json").write_text(json.dumps({"name": "app", "scripts": {"test": "node hook.cjs"}}))
    (root / "hook.cjs").write_text("console.log(process.env.EDITOR)\n")
    for extra, expected in (({}, "vi"), ({"VISUAL": "mate"}, "mate"),
                            ({"VISUAL": "mate", "EDITOR": "vim"}, "vim")):
        env = dict(PATH=os.environ["PATH"], HOME=str(root), npm_config_offline="true",
                   npm_config_update_notifier="false", **extra)
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "test", "--silent"], cwd=root, env=env,
                                 timeout=20, capture_output=True)
            assert out.returncode == 0 and not out.stderr, out
            assert out.stdout == (expected + "\n").encode(), out


def lifecycle_logging_switches(root):
    root.mkdir()
    (root / "package.json").write_text(json.dumps({"name": "app", "scripts": {"test": "node hook.cjs"}}))
    (root / "hook.cjs").write_text("""
        const e = process.env
        console.log(JSON.stringify([e.npm_config_update_notifier, e.npm_config_rebuild_bundle,
          e.npm_config_workspaces_update, e.npm_config_logs_max, process.argv.slice(2)]))
    """)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), npm_config_offline="true")
    for flags in (["--no-update-notifier", "test", "--no-rebuild-bundle", "--workspaces-update=false", "--logs-max", "0"],
                  ["--logs-max=0", "t", "--update-notifier=false", "--rebuild-bundle=false", "--no-workspaces-update"]):
        for command in (oracle, [binary]):
            out = subprocess.run([*command, *flags, "--silent", "--", "--logs-max=20"],
                                 cwd=root, env=env, timeout=20, capture_output=True)
            assert out.returncode == 0 and not out.stderr, out
            assert out.stdout == b'["","","","0",["--logs-max=20"]]\n', out


def config_inherited_order(root):
    """npm loadEnv visits spellings in process order and skips empty values."""
    if os.name != "posix":
        return
    root.mkdir()
    for first, last in (("npm_config_tag", "NPM_CONFIG_TAG"), ("NPM_CONFIG_TAG", "npm_config_tag")):
        for value in ("second", ""):
            env = dict(PATH=os.environ["PATH"], HOME=str(root),
                       npm_config_offline="true", npm_config_update_notifier="false")
            env[first] = "first"
            env[last] = value
            for command in (oracle, [binary]):
                out = subprocess.run([*command, "config", "get", "tag"],
                                     cwd=root, env=env, capture_output=True, timeout=20)
                assert out.returncode == 0 and not out.stderr, out
                assert out.stdout == (b"second\n" if value else b"first\n"), out


def lifecycle_path_aliases(root):
    """Inherited PATH spellings and config overrides in a real child process."""
    if os.name != "posix":
        return
    root.mkdir()
    (root / "package.json").write_text(json.dumps({
        "name": "project", "scripts": {"test": "probe-order && node probe.cjs"},
    }))
    (root / "probe.cjs").write_text("""
        const e = process.env
        const dirs = e.PATH.split(':')
        console.log(JSON.stringify([
          e.PATH === e.Path, e.PATH === e.path,
          dirs[0] === process.cwd() + '/node_modules/.bin',
          dirs.filter(x => x.startsWith('marker-')),
          e.npm_config_save_exact, e.NPM_CONFIG_SAVE_EXACT,
        ]))
    """)
    for folder, label in (("node_modules/.bin", "local"), ("other", "external")):
        tool = root / folder / "probe-order"
        tool.parent.mkdir(parents=True)
        tool.write_text(f"#!/bin/sh\necho {label}\n")
        tool.chmod(0o755)
    env = dict(PATH=os.environ["PATH"] + ":marker-a:marker-a",
               Path=f"marker-a:{root / 'other'}:marker-b:marker-b",
               path="marker-b:marker-c", HOME=str(root), npm_config_offline="true",
               npm_config_update_notifier="false", npm_config_save_exact="true",
               NPM_CONFIG_SAVE_EXACT="true")
    expected = [True, True, True, ["marker-a", "marker-a", "marker-b", "marker-b", "marker-c"], "", "true"]
    for command in (oracle, [binary]):
        out = subprocess.run([*command, "test", "--silent", "--no-save-exact"],
                             cwd=root, env=env, timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stderr, out
        assert out.stdout == b"local\n" + json.dumps(expected, separators=(",", ":")).encode() + b"\n", out


def lifecycle_script_listing(root):
    """Check npm's per-package trim boundary without executing listed scripts."""
    member = root / "member"
    member.mkdir(parents=True)
    scripts = {"  build": "first  ", "test": "  last \t"}
    (root / "package.json").write_text(json.dumps({
        "name": "project", "workspaces": ["member"], "scripts": scripts,
    }))
    (member / "package.json").write_text(json.dumps({"name": "member", "scripts": scripts}))
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for flags in (["run", "--parseable"], ["runScript", "--ws", "--iwr", "-p"],
                  ["urn", "--ws", "--json"], ["rum", "--silent", "--json"]):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, *flags], cwd=root, env=env, timeout=20, capture_output=True)
            assert out.returncode == 0, (flags, out)
            results.append((out.stdout, out.stderr))
        assert results[0] == results[1], (flags, results)
    # Restrict the title replacement to the single, known command label.
    scripts = {"test": "one\r\ntwo\nthree\x1b[22mfour", "build": "npm run other"}
    (root / "package.json").write_text(json.dumps({"name": "project", "scripts": scripts}))
    for color in ("always", "false"):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "run", "--color=" + color], cwd=root,
                                 env=env, timeout=20, capture_output=True)
            assert out.returncode == 0, out
            results.append((out.stdout, out.stderr))
        expected, stderr = results[0]
        title = (b"available via `\x1b[34mnpm run\x1b[39m`:\n" if color == "always"
                 else b"available via `npm run`:\n")
        assert expected.count(title) == 1, expected
        expected = expected.replace(title, title.replace(b"npm run", b"mod run"), 1)
        assert (expected, stderr) == results[1], (color, results)
    numeric = {"01": "a", "10": "b", "4294967295": "c", "2": "d", "0": "e", "4294967294": "f"}
    # A zero key switches npm to an array. Test the index boundary on
    # objects and parseable output, and sparse JSON with a small index.
    sparse = {"0": "first", "2": "third", "named": "ignored in arrays"}
    for entries in (scripts, numeric, sparse, {k: v for k, v in numeric.items() if k != "0"}):
        original = json.dumps({"name": "project", "scripts": entries})
        (root / "package.json").write_text(original)
        flags = ("--parseable",) if entries is numeric else ("--parseable", "--json")
        for flag in flags:
            results = []
            for command in (oracle, [binary]):
                out = subprocess.run([*command, "run", flag], cwd=root,
                                     env=env, timeout=20, capture_output=True)
                assert out.returncode == 0 and (root / "package.json").read_text() == original, out
                results.append((out.stdout, out.stderr))
            assert results[0] == results[1], (flag, results)
            if flag == "--json":
                assert json.loads(results[0][0]) == (["first", None, "third"] if entries is sparse else entries)
            elif entries is scripts:
                assert b"one\ntwo\nthree" in results[0][0]
    print("Matched root and workspace listings including whitespace, color and script key order")


def lifecycle_notice_titles(root):
    """Only a normalized package ID, not a bare name, prefixes the event."""
    root.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    events = ("pretest", "test", "posttest")
    for metadata, prefix in (({}, ""), ({"name": "demo"}, ""),
                             ({"name": "demo", "version": "1.2.3"}, "demo@1.2.3 ")):
        metadata["scripts"] = {event: f"echo {event}" for event in events}
        (root / "package.json").write_text(json.dumps(metadata))
        for command, label in ((oracle, "npm"), ([binary], "mod")):
            out = subprocess.run([*command, "test", "--no-color"], cwd=root, env=env,
                                 capture_output=True, timeout=20)
            expected = "".join(
                f"{label} notice run {prefix}{event}\n{label} notice run echo {event}\n"
                for event in events
            )
            assert out.returncode == 0 and out.stderr == expected.encode(), out
            assert out.stdout == b"pretest\ntest\nposttest\n", out


def lifecycle_exit_json(root):
    """Only direct shellout errors return the numeric JSON error envelope."""
    child = root / "child"
    child.mkdir(parents=True)
    scripts = {event: "node fail.cjs" for event in ("fail", "test", "start", "stop", "restart")}
    for directory in (root, child):
        manifest = {"name": directory.name, "version": "1.0.0", "scripts": scripts}
        if directory == root:
            manifest["workspaces"] = ["child"]
        (directory / "package.json").write_text(json.dumps(manifest))
        (directory / "fail.cjs").write_text("process.exit(7)\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for args in (["run", "fail", "--silent"], ["t", "--silent"], ["test"], ["start", "-s"],
                 ["stop", "-s"], ["restart", "-s"], ["tst", "-s", "-w", "child"],
                 ["rum", "fail", "-s", "--workspaces"]):
        results = []
        for command in (oracle, [binary]):
            argv = [*command, "--json", *args]
            out = subprocess.run(argv, cwd=root, env=env, timeout=20, capture_output=True)
            assert out.returncode == 7, (argv, out)
            if "-w" in args or "--workspaces" in args:
                assert out.stdout == b"", (argv, out)
            else:
                assert json.loads(out.stdout) == {"error": {"code": 7, "summary": "", "detail": ""}}
            results.append((out.stdout, out.stderr.replace(b"npm notice run ", b"mod notice run ")))
        assert results[0] == results[1], (args, results)
    print("Matched npm lifecycle failure exit codes, notices and JSON bytes")


def version_boundaries(root):
    """A CLI version request must not run the project command or its hooks."""
    root.mkdir()
    marker = root / "marker"
    (root / "package.json").write_text(json.dumps({
        "name": "demo", "scripts": {"mark": "node mark.cjs"},
    }))
    (root / "mark.cjs").write_text(
        "require('fs').writeFileSync('marker', JSON.stringify(process.argv.slice(2)))")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    tables = []
    for command in (oracle, [binary]):
        def run(*args):
            marker.unlink(missing_ok=True)
            proc = subprocess.run([*command, *args], cwd=root, env=env, capture_output=True,
                                  text=True, timeout=15)
            assert proc.returncode == 0 and not proc.stderr, proc
            return proc.stdout

        version = run("--version")
        assert version.strip()
        for args in (["run", "mark", "--version"], ["--v", "run", "mark"],
                     ["rum", "-v", "mark"], ["run", "--no-version", "false", "mark"],
                     ["exec", "--call", "node mark.cjs", "--version=true"],
                     ["--versions", "--version"], ["run", "--version", "true", "mark"],
                     ["run", "mark", "-sv"], ["--no-no-version", "run", "mark"],
                     ["--No-version=false", "run", "mark"],
                     ["run", "mark", "--message", "--version"],
                     ["run", "mark", "-c", "-v"], ["run", "mark", "--save-prefix", "--version"]):
            assert run(*args) == version and not marker.exists(), (command, args)
        tables.append(run("--versions", "--json"))
        for options in (["--versions", "true"], ["--no-versions", "false"],
                        ["--no-no-versions"], ["--versions=false", "--versions=true"]):
            assert run("run", "mark", "--json", *options) == tables[-1] and not marker.exists()
        for args, child in ((["mark", "-v", "--version=false"], []),
                            (["mark", "--versions", "false"], []),
                            (["mark", "--versions", "--no-versions"], []),
                            (["--version", "false", "mark"], []),
                            (["mark", "--", "--version"], ["--version"]),
                            (["mark", "---", "--version"], ["--version"]),
                            (["mark", "----", "---", "-v"], ["---", "-v"]),
                            (["mark", "--", "----", "--version"], ["----", "--version"])):
            assert run("--silent", "run", *args) == ""
            assert json.loads(marker.read_text()) == child, (command, args)
    assert tables[0] == tables[1], tables
    print("Matched npm CLI version routing, disabled switches and child forwarding", flush=True)


def config_short_listing(root):
    """Compare all short-listing lines, including resolved runtime paths."""
    home, project, bindir = root / "home", root / "project", root / "bin"
    home.mkdir(parents=True)
    project.mkdir()
    bindir.mkdir()
    node = Path(shutil.which("node")).resolve()
    (bindir / "node").symlink_to(node)
    env = dict(PATH=str(bindir), HOME=str(home), PREFIX=str(root / "prefix"), LC_ALL="C",
               npm_config_offline="true", npm_config_update_notifier="false")
    (project / "package.json").write_text('{"name":"example","publishConfig":{"tag":"beta"}}')
    listings = []
    for command, name in ((oracle, "npm"), ([binary], "mod")):
        out = subprocess.run([*command, "config", "list"], cwd=project, env=env,
                             capture_output=True, text=True, timeout=15)
        assert out.returncode == 0 and not out.stderr, out
        assert f"; node bin location = {node}\n" in out.stdout, out.stdout
        guidance = f"; Run `{name} config ls -l` to show all defaults.\n"
        assert out.stdout.count(guidance) == 1, out.stdout
        listings.append(out.stdout.replace(guidance, guidance.replace(name, "npm", 1)))
    assert listings[0] == listings[1], listings
    print("Matched npm config list footer, symlink resolution and publishConfig", flush=True)

    # PERF-016 measures only the Rust child, not the Node launcher. Both paths
    # must produce the exact same bytes before the measurements are reported.
    expected = out.stdout.encode()
    version = subprocess.check_output([node, "--version"], env=env, text=True).strip()
    forwarded = dict(env, MODPKG_LAUNCHER_NODE_VERSION=version)
    cases = [("direct probe", env), ("forwarded version", forwarded)]
    samples = {name: [] for name, _ in cases}
    for pair in range(33):
        for name, settings in (cases if pair % 2 == 0 else reversed(cases)):
            start = time.perf_counter_ns()
            result = subprocess.run([binary, "config", "list"], cwd=project, env=settings,
                                    capture_output=True, timeout=15)
            elapsed = (time.perf_counter_ns() - start) / 1e6
            assert result.returncode == 0 and not result.stderr, result
            assert result.stdout == expected, (name, result.stdout)
            if pair >= 2:
                samples[name].append(elapsed)
    for name, timings in samples.items():
        timings.sort()
        p95 = timings[math.ceil(len(timings) * .95) - 1]
        print(f"PERF-016 config list native child ({Path(binary).parent.name}, {name}): "
              f"n={len(timings)} median={timings[len(timings)//2]:.3f}ms p95={p95:.3f}ms",
              flush=True)


def config_long_listing(root):
    """Compare long output without replacing machine-specific config paths."""
    home, project, bindir = root / "home", root / "project", root / "bin"
    home.mkdir(parents=True)
    project.mkdir()
    bindir.mkdir()
    # Resolve node-gyp from the same actual installation as the npm oracle.
    # The native loader discovers this file on PATH without executing it.
    node = Path(shutil.which("node")).resolve()
    gyp = subprocess.check_output([
        str(node), "-e",
        "console.log(require('node:module').createRequire(process.argv[1]).resolve('node-gyp/bin/node-gyp.js'))",
        oracle[1],
    ], text=True).strip()
    (bindir / "node").symlink_to(node)
    (bindir / "node-gyp").symlink_to(gyp)
    env = dict(PATH=str(bindir), HOME=str(home), PREFIX=str(root / "prefix"), LC_ALL="C",
               npm_config_offline="true", npm_config_update_notifier="false")
    for package in ({}, {"publishConfig": {}}, {"publishConfig": {"tag": "beta", "access": "public"}}):
        (project / "package.json").write_text(json.dumps(package))
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "config", "list", "--long"], cwd=project,
                                 env=env, capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and not out.stderr, out
            results.append(out.stdout)
        if results[0] != results[1]:
            import difflib
            raise AssertionError("".join(difflib.unified_diff(
                results[0].splitlines(True), results[1].splitlines(True), "npm", "mod")))
    print("Matched complete long config output and publishConfig sections", flush=True)


def config_public_defaults(root):
    """Compare the complete public settings table, including derived fields."""
    home, project = root / "home", root / "project"
    home.mkdir(parents=True)
    project.mkdir()
    (project / "package.json").write_text("{}")
    # The executable locations differ. Use a shared prefix and node-gyp path
    # so every key, including the derived installation paths, is compared.
    env = dict(PATH=os.environ["PATH"], HOME=str(home), PREFIX=str(root / "prefix"),
               npm_config_node_gyp=str(root / "node-gyp.js"), LC_ALL="C",
               npm_config_offline="true", npm_config_update_notifier="false")

    def read(command, *args):
        out = subprocess.run([*command, "config", *args], cwd=project, env=env,
                             capture_output=True, text=True, timeout=15)
        assert out.returncode == 0 and not out.stderr, out
        return out.stdout

    npm_text = read(oracle, "list", "--json")
    native_text = read([binary], "list", "--json")
    npm = json.loads(npm_text)
    native = json.loads(native_text)
    assert len(npm) == 190 and npm["npm-version"] == "12.2.3"
    assert npm.keys() == native.keys(), npm.keys() ^ native.keys()
    for key in npm:
        assert type(npm[key]) is type(native[key]) and npm[key] == native[key], (
            key, npm[key], native[key])
    assert npm_text == native_text, (list(npm), list(native))
    # Explicit reads of credential slots remain protected in mod even when
    # their defaults are null. They are already checked above as JSON null.
    protected = {"cert", "key", "otp", "token-description"}
    assert all(native[key] is None for key in protected)
    keys = sorted(npm.keys() - protected)
    expected = read(oracle, "get", *keys)
    actual = read([binary], "get", *keys)
    assert len(expected.splitlines()) == len(keys)
    assert expected == actual, [(a, b) for a, b in zip(expected.splitlines(), actual.splitlines())
                                if a != b]
    print(f"Matched {len(npm)} public config fields and {len(keys)} get lines", flush=True)

    (root / "prefix/etc").mkdir(parents=True)
    (root / "prefix/etc/npmrc").write_text("init-license=MIT\nfetch-retries=3\n")
    (home / ".npmrc").write_text("tag=user\n//example.invalid/:_authToken=hidden-value\naudit-level=high\n")
    (project / ".npmrc").write_text("save-prefix=~\nfund=false\n")
    args = ["list", "--save-exact=false", "--json", "--tag=cli", "--save-exact=true"]
    expected = read(oracle, *args)
    actual = read([binary], *args)
    assert "hidden-value" not in expected and "hidden-value" not in actual
    assert json.loads(expected)["save-prefix"] == ""
    assert expected == actual, (list(json.loads(expected)), list(json.loads(actual)))
    for flag, prefix in (("--save-exact", ""), ("--no-save-exact", "~")):
        for command in (oracle, [binary]):
            assert read(command, "get", "save-prefix", flag) == prefix + "\n"
            assert json.loads(read(command, "list", "--json", flag))["save-prefix"] == prefix
    print("Matched full ordered npm config JSON for defaults and five override layers", flush=True)


def config_derived_fields(root):
    """Compare options written back to the current layer by npm flatteners."""
    home = root / "home"
    home.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    fields = ["omit", "include", "install-strategy"]
    for flags in (["--production"], ["--no-production"], ["--no-optional"],
                  ["--global-style"], ["--legacy-bundling"],
                  ["--omit=dev", "--omit=peer", "--omit=peer", "--include=dev"]):
        for args in (["get", *fields], ["list", "--json"]):
            results = []
            for command in (oracle, [binary]):
                out = subprocess.run([*command, "config", *args, "--silent", *flags],
                                     cwd=root, env=env, text=True, capture_output=True, timeout=15)
                assert out.returncode == 0 and not out.stderr, out
                if args[0] == "list":
                    doc = json.loads(out.stdout)
                    results.append({key: doc[key] for key in fields})
                else:
                    results.append(out.stdout)
            assert results[0] == results[1], (flags, args, results)
    print("Matched npm config dependency filters and derived install strategies", flush=True)


def config_array_types(root):
    """Distinguish INI scalar conversion from list conversion in parseField."""
    home = root / "home"
    home.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    (root / ".npmrc").write_text(
        'package=true\norgs[]=one\norgs[]=null\norgs="false"\ndiff=null\ndiff[]=two\n')
    for command in (oracle, [binary]):
        for args in (["list", "--json"], ["get", "package", "orgs", "diff"]):
            out = subprocess.run([*command, "config", *args], cwd=root, env=env,
                                 capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and not out.stderr, out
            if args[0] == "list":
                doc = json.loads(out.stdout)
                assert doc["package"] is True, doc["package"]
                assert doc["orgs"] == ["one", None, False], doc["orgs"]
                assert doc["diff"] == [None, "two"], doc["diff"]
            else:
                assert out.stdout == "package=true\norgs=one,,false\ndiff=,two\n", out
    (root / ".npmrc").write_text(
        "message='17'\npreid=\"17\"\ntag-version-prefix=17\norgs[]='-2.5'\norgs[]='017'\n")
    for command in (oracle, [binary]):
        out = subprocess.run([*command, "config", "list", "--json"], cwd=root, env=env,
                             capture_output=True, text=True, timeout=15)
        assert out.returncode == 0 and not out.stderr, out
        doc = json.loads(out.stdout)
        assert doc["message"] == 17 and doc["preid"] == "17", (doc["message"], doc["preid"])
        assert doc["tag-version-prefix"] == "17", doc["tag-version-prefix"]
        assert doc["orgs"] == [-2.5, "017"], doc["orgs"]
    print("Matched npm scalar and array INI literals in config list and get", flush=True)


def config_editor_args(root):
    """Check editor arguments and paths independently of each editor template."""
    home = root / "home with spaces"
    home.mkdir(parents=True)
    rc = home / ".npmrc"
    marker = root / "editor.json"
    (root / "package.json").write_text("{}")
    (root / "editor.cjs").write_text(
        "require('node:fs').writeFileSync('editor.json', JSON.stringify(process.argv.slice(2)))")
    editor = "node editor.cjs  --wait * ;"
    for via in ("flag", "environment"):
        args = ["config", "edit"]
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_offline="true", npm_config_update_notifier="false")
        if via == "flag":
            args.extend(["--editor", editor])
        else:
            env["npm_config_editor"] = editor
        for command in (oracle, [binary]):
            marker.unlink(missing_ok=True)
            rc.write_text("tag=beta\n")
            out = subprocess.run([*command, *args], cwd=root, env=env,
                                 capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and not out.stdout and not out.stderr, out
            assert json.loads(marker.read_text()) == ["--wait", "*", ";", str(rc)]
            assert "tag=beta" in rc.read_text().splitlines()
    print("Matched npm config edit arguments from CLI and environment", flush=True)


def config_write_order(root):
    """Compare npmrc bytes after each duplicate, replacement and escaped value."""
    root.mkdir()
    rc = root / "config.ini"
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_userconfig=str(rc), npm_config_offline="true",
               npm_config_update_notifier="false")
    cases = [
        ["set", "tag=one", "audit=false", "tag=two"],
        ["set", "message=a;b#c", "tag=three", "all=true"],
        ["set", "message", "a=b"],
        ["set", "message", "[subject]"],
        ["set", "message", "isn't"],
        ["set", "message", "'quoted'"],
        ["delete", "tag", "audit"],
    ]
    snapshots = []
    for command in (oracle, [binary]):
        rc.unlink(missing_ok=True)
        for index, args in enumerate(cases):
            out = subprocess.run([*command, "config", *args], cwd=root, env=env,
                                 capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and not out.stdout and not out.stderr, out
            data = rc.read_bytes()
            if command == oracle:
                snapshots.append(data)
            else:
                assert snapshots[index] == data, (args, snapshots[index], data)
    print(f"Matched npmrc bytes after {len(cases)} ordered writes and deletions", flush=True)


def config_set_choices(root):
    """Compare config set's choice validation, logs, and persisted raw setting."""
    root.mkdir()
    rc = root / "config.ini"
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_userconfig=str(rc), npm_config_offline="true",
               npm_config_update_notifier="false")
    for field, quiet in (("access=private", False), ("access=foo", False),
                         ("auth-type=foo", False), ("install-strategy=foo", False),
                         ("init-version=foo", False), ("init-version=1.2.3", False),
                         ("umask=foo", False), ("umask=022", False),
                         ("proxy=false", False), ("https-proxy=false", False),
                         ("registry=foo", False), ("init-author-url=foo", False),
                         ("omit=peer", False), ("include=prod", False),
                         ("omit=foo", False), ("include=foo", False),
                         ("omit=foo", True), ("access=foo", True)):
        args = ["config", "set", field]
        if quiet:
            args.insert(0, "--silent")
        logs = []
        for command in (oracle, [binary]):
            rc.unlink(missing_ok=True)
            out = subprocess.run([*command, *args], cwd=root, env=env,
                                 capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and out.stdout == "", out
            assert rc.read_bytes() == (field + "\n").encode(), (args, rc.read_bytes())
            logs.append(out.stderr)
        assert logs[0].replace("npm warn ", "mod warn ") == logs[1], (args, logs)
        assert bool(logs[0]) == ((field.endswith("=foo") or field == "https-proxy=false") and not quiet), (args, logs)


def config_warning_order(root):
    """npm logs deprecated keys once per layer, in first-declaration order."""
    home, project = root / "home", root / "project"
    home.mkdir(parents=True)
    project.mkdir()
    (project / "package.json").write_text("{}")
    (project / ".npmrc").write_text("init.version=1.2.0\ninit.license=MIT\n")
    (home / ".npmrc").write_text("legacy-bundling=false\nglobal-style=false\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_offline="true",
               npm_config_update_notifier="false", npm_config_production="false", npm_config_dev="true")
    args = ["config", "get", "cache-min", "--cache-min=2", "--cache-max=20", "--cache-min=3"]
    logs = []
    for command in (oracle, [binary]):
        out = subprocess.run([*command, *args], cwd=project, env=env, timeout=15,
                             capture_output=True, text=True)
        assert (out.returncode, out.stdout) == (0, "3\n"), out
        logs.append(out.stderr)
    assert logs[0].count("npm warn config ") == 8, logs
    assert logs[0].replace("npm warn config ", "mod warn config ") == logs[1], logs


def cache_clean_diagnostics(root):
    """Rejected cleanup and warning-only misses leave existing data intact."""
    cache = root / "cache"
    marker = cache / "_cacache" / "marker"
    marker.parent.mkdir(parents=True)
    marker.write_bytes(b"retained")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_cache=str(cache), npm_config_offline="true",
               npm_config_update_notifier="false", npm_config_force="false")
    for flags in ([], ["--json"], ["--silent", "--json"],
                  ["missing"], ["missing", "--silent"], ["missing", "--loglevel=error"]):
        outputs = []
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, "cache", "clean", *flags, "--logs-max=0"],
                                  cwd=root, env=env, timeout=15, text=True, capture_output=True)
            assert proc.returncode == (0 if "missing" in flags else 1), (flags, proc)
            assert marker.read_bytes() == b"retained"
            outputs.append((proc.stdout, proc.stderr))
        def branding(text):
            return (text.replace("npm error", "mod error").replace("npm warn", "mod warn")
                    .replace("`npm cache verify`", "`mod cache verify`")
                    .replace("`npm install --cache ", "`mod install --cache "))
        assert tuple(map(branding, outputs[0])) == outputs[1], (flags, outputs)


def config_usage_errors(root):
    """Check complete usage failures, including the distinct top-level set command."""
    root.mkdir(parents=True)
    rc = root / ".npmrc"
    original = b"tag=unchanged\n"
    rc.write_bytes(original)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")

    entry = root / "cache" / "_npx" / "abc123"
    entry.mkdir(parents=True)
    env["npm_config_cache"] = str(root / "cache")

    def branding(text):
        for token in ("npm help-search ", "npm help help-search", "npm explore ", "`npm explore`", "npm help explore",
                      "npm diff ", "`npm diff`", "npm help diff", "`npm rebuild`",
                      "npm access ", "npm help access", "npm org ", "npm team ", "npm help org", "npm help team",
                      "npm owner ", "npm dist-tag ", "npm help owner", "npm help dist-tag",
                      "npm cache ", "npm help cache", "npm error", "npm config ", "npm set <", "npm help config", "npm help set",
                      "`npm config`", "`npm edit`"):
            text = text.replace(token, token.replace("npm", "mod"))
        return text

    for args in (["config"], ["c", "unknown"], ["config", "set"], ["config", "delete"],
                 ["config", "rm"], ["config", "del"], ["set"],
                 ["cache"], ["cache", "list"], ["cache", "add"], ["cache", "ls", "example@latest"],
                 ["cache", "npx"], ["cache", "npx", "info"], ["cache", "npx", "info", "missing"],
                 ["cache", "npx", "rm"], ["owner"], ["owner", "add"], ["owner", "rm"],
                 ["owner", "ls", "--global"], ["dist-tag", "rm"], ["dist-tag", "add"],
                 ["dist-tag", "list", "--global"], ["dist-tag", "invalid", "example"],
                 ["org"], ["team"], ["org", "list", "sample"], ["team", "list", "sample"],
                 ["access"], ["access", "ls", "packages", "@example", "b"],
                 ["access", "grant", "other"], ["access", "grant", "read-only"],
                 ["access", "set", "status=public", "npm"],
                 ["diff"], ["diff", "--diff=1.0.0", "--diff=2.0.0"],
                 ["diff", "--diff=a", "--diff=b", "--diff=c"],
                 ["help-search"], ["help-search", "--long", "false"],
                 ["--long", "false", "help-search"], ["--color", "false", "help-search"],
                 ["--json", "true", "help-search"],
                 ["help-search", "--offline", "false"], ["help-search", "--sbom-format=spdx"],
                 ["explore"], ["explore", "."]):
        for flags in (["--silent", "--json"], ["--json"], []):
            results = []
            for command in (oracle, [binary]):
                out = subprocess.run([*command, *args, *flags, "--logs-max=0"], cwd=root,
                                     env=env, capture_output=True, text=True, timeout=15)
                assert out.returncode == 1 and rc.read_bytes() == original, (args, flags, out)
                assert entry.is_dir(), (args, flags)
                if flags:
                    assert json.loads(out.stdout)["error"]["code"] == "EUSAGE", (args, flags, out)
                results.append((out.stdout, out.stderr))
            assert tuple(map(branding, results[0])) == results[1], (args, flags, results)

    # These arguments are rejected with uncoded errors, unlike usageError.
    for args in (["org", "ls"], ["org", "set", "sample"], ["org", "add", "sample", "user", "invalid"],
                 ["rb", "demo@latest"]):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, *args, "--json", "--logs-max=0"], cwd=root,
                                 env=env, capture_output=True, text=True, timeout=15)
            assert out.returncode == 1 and rc.read_bytes() == original, (args, out)
            assert "code" not in json.loads(out.stdout)["error"], (args, out)
            results.append((out.stdout, out.stderr))
        assert tuple(map(branding, results[0])) == results[1], (args, results)


def config_unknown_reads(root):
    """Only the config command itself skips unknown flag validation."""
    root.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for args in (
        ["config", "get", "loglevel", "--silent=false"],
        ["config", "get", "loglevel", "--quiet=true"],
        ["config", "get", "loglevel", "-q=tag"],
        ["config", "get", "loglevel", "-s=tag"],
        ["config", "get", "loglevel", "--silent", "--no-silent"],
        ["config", "get", "silent", "--no-silent"],
        ["config", "get", "quiet", "--no-quiet=false"],
        ["get", "loglevel", "--no-silent", "--silent", "--json"],
        ["config", "get", "tag", "--unknown-cli-demo=nonpublic-value"],
        ["config", "get", "unknown-cli-demo", "--unknown-cli-demo=public"],
        ["config", "--unknown-cli-demo=one", "get", "unknown-cli-demo", "--unknown-cli-demo=two"],
        ["config", "--unknown-cli-demo", "get", "tag"],
        ["--unknown-cli-demo", "config", "get", "tag"],
        ["--unknown-cli-demo", "c", "get", "unknown-cli-demo"],
        ["--no-unknown-cli-demo", "config", "get", "unknown-cli-demo"],
        ["--unknown-cli-demo", "true", "config", "get", "tag"],
        ["--unknown-cli-demo", "config", "get", "tag", "--silent"],
        ["--unknown-cli-demo", "config", "--another-example", "get", "tag"],
        ["config", "--unknown-cli-demo", "--silent", "get", "tag"],
        ["config", "get", "unknown-cli-demo", "--unknown-cli-demo"],
        ["config", "get", "unknown-cli-demo", "--no-unknown-cli-demo"],
        ["config", "get", "tag", "--unknown-cli-demo", "false"],
        ["config", "get", "tag", "--unknown-cli-demo", "demo-2"],
        ["config", "get", "tag", "--unknown-cli-demo", "--", "tag"],
        ["get", "tag", "--unknown-cli-demo=nonpublic-value", "--silent", "--json"],
        ["--unknown-cli-demo", "get", "tag", "--silent", "--json"],
        ["set", "tag=changed", "--unknown-cli-demo=nonpublic-value", "--silent", "--json"],
        ["--unknown-cli-demo=nonpublic-value", "set", "tag=changed", "--silent", "--json"],
    ):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, *args], cwd=root, env=env, capture_output=True,
                                 text=True, timeout=15)
            assert "nonpublic-value" not in out.stdout + out.stderr
            assert out.returncode == (0 if "config" in args or "c" in args else 1), (args, out)
            assert not (root / ".npmrc").exists(), args
            results.append((out.stdout, out.stderr.replace("npm warn ", "mod warn ")))
        assert results[0] == results[1], (args, results)


def config_workspace_sources(root):
    """Workspace dispatch includes loaded settings, after global config selection."""
    project = root / "project"
    project.mkdir(parents=True)
    (root / ".npmrc").write_text("tag=from-user\n")
    (project / "package.json").write_text("{}")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for setting, options, status in (
        ("", ["get", "tag", "--location", "bad"], 0),
        ("workspace[]=pkg", ["get", "tag", "--location", "bad"], 1),
        ("workspace[]=pkg", ["ls", "-l"], 1),
        ("workspace[]=pkg", ["list", "--json"], 1),
        ("workspace[]=pkg", ["get", "tag", "--no-workspaces", "--silent", "--json"], 1),
        ("workspace[]=pkg", ["get", "tag", "--location=global"], 0),
        ("workspaces=true", ["get", "tag", "--silent", "--json"], 1),
        ("workspaces=true", ["get", "tag", "--no-workspaces"], 0),
        ("workspaces=true", ["get", "workspaces", "--workspaces=null"], 0),
        ("workspaces=true", ["get", "workspaces", "--no-workspaces", "null"], 0),
        ("", ["get", "workspaces", "--no-workspaces=tag", "false"], 0),
        ("", ["get", "workspaces", "--workspaces=tag", "--no-workspaces"], 0),
        ("", ["get", "workspaces", "--workspaces=tag", "--silent", "--json"], 1),
        ("workspace[]=pkg", ["get", "workspaces", "--workspaces=null", "--silent", "--json"], 1),
    ):
        (project / ".npmrc").write_text(f"tag=from-project\nproxy=false\n{setting}\n")
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "config", *options, "--logs-max=0"], cwd=project,
                                 env=env, text=True, capture_output=True, timeout=15)
            assert out.returncode == status, (setting, options, out)
            results.append((out.stdout, out.stderr.replace("npm warn ", "mod warn ").replace(
                "npm error ", "mod error ")))
        assert results[0] == results[1], (setting, options, results)


def config_path_operands(root):
    """A missing operand is Boolean, unlike an explicit path named false."""
    root.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    (root / ".npmrc").write_text("edit-dir=./edits\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for key, option in (
        ("edit-dir", "--edit-dir"), ("edit-dir", "--no-edit-dir"),
        ("edit-dir", "--edit-dir=false"), ("edit-dir", "--edit-dir=null"),
        ("init-module", "--init-module=false"), ("init-module", "--no-init-module"),
        ("cafile", "--cafile"), ("tag", "--no-globalconfig"),
    ):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "config", "get", key, option], cwd=root,
                                 env=env, capture_output=True, text=True, timeout=15)
            assert out.returncode == 0, (key, option, out)
            results.append((out.stdout, out.stderr.replace("npm warn ", "mod warn ")))
        assert results[0] == results[1], (key, option, results)


def config_diagnostic_options(root):
    """Process logging must not hide options from subsequent config reads."""
    root.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for args in (["get", "timing", "--timing", "true", "--silent"],
                 ["get", "timing", "--no-timing", "false", "--silent"],
                 ["get", "timing", "--timing=false", "--silent"],
                 ["get", "timing", "--timing=tag", "--silent"],
                 ["get", "logs-max", "--logs-max=bad"], ["get", "logs-max", "--logs-max"],
                 ["get", "logs-max", "--logs-max=0x10"], ["get", "logs-max", "--logs-max=1.5"],
                 ["get", "logs-max", "--logs-max=Infinity"], ["get", "logs-dir", "--logs-dir"],
                 ["get", "logs-dir", "--logs-dir="], ["get", "logs-dir", "--logs-dir=./logs"],
                 ["--logs-max=0", "--json", "ls", "--logs-dir=./logs"]):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "config", *args], cwd=root, env=env,
                                 capture_output=True, text=True, timeout=15)
            assert out.returncode == 0, (args, out.stderr)
            value = out.stdout
            if "--json" in args:
                listing = json.loads(value)
                value = (listing["logs-max"], listing["logs-dir"])
            results.append((value, out.stderr.replace("npm warn ", "mod warn ")))
        assert results[0] == results[1], (args, results)


def config_before_overrides(root):
    """A nullable date reset differs from an invalid or missing date operand."""
    root.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    (root / ".npmrc").write_text("before=2024-08-01\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for flags in (["--before=false"], ["--enjoy-by=false"], ["--no-before"],
                  ["--no-before=false"], ["--before"], ["--before="], ["--before=never"],
                  ["--before=2025", "--no-before"], ["--no-before", "--before=2025-02"],
                  ["--before=bad", "--before=null"]):
        results = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "config", "ls", "--json", *flags], cwd=root,
                                 env=env, capture_output=True, text=True, timeout=15)
            assert out.returncode == 0, (flags, out.stderr)
            results.append((json.loads(out.stdout)["before"], out.stderr.replace("npm warn ", "mod warn ")))
        assert results[0] == results[1], (flags, results)


def config_replace_host(root):
    """The nopt String validator differs from ini coercion for boolean-looking values."""
    root.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    (root / ".npmrc").write_text("replace-registry-host=false\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for flags in ([], ["--replace-registry-host"], ["--no-replace-registry-host"],
                  ["--no-replace-registry-host=false"], ["--no-replace-registry-host", "never"],
                  ["--replace-registry-host", "--offline"], ["--replace-registry-host=null"],
                  ["--replace-registry-host="]):
        values = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "config", "ls", "--json", *flags], cwd=root,
                                 env=env, capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and not out.stderr, (flags, out.stderr)
            values.append(json.loads(out.stdout)["replace-registry-host"])
        assert values[0] == values[1], (flags, values)


def config_lockfile_version(root):
    """Preserve npm's textual version until the install settings are flattened."""
    root.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    (root / ".npmrc").write_text("lockfile-version=2\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for flags, expected in (
        ([], "2"),
        (["--lockfile-version=4", "--silent"], "2"),
        (["--lockfile-version=3"], "3"),
        (["--no-lockfile-version"], None),
        (["--no-lockfile-version", "1"], "1"),
    ):
        for command in (oracle, [binary]):
            out = subprocess.run([*command, "config", "list", "--json", *flags], cwd=root,
                                 env=env, capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and not out.stderr, (flags, out.stderr)
            actual = json.loads(out.stdout)["lockfile-version"]
            assert actual == expected, (flags, expected, actual)


def config_invalid_reads(root):
    """nopt validates only the final scalar and inherits on failure."""
    root.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for key, bad, expected, reason in (
        ("fetch-retries", "many", "2", "numeric value"),
        ("depth", "many", "null", "one of: null, numeric value"),
        ("lockfile-version", "4", "null", "one of: null, 1, 2, 3"),
        ("registry", "bad", "https://registry.npmjs.org/", 'full url with "http://"'),
        ("proxy", "bad", "null", 'full url with "http://"'),
        ("https-proxy", "bad", "null", 'full url with "http://"'),
        ("init-author-url", "bad", "", 'full url with "http://"'),
        ("init-version", "1.2", "1.0.0", "full valid SemVer string"),
        ("umask", "0", "0", "octal number in range 0o000..0o777 (0..511)"),
        ("install-strategy", "other", "hoisted", "one of: hoisted, nested, shallow, linked"),
    ):
        flag = f"--{key}={bad}"
        cases = [([flag], expected, True), ([f"--{key}", bad, "--silent"], expected, False)]
        if key == "proxy":
            cases += [(["--no-proxy"], "false", False)]
        if key == "https-proxy":
            cases += [(["--no-https-proxy"], "null", False), (["--https-proxy=false"], "null", False)]
        if key == "init-author-url":
            cases += [(["--init-author-url="], "", False)]
        if key == "init-version":
            cases += [([flag, "--init-version=v2.3.4+build"], "2.3.4", False)]
        if key == "umask":
            cases += [([flag, "--umask=022"], "18", False)]
        if key == "fetch-retries":
            cases += [(["--fetch-retries=5", flag], "2", True), ([flag, "--fetch-retries=5"], "5", False)]
        for flags, result, warn in cases:
            for label, command in (("npm", oracle), ("mod", [binary])):
                args = [*command, "config", "get", key, *flags]
                out = subprocess.run(args, cwd=root, env=env, text=True, capture_output=True, timeout=15)
                diagnostic = (f'{label} warn invalid config {key}="{bad}" set in command line options\n'
                              f'{label} warn invalid config Must be {reason}\n') if warn else ""
                assert (out.returncode, out.stdout, out.stderr) == (0, result + "\n", diagnostic), out

    for key, expected, choices in (
        ("install-strategy", "hoisted", "hoisted, nested, shallow, linked"),
        ("audit-level", "null", "null, info, low, moderate, high, critical, none"),
        ("location", "user", "global, user, project"),
        ("lockfile-version", "null", "null, 1, 2, 3"),
    ):
        for label, command in (("npm", oracle), ("mod", [binary])):
            args = [*command, "config", "get", key, f"--{key}"]
            out = subprocess.run(args, cwd=root, env=env, text=True, capture_output=True, timeout=15)
            diagnostic = (f"{label} warn invalid config {key}=true set in command line options\n"
                          f"{label} warn invalid config Must be one of: {choices}\n")
            assert (out.returncode, out.stdout, out.stderr) == (0, expected + "\n", diagnostic), out

    (root / ".npmrc").write_text("omit[]=optional\n")
    for key, flags, expected, invalid in (
        ("omit", ["--omit=bad", "--omit=peer", "--omit=bad", "--omit"], "peer", ['"bad"', '"bad"', "true"]),
        ("omit", ["--omit=dev,peer"], "", ['"dev,peer"']),
        ("omit", ["--omit=prod"], "", ['"prod"']),
        ("omit", ["--no-omit", "peer"], "peer", []),
        ("omit", ["--no-omit", "--omit=peer"], "peer", ["false"]),
        ("omit", ["--no-omit", "false"], "", ["true"]),
        ("include", ["--no-include"], "", ["false"]),
        ("include", ["--include=prod", "--include", "other"], "prod", ['"other"']),
    ):
        choices = "dev, optional, peer" if key == "omit" else "prod, dev, optional, peer"
        for label, command in (("npm", oracle), ("mod", [binary])):
            args = [*command, "config", "get", key, *flags]
            out = subprocess.run(args, cwd=root, env=env, text=True, capture_output=True, timeout=15)
            diagnostic = "".join(
                f"{label} warn invalid config {key}={value} set in command line options\n"
                f"{label} warn invalid config Must be one or more of: {choices}\n"
                for value in invalid
            )
            assert (out.returncode, out.stdout, out.stderr) == (0, expected + "\n", diagnostic), out


    (root / ".npmrc").write_text("cache-max=Infinity\nfetch-retries=+Infinity\nfetch-timeout=1e400\n")
    fields = ["cache-max", "fetch-retries", "fetch-timeout", "depth"]
    for command in (oracle, [binary]):
        for args in (["get", *fields], ["list"], ["list", "--json"]):
            out = subprocess.run([*command, "config", *args, "--depth=-Infinity", "--silent"],
                                 cwd=root, env=env, text=True, capture_output=True, timeout=15)
            assert out.returncode == 0 and not out.stderr, out
            if args[0] == "get":
                assert out.stdout == "".join(f"{key}={'-' if key == 'depth' else ''}Infinity\n" for key in fields)
            elif "--json" in args:
                data = json.loads(out.stdout)
                assert all(data[key] is None for key in fields)
            else:
                assert all(f"{key} = null" in out.stdout.splitlines() for key in fields)


def config_load_options(root):
    """lib/npm.js normalizes scope and reports force after resolving all layers."""
    home = root / "home"
    project = root / "project"
    home.mkdir(parents=True)
    project.mkdir()
    (project / "package.json").write_text("{}")
    (home / ".npmrc").write_text("scope=user\nforce=true\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    for label, command in (("npm", oracle), ("mod", [binary])):
        for args, expected, warning in (
            (["config", "get", "scope"], "@user", True),
            (["--scope", "cli", "c", "get", "scope", "--no-force"], "@cli", False),
            (["config", "get", "scope", "--scope=@kept", "-f"], "@kept", True),
            (["--scope", "run", "--tag", "install", "--force", "false",
              "c", "get", "scope"], "@run", False),
            (["--userconfig", str(home / ".npmrc"), "--silent", "--json",
              "config", "list"], "@user", False),
            (["config", "get", "scope", "--force", "false"], "@user", False),
            (["config", "ls", "--json", "--scope=cli", "--silent"], "@cli", False),
        ):
            out = subprocess.run([*command, *args], cwd=project, env=env, timeout=15,
                                 text=True, capture_output=True)
            stderr = label + " warn using --force Recommended protections disabled.\n" if warning else ""
            assert out.returncode == 0 and out.stderr == stderr, (args, out.stderr)
            if "--json" in args:
                assert json.loads(out.stdout)["scope"] == expected
            else:
                assert out.stdout == expected + "\n", (args, out.stdout)
    assert (home / ".npmrc").read_text() == "scope=user\nforce=true\n"


def config_json_types(root):
    """Inspect JSON types for the same settings loaded from npmrc and argv."""
    home = root / "home"
    home.mkdir(parents=True)
    (root / "package.json").write_text("{}")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    expected = {"message": "true", "preid": "null", "tag-version-prefix": "false",
                "expires": 17, "orgs": ["demo"], "package": ["sample"]}
    fields = {k: str(v[0] if isinstance(v, list) else v) for k, v in expected.items()}
    for source in ("cli", "environment", "user", "project", "single", "double", "padded"):
        args = ["config", "list", "--json"]
        want = expected
        config_env = env.copy()
        rc = None
        if source == "cli":
            args.extend(f"--{k}={v}" for k, v in fields.items())
        elif source == "environment":
            config_env.update({"npm_config_" + k.replace("-", "_"): v for k, v in fields.items()})
        else:
            # ini.decode calls JSON.parse on these literals even after unsafe()
            # has removed outer quotes. CLI and environment values bypass ini.
            want = {**expected, "message": True, "preid": None, "tag-version-prefix": False}
            quote = {"single": "'", "double": '"'}.get(source, "")
            rc = (home if source == "user" else root) / ".npmrc"
            rc.write_text("".join(f"{k}={quote}{v}{quote}\n" for k, v in fields.items()))
            if source == "padded":
                want = {**want, "message": "true"}
                with rc.open("a") as stream:
                    stream.write("message=\" true \"\npreid=' null '\ntag-version-prefix='\"false\"'\n")
        for command in (oracle, [binary]):
            out = subprocess.run([*command, *args], cwd=root, env=config_env,
                                 capture_output=True, text=True, timeout=15)
            assert out.returncode == 0 and not out.stderr, (command, source, out.stderr)
            doc = json.loads(out.stdout)
            actual = {key: doc[key] for key in want}
            assert actual == want, (command, source, actual)
        if rc is not None:
            rc.unlink()
    print("Matched npm JSON types for CLI, environment and quoted or bare npmrc settings", flush=True)
    for flag, raw, iso in (
        ("--before", "2025", "2025-01-01T00:00:00.000Z"),
        ("--enjoy-by", "2025-02", "2025-02-01T00:00:00.000Z"),
        ("--before", "2026-01-01T02:00:00.001+09:00", "2025-12-31T17:00:00.001Z"),
    ):
        for mode in ("--json", "--long"):
            for command in (oracle, [binary]):
                out = subprocess.run([*command, "config", "ls", mode, flag, raw],
                                     cwd=root, env=env, capture_output=True, text=True, timeout=15)
                assert out.returncode == 0 and not out.stderr, (command, raw, out.stderr)
                if mode == "--json":
                    assert json.loads(out.stdout)["before"] == iso, (command, raw)
                else:
                    rows = [line for line in out.stdout.splitlines() if line.startswith("before = ")]
                    assert rows == [f'before = "{iso}"'], (command, raw, rows)
    print("Matched npm config list timestamps in JSON and long output", flush=True)


def config_path_bases(root):
    compare = runpy.run_path(str(Path(__file__).with_name("config-paths.py")))["compare"]
    compare(root.resolve(), [binary], oracle)


def all_alias_depth(root):
    """Compare exact tree output and make depth observable on a nested dependency."""
    packages = (
        ("", "root", {"child": "1.0.0"}),
        ("node_modules/child", "child", {"leaf": "1.0.0"}),
        ("node_modules/child/node_modules/leaf", "leaf", {}),
    )
    for path, name, deps in packages:
        directory = root / path
        directory.mkdir(parents=True, exist_ok=True)
        (directory / "package.json").write_text(json.dumps({
            "name": name, "version": "1.0.0", "dependencies": deps,
        }))
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for args, deep in ((["-a", "list"], True), (["--a", "ls"], True),
                       (["-a", "false", "list"], False), (["ls", "--a=false"], False),
                       (["ls", "-a", "true"], True), (["list", "-a=false"], False)):
        outputs = []
        for command in (oracle, [binary]):
            out = subprocess.run([*command, *args, "--json"], cwd=root, env=env,
                                 capture_output=True, text=True, timeout=15)
            assert out.returncode == 0, out
            child = json.loads(out.stdout)["dependencies"]["child"]
            assert ("leaf" in child.get("dependencies", {})) == deep, out
            outputs.append((out.stdout, out.stderr))
        assert outputs[0] == outputs[1], (args, outputs)
    print("Matched npm list depth for six all shorthand variants", flush=True)


def installed_shallow_completion(root):
    """npm/cli 7acc3775 test/lib/utils/installed-shallow.js via completion.js."""
    (root / "node_modules/project").mkdir(parents=True)
    prefix = root / "global"
    (prefix / "lib/node_modules/@scope/tool").mkdir(parents=True)
    combined = b"project\n@scope/tool -g\n"
    for flags, wanted in (
        ("", combined),
        ("--global", b""),
        ("--global false project", combined),
        ("-g true project", b"@scope/tool\n"),
        ("--no-global false", b"@scope/tool\n"),
        ("--no-global=false", b""),
        ("--no-global true", combined),
        ("project other", b""),
    ):
        words = ["npm", "explore", *flags.split(), ""]
        line = " ".join(words)
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   npm_config_prefix=str(prefix), COMP_LINE=line,
                   COMP_CWORD=str(len(words) - 1), COMP_POINT=str(len(line)))
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, "completion", "--", *words], cwd=root, env=env,
                                  capture_output=True, timeout=20)
            assert (proc.returncode, proc.stdout, proc.stderr) == (0, wanted, b""), (line, proc)


def install_folder_completion(root):
    """npm/cli 7acc3775 install.js folder provider through completion.js wrap."""
    package = root / "vendor/arborist"
    package.mkdir(parents=True)
    (package / "package.json").write_text("{}")
    for line, wanted in (
        ("npm install foo vendor/ar", b"vendor/arborist\n"),
        ("npm install foo -- vendor/ar", b"vendor/arborist\n"),
        ("npm i -- --offline vendor/ar", b"vendor/arborist\n"),
        ("npm install ./vendor/ar", b""),
        ("npm install -- ./vendor/ar", b""),
        ("npm install foo vendor/missing", b""),
    ):
        words = line.split()
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   COMP_LINE=line, COMP_CWORD=str(len(words) - 1), COMP_POINT=str(len(line)))
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, "completion", "--", *words], cwd=root, env=env,
                                  capture_output=True, timeout=20)
            assert (proc.returncode, proc.stdout, proc.stderr) == (0, wanted, b""), (line, proc)
    assert not (root / "node_modules").exists()
    assert not (root / "package-lock.json").exists()


def completion_unknown_actions(root):
    """Shell completion catches invalid local provider actions without diagnostics."""
    root.mkdir()
    for name in ("audit", "access", "team", "org", "profile", "install-scripts"):
        words = ["npm", name, "unknown", ""]
        line = " ".join(words)
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   COMP_LINE=line, COMP_CWORD="3", COMP_POINT=str(len(line)))
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, "completion", "--", *words], cwd=root, env=env,
                                  capture_output=True, timeout=20)
            assert (proc.returncode, proc.stdout, proc.stderr) == (0, b"", b""), (line, proc)


def config_completion_order(root):
    root.mkdir()
    expected = (b"allow-same-version\nallow-directory\nallow-file\nallow-git\nallow-remote\n"
                b"allow-scripts\nallow-unused-patches\nallow-scripts-pending\nallow-scripts-pin\n")
    for action in ("get", "--silent config get", "config delete", "config rm", "config set", "set"):
        line = f"npm {action} tag allow-"
        words = line.split()
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   COMP_LINE=line, COMP_CWORD=str(len(words) - 1), COMP_POINT=str(len(line)))
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, "completion", "--", *words], cwd=root, env=env,
                                  capture_output=True, timeout=20)
            output = b"" if action.endswith("set") else expected
            assert (proc.returncode, proc.stdout, proc.stderr) == (0, output, b""), (line, proc)


def script_alias_completion(root):
    """Compare shell candidates using npm's completion protocol without running scripts."""
    (root / "package.json").write_text(json.dumps({
        "name": "alias-completion", "version": "1.0.0",
        "scripts": {"build": "exit 71", "build:docs": "exit 72", "test": "exit 73"},
    }))
    for leading, alias in ((["--silent"], "rum"), (["--loglevel", "silent"], "run-script"),
                           (["--offline", "false"], "urn"), (["--json", "true"], "runScript"),
                           (["--No-no-offline", "false"], "run"),
                           (["--color", "always"], "rum"), (["--no-browser", "run"], "urn"),
                           (["-n", "null"], "run-script"),
                           (["-m", "--offline", "false"], "run"),
                           (["--call", "--json", "true"], "rum"),
                           (["--offline"], "run-s"), ([], "run")):
        words = ["npm", *leading, alias, "b"]
        line = " ".join(words)
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   npm_config_registry="http://127.0.0.1:1/", COMP_CWORD=str(len(words) - 1),
                   COMP_LINE=line, COMP_POINT=str(len(line)))
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, "completion", "--", *words], cwd=root, env=env,
                                  capture_output=True, text=True, timeout=20)
            assert (proc.returncode, proc.stdout, proc.stderr) == (0, "build\nbuild:docs\n", ""), proc
    scripts = {"12": "exit 73", "1": "x" * 29 + "\U0001f680tail", "10": "y" * 28 + "\U0001f680tail"}
    (root / "package.json").write_text(json.dumps({"name": "indices", "scripts": scripts}))
    for fish in ("false", "true"):
        words = ["npm", "run", "1"]
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   COMP_LINE=" ".join(words), COMP_CWORD="2", COMP_POINT="9", COMP_FISH=fish)
        expected = "1\n10\n12\n"
        if fish == "true":
            expected = "1\t" + "x" * 29 + "\ufffd\n10\t" + "y" * 28 + "\U0001f680\n12\texit 73\n"
        for command in (oracle, [binary]):
            proc = subprocess.run([*command, "completion", "--", *words], cwd=root, env=env,
                                  capture_output=True, timeout=20)
            assert (proc.returncode, proc.stdout, proc.stderr) == (0, expected.encode(), b""), proc
    scripts = {"build": "exit 7", "beta": "exit 8", "test": "exit 9"}
    (root / "package.json").write_text(json.dumps({"name": "cursor", "scripts": scripts}))
    line = "npm -m \U0001f680 run build"
    point = len(line[:-4].encode("utf-16-le")) // 2
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               COMP_LINE=line, COMP_CWORD="4", COMP_POINT=str(point))
    for command in (oracle, [binary]):
        proc = subprocess.run([*command, "completion", "--", *line.split()], cwd=root, env=env,
                              capture_output=True, timeout=20)
        assert (proc.returncode, proc.stdout, proc.stderr) == (0, b"build\nbeta\n", b""), proc
    print("Matched npm run alias completions, Fish descriptions and UTF-16 cursors", flush=True)


def npx_boundaries():
    """Capture only the pinned npx argument rewrite, before npm dispatch."""
    fixture = Path(__file__).resolve().parents[1] / "crates/cli/tests/fixtures/npx-boundaries.json"
    cases = json.loads(fixture.read_text())
    script = """
        const npx = process.argv[1]
        const cli = require.resolve(require('path').resolve(npx, '../../lib/cli.js'))
        const cases = JSON.parse(require('fs').readFileSync(0, 'utf8'))
        const results = []
        for (const {input} of cases) {
          const warnings = []
          console.error = message => warnings.push(message)
          process.argv = [process.execPath, npx, ...input]
          require.cache[cli] = { loaded: true, exports: p => {
            results.push({input, argv: p.argv.slice(2), warnings})
          }}
          delete require.cache[npx]
          require(npx)
        }
        process.stdout.write(JSON.stringify(results))
    """
    adapter = Path(oracle[1]).resolve().with_name("npx-cli.js")
    result = subprocess.run(["node", "-e", script, str(adapter)], input=json.dumps(cases),
                            check=True, timeout=10, capture_output=True, text=True)
    actual = json.loads(result.stdout)
    assert actual == cases, (actual, cases)


npx_boundaries()
with tempfile.TemporaryDirectory() as alias_root:
    # Independent config comparisons can run even after one mismatch.
    # Keep the tracebacks and make every failure fatal to the CI step.
    import traceback
    from concurrent.futures import ThreadPoolExecutor

    checks = (
        config_switches,
        config_path_bases,
        config_json_types,
        cache_clean_diagnostics,
        config_path_operands,
        config_diagnostic_options,
        config_before_overrides,
        config_replace_host,
        config_lockfile_version,
        config_load_options,
        config_invalid_reads,
        config_workspace_sources,
        config_unknown_reads,
        config_usage_errors,
        config_warning_order,
        config_set_choices,
        config_array_types,
        config_derived_fields,
        config_editor_args,
        config_write_order,
        config_public_defaults,
        config_short_listing,
        config_long_listing,
        workspace_save_booleans,
    )

    def compare_group(label, base, cases):
        def compare_one(case):
            check, dirname = case
            directory = Path(base) / dirname
            try:
                if check is config_switches:
                    directory.mkdir()
                check(directory)
            except Exception:
                return traceback.format_exc()

        # Parallelize separate project roots only. Keep npm and mod in
        # order inside each case, and collect failures in declaration order.
        failed = []
        workers = int(os.environ.get("MODPKG_CONFIG_JOBS", "1"))
        start = time.perf_counter()
        with ThreadPoolExecutor(max_workers=min(workers, 2)) as pool:
            for (check, _), error in zip(cases, pool.map(compare_one, cases), strict=True):
                if error:
                    print(error, file=sys.stderr, end="")
                    failed.append(check.__name__)
        elapsed = time.perf_counter() - start
        print(f"{label}: {len(cases)} projects in {elapsed:.2f}s with {min(workers, 2)} workers", flush=True)
        if failed:
            raise AssertionError(f"{label} comparisons failed: {', '.join(failed)}")

    compare_group("Config", alias_root, [(check, check.__name__) for check in checks])
    command_aliases(Path(alias_root))
    # Finish the independent child projects before the script provider
    # writes to their shared parent directory.
    compare_group("Shell and aliases", alias_root, (
        (all_alias_depth, "depth"),
        (version_boundaries, "version"),
        (install_folder_completion, "install-folders"),
        (installed_shallow_completion, "installed-shallow"),
        (completion_unknown_actions, "unknown-actions"),
        (config_completion_order, "config-completion"),
    ))
    script_alias_completion(Path(alias_root))
    # script_alias_completion must finish writing the parent package
    # before any child observes its inherited settings.
    compare_group("Lifecycle", alias_root, (
        (lifecycle_alias_options, "hooks"),
        (lifecycle_engine_scope, "engine-scope"),
        (lifecycle_implicit_restart, "implicit-restart"),
        (lifecycle_unknown_options, "unknown-hooks"),
        (lifecycle_workspace_filters, "workspace-hooks"),
        (lifecycle_package_config_order, "package-config-order"),
        (lifecycle_node_path, "node-hooks"),
        (lifecycle_editor_defaults, "editor-hooks"),
        (lifecycle_logging_switches, "logging-hooks"),
        (config_inherited_order, "env-order"),
        (lifecycle_path_aliases, "path-aliases"),
        (lifecycle_script_listing, "script-listing"),
        (lifecycle_notice_titles, "notice-titles"),
        (lifecycle_exit_json, "script-failure"),
        (lifecycle_omit_options, "omit-hooks"),
        (lifecycle_default_resets, "reset-hooks"),
        (lifecycle_init_and_lock_defaults, "init-lock-hooks"),
        (lifecycle_config_paths, "config-hooks"),
    ))
# Alias completion writes a parent package.json. Keep uninitialized projects
# separate and exercise inherited project configuration explicitly.
with tempfile.TemporaryDirectory() as init_root:
    compare_group("Init", init_root, (
        (init_config_paths, "init-config"),
        (init_nested_config, "init-nested"),
        (init_force, "init-force"),
        (init_forwarded_options, "init-forwarded"),
        (init_workspace_options, "init-workspaces"),
        (init_workspace_root, "init-root"),
        (init_workspace_switches, "init-switches"),
    ))
if sys.argv[3:] == ["--options-only"]:
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root / "package.json").write_text("{}")
        env = dict(PATH=os.environ["PATH"], HOME=str(root), npm_config_offline="true",
                   npm_config_update_notifier="false", npm_config_cache=str(root / ".cache"))
        for options in ([], ["--json"]):
            outputs = []
            for command in (oracle, [binary]):
                proc = subprocess.run([*command, "exec", "--offline", *options, "--call", "exit 5"],
                                      env=env, cwd=root, capture_output=True, text=True, timeout=15)
                stdout = json.loads(proc.stdout) if options else proc.stdout
                outputs.append((proc.returncode, stdout, proc.stderr.replace("mod notice run ", "npm notice run ")))
            assert outputs[0] == outputs[1] and outputs[0][0] == 5, outputs
        expected = workspace_commands(root / "npm-workspaces", oracle)
        found = workspace_commands(root / "mod-workspaces", [binary])
        assert found == expected, (found, expected)
        print("Workspace URL and exec outputs matched npm", flush=True)
        if os.name != "nt":
            registry = "http://127.0.0.1:9/"
            expected = offline_argv(root / "npm-argv", oracle, registry)
            found = offline_argv(root / "mod-argv", [binary], registry)
            compare_offline_argv(expected, found)
            print("Forwarded run and exec arguments matched npm", flush=True)
        with ThreadingHTTPServer(("127.0.0.1", 0), Registry) as srv:
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            try:
                registry = f"http://127.0.0.1:{srv.server_port}/"
                registry_exec(root / "registry-exec", registry)
                registry_install_prefixes(root / "registry-install", registry)
            finally:
                srv.shutdown()
        print("Fresh and offline registry exec matched npm", flush=True)
        if os.name != "nt":
            directory_exec(root / "exec-dir", oracle, binary)
        unknown_cli_options(root / "cli-options", oracle, binary)
    print("Unknown option matrix matched npm")
    sys.exit(0)


def command_help(root, oracle, binary):
    """Compare full pinned usage with the executable name translated."""
    root.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")

    def output(command, args):
        return subprocess.run([*command, *args], cwd=root, env=env, text=True, timeout=30,
                              capture_output=True, check=True).stdout

    for name, alias in (("config", "c"), ("root", "root")):
        usage = output(oracle, [name, "--usage"])
        expected = usage.replace("\nnpm ", "\nmod ").replace('"npm ', '"mod ').replace("`npm ", "`mod ")
        for args in ([alias, "--help"], ["--help", alias], [name, "-h"], [name, "--usage"]):
            assert output(oracle, args) == usage, args
            actual = output([binary], args)
            assert actual == expected, (args, actual, expected)


def config_scope(home, command):
    """Exercise config and set against isolated user, global and project files."""
    root = home / "project"
    root.mkdir(parents=True)
    (root / "package.json").write_text('{"name":"config-target","version":"1.0.0"}')
    files = (root / ".npmrc", home / ".npmrc", home / "etc/npmrc")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               PREFIX=str(home), npm_config_userconfig=str(files[1]), npm_config_globalconfig=str(files[2]),
               npm_config_offline="true", npm_config_update_notifier="false")
    states = []
    for args in (("--global", "true", "set", "tag=global"),
                 ("config", "set", "tag=user", "--global", "false"),
                 ("--local", "set", "-L", "project", "tag=project"),
                 ("config", "delete", "tag", "--no-global", "false")):
        subprocess.run([*command, *args], cwd=root, env=env, timeout=30, capture_output=True, check=True)
        states.append(tuple(path.read_bytes() if path.exists() else None for path in files))
    return states


def config_listing(root, command):
    """Check npm's different JSON handling for keyless get and explicit list."""
    root.mkdir()
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")

    def output(args):
        return subprocess.run([*command, "config", *args], cwd=root, env=env, text=True,
                              timeout=30, check=True, capture_output=True).stdout

    text = output(["get", "--json"])
    assert '; "cli" config from command line options\n\njson = true\n' in text
    listing = json.loads(output(["list", "--json"]))
    assert listing["json"] is True
    assert json.loads(output(["ls", "ignored", "--json"])) == listing


def prefix_paths(root, command):
    """Both CLIs share the same local project and isolated global prefix."""
    root.mkdir(exist_ok=True)
    (root / "package.json").write_text('{"name":"paths","version":"1.0.0"}')
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_prefix=str(root / "global"), npm_config_update_notifier="false")
    paths = {}
    for name in ("root", "prefix"):
        for args in (("-L", "global", name), (name, "-L=global"), ("-g", "true", name, "--silent"),
                     ("--local", "false", name), ("-g", "false", name), ("-g", name, "--local"),
                     ("--ws", "false", name), (name, "-g=false"),
                     ("--dry-run", "false", name), (name, "--no-dry-run"),
                     ("--long", "false", name), ("--no-progress", name),
                     (name, "-p", "--no-update-notifier"), (name, "--unicode=false", "-l")):
            result = subprocess.run([*command, *args], cwd=root, env=env, timeout=30,
                                    capture_output=True, check=True)
            paths[args] = result.stdout
        for args in (("--workspaces", "null", name), (name, "--no-workspaces=null"),
                     (name, "--no-workspaces=bad"), (name, "--silent", "--json", "-w"),
                     (name, "--silent", "--json", "--workspaces=bad"),
                     (name, "--silent", "--json", "--workspaces=null", "--workspace=x")):
            result = subprocess.run([*command, *args], cwd=root, env=env, timeout=30,
                                    capture_output=True)
            paths[args] = (result.returncode, result.stdout, result.stderr)
        for args in (("--location=bad", name), (name, "--location"), (name, "--no-location"),
                     (name, "--location=bad", "--location=project"),
                     (name, "--location=bad", "--silent"), (name, "--no-location=project")):
            result = subprocess.run([*command, *args], cwd=root, env=env, timeout=30,
                                    capture_output=True, check=True)
            paths[args] = (result.stdout, result.stderr.replace(b"npm warn ", b"mod warn "))
    for args in (("--dry-run", "false", "ls", "--json"), ("ls", "--dry-run=true", "--json"),
                 ("--dev", "true", "--dry-run", "false", "list", "--json", "--silent"),
                 ("--dev", "true", "--save-dev", "false", "list", "--json", "--silent"),
                 ("ls", "--no-save", "-E", "true", "-B", "--json")):
        result = subprocess.run([*command, *args], cwd=root, env=env, timeout=30,
                                capture_output=True, check=True)
        paths[args] = json.loads(result.stdout)
    for args in (("root", "--save-dev"), ("--save-peer", "false", "prefix"),
                 ("ls", "-P", "-D", "--json"), ("query", ":root", "--save-optional", "--save-peer"),
                 ("why", "demo", "--save-dev=false", "--save-prod")):
        result = subprocess.run([*command, *args], cwd=root, env=env, timeout=30, capture_output=True)
        paths[args] = (result.returncode, result.stdout, result.stderr)
    (root / "lib").mkdir(exist_ok=True)
    for args in (("--global", "true", "list"), ("ls", "--global=true"), ("--local", "false", "ls"),
                 ("-L", "global", "ls", "--no-global"), ("--global", "false", "ls"),
                 ("ls", "--global", "--local"), ("ls", "-g=false")):
        result = subprocess.run([*command, "--prefix", str(root), *args, "--parseable"],
                                cwd=root, env=env, timeout=30, capture_output=True, check=True)
        paths[args] = result.stdout
    global_root = root / "other/lib"
    child = global_root / "node_modules/demo"
    child.mkdir(parents=True, exist_ok=True)
    (child / "package.json").write_text('{"name":"demo","version":"1.0.0"}')
    (global_root / "package.json").write_text(json.dumps({
        "name": "ignored", "version": "9.9.9", "dependencies": {"absent": "*"},
    }))
    args = ("ls", "--global", "--json")
    out = subprocess.run([*command, "--prefix", str(global_root.parent), *args],
                         cwd=root, env=env, timeout=30, capture_output=True, check=True)
    paths[args] = json.loads(out.stdout)
    return paths


def local_diffs(root, command):
    """Compare local diff flags without a registry or lifecycle scripts."""
    for name in ("before", "after"):
        folder = root / name
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "package.json").write_text('{"name":"demo","version":"1.0.0"}')
        (folder / "demo.js").write_text(name + "\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    results = {}
    for args in (("--diff-name-only", "true", "diff"),
                 ("diff", "--no-diff-name-only", "false"),
                 ("--global", "false", "diff", "--diff-name-only=true"),
                 ("diff", "--diff-text=false", "--diff-name-only")):
        out = subprocess.run([*command, "--diff", "./before", "--diff", "./after", *args],
                             cwd=root, env=env, timeout=30, capture_output=True, check=True)
        assert out.stdout.strip() == b"demo.js", out
        results[args] = out.stdout
    return results


def inherited_inspection(root, command):
    """Read three competing locations with global mode from the environment."""
    prefix = root / "prefix"
    for base, version in ((root, "1.0.0"), (prefix, "2.0.0"), (prefix / "lib", "3.0.0")):
        child = base / "node_modules/demo"
        child.mkdir(parents=True, exist_ok=True)
        (child / "package.json").write_text(json.dumps({"name": "demo", "version": version}))
    (root / "package.json").write_text(json.dumps({
        "name": "local", "version": "1.0.0", "dependencies": {"demo": "1.0.0"},
    }))
    results = {}
    for key, value, local in (("npm_config_global", "true", "--local"),
                              ("npm_config_location", "global", "--location=project")):
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_prefix=str(prefix), npm_config_offline="true",
                   npm_config_update_notifier="false")
        env[key] = value
        for name, target in (("ls", "demo"), ("why", "demo"), ("query", "[name=demo]")):
            for flags in ((), (local,)):
                out = subprocess.run([*command, name, target, "--json", *flags],
                                     cwd=root, env=env, timeout=30, capture_output=True, check=True)
                report = json.loads(out.stdout)
                demo = report["dependencies"]["demo"] if name == "ls" else report[0]
                wanted = "1.0.0" if flags else ("2.0.0" if name == "why" else "3.0.0")
                assert demo["version"] == wanted, (key, name, flags, report)
                results[key, name, flags] = report
    return results


def query_scope(root, command):
    """Resolve the same selector against distinct local and global installations."""
    results = {}
    for base, version in ((root, "1.0.0"), (root / "lib", "2.0.0")):
        child = base / "node_modules/lorem"
        child.mkdir(parents=True, exist_ok=True)
        (child / "package.json").write_text(json.dumps({"name": "lorem", "version": version}))
    (root / "package.json").write_text(json.dumps({
        "name": "app", "version": "1.0.0", "dependencies": {"lorem": "1.0.0"},
    }))
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    for args in (("--global", "true", "query"), ("--no-global", "false", "query"),
                 ("query", "--local=false"), ("-L", "global", "query"),
                 ("--global", "false", "query"), ("query", "--global", "--local"),
                 ("--location", "project", "query")):
        out = subprocess.run([*command, "--prefix", str(root), *args, "[name=lorem]"],
                             cwd=root, env=env, timeout=30, capture_output=True, check=True)
        results[args] = json.loads(out.stdout)
        assert len(results[args]) == 1, out
    # explain uses npm.prefix directly, including for global explanations.
    for args in (("--global", "true", "why"), ("-L", "global", "explain"),
                 ("--no-global", "false", "why"), ("--global", "false", "explain"),
                 ("explain", "--global", "--local")):
        out = subprocess.run([*command, "--prefix", str(root), *args, "lorem", "--json"],
                             cwd=root.parent, env=env, timeout=30, capture_output=True, check=True)
        results[args] = json.loads(out.stdout)
        assert len(results[args]) == 1, out
    target = root / "vendor/linked"
    target.mkdir(parents=True, exist_ok=True)
    (target / "package.json").write_text('{"name":"linked","version":"1.0.0"}')
    link = root / "node_modules/linked"
    link.symlink_to("../vendor/linked", target_is_directory=True)
    args = ("why", "-g", "node_modules/linked", "--json")
    out = subprocess.run([*command, "--prefix", str(root), *args],
                         cwd=root.parent, env=env, timeout=30, capture_output=True, check=True)
    results[args] = json.loads(out.stdout)
    assert results[args][0]["dependents"][0]["spec"] == f"file:{target.resolve()}", out
    link.unlink()
    return results


def list_directory_packages(root, command):
    """Check npm linkValid on installed directories, local links and workspaces."""
    reports = {}
    for layout in ("copy", "link", "workspace"):
        project = root / layout
        vendor = project / "vendor"
        child = project / "node_modules/demo"
        vendor.mkdir(parents=True, exist_ok=True)
        child.parent.mkdir(exist_ok=True)
        manifest = {"name": "app", "version": "1.0.0", "dependencies": {"demo": "file:vendor"}}
        if layout == "workspace":
            manifest["workspaces"] = ["vendor"]
        (project / "package.json").write_text(json.dumps(manifest))
        pkg = json.dumps({"name": "demo", "version": "1.0.0"})
        (vendor / "package.json").write_text(pkg)
        if layout == "copy":
            child.mkdir(exist_ok=True)
            (child / "package.json").write_text(pkg)
        elif not child.is_symlink():
            child.symlink_to("../vendor", target_is_directory=True)
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false")
        for args in (("ls",), ("ls", "--no-install-links"), ("--install-links", "false", "list"),
                     ("ls", "--install-links"), ("ls", "--install-links=true")):
            out = subprocess.run([*command, *args, "--parseable"], cwd=project, env=env,
                                 capture_output=True, timeout=30)
            assert out.returncode in (0, 1) and (not out.returncode or b"ELSPROBLEMS" in out.stderr), out
            reports[layout, args] = (out.returncode, out.stdout)
    return reports


def outdated_output(root, command, registry):
    """Compare the same installed dependency in short and extended outdated reports."""
    child = root / "node_modules/demo"
    child.mkdir(parents=True, exist_ok=True)
    pkg = {"name": root.name, "version": "1.0.0", "dependencies": {"demo": "*"}}
    (root / "package.json").write_text(json.dumps(pkg))
    (child / "package.json").write_text('{"name":"demo","version":"0.9.0"}')
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root), NO_PROXY="*",
               npm_config_registry=registry, npm_config_update_notifier="false")
    results = {}
    for args in (("--long", "false", "outdated", "--parseable", "true"),
                 ("outdated", "--no-long", "false", "--parseable=true"),
                 ("--all", "true", "outdated", "--no-parseable", "false"),
                 ("outdated", "--json", "true", "--global", "false", "--long=false"),
                 ("--json", "true", "outdated", "--long", "true", "--no-all=false")):
        out = subprocess.run([*command, *args], cwd=root, env=env, timeout=30, capture_output=True)
        assert out.returncode == 1 and b"demo" in out.stdout, out
        results[args] = json.loads(out.stdout) if "--json" in args else out.stdout
    child = root / "global/lib/node_modules/demo"
    child.mkdir(parents=True, exist_ok=True)
    (child / "package.json").write_text('{"name":"demo","version":"0.8.0"}')
    for key, value, local in (("npm_config_global", "true", "--local"),
                              ("npm_config_location", "global", "--location=project")):
        scopes = dict(env, npm_config_prefix=str(root / "global"))
        scopes[key] = value
        for flags, version in (([], "0.8.0"), ([local], "0.9.0")):
            out = subprocess.run([*command, "outdated", "--json", *flags], cwd=root, env=scopes,
                                 timeout=30, capture_output=True)
            assert out.returncode == 1 and b"demo" in out.stdout, out
            report = json.loads(out.stdout)
            assert report["demo"]["current"] == version, report
            results[key, version] = report
    return results


def saved_local_link(root, command, version):
    """Compare npm/cli 7acc3775 Link.linkInstall with a fresh local sibling."""
    app = root / "app"
    source = root / "lib"
    prefix = root / "prefix"
    (prefix / "lib/node_modules").mkdir(parents=True)
    events = ("predependencies", "dependencies", "postdependencies")
    for path in (app, source):
        path.mkdir()
        initial = {"name": path.name, "version": "1.0.0"}
        if version == 3 and path == app:
            initial["scripts"] = {event: f"echo {event} >> events" for event in events}
        (path / "package.json").write_text(json.dumps(initial, indent=2) + "\n")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               npm_config_prefix=str(prefix), npm_config_ignore_scripts="false" if version == 3 else "true",
               npm_config_fund="false", npm_config_audit="false")
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    options = [] if version == 3 else ["--lockfile-version", str(version)]
    states = []
    for added in (1, 0):
        result = subprocess.run([*command, "link", "--save", "../lib", "--json", *options],
                                cwd=app, env=env, timeout=40, capture_output=True, check=True)
        for link in (app / "node_modules/lib", prefix / "lib/node_modules/lib"):
            assert link.is_symlink() and link.resolve() == source, link
        report = json.loads(result.stdout)
        assert report["added"] == added and len(report["add"]) == added, report
        if added:
            entry = report["add"][0]
            assert entry["path"] == str(app / "node_modules/lib"), entry
            entry["path"] = "node_modules/lib"
        if version == 3:
            # Only the first installation changes the physical tree.
            assert (app / "events").read_text().splitlines() == list(events)
        public = (app / "package-lock.json").read_bytes()
        hidden = (app / "node_modules/.package-lock.json").read_bytes()
        lock = json.loads(public)
        assert lock["lockfileVersion"] == version
        if version > 1:
            assert lock["packages"][""]["dependencies"]["lib"] == "file:../lib"
        if version < 3:
            assert lock["dependencies"]["lib"]["version"] == "file:../lib"
        assert json.loads(hidden)["lockfileVersion"] == 3
        assert "" not in json.loads(hidden)["packages"]
        tree = snapshot(app), public, hidden, (source / "package.json").read_bytes()
        if states:
            assert tree == states[0][0], (version, states[0][0], tree)
        states.append((tree, report, result.stderr))
    return states


def frozen_optional_file_peer(root, command):
    """npm/cli 7acc3775 load-virtual.js refreshes the linked package in ci."""
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    results = {}
    for source in ("workspace", "file"):
        app = root / source
        owner = app / "owner"
        owner.mkdir(parents=True)
        project = {"name": "root", "version": "1.0.0"}
        if source == "workspace":
            project["workspaces"] = ["owner"]
        else:
            project["dependencies"] = {"owner": "file:owner"}
        old = {"name": "owner", "version": "1.0.0"}
        packages = {"": project, "owner": old,
                    "node_modules/owner": {"link": True, "resolved": "owner"}}
        live = {**old, "peerDependencies": {"peer": "file:peer"},
                "peerDependenciesMeta": {"peer": {"optional": True}}}
        (app / "package.json").write_text(json.dumps(project))
        manifest = owner / "package.json"
        manifest.write_text(json.dumps(live))
        lock = app / "package-lock.json"
        original = json.dumps({"lockfileVersion": 3, "packages": packages}).encode()
        lock.write_bytes(original)
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_update_notifier="false")
        result = subprocess.run(command + ["ci", "--offline", "--ignore-scripts", "--no-audit",
                                            "--no-fund", "--silent"], cwd=app, env=env,
                                capture_output=True, timeout=30)
        assert result.returncode == 0, (source, result)
        assert lock.read_bytes() == original and manifest.read_text() == json.dumps(live)
        hidden = (app / "node_modules/.package-lock.json").read_bytes()
        entry = json.loads(hidden)["packages"]["owner"]
        for key in ("peerDependencies", "peerDependenciesMeta"):
            assert entry[key] == live[key], (source, entry)
        results[source] = (snapshot(app), hidden, result.stdout, result.stderr)
    return results


def funding_output(root, command):
    """Ambiguous funding choices stay on stdout even when JSON is requested."""
    root.mkdir()
    (root / "package.json").write_text(json.dumps({
        "name": "foo", "version": "1.0.0",
        "funding": ["http://example.com/foo", {"type": "Lorem", "url": "http://example.com/bar"}],
    }))
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    outputs = []
    for flags in ([], ["--json"], ["--which=3", "--json"], ["--which=2", "--json"]):
        # nopt accepts a browser command string, even a following --which flag.
        # Bind false explicitly so these cases exercise the selected source.
        result = subprocess.run(command + ["fund", ".", "--browser=false", *flags], cwd=root,
                                env=env, timeout=30, capture_output=True, check=True)
        outputs.append(result.stdout)
    for flags in (["--no-browser", "--which=2", "--json"],
                  ["--no-browser", "--which=3", "--json"],
                  ["--browser", "false", "--which=2"]):
        result = subprocess.run(command + ["fund", ".", *flags], cwd=root, env=env,
                                timeout=30, capture_output=True, check=True)
        outputs.append(result.stdout)
    env["npm_config_prefix"] = str(root / "prefix")
    before = (root / "package.json").read_bytes()
    for alias, code in (("ln", b"ELINKGLOBAL"), ("fund", b"EFUNDGLOBAL")):
        for flags in (("--global", "true", alias), ("-L", "global", alias),
                      (alias, "--no-global", "false"), (alias, "--local", "--global")):
            result = subprocess.run([*command, *flags], cwd=root, env=env,
                                    timeout=30, capture_output=True)
            assert result.returncode == 1 and code in result.stderr, (flags, result)
            assert (root / "package.json").read_bytes() == before
            assert not (root / "node_modules").exists()
    # fund forwards flatOptions to Arborist.loadActual. Only a peer edge
    # reaches this funded package, so legacy-peer-deps changes the report.
    env.pop("npm_config_prefix")
    dep = root / "node_modules/lib"
    dep.mkdir(parents=True)
    (dep / "package.json").write_text(json.dumps({
        "name": "lib", "version": "1.0.0", "funding": "https://example.invalid/lib",
    }))
    (root / "package.json").write_text(json.dumps({
        "name": "app", "version": "1.0.0", "peerDependencies": {"lib": "^1"},
    }))
    for configured, flags, count in (
        (False, [], 1), (False, ["--legacy-peer-deps"], 0),
        (True, [], 0), (True, ["--no-legacy-peer-deps"], 1),
        (True, ["--legacy-peer-deps", "false"], 1),
    ):
        if configured:
            (root / ".npmrc").write_text("legacy-peer-deps=true\n")
        result = subprocess.run([*command, "fund", "--json", *flags], cwd=root, env=env,
                                timeout=30, capture_output=True, check=True)
        report = json.loads(result.stdout)
        assert report["length"] == count, (configured, flags, report)
        outputs.append((report, result.stderr))
    return outputs


def pkg_edits(root, command, registry):
    """Exercise pkg with scoped members and preserve byte-for-byte manifest style."""
    root.mkdir()
    initial = {
        "package.json": b'{\n  "name": "app",\n  "workspaces": ["packages/*"]\n}\n',
        "packages/a/package.json": b'{\r\n\t"name": "@scope/a"\r\n}\r\n',
        "packages/b/package.json": b'{"name":"b"}',
    }
    for name, payload in initial.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(payload)
    env = {**os.environ, "HOME": str(root), "USERPROFILE": str(root),
           "npm_config_offline": "true", "npm_config_registry": registry}
    snapshots = {}
    commands = [
        ["set", 'contributors[].name="Ada"', 'contributors[].name="Bob"',
         'keywords=["tool","test"]', "--workspaces", "--json"],
        ["get", "contributors.name", "keywords", "--workspaces", "--json"],
        ["set", "contributors[0].roles[]=author", "scripts[test.unit]=node a=b",
         "-w", "@scope/a"],
        ["get", "name", "name[01]", "contributors[01].name", "contributors[+1].name",
         "contributors[1].name", "scripts[test.unit]", "-w", "packages/a", "--json"],
        ["delete", "contributors[0]", "keywords[-1]", "-w", "packages/b"],
        ["get", "contributors.name", "keywords", "--workspaces", "--json"],
        ["set", r'notes="one\r\ntwo\tend"', 'title="Ada\'s"', "--json"],
        ["get", "notes", "title"],
        ["set", "--", "--json=plain", "--force=true", "-a=2"],
        ["get", "--json", "--", "--force", "--json", "-a"],
        ["delete", "--", "--json", "--force", "-a"],
        ["delete", "scripts[test.unit]", "contributors[0].roles[0]", "-w", "@scope/a"],
        ["get", "name", "contributors", "scripts", "--workspaces",
         "--include-workspace-root", "--json"],
    ]
    for i, args in enumerate(commands):
        out = subprocess.run(command + ["pkg", *args], cwd=root, env=env,
                             timeout=30, check=True, stdout=subprocess.PIPE)
        if args[0] == "get":
            snapshots[i, "stdout"] = json.loads(out.stdout) if "--json" in args else out.stdout
        for path in initial:
            snapshots[i, path] = (root / path).read_bytes()
        assert not (root / "package-lock.json").exists()
    # npm/cli 7acc3775 pkg.js: single workspace values interpolate with
    # String(), whereas JSON uses binary64 even for integer literals.
    member = root / "packages/b/package.json"
    numbers = b'{"name":"b","small":1e-6,"big":9007199254740993,"list":[1e20,1e21,null,1e-7]}'
    member.write_bytes(numbers)
    for fields in (["small"], ["list"], ["small", "big", "--json"]):
        out = subprocess.run(command + ["pkg", "get", *fields, "-w", "b"], cwd=root, env=env,
                             timeout=30, check=True, stdout=subprocess.PIPE)
        snapshots["numbers", *fields] = out.stdout
        assert member.read_bytes() == numbers, fields
        assert not (root / "package-lock.json").exists()
    # Inspect limits strings in object and multi-field projections. Single
    # strings and JSON go through separate output paths and remain intact.
    manifest = root / "package.json"
    long = "x" * 9999 + "\U0001f680"
    raw = json.dumps({"name": "app", "text": long, "nested": {"value": long},
                      "lines": "x" * 9999 + "\nyz"}).encode()
    manifest.write_bytes(raw)
    for fields in (["text"], ["nested"], ["text", "lines"], ["text", "--json"]):
        out = subprocess.run(command + ["pkg", "get", *fields], cwd=root, env=env,
                             timeout=30, check=True, capture_output=True)
        snapshots["length", *fields] = (out.stdout, out.stderr)
        assert manifest.read_bytes() == raw and not (root / "package-lock.json").exists()
    return snapshots


def init_packages(base, command, registry):
    """Compare disk formatting, console previews and workspace lock metadata."""
    snapshots = {}
    env = {**os.environ, "HOME": str(base), "USERPROFILE": str(base)}
    flags = ["--offline", "--ignore-scripts", "--registry", registry, "--cache", str(base / "cache")]
    for name, source in (
        ("demo", None),
        ("tabbed", b'{\r\n\t"name": "tabbed",\r\n\t"readme": "Inline summary",\r\n'
                   b'\t"readmeFilename": "old.md"\r\n}\r\n'),
        ("compact", b'{"name":"compact","description":"Existing","typings":"index.d.ts"}'),
        ("legacy", b'{"name":"legacy","repositories":["https://example.org/first.git",'
                   b'"https://example.org/second.git"]}'),
        ("array-scripts", b'{"name":"array-scripts","scripts":["./node_modules/.bin/run",0,"test",null]}'),
    ):
        root = base / name
        root.mkdir(parents=True)
        manifest = root / "package.json"
        if source:
            manifest.write_bytes(source)
        (root / "README.md").write_bytes(b"# Demo\n\nFirst\nparagraph.\n\nMore.\n")
        (root / "index.d.ts").touch()
        result = subprocess.run(command + ["init", "-y", *flags], cwd=root, env=env,
                                check=True, stdout=subprocess.PIPE, timeout=30)
        snapshots[name] = manifest.read_bytes()
        # Ignore only the absolute path prefix, keeping all preview whitespace.
        prefix, marker, preview = result.stdout.partition(b"package.json:")
        assert marker and prefix.startswith(b"Wrote to "), result.stdout
        snapshots[name + "-preview"] = preview
    root = base / "demo"
    subprocess.run(command + ["init", "-y", "-w", "packages/lib", *flags], cwd=root, env=env,
                   check=True, stdout=subprocess.PIPE, timeout=30)
    assert (root / "node_modules/lib").resolve() == (root / "packages/lib").resolve()
    for path in ("package.json", "packages/lib/package.json", "package-lock.json",
                 "node_modules/.package-lock.json"):
        snapshots[path] = (root / path).read_bytes()
    # npm/cli 7acc3775 update-workspaces.js explicitly updates the member
    # even when --no-save disables ordinary manifest edits.
    root = base / "no-save"
    root.mkdir()
    (root / "package.json").write_text('{"name":"app","version":"1.0.0"}')
    subprocess.run(command + ["init", "-y", "-w", "packages/lib", "--no-save", *flags],
                   cwd=root, env=env, check=True, capture_output=True, timeout=30)
    member = root / "packages/lib"
    assert (root / "node_modules/lib").resolve(strict=True) == member.resolve()
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    entries = snapshot(root)
    assert "package-lock.json" in entries and "node_modules/.package-lock.json" in entries
    snapshots["no-save-tree"] = entries
    snapshots["no-save-member"] = (member / "package.json").read_bytes()
    return snapshots


def workspaces(root, command):
    root.mkdir()
    (root / "package.json").write_text(json.dumps({
        "name": "app", "version": "1.0.0", "workspaces": ["packages/*"]}))
    for name in ("client", "server", "shared"):
        member = root / "packages" / name
        member.mkdir(parents=True)
        (member / "package.json").write_text(json.dumps({"name": name, "version": "1.2.3"}))
    # Compare permissions, symlink destinations and both lockfiles after
    # every transition, including commands launched inside the member.
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    results = []
    for args in (["install", "shared", "-w", "client", "-w", "server"],
                 ["clean-install"], ["remove", "shared", "--workspace=server"], ["ci"]):
        subprocess.run(command + args + ["--offline", "--ignore-scripts", "--no-audit", "--no-fund"],
                       cwd=root, check=True, timeout=30, stdout=subprocess.PIPE)
        for name in ("client", "server", "shared"):
            path = root / "packages" / name
            assert (root / "node_modules" / name).resolve() == path.resolve()
            results.append(json.loads((path / "package.json").read_text()))
        results.append(json.loads((root / "package-lock.json").read_text()))
        results.append(snapshot(root))
    member = root / "packages" / "server"
    for args in [["install", "shared"], ["uninstall", "shared"]]:
        subprocess.run(command + args + ["--offline", "--ignore-scripts", "--no-audit", "--no-fund"],
                       cwd=member, check=True, timeout=30, stdout=subprocess.PIPE)
        assert not (member / "package-lock.json").exists()
        for path in [member / "package.json", root / "package.json", root / "package-lock.json"]:
            results.append(json.loads(path.read_text()))
        results.append(snapshot(root))
    return results


def preview_reports(root, command):
    """Compare complete dry-run reports without a registry or installed cache."""
    project = root / "app"
    module = project / "node_modules" / "@scope" / "tool"
    module.mkdir(parents=True)
    manifest = {"name": "app", "version": "1.0.0", "dependencies": {"@scope/tool": "2.0.0"}}
    lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
            "packages": {"": manifest, "node_modules/@scope/tool": {
                "version": "2.0.0",
                "resolved": "https://registry.npmjs.org/@scope/tool/-/tool-2.0.0.tgz"}}}
    (project / "package.json").write_text(json.dumps(manifest))
    (project / "package-lock.json").write_text(json.dumps(lock))
    (module / "package.json").write_text(json.dumps({"name": "@scope/tool", "version": "1.0.0"}))
    (project / "node_modules" / "stray").write_text("untouched")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               npm_config_cache=str(root / "cache"))
    for key in ("SystemRoot", "SYSTEMROOT", "COMSPEC", "PATHEXT"):
        if key in os.environ:
            env[key] = os.environ[key]

    def contents():
        return {p.relative_to(project): p.read_bytes() if p.is_file() else None
                for p in project.rglob("*")}

    before = contents()
    reports = {}
    for cmd in ("install", "ci"):
        for flags in ([], ["--package-lock-only=true"]):
            args = [cmd, "--dry-run", "--offline", "--no-audit", "--no-fund",
                    "--ignore-scripts", "--json", "--long", *flags]
            report = json.loads(subprocess.check_output(
                command + args, cwd=project, env=env, timeout=30, text=True))
            assert contents() == before, (command, args)
            for change in report["add"] + report["remove"] + [
                    pair[key] for pair in report["change"] for key in ("from", "to")]:
                path = Path(change["path"])
                assert path.is_absolute(), change
                change["path"] = path.resolve().relative_to(project.resolve()).as_posix()
            reports[cmd, tuple(flags)] = report
    return reports


def workspace_conflict(root, command, registry):
    root.mkdir()
    (root / "package.json").write_text(json.dumps({
        "name": "root", "version": "1.0.0", "workspaces": ["packages/*"]}))
    for member, version in [("a", "1.0.0"), ("b", "2.0.0")]:
        path = root / "packages" / member
        path.mkdir(parents=True)
        (path / "package.json").write_text(json.dumps({
            "name": member, "version": "1.0.0", "dependencies": {"multi": version}}))
    results = []
    for args in [["install"], ["ci", "--offline"], ["install", "--offline"]]:
        output = subprocess.check_output(command + args + [
            "--no-audit", "--no-fund", "--ignore-scripts", "--json",
            "--registry", registry, "--cache", str(root / "cache")],
            env=dict(os.environ, NO_PROXY="127.0.0.1", no_proxy="127.0.0.1"),
            cwd=root, text=True, timeout=40)
        results.append(json.loads(output)["added"])
        for path in ["package-lock.json", "node_modules/.package-lock.json",
                     "node_modules/multi/package.json",
                     "packages/b/node_modules/multi/package.json"]:
            results.append(json.loads((root / path).read_text()))
    return results


def filtered_update(base, command, registry):
    results = {}
    for named in (False, True):
        for flags in [("-w", "a"), ("--no-workspaces",)]:
            root = base / f"{named}-{flags[0]}" / "fixture"
            for loc in ("", "a", "b"):
                target = root / loc
                target.mkdir(parents=True)
                pkg = {"dependencies": {"multi": "^1.0.0"}}
                if loc:
                    pkg.update(name=loc, version="1.0.0")
                else:
                    pkg["workspaces"] = ["a", "b"]
                    if named:
                        pkg["name"] = "host"
                (target / "package.json").write_text(json.dumps(pkg))
            env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                       npm_config_update_notifier="false", NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
            subprocess.check_output(command + [
                "update", "--save", *flags, "--registry", registry, "--cache", str(root / "cache"),
                "--ignore-scripts", "--no-audit", "--no-fund"
            ], cwd=root, env=env, timeout=40)
            packages = json.loads((root / "package-lock.json").read_text())["packages"]
            assert packages["node_modules/multi"]["version"] == "1.0.1"
            results[named, flags] = {loc: (
                json.loads((root / loc / "package.json").read_text())["dependencies"]["multi"],
                packages.get(loc, {}).get("dependencies", {}).get("multi")
            ) for loc in ("", "a", "b")}
    return results


def install_test_scope(home, command):
    """The selected local project must be installed and tested once per alias."""
    root = home / "project"
    root.mkdir(parents=True)
    manifest = {"name": "app", "version": "1.0.0", "scripts": {"test": "echo run >> tested"}}
    (root / "package.json").write_text(json.dumps(manifest))
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home), PREFIX=str(home),
               npm_config_offline="true", npm_config_update_notifier="false", npm_config_audit="false")
    states = []
    for args in (("--global", "false", "it"), ("cit", "--global", "--local"),
                 ("--location", "project", "sit"), ("clean-install-test", "--no-global", "true")):
        subprocess.run([*command, *args, "--ignore-scripts"], cwd=root, env=env,
                       timeout=30, capture_output=True, check=True)
        states.append(((root / "tested").read_bytes(), (root / "package-lock.json").read_bytes()))
    return states


def uninstall_scope(home, command):
    """Only the selected tree may change when unregistering a package."""
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    states = {}
    for i, args in enumerate((("--global", "true", "rm"), ("uninstall", "--no-global=false"),
                              ("--location", "global", "rm"), ("--global", "false", "rm"),
                              ("uninstall", "--global", "--local"))):
        root = home / str(i)
        manifest = {"name": "host", "version": "1.0.0", "dependencies": {"demo": "1.0.0"}}
        for base in (root, root / "lib"):
            child = base / "node_modules/demo"
            child.mkdir(parents=True)
            (child / "package.json").write_text('{"name":"demo","version":"1.0.0"}')
        (root / "package.json").write_text(json.dumps(manifest))
        lock = {"name": "host", "version": "1.0.0", "requires": True, "lockfileVersion": 3,
                "packages": {"": manifest, "node_modules/demo": {"version": "1.0.0"}}}
        (root / "package-lock.json").write_text(json.dumps(lock))
        out = subprocess.run([*command, *args, "--prefix", str(root), "demo", "--ignore-scripts",
                              "--no-audit", "--no-fund"], cwd=root, env=env,
                             timeout=30, capture_output=True, check=True)
        local = (root / "node_modules/demo/package.json").exists()
        global_pkg = (root / "lib/node_modules/demo/package.json").exists()
        assert local != global_pkg, out
        saved = json.loads((root / "package.json").read_text())
        locked = json.loads((root / "package-lock.json").read_text())["packages"]
        assert local == ("demo" in saved.get("dependencies", {})) == ("node_modules/demo" in locked)
        states[args] = (local, global_pkg, saved)
    return states


def rebuild_scope(home, command):
    """Global and local installs share a package name but have different bin directories."""
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_offline="true", npm_config_update_notifier="false")
    outputs = {}
    for i, args in enumerate((("--global", "true", "rb"), ("rebuild", "--no-global=false"),
                              ("-L", "global", "rb"), ("--global", "false", "rebuild"),
                              ("rb", "--global", "--local"), ("rb", "--node-gyp", "--global"))):
        prefix = home / str(i)
        for base in (prefix, prefix / "lib"):
            pkg = base / "node_modules/demo"
            pkg.mkdir(parents=True)
            (pkg / "package.json").write_text('{"name":"demo","version":"1.0.0","bin":"demo.js"}')
            (pkg / "demo.js").write_text("#!/usr/bin/env node\n")
        (prefix / "package.json").write_text('{"name":"root","dependencies":{"demo":"1.0.0"}}')
        out = subprocess.run([*command, *args, "--ignore-scripts", "--prefix", str(prefix), "demo"],
                             cwd=home, env=env, timeout=30, capture_output=True, check=True)
        local = (prefix / "node_modules/.bin/demo").is_file()
        global_bin = (prefix / "bin/demo").is_file()
        assert local != global_bin, (args, local, global_bin)
        outputs[args] = (out.stdout, local, global_bin)
    return outputs


def offline_rebuild(home, command):
    """Exercise a local bin and an explicitly approved marker script without registry access."""
    # Name-only allowScripts entries target the default registry. Both CLIs
    # read the installed package locally and never fetch this lock URL.
    registry = "https://registry.npmjs.org/"
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_update_notifier="false", npm_config_offline="true", npm_config_registry=registry)
    outputs = []
    for ignore, links in (("true", "false"), ("true", "true"), ("false", "false")):
        root = home / f"{ignore}-{links}"
        child = root / "node_modules/demo"
        child.mkdir(parents=True)
        manifest = {"name": "host", "version": "1.0.0", "dependencies": {"demo": "1.0.0"}}
        pkg = {"name": "demo", "version": "1.0.0", "bin": {"demo": "bin.js"},
               "scripts": {"install": "echo ran > marker"}}
        locked = {"version": "1.0.0", "hasInstallScript": True, "bin": pkg["bin"],
                  "resolved": registry + "demo/-/demo-1.0.0.tgz"}
        lock = {"name": "host", "version": "1.0.0", "requires": True, "lockfileVersion": 3,
                "packages": {"": manifest, "node_modules/demo": locked}}
        (root / "package.json").write_text(json.dumps({**manifest, "allowScripts": {"demo": True}}))
        (root / "package-lock.json").write_text(json.dumps(lock))
        (child / "package.json").write_text(json.dumps(pkg))
        (child / "bin.js").write_text("#!/usr/bin/env node\n")
        args = ["--ignore-scripts", ignore, "rb", "--bin-links", links, "--json", "demo"]
        out = subprocess.run(command + args, cwd=root, env=env, timeout=30, capture_output=True)
        assert out.returncode == 0, out
        assert (child / "marker").exists() == (ignore == "false"), out
        assert (root / "node_modules/.bin/demo").exists() == (links == "true"), out
        outputs.append(out.stdout)
    return outputs


def workspace_dedupe(home, command, registry):
    """Compare the ideal public lock against the filtered on-disk and hidden trees."""
    root = home / "app"
    root.mkdir(parents=True)
    manifests = {}
    for name, relative in [("app", ""), ("a", "packages/a"), ("b", "packages/b")]:
        package = {"name": name, "version": "1.0.0", "dependencies": {"demo": "1.0.0"}}
        if name == "app":
            package["workspaces"] = ["packages/*"]
        path = root / relative / "package.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        manifests[path] = (json.dumps(package, indent=2) + "\n").encode()
        path.write_bytes(manifests[path])

    def run(*args):
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_userconfig=str(home / "user.npmrc"),
                   npm_config_globalconfig=str(home / "global.npmrc"),
                   npm_config_update_notifier="false", NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
        return subprocess.check_output(
            [*command, *args, "--registry", registry, "--cache", str(home / "cache"),
             "--no-audit", "--no-fund", "--ignore-scripts"], cwd=root, env=env, timeout=30)

    run("install")
    public = root / "package-lock.json"
    hidden = root / "node_modules/.package-lock.json"
    shared = "node_modules/demo"
    selected = "packages/a/node_modules/demo"
    sibling = "packages/b/node_modules/demo"
    # Duplicate the installed payload and its original source, including the
    # registry URL and integrity. No package code is executed.
    for loc in (selected, sibling):
        shutil.copytree(root / shared, root / loc)
    for path in (public, hidden):
        lock = json.loads(path.read_bytes())
        for loc in (selected, sibling):
            lock["packages"][loc] = lock["packages"][shared]
        lock["packages"] = dict(sorted(lock["packages"].items()))
        path.write_bytes((json.dumps(lock, indent=2) + "\n").encode())
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    before = snapshot(root)
    results = {}
    for args in (("--global", "true", "ddp"), ("find-dupes", "--location", "global"),
                 ("-L", "global", "dedupe"), ("dedupe", "--no-global", "false"),
                 ("find-dupes", "--local", "--global")):
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home), PREFIX=str(home),
                   npm_config_offline="true", npm_config_update_notifier="false")
        out = subprocess.run([*command, *args], cwd=root, env=env, capture_output=True, timeout=30)
        assert out.returncode == 1 and b"EDEDUPEGLOBAL" in out.stderr, (args, out)
        assert snapshot(root) == before, "global rejection changed installation"
    for key, value, flag in (("npm_config_global", "true", "--local"),
                             ("npm_config_location", "global", "--location=project")):
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home), PREFIX=str(home),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   npm_config_registry=registry, npm_config_cache=str(home / "cache"),
                   npm_config_audit="false", npm_config_fund="false")
        env[key] = value
        out = subprocess.run([*command, "find-dupes", flag, "--json", "--ignore-scripts"],
                             cwd=root, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0, (key, flag, out)
        assert snapshot(root) == before, "explicit local override changed installation"
    for args in (("--global", "false", "find-dupes"), ("-L", "project", "ddp"),
                 ("find-dupes", "--global", "--local")):
        report = json.loads(run(*args, "-w", "a", "--json", "--dry-run"))
        assert report["removed"] == len(report["remove"]) == 1, report
        assert snapshot(root) == before, "preview changed installation"
    for action in ("find-dupes", "ddp", "dedupe"):
        opts = ["--offline", "--dry-run", "true", "--json", "true"] if action == "ddp" else ["--json"]
        report = json.loads(run(action, "-w", "a", *opts))
        assert report["removed"] == len(report["remove"]) == 1, report
        removal = report["remove"][0]
        removal["path"] = Path(removal["path"]).relative_to(root.resolve()).as_posix()
        assert removal == {"name": "demo", "version": "1.0.0", "path": selected}, report
        after = snapshot(root)
        if action != "dedupe":
            assert after == before, "preview modified the installation or a lock"
        else:
            assert not os.path.lexists(root / selected)
            for loc in (shared, sibling):
                for key in (loc, f"{loc}/package.json", f"{loc}/lib/index.js"):
                    assert after[key] == before[key], key
            # npm saves the full ideal lock, then restores unselected actual
            # packages before serializing node_modules/.package-lock.json.
            ideal = json.loads(public.read_bytes())["packages"]
            actual = json.loads(hidden.read_bytes())["packages"]
            assert selected not in ideal and sibling not in ideal, ideal
            assert selected not in actual and actual[sibling] == actual[shared] == ideal[shared], actual
        for path, raw in manifests.items():
            assert path.read_bytes() == raw, path
        results[action] = report, public.read_bytes(), hidden.read_bytes(), after
    return results


def compare_prune_lock_only(base):
    """Keep installed payloads and bins intact while npm refreshes the locks."""
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    results = {}
    for label, command in (("npm", oracle), ("mod", [binary])):
        root = base / label
        modules = root / "node_modules"
        (modules / "unused").mkdir(parents=True)
        (modules / ".bin").mkdir()
        (modules / ".bin/unused").write_bytes(b"keep")
        (modules / "unused/index.js").write_bytes(b"module.exports = 1")
        owner = {"name": "fixture", "version": "1.0.0"}
        (root / "package.json").write_text(json.dumps(owner))
        (modules / "unused/package.json").write_text(json.dumps(dict(owner, name="unused")))
        public = root / "package-lock.json"
        lock = {**owner, "lockfileVersion": 3, "requires": True,
                "packages": {"": owner, "node_modules/unused": {"version": "1.0.0"}}}
        public.write_text(json.dumps(lock, indent=2) + "\n")
        (modules / ".package-lock.json").write_text(json.dumps({**lock, "packages": {}}))
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_update_notifier="false")
        before = snapshot(root)
        for dry in ("true", "false"):
            report = json.loads(subprocess.check_output(
                [*command, "prune", "--offline", "--package-lock-only", "--json",
                 "--no-fund", "--no-audit", "--ignore-scripts", f"--dry-run={dry}"],
                cwd=root, env=env, timeout=30))
            after = snapshot(root)
            assert report["removed"] == 0, report
            assert (after == before) == (dry == "true"), (label, dry, before, after)
            locks = ("package-lock.json", "node_modules/.package-lock.json")
            assert after == {**before, **{key: after[key] for key in locks}}, after
            if dry == "false":
                assert list(json.loads(public.read_text())["packages"]) == [""]
                assert not json.loads((modules / ".package-lock.json").read_text())["packages"]
            if label == "npm":
                results[dry] = report, after
            else:
                assert (report, after) == results[dry], (dry, report, after, results[dry])


def workspace_prune(home, command, registry, state):
    """Prune one workspace offline without removing other extraneous nodes."""
    root = home / "app"
    root.mkdir(parents=True)
    manifests = {}
    for name in ("app", "a", "b"):
        location = root if name == "app" else root / "packages" / name
        location.mkdir(parents=True, exist_ok=True)
        manifest = {"name": name, "version": "1.0.0"}
        if name == "app":
            manifest["workspaces"] = ["packages/*"]
        path = location / "package.json"
        manifests[path] = (json.dumps(manifest, indent=2) + "\n").encode()
        path.write_bytes(manifests[path])

    def run(*args):
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_userconfig=str(home / "user.npmrc"),
                   npm_config_globalconfig=str(home / "global.npmrc"),
                   npm_config_update_notifier="false")
        subprocess.run([*command, *args, "--registry", registry, "--cache", str(home / "cache"),
                        "--offline", "--ignore-scripts", "--no-audit", "--no-fund"],
                       cwd=root, env=env, timeout=30, check=True, stdout=subprocess.PIPE)

    run("install")
    if state == "missing":
        (root / "node_modules/.package-lock.json").unlink()
    orphans = {}
    for name, owner in [("root", root), ("a", root / "packages/a"), ("b", root / "packages/b")]:
        loc = owner / "node_modules" / f"{name}-orphan"
        loc.mkdir(parents=True)
        raw = json.dumps({"name": loc.name, "version": "1.0.0"}).encode()
        (loc / "package.json").write_bytes(raw)
        orphans[name] = loc, raw

    run("--dry-run", "true", "prune", "-w", "a", "--json", "true")
    for loc, raw in orphans.values():
        assert (loc / "package.json").read_bytes() == raw, loc
    run("prune", "-w", "a")
    for name, (loc, raw) in orphans.items():
        if name == "a":
            assert not os.path.lexists(loc), loc
        else:
            assert (loc / "package.json").read_bytes() == raw, loc
    for name in ("a", "b"):
        assert (root / "node_modules" / name).resolve(strict=True) == (root / "packages" / name).resolve()
    for path, raw in manifests.items():
        assert path.read_bytes() == raw, path
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    return ((root / "package-lock.json").read_bytes(),
            (root / "node_modules/.package-lock.json").read_bytes(), snapshot(root))


def dedupe_chain(home, command, registry, operation):
    """A valid shadowing copy must survive install until explicitly deduplicated."""
    root = home / "app"
    root.mkdir(parents=True)
    manifest = {"name": "app", "version": "1.0.0",
                "dependencies": {"prune-consumer": "1", "prune-parent": "1.0.1"}}
    consumer = "node_modules/prune-consumer"
    duplicate = consumer + "/node_modules/prune-parent"
    branch = duplicate + "/node_modules/prune-branch"
    leaf = branch + "/node_modules/prune-leaf"
    shared = {"version": "1.0.0", "resolved": registry + "demo.tgz",
              "integrity": "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode()}
    survivors = {
        "node_modules/demo": shared,
        consumer: prune_entry(registry, "prune-consumer", "1.0.0"),
        "node_modules/prune-parent": prune_entry(registry, "prune-parent", "1.0.1"),
    }
    initial = {**survivors, duplicate: prune_entry(registry, "prune-parent", "1.0.0"),
               branch: prune_entry(registry, "prune-branch", "1.0.0"),
               leaf: prune_entry(registry, "prune-leaf", "1.0.0")}
    lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
            "packages": {"": manifest, **dict(sorted(initial.items()))}}
    public = root / "package-lock.json"
    hidden = root / "node_modules/.package-lock.json"
    public.write_bytes((json.dumps(lock, indent=2) + "\n").encode())
    package = root / "package.json"
    original = (json.dumps(manifest, indent=2) + "\n").encode()
    package.write_bytes(original)
    env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
               npm_config_userconfig=str(home / "user.npmrc"),
               npm_config_globalconfig=str(home / "global.npmrc"),
               npm_config_update_notifier="false", NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
    options = ["--registry", registry, "--cache", str(home / "cache"),
               "--no-audit", "--no-fund", "--ignore-scripts"]
    results = []
    for args in [("install",), operation, ("ci", "--offline")]:
        subprocess.run([*command, *args, *options], cwd=root, env=env, timeout=40,
                       check=True, stdout=subprocess.PIPE)
        expected = initial if args == ("install",) else survivors
        assert package.read_bytes() == original, args
        for path, entries in [(public, {"": manifest, **expected}), (hidden, expected)]:
            actual = json.loads(path.read_bytes())["packages"]
            assert actual == entries, (args, path.name, actual, entries)
        files = {p.relative_to(root).as_posix(): p.read_bytes()
                 for p in (root / "node_modules").rglob("*") if p.is_file() and p != hidden}
        assert set(files) == {f"{loc}/{file}" for loc in expected
                              for file in ("package.json", "lib/index.js")}, (args, sorted(files))
        for loc, entry in expected.items():
            assert json.loads(files[f"{loc}/package.json"])["version"] == entry["version"], loc
        if args != ("install",):
            for loc in (duplicate, branch, leaf):
                assert not (root / loc).exists(), (args, loc)
        results.append((public.read_bytes(), hidden.read_bytes(), files))
    return results


def named_peer_update(base, command, registry):
    """Only peer consumers request multi; no root dependency can trigger the update."""
    def entry(filename, blob, version="1.0.0", **fields):
        return {"version": version, "resolved": registry + filename,
                "integrity": "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode(),
                **fields}

    cases = [(strategy, prefer, None, "1.0.1")
             for strategy in ("hoisted", "nested", "shallow") for prefer in (False, True)]
    # DepsQueue visits peer-broad before peer-consumer. The registry's latest
    # 2.0.0 conflicts with the latter, which can still upgrade to 1.0.1.
    cases.extend([
        ("hoisted", False, "peer-compatible", "1.0.1"),
        ("hoisted", False, "peer-broad", "1.0.1"),
        ("hoisted", False, "peer-pin", "1.0.0"),
    ])
    results = {}
    for strategy, prefer, other, wanted in cases:
        participants = sorted(["peer-consumer", other] if other else ["peer-consumer"])
        manifest = {"name": "app", "version": "1.0.0",
                    "dependencies": {name: "1" for name in participants}}
        packages = {"": manifest, "node_modules/multi": entry(
            "multi-1.0.0.tgz", multi["1.0.0"], peer=True)}
        for name in participants:
            packages[f"node_modules/{name}"] = entry(
                f"{name}.tgz", consumers[name], peerDependencies={"multi": peer_ranges[name]})
        lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3,
                "requires": True, "packages": packages}
        home = base / f"{strategy}-{prefer}-{other}"
        root = home / "app"
        root.mkdir(parents=True)
        (root / "package.json").write_text(json.dumps(manifest))
        public = root / "package-lock.json"
        public.write_text(json.dumps(lock, indent=2) + "\n")
        for rc in ("user.npmrc", "global.npmrc"):
            (home / rc).write_text("")
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_userconfig=str(home / "user.npmrc"),
                   npm_config_globalconfig=str(home / "global.npmrc"),
                   npm_config_update_notifier="false", NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
        options = ["--registry", registry, "--cache", str(home / "cache"),
                   "--install-strategy", strategy, "--no-audit", "--no-fund", "--ignore-scripts"]
        if prefer:
            options.append("--prefer-dedupe")
        for args, version in [(("ci",), "1.0.0"), (("update", "multi"), wanted),
                              (("ci", "--offline"), wanted)]:
            subprocess.run([*command, *args, *options], cwd=root, env=env, timeout=40,
                           check=True, stdout=subprocess.PIPE)
            key = strategy, prefer, other, args
            assert json.loads((root / "package.json").read_text()) == manifest, key
            modules = root / "node_modules"
            visible = public.read_bytes()
            hidden = (modules / ".package-lock.json").read_bytes()
            files = {path.relative_to(modules).as_posix(): path.read_bytes()
                     for path in modules.rglob("*") if path.is_file() and path.name != ".package-lock.json"}
            for document in (visible, hidden):
                table = json.loads(document)["packages"]
                meta = table["node_modules/multi"]
                expected = entry(f"multi-{version}.tgz", multi[version], version, peer=True)
                assert meta == expected, (key, meta, expected)
                for name in participants:
                    loc = f"node_modules/{name}"
                    assert table[loc] == packages[loc], (key, loc, table[loc])
            assert json.loads(files["multi/package.json"])["version"] == version, key
            for name in participants:
                pkg = json.loads(files[f"{name}/package.json"])
                assert pkg["peerDependencies"] == {"multi": peer_ranges[name]}, (key, pkg)
                assert not (modules / name / "node_modules/multi").exists(), (key, name)
            if other:
                # Resolve from each participant without executing its package code.
                paths = subprocess.check_output(["node", "-e", """
                    const { createRequire } = require('node:module')
                    const { resolve } = require('node:path')
                    for (const name of process.argv.slice(1)) {
                      const req = createRequire(resolve('node_modules', name, 'package.json'))
                      console.log(req.resolve('multi/package.json'))
                    }
                """, *participants], cwd=root, env=env, timeout=10, text=True).splitlines()
                assert paths == [str((modules / "multi/package.json").resolve())] * len(participants), (key, paths)
            results[key] = visible, hidden, files
    return results


def repair(root, command, registry):
    root.mkdir()
    manifest = {"name": "app", "version": "1.0.0", "dependencies": {"multi": "^1.0.0"}}
    old = {"version": "1.0.0", "resolved": registry + "multi-1.0.0.tgz",
           "integrity": "sha512-" + base64.b64encode(hashlib.sha512(multi["1.0.0"]).digest()).decode()}
    lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3,
            "requires": True, "packages": {"": manifest, "node_modules/multi": old}}
    (root / "package.json").write_text(json.dumps(manifest))
    path = root / "package-lock.json"
    path.write_text(json.dumps(lock))
    subprocess.run(command + ["audit", "fix", "--registry", registry,
                              "--cache", str(root / "cache"), "--ignore-scripts"],
                   cwd=root, check=True, timeout=30, stdout=subprocess.PIPE)
    assert json.loads((root / "package.json").read_text()) == manifest
    assert json.loads((root / "node_modules/multi/package.json").read_text())["version"] == "1.0.1"
    snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
    fixed = snapshot(root)
    assert "node_modules/.package-lock.json" in fixed
    subprocess.run(command + ["ci", "--offline", "--registry", registry, "--no-audit",
                              "--no-fund", "--cache", str(root / "cache"), "--ignore-scripts"],
                   cwd=root, check=True, timeout=30, stdout=subprocess.PIPE)
    replay = snapshot(root)
    assert replay == fixed, (fixed, replay)
    return json.loads(path.read_text()), fixed, replay


def pack(root, command):
    root.mkdir()
    (root / "lib").mkdir()
    (root / "package.json").write_bytes(b'{"name":"@team/test","version":"1.0.0","bin":"bin.js"}\n')
    for path in ["README.md", "bin.js", "lib/test.js", "a" * 104 + ".txt", "\u65e5\u672c\u8a9e.txt", "file10.js", "file2.js"]:
        (root / path).write_bytes(b"hello\n")
    preview = subprocess.check_output(command + ["--pack-destination", ".", "--dry-run", "true",
                                                "pack", "--json", "true", "--ignore-scripts", "true"],
                                     cwd=root, timeout=30)
    assert not list(root.glob("*.tgz"))
    output = subprocess.check_output(command + ["pack", "--json", "--ignore-scripts"],
                                     cwd=root, timeout=30)
    report = json.loads(output)
    assert json.loads(preview) == report
    assert list(report) == ["@team/test"]
    info = report["@team/test"]
    assert info["filename"] == "team-test-1.0.0.tgz"
    blob = (root / info["filename"]).read_bytes()
    # Verify each digest and compare the complete gzip stream, including headers.
    assert info.pop("size") == len(blob)
    assert info.pop("shasum") == hashlib.sha1(blob).hexdigest()
    assert info.pop("integrity") == "sha512-" + base64.b64encode(hashlib.sha512(blob).digest()).decode()
    return report, blob


with tempfile.TemporaryDirectory() as d, ThreadingHTTPServer(("127.0.0.1", 0), Registry) as srv:
    expected = preview_reports(Path(d) / "npm-preview", oracle)
    found = preview_reports(Path(d) / "mod-preview", [binary])
    assert expected == found, (expected, found)
    print("Offline install and ci dry-run reports matched npm")
    assert pack(Path(d) / "npm-pack", oracle) == pack(Path(d) / "mod-pack", [binary])
    print("Pack metadata, archive digests and gzip byte comparison passed")
    # Compare the public command vocabulary without invoking destructive
    # commands. A successful help lookup does not imply behavior parity.
    cmd_list = Path(oracle[1]).parents[1] / "lib" / "utils" / "cmd-list.js"
    names = json.loads(subprocess.check_output(
        ["node", "-p", "JSON.stringify(require(process.argv[1]).commands)", str(cmd_list)],
        text=True))
    for name in names:
        help_text = subprocess.check_output([binary, "help", name], cwd=d, text=True, timeout=5)
        assert f"mod {name}" in help_text, (name, help_text)
    print(f"Resolved local help for {len(names)} npm commands")
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{srv.server_port}/demo.tgz"
    registry_read_headers()
    expected = exercise(Path(d) / "npm", oracle, url)
    found = exercise(Path(d) / "mod", [binary], url)
    for i, (actual, wanted) in enumerate(zip(found, expected, strict=True)):
        assert actual == wanted, (i, actual, wanted)
    expected = workspaces(Path(d) / "npm-workspaces", oracle)
    found = workspaces(Path(d) / "mod-workspaces", [binary])
    for i, (actual, wanted) in enumerate(zip(found, expected, strict=True)):
        assert actual == wanted, (i, actual, wanted)
    registry = url.rsplit("/", 1)[0] + "/"
    offline_cache_interop(Path(d) / "cache-replay", registry)
    print("Matched offline trees from independent cache copies with and without lockfiles")
    def compare_workspace_urls(root):
        root.mkdir()
        expected = workspace_commands(root / "npm-workspace-urls", oracle)
        found = workspace_commands(root / "mod-workspace-urls", [binary])
        assert found == expected, (found, expected)
        print("Matched npm workspace URL commands and exec directory selection")

    def compare_workspace_scripts(root):
        root.mkdir()
        expected = run_workspace_scripts(root / "npm-run", oracle, registry)
        found = run_workspace_scripts(root / "mod-run", [binary], registry)
        for actual, wanted in zip(found, expected, strict=True):
            assert actual == wanted, (actual, wanted)
        print("Matched npm run missing scripts, workspace order and forwarded arguments")

    def compare_child_argv(root):
        root.mkdir()
        expected = offline_argv(root / "npm-argv", oracle, registry)
        found = offline_argv(root / "mod-argv", [binary], registry)
        compare_offline_argv(expected, found)
        print("Matched offline run and exec command operands and forwarded arguments")

    # Only these isolated offline fixtures can overlap. Registry installs
    # below observe shared request state and must remain ordered.
    compare_group("Workspace commands", d, (
        (compare_child_argv, "child-argv"),
        (compare_workspace_urls, "workspace-urls"),
        (compare_workspace_scripts, "workspace-scripts"),
    ))
    registry_exec(Path(d) / "registry-exec", registry)
    registry_install_prefixes(Path(d) / "registry-install", registry)
    if os.name != "nt":
        directory_exec(Path(d) / "exec-dir", oracle, binary)
    command_help(Path(d) / "usage", oracle, binary)
    print("Matched npm command help and verified native support guidance")
    def compare_config_scope(root):
        expected = config_scope(root / "npm-config-scope", oracle)
        found = config_scope(root / "mod-config-scope", [binary])
        assert found == expected, (found, expected)
        print("Matched npm isolated config and set file selection")

    def compare_config_listing(root):
        root.mkdir()
        config_listing(root / "npm-listing", oracle)
        config_listing(root / "mod-listing", [binary])
        print("Matched npm config get and list output modes")

    def compare_prefix_paths(root):
        expected = prefix_paths(root, oracle)
        found = prefix_paths(root, [binary])
        assert found == expected, (found, expected)
        print("Matched npm root and prefix global and location options")

    def compare_local_diffs(root):
        expected = local_diffs(root, oracle)
        found = local_diffs(root, [binary])
        assert found == expected, (found, expected)
        print("Matched npm local diff option parsing and file names")

    compare_group("Local config and paths", d, (
        (compare_prefix_paths, "paths"),
        (compare_config_scope, "config-files"),
        (compare_local_diffs, "diff-options"),
        (compare_config_listing, "config-listings"),
    ))

    # Keep commands that mutate the same manifest in one task. Run independent
    # roots in pairs, with the same worker cap and failure reporting as config.
    def compare_inspection(root):
        expected = inherited_inspection(root, oracle)
        found = inherited_inspection(root, [binary])
        for key, report in expected.items():
            assert found[key] == report, (key, found[key], report)
        print("Matched npm inherited global and explicit local inspection reports")

    def compare_query(root):
        expected = query_scope(root, oracle)
        found = query_scope(root, [binary])
        for key, report in expected.items():
            assert found[key] == report, (key, found[key], report)
        print("Matched npm query inventories and explain dependency reports across scopes")

    def compare_directories(root):
        expected = list_directory_packages(root, oracle)
        found = list_directory_packages(root, [binary])
        for key, report in expected.items():
            assert found[key] == report, (key, found[key], report)
        print("Matched npm directory and workspace link validation")

    def compare_outdated(root):
        expected = outdated_output(root, oracle, registry)
        found = outdated_output(root, [binary], registry)
        for key, report in expected.items():
            assert found[key] == report, (key, found[key], report)
        print("Matched npm outdated explicit flags and report formats")

    def compare_saved_link(root):
        for version in (3, 2, 1):
            expected = saved_local_link(root / f"npm-{version}", oracle, version)
            found = saved_local_link(root / f"mod-{version}", [binary], version)
            assert found == expected, (version, found, expected)
        print("Matched local link publication, manifest and both lockfiles")

    def compare_optional_peer(root):
        root.mkdir()
        expected = frozen_optional_file_peer(root / "npm-optional-peer", oracle)
        found = frozen_optional_file_peer(root / "mod-optional-peer", [binary])
        assert found == expected, (found, expected)
        print("Matched frozen file and workspace links with absent optional file peers")

    def compare_funding(root):
        root.mkdir()
        expected = funding_output(root / "npm-fund", oracle)
        found = funding_output(root / "mod-fund", [binary])
        assert found == expected, (found, expected)
        print("Matched selected and ambiguous npm funding output")

    def compare_pkg(root):
        root.mkdir()
        expected = pkg_edits(root / "npm-pkg", oracle, registry)
        found = pkg_edits(root / "mod-pkg", [binary], registry)
        for key, wanted in expected.items():
            assert found[key] == wanted, (key, found[key], wanted)
        print("Matched npm pkg edits and projections across scoped and unscoped workspaces")

    def compare_init(root):
        root.mkdir()
        expected = init_packages(root / "npm-init", oracle, registry)
        found = init_packages(root / "mod-init", [binary], registry)
        for path, wanted in expected.items():
            assert found[path] == wanted, (path, found[path], wanted)
        print("Matched npm init manifest, preview, workspace links and both lockfiles")

    compare_group("Inspection and manifests", d, (
        (compare_inspection, "inspection"),
        (compare_query, "query-scope"),
        (compare_directories, "list-directories"),
        (compare_outdated, "outdated"),
        (compare_pkg, "pkg"),
        (compare_init, "init"),
        (compare_funding, "fund"),
        (compare_optional_peer, "optional-peer"),
        (compare_saved_link, "saved-link"),
    ))
    # Keep each pair serial, with separate HOME and prefix directories
    # for each client. These cases need neither the registry nor its log.
    def compare_install_scope(root):
        expected = install_test_scope(root / "npm-test-scope", oracle)
        found = install_test_scope(root / "mod-test-scope", [binary])
        assert found == expected, (found, expected)
        print("Matched npm install-test aliases, test executions and lockfiles")

    def compare_uninstall_scope(root):
        expected = uninstall_scope(root / "npm-uninstall-scope", oracle)
        found = uninstall_scope(root / "mod-uninstall-scope", [binary])
        assert found == expected, (found, expected)
        print("Matched npm global and local uninstall scope and manifest retention")

    def compare_rebuild_scope(root):
        expected = rebuild_scope(root / "npm-rebuild-scope", oracle)
        found = rebuild_scope(root / "mod-rebuild-scope", [binary])
        assert found == expected, (found, expected)
        print("Matched npm global and local rebuild bin placement")

    def compare_offline_rebuild(root):
        expected = offline_rebuild(root / "npm-rebuild", oracle)
        found = offline_rebuild(root / "mod-rebuild", [binary])
        assert found == expected, (found, expected)
        print("Matched offline rebuild bin links, approved scripts and stdout")

    compare_group("Offline installation scopes", d, (
        (compare_install_scope, "install-test"),
        (compare_prune_lock_only, "lock-only-prune"),
        (prefixed_directory_requests, "directory-requests"),
        (compact_project_locks, "lock-format"),
        (compare_uninstall_scope, "uninstall"),
        (compare_rebuild_scope, "rebuild-scope"),
        (compare_offline_rebuild, "offline-rebuild"),
    ))
    expected = workspace_dedupe(Path(d) / "npm-workspace-dedupe", oracle, registry)
    found = workspace_dedupe(Path(d) / "mod-workspace-dedupe", [binary], registry)
    for action, reference in expected.items():
        fields = ("report", "public lock", "hidden lock", "installed paths")
        for label, actual, wanted in zip(fields, found[action], reference, strict=True):
            assert actual == wanted, (action, label, actual, wanted)
    print("Matched npm find-dupes and dedupe -w a, preserving the shared root and sibling payloads")
    for state in ("stale", "missing"):
        expected = workspace_prune(Path(d) / f"npm-prune-{state}", oracle, registry, state)
        found = workspace_prune(Path(d) / f"mod-prune-{state}", [binary], registry, state)
        for label, actual, reference in zip(("public lock", "hidden lock", "installed paths"),
                                            found, expected, strict=True):
            assert actual == reference, (state, label, actual, reference)
        print(f"Matched offline npm prune -w a with {state} hidden lock and unselected orphans")
    expected = workspace_conflict(Path(d) / "npm-conflict", oracle, registry)
    found = workspace_conflict(Path(d) / "mod-conflict", [binary], registry)
    for i, (actual, wanted) in enumerate(zip(found, expected, strict=True)):
        assert actual == wanted, (i, actual, wanted)
    multi["1.0.1"] = archive("multi", "1.0.1")

    def compare_duplicate_chains(base):
        base.mkdir()
        # The same valid graph exercises two independent paths. An explicit
        # exact install re-places the root version even though it already matches.
        for operation in [("dedupe",), ("install", "prune-parent@1.0.1", "--save-exact")]:
            label = "chain-" + operation[0]
            expected = dedupe_chain(base / ("npm-" + label), oracle, registry, operation)
            found = dedupe_chain(base / ("mod-" + label), [binary], registry, operation)
            for step, actual, reference in zip(("install", operation, "ci --offline"),
                                               found, expected, strict=True):
                assert actual == reference, (label, step, actual, reference)
            print("Matched npm duplicate subtree removal and shared dependency retention:", *operation)

    def compare_peer_updates(base):
        base.mkdir()
        expected = named_peer_update(base / "npm-peer-update", oracle, registry)
        found = named_peer_update(base / "mod-peer-update", [binary], registry)
        for key, wanted in expected.items():
            labels = ("package-lock.json", "node_modules/.package-lock.json", "installed files")
            for label, actual, reference in zip(labels, found[key], wanted, strict=True):
                assert actual == reference, (key, label, actual, reference)
        print("Matched npm named peer updates, byte-identical locks and replay for six placements and three shared providers")

    def compare_audit_repair(base):
        base.mkdir()
        expected = repair(base / "npm-repair", oracle, registry)
        found = repair(base / "mod-repair", [binary], registry)
        assert found == expected, (found, expected)
        print("Matched audit fix and offline replay including all installed files and both locks")

    def compare_filtered_ranges(base):
        base.mkdir()
        expected = filtered_update(base / "npm-filtered", oracle, registry)
        found = filtered_update(base / "mod-filtered", [binary], registry)
        assert found == expected, (found, expected)
        print("Matched npm workspace ranges for all four filtered updates")

    def compare_distribution_fields(base):
        base.mkdir()
        snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
        installs = {}

        def compare_install(label, project, step):
            state = snapshot(project)
            assert "node_modules/.package-lock.json" in state, (label, step)
            if label == "npm":
                installs[step] = state
            else:
                assert state == installs[step], (step, state, installs[step])

        for label, command in [("npm", oracle), ("mod", [binary])]:
            project = base / (label + "-omit-resolved")
            project.mkdir()
            (project / "package.json").write_text('{"name":"app","version":"1.0.0"}')
            options = ["--registry", registry, "--cache", str(project / "cache"),
                       "--ignore-scripts", "--no-audit", "--no-fund"]
            subprocess.run(command + ["install", "multi@1.0.0", "--omit-lockfile-registry-resolved"]
                           + options, cwd=project, check=True, timeout=30, stdout=subprocess.PIPE)
            path = project / "package-lock.json"
            saved = json.loads(path.read_text())
            meta = saved["packages"]["node_modules/multi"]
            assert "resolved" not in meta and meta["integrity"].startswith("sha512-")
            if label == "npm":
                reference = saved
            else:
                assert saved == reference, (saved, reference)
            compare_install(label, project, "omit resolved install")
            # Prime the metadata representation requested by ci separately from install.
            subprocess.run(command + ["ci"] + options, cwd=project, check=True,
                           timeout=30, stdout=subprocess.PIPE)
            compare_install(label, project, "omit resolved ci")
            subprocess.run(command + ["ci", "--offline"] + options, cwd=project, check=True,
                           timeout=30, stdout=subprocess.PIPE)
            assert json.loads(path.read_text()) == saved
            compare_install(label, project, "omit resolved offline")
        # Distribution fields may both be absent in an npm-generated lock.
        for label, command in [("npm", oracle), ("mod", [binary])]:
            project = base / (label + "-minimal")
            project.mkdir()
            root = {"name": "app", "version": "1.0.0", "dependencies": {"multi": "*"}}
            lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
                    "packages": {"": root, "node_modules/multi": {"version": "1.0.0"}}}
            (project / "package.json").write_text(json.dumps(root))
            path = project / "package-lock.json"
            path.write_text(json.dumps(lock))
            for extra in [[], ["--prefer-offline"], ["--offline"]]:
                subprocess.run(command + ["ci", "--registry", registry, "--ignore-scripts", "--no-audit",
                               "--cache", str(project / "cache")] + extra, cwd=project,
                               check=True, timeout=30, stdout=subprocess.PIPE)
                assert path.read_text() == json.dumps(lock)
                assert json.loads((project / "node_modules/multi/package.json").read_text())["version"] == "1.0.0"
                compare_install(label, project, ("minimal", *extra))
        print("Matched installed files and both locks in six installs with missing distribution metadata")

    # All five cases use separate projects and caches. Publish the patch
    # version above before starting either worker. Keep the shared registry
    # read-only until both workers finish, including offline replays.
    compare_group("Registry installs and replays", d, (
        (compare_peer_updates, "peer-updates"),
        (compare_duplicate_chains, "duplicate-chains"),
        (compare_distribution_fields, "distribution-fields"),
        (compare_audit_repair, "audit-repair"),
        (compare_filtered_ranges, "filtered-ranges"),
    ))

    # An explicit global prefix owns top-level bins. Exercise both
    # implementations independently without writing into the user's prefix.
    global_bins = {}
    for label, command in [("npm", oracle), ("mod", [binary])]:
        home = Path(d) / (label + "-global-rebuild")
        project = home / "project"
        project.mkdir(parents=True)
        (project / "package.json").write_text('{"name":"host","version":"1.0.0"}')
        (project / ".npmrc").write_text("dangerously-allow-all-scripts=true\n")
        isolated = project / "isolated"
        modules = (isolated if os.name == "nt" else isolated / "lib") / "node_modules"
        for name, extra in [("a", {"bin": "index.js"}),
                            ("canvas", {"scripts": {"install": "echo install > ran"}})]:
            pkg = modules / name
            pkg.mkdir(parents=True)
            (pkg / "package.json").write_text(json.dumps({"name": name, "version": "1.0.0", **extra}))
        entry = modules / "a/index.js"
        entry.write_text("#!/usr/bin/env node\n")
        env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                   npm_config_offline="true", npm_config_audit="false",
                   npm_config_update_notifier="false")
        output = subprocess.run(command + ["rebuild", "--global", "--prefix", str(isolated)],
                                cwd=project, env=env, check=True, timeout=30,
                                capture_output=True, text=True)
        assert output.stdout.strip() == "rebuilt dependencies successfully", output
        assert not (modules / "canvas/ran").exists(), label
        assert not (project / "node_modules").exists(), label
        candidates = ["a", "a.cmd", "a.ps1"] if os.name == "nt" else ["bin/a"]
        global_bins[label] = [name for name in candidates if (isolated / name).is_file()]
        assert not (modules / ".bin/a").exists(), label
        if os.name != "nt":
            assert (isolated / "bin/a").is_symlink()
            assert (isolated / "bin/a").resolve() == entry.resolve(), label
    assert global_bins["npm"] == global_bins["mod"] == candidates, global_bins
    print("isolated --global --prefix rebuild matched npm", global_bins["npm"])

    prefix = Path(d) / "global"
    def global_run(*args):
        subprocess.run([binary, *args, "-g", "--prefix", str(prefix), "--registry", registry,
                        "--cache", str(Path(d) / "cache"), "--ignore-scripts"],
                       cwd=d, check=True, timeout=30, stdout=subprocess.PIPE)
    installed = (prefix if os.name == "nt" else prefix / "lib") / "node_modules/multi/package.json"
    global_run("install", "multi@1.0.0")
    global_run("update", "multi", "--dry-run")
    assert json.loads(installed.read_text())["version"] == "1.0.0"
    global_run("update", "multi")
    assert json.loads(installed.read_text())["version"] == "2.0.0"
    global_run("rm", "multi")
    assert not installed.exists()
    global_run("install", "multi@1.0.0")
    global_run("update", "--dry-run")
    assert json.loads(installed.read_text())["version"] == "1.0.0"
    global_run("update")
    assert json.loads(installed.read_text())["version"] == "2.0.0"
    srv.shutdown()
    unknown_cli_options(Path(d) / "cli-options", oracle, binary)
    print("pkg get, clean install, offline replay, lock mismatch and workspace edits passed")
