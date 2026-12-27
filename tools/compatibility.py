"""Exercise the Rust CLI against a real npm release and a local HTTP registry."""
import base64
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

binary = str(Path(sys.argv[1]).resolve())
oracle = ["node", str(Path(sys.argv[2]).resolve())]
if subprocess.check_output(oracle + ["--version"], text=True).strip() != "12.2.3":
    raise RuntimeError("Expected npm 12.2.3")


def archive(package="demo", version="1.0.0"):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tgz:
        for name, data in [
            ("package.json", json.dumps({"name": package, "version": version}).encode()),
            ("lib/index.js", b"module.exports = 42;"),
        ]:
            entry = tarfile.TarInfo("package/" + name)
            entry.size = len(data)
            tgz.addfile(entry, io.BytesIO(data))
    return buf.getvalue()


data = archive()
multi = {version: archive("multi", version) for version in ("1.0.0", "2.0.0")}


class Registry(BaseHTTPRequestHandler):
    def do_POST(self):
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
        if self.path not in archives:
            self.send_error(404)
            return
        blob = archives[self.path]
        self.send_response(200)
        self.send_header("Content-Length", str(len(blob)))
        self.end_headers()
        self.wfile.write(blob)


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
              [[], ["version"], ["--json", "dependencies.demo"], ["--json", "absent"]]]
    modules = root / "node_modules"
    preview = json.loads(run("ci", "--offline", "--dry-run", "--json"))
    assert not modules.exists()
    for change in preview["add"]:
        change["path"] = str(Path(change["path"]).relative_to(root))
    result.append(preview)
    for args in [[], ["--offline"]]:
        modules.mkdir(exist_ok=True)
        (modules / "old").touch()
        run("ci", "--cache", str(root / "cache"), *args)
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
    for args in [("install", "demo@1.0.0"), ("install", "--offline"), ("uninstall", "demo"),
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


def workspaces(root, command):
    root.mkdir()
    (root / "package.json").write_text(json.dumps({
        "name": "app", "version": "1.0.0", "workspaces": ["packages/*"]}))
    for name in ("client", "server", "shared"):
        member = root / "packages" / name
        member.mkdir(parents=True)
        (member / "package.json").write_text(json.dumps({"name": name, "version": "1.2.3"}))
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
    member = root / "packages" / "server"
    for args in [["install", "shared"], ["uninstall", "shared"]]:
        subprocess.run(command + args + ["--offline", "--ignore-scripts", "--no-audit", "--no-fund"],
                       cwd=member, check=True, timeout=30, stdout=subprocess.PIPE)
        assert not (member / "package-lock.json").exists()
        for path in [member / "package.json", root / "package.json", root / "package-lock.json"]:
            results.append(json.loads(path.read_text()))
    return results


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
    return json.loads(path.read_text())


def pack(root, command):
    root.mkdir()
    (root / "lib").mkdir()
    (root / "package.json").write_bytes(b'{"name":"@team/test","version":"1.0.0","bin":"bin.js"}\n')
    for path in ["README.md", "bin.js", "lib/test.js", "a" * 104 + ".txt", "\u65e5\u672c\u8a9e.txt", "file10.js", "file2.js"]:
        (root / path).write_bytes(b"hello\n")
    output = subprocess.check_output(command + ["pack", "--json", "--ignore-scripts"],
                                     cwd=root, timeout=30)
    report = json.loads(output)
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
    expected = exercise(Path(d) / "npm", oracle, url)
    found = exercise(Path(d) / "mod", [binary], url)
    for i, (actual, wanted) in enumerate(zip(found, expected, strict=True)):
        assert actual == wanted, (i, actual, wanted)
    expected = workspaces(Path(d) / "npm-workspaces", oracle)
    found = workspaces(Path(d) / "mod-workspaces", [binary])
    for i, (actual, wanted) in enumerate(zip(found, expected, strict=True)):
        assert actual == wanted, (i, actual, wanted)
    registry = url.rsplit("/", 1)[0] + "/"
    expected = workspace_conflict(Path(d) / "npm-conflict", oracle, registry)
    found = workspace_conflict(Path(d) / "mod-conflict", [binary], registry)
    for i, (actual, wanted) in enumerate(zip(found, expected, strict=True)):
        assert actual == wanted, (i, actual, wanted)
    multi["1.0.1"] = archive("multi", "1.0.1")
    expected = repair(Path(d) / "npm-repair", oracle, registry)
    found = repair(Path(d) / "mod-repair", [binary], registry)
    assert found == expected, (found, expected)
    expected = filtered_update(Path(d) / "npm-filtered", oracle, registry)
    found = filtered_update(Path(d) / "mod-filtered", [binary], registry)
    assert found == expected, (found, expected)
    print("Matched npm workspace ranges for all four filtered updates")
    for label, command in [("npm", oracle), ("mod", [binary])]:
        project = Path(d) / (label + "-omit-resolved")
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
        # Prime the metadata representation requested by ci separately from install.
        subprocess.run(command + ["ci"] + options, cwd=project, check=True,
                       timeout=30, stdout=subprocess.PIPE)
        subprocess.run(command + ["ci", "--offline"] + options, cwd=project, check=True,
                       timeout=30, stdout=subprocess.PIPE)
        assert json.loads(path.read_text()) == saved
    # Distribution fields may both be absent in an npm-generated lock.
    for label, command in [("npm", oracle), ("mod", [binary])]:
        project = Path(d) / (label + "-minimal")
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
    print("pkg get, clean install, offline replay, lock mismatch and workspace edits passed")
