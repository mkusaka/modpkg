"""Compare composite lifecycle dispatch and lockfiles with pinned npm offline."""
import gzip
import io
import json
import os
import signal
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def exercise(root, command):
    home = root / "home"
    home.mkdir(parents=True)
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "ComSpec", "PATHEXT")
           if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), TMPDIR=str(home), npm_config_cache=str(home / "cache"),
               npm_config_offline="true", npm_config_update_notifier="false")
    scripts = {event: "node probe.cjs" for event in ("pretest", "test", "posttest")}
    probe = """
        const e = process.env
        const row = [e.npm_package_name, e.npm_command, e.npm_lifecycle_event,
                     e.npm_config_dry_run, process.argv.slice(2),
                     require('path').relative(e.INIT_CWD, process.cwd())]
        require("fs").appendFileSync("events", JSON.stringify(row) + "\\n")
    """
    manifest = {"name": "project", "version": "1.0.0"}

    def invoke(cwd, *args):
        out = subprocess.run([*command, *args, "--silent", "--offline", "--no-fund", "--no-audit"],
                             cwd=cwd, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out

    def events(cwd):
        rows = (cwd / "events").read_bytes()
        (cwd / "events").unlink()
        return [json.loads(line) for line in rows.splitlines()]

    results = []
    label = "npm" if command[0] == "node" else "mod"
    # Identical tar bytes on both sides keep integrity values comparable.
    named = b'{"name":"demo","version":"2.1.0"}'
    unnamed = b'{"version":"2.1.0"}'
    for index, (name, source, flags, package_bytes) in enumerate((
        ("alias", "local", [], named),
        ("@group/alias", "demo.tgz", [], named),
        ("alias", "local", ["--install-links"], named),
        ("alias", "local", [], unnamed),
        ("@group/alias", "demo.tgz", [], unnamed),
        ("alias", "local", ["--install-links"], unnamed),
        ("alias", "local", ["--install-links"], b'{"name":"demo"}'),
        ("alias", "local", ["--install-links"], b'{}'),
        ("@group/alias", "demo.tgz", [], b'{"name":"demo"}'),
        ("@group/alias", "demo.tgz", [], b'{}'),
        (None, "demo.tgz", [], b'{"name":"@group/alias"}'),
        ("alias", "demo.tgz", ["-w", "member"], b'{"name":"demo"}'),
    )):
        archive = io.BytesIO()
        with tarfile.open(mode="w", fileobj=archive) as tar:
            entry = tarfile.TarInfo("package/package.json")
            entry.size = len(package_bytes)
            tar.addfile(entry, io.BytesIO(package_bytes))
        case = root / f"local-alias-{index}"
        (case / "local").mkdir(parents=True)
        (case / "local/package.json").write_bytes(package_bytes)
        (case / "demo.tgz").write_bytes(gzip.compress(archive.getvalue(), mtime=0))
        project = manifest
        files = ["package.json", "package-lock.json", "node_modules/.package-lock.json"]
        selection = []
        if "-w" in flags:
            selection, flags = flags, []
            project = {**manifest, "workspaces": ["member"]}
            (case / "member").mkdir()
            files.append("member/package.json")
            (case / "member/package.json").write_text('{"name":"member"}\n')
        (case / "package.json").write_text(json.dumps(project, indent=2) + "\n")
        request = f"{name}@file:./{source}" if name else f"./{source}"
        for action in (["install", *selection, request], ["ci"]):
            invoke(case, *action, "--ignore-scripts", *flags)
            installed = case / "node_modules" / (name or "@group/alias")
            assert (installed / "package.json").read_bytes() == package_bytes
            assert not (case / "node_modules/demo").exists()
            assert installed.samefile(case / "local") == (source == "local" and not flags)
            results.append(tuple((case / path).read_bytes() for path in files))

    switch = root / "copy-locked-link"
    (switch / "lib").mkdir(parents=True)
    (switch / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (switch / "lib/package.json").write_text(json.dumps({
        "name": "lib", "version": "1.0.0", "files": ["index.js"],
    }))
    (switch / "lib/index.js").write_text("one")
    (switch / "lib/private.txt").write_text("excluded")
    invoke(switch, "install", "file:./lib", "--ignore-scripts", "--no-install-links")
    public = (switch / "package-lock.json").read_bytes()
    target = switch / "node_modules/lib"
    for flag, link in [("--install-links", False), ("--no-install-links", True)]:
        invoke(switch, "ci", "--ignore-scripts", flag)
        assert target.samefile(switch / "lib") == link
        assert (target / "private.txt").exists() == link
        assert (target / "index.js").read_text() == "one"
        assert (switch / "package-lock.json").read_bytes() == public
        results.append((public, (switch / "node_modules/.package-lock.json").read_bytes()))

    for save, copy in [("--save-peer", True), ("--save-optional", False)]:
        case = root / ("alias" + save)
        (case / "lib").mkdir(parents=True)
        (case / "lib/package.json").write_text('{"name":"lib","version":"1.0.0"}')
        (case / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        for action in (["install", "alias@file:./lib", save], ["ci"], ["install"]):
            invoke(case, *action, "--ignore-scripts", "--install-links" if copy else "--no-install-links")
            assert (case / "node_modules/alias").samefile(case / "lib") == (not copy)
            results.append(tuple((case / path).read_bytes() for path in
                                 ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    bare = root / "optional-file-alias"
    (bare / "lib").mkdir(parents=True)
    (bare / "lib/package.json").write_text('{"name":"lib","version":"1.0.0"}')
    (bare / "package.json").write_text(json.dumps(
        dict(manifest, optionalDependencies={"alias": "file:./lib"}), indent=2) + "\n")
    for request in ["alias", "alias@*"]:
        invoke(bare, "install", request, "--no-install-links", "--ignore-scripts")
        assert (bare / "node_modules/alias").samefile(bare / "lib")
        results.append(tuple((bare / path).read_bytes() for path in
                             ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    for flag in ["--install-links", "--no-install-links"]:
        case = root / ("bundle" + flag)
        (case / "lib").mkdir(parents=True)
        (case / "lib/package.json").write_text('{"name":"lib","version":"1.0.0","files":["index.js"]}')
        (case / "lib/index.js").write_text("one")
        (case / "lib/excluded.txt").write_text("excluded")
        (case / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        for action in (["install", "alias@file:./lib", "--save-bundle", flag], ["ci", "--install-links"]):
            invoke(case, *action, "--ignore-scripts")
            installed = case / "node_modules/alias"
            assert (installed / "index.js").read_text() == "one"
            assert (installed / "excluded.txt").exists() == ("--no-install-links" in action)
            results.append(tuple((case / path).read_bytes() for path in
                                 ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    def denied(cwd, source, *args, detail=""):
        command_line = [*command, *args, f"--allow-{source}=none", "--ignore-scripts",
                        "--json", "--offline", "--no-audit", "--no-fund", "--logs-max=0"]
        out = subprocess.run(command_line, cwd=cwd, env=env, capture_output=True, timeout=30)
        code = "EALLOW" + source.upper()
        summary = f'Fetching packages of type "{source}" have been disabled'
        expected = dict(error=dict(code=code, summary=summary, detail=detail))
        extra = f"{label} error {detail}\n" if detail else ""
        assert out.returncode == 1, out
        assert out.stdout == (json.dumps(expected, indent=2) + "\n").encode(), out
        assert out.stderr == (f"{label} error code {code}\n{label} error {summary}\n"
                              f"{extra}{label} error Log files were not written due to the config logs-max=0\n").encode(), out

    for source, request in [("directory", "local"), ("file", "demo.tgz")]:
        case = root / ("deny-" + source)
        (case / "local").mkdir(parents=True)
        (case / "local/package.json").write_bytes(named)
        (case / "demo.tgz").write_bytes((root / "local-alias-1/demo.tgz").read_bytes())
        package = (json.dumps(manifest, indent=2) + "\n").encode()
        (case / "package.json").write_bytes(package)
        spec = "alias@file:./" + request
        denied(case, source, "install", spec)
        assert (case / "package.json").read_bytes() == package
        assert not (case / "package-lock.json").exists()
        assert not (case / "node_modules").exists()
        if source == "file":
            invoke(case, "install", spec, "--package-lock-only", "--ignore-scripts")
            lock = (case / "package-lock.json").read_bytes()
            denied(case, source, "ci")
            assert (case / "package-lock.json").read_bytes() == lock
            assert not (case / "node_modules/alias").exists()

    public = "https://registry.npmjs.org/abbrev/-/abbrev-2.0.0.tgz"
    for source, request, display in [("git", "npm/npm", "github:npm/npm"), ("remote", public, public)]:
        for origin in ["argument", "named", "manifest"]:
            case = root / f"blocked-{source}-{origin}"
            case.mkdir()
            pkg = dict(manifest)
            if origin == "manifest":
                pkg["dependencies"] = {"alias": request}
            (case / "package.json").write_text(json.dumps(pkg))
            prefix = "" if origin == "argument" else "alias@"
            args = [] if origin == "manifest" else [prefix + request]
            denied(case, source, "install", *args, detail=f'Refusing to fetch "{prefix}{display}"')
            assert not (case / "node_modules").exists()
            assert not (case / "package-lock.json").exists()

    for i, (binary, files, link) in enumerate([
        ("./index.js", ["other.js"], True),
        ("./index.js", ["other.js"], False),
        ("./index.js", ["index.js", "other.js"], False),
        ({"tool": "./index.js"}, ["other.js"], False),
    ]):
        case = root / f"unnamed-bin-{i}"
        (case / "lib").mkdir(parents=True)
        package = json.dumps({"version": "1.0.0", "bin": binary, "files": files}).encode()
        (case / "lib/package.json").write_bytes(package)
        (case / "lib/index.js").write_text("#!/usr/bin/env node\n")
        (case / "lib/other.js").write_text("included")
        (case / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        for action in (["install", "@group/alias@file:./lib"], ["ci"]):
            invoke(case, *action, "--ignore-scripts", "--no-install-links" if link else "--install-links")
            target = case / "node_modules/@group/alias"
            assert (target / "package.json").read_bytes() == package
            assert target.samefile(case / "lib") == link
            explicit = isinstance(binary, dict)
            script = target / "index.js"
            assert script.exists() == (link or explicit or "index.js" in files)
            assert (case / "node_modules/.bin/tool").exists() == explicit
            assert not (case / "node_modules/.bin/alias").exists()
            if os.name != "nt" and script.exists():
                assert bool(script.stat().st_mode & 0o111) == explicit
            results.append(tuple((case / path).read_bytes() for path in
                                 ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    for flag in ["--install-links", "--no-install-links"]:
        case = root / ("dir-bins" + flag)
        lib = case / "lib"
        (lib / "cmd").mkdir(parents=True)
        package = b'{"name":"demo","version":"1.0.0","directories":{"bin":"cmd"},"files":["index.js"]}'
        (lib / "package.json").write_bytes(package)
        (lib / "index.js").write_bytes(b"one")
        (lib / "cmd/run").write_bytes(b"#!/usr/bin/env node\n")
        (lib / "cmd/.skip").write_bytes(b"ignored")
        (case / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        packed = subprocess.run([*command, "pack", "--offline", "--json", "--dry-run", "--ignore-scripts"],
                                cwd=lib, env=env, capture_output=True, timeout=30)
        assert packed.returncode == 0 and not packed.stderr, packed
        results.append((packed.stdout,))
        for action in (["install", "alias@file:./lib"], ["ci"]):
            invoke(case, *action, "--ignore-scripts", flag)
            target = case / "node_modules/alias"
            assert (target / "package.json").read_bytes() == package
            assert (target / "cmd/run").is_file()
            assert (case / "node_modules/.bin/run").exists()
            assert not (case / "node_modules/.bin/.skip").exists()
            results.append(tuple((case / path).read_bytes() for path in
                                 ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    owners = root / "workspace-bins"
    for folder, name, tool in [("", "project", "root-tool"), ("member", "@group/demo", "member-tool")]:
        dest = owners / folder
        (dest / "cmd").mkdir(parents=True)
        pkg = dict(manifest, name=name, directories={"bin": "cmd"})
        if not folder:
            pkg["workspaces"] = ["member"]
        (dest / "package.json").write_bytes(json.dumps(pkg).encode())
        (dest / "cmd" / tool).write_bytes(b"#!/usr/bin/env node\n")
    for action in ["install", "ci"]:
        invoke(owners, action, "--no-install-links", "--ignore-scripts")
        assert (owners / "node_modules/.bin/member-tool").exists()
        assert not (owners / "node_modules/.bin/root-tool").exists()
        results.append(tuple((owners / path).read_bytes() for path in
                             ("package.json", "member/package.json", "package-lock.json",
                              "node_modules/.package-lock.json")))

    reports = root / "reify-output"
    local = reports / "local"
    local.mkdir(parents=True)
    (local / "package.json").write_text('{"name":"local","version":"1.0.0"}')
    (reports / "package.json").write_text(json.dumps(dict(manifest, dependencies={"local": "file:local"})))
    entry = {"name": "local", "version": "1.0.0", "path": str(reports.resolve() / "node_modules/local")}
    for args, action in ((["install", "--package-lock-only"], None), (["install", "--dry-run"], "add"),
                         (["ci"], "add"), (["install"], None), (["update"], None), (["uninstall", "local"], "remove")):
        out = subprocess.run([*command, *args, "--json", "--ignore-scripts", "--no-audit", "--no-fund", "--offline"],
                             cwd=reports, env=env, capture_output=True, timeout=30)
        expected = dict(add=[], added=0, audited=0, change=[], changed=0, funding=0, remove=[], removed=0)
        if action:
            expected[action].append(entry)
            expected["added" if action == "add" else "removed"] = 1
        assert out.returncode == 0 and not out.stderr, (args, out)
        assert out.stdout == (json.dumps(expected, indent=2, ensure_ascii=False) + "\n").encode(), (args, out)
        results.append((reports / "package-lock.json").read_bytes())

    switches = root / "reify-switches"
    switches.mkdir()
    (switches / "package.json").write_text(json.dumps(dict(manifest, scripts={"preinstall": "node probe.cjs"})))
    (switches / "package-lock.json").write_text(json.dumps(dict(manifest, lockfileVersion=3, packages={"": manifest})))
    (switches / "probe.cjs").write_text("""
        const row = ["npm_config_progress","npm_config_unicode","npm_config_yes","npm_config_color","COLOR","npm_config_audit_level",
                     "npm_config_install_strategy","NODE_ENV"]
          .map(key => process.env[key])
        require("fs").appendFileSync("events", JSON.stringify(row) + "\\n")
    """)
    for args in (["--no", "false", "ci", "--no-progress"],
                 ["--unicode", "true", "install", "--progress", "false", "--yes"],
                 ["ci", "--progress", "true", "--unicode", "false", "-n"],
                 ["--yes", "false", "ci", "--no-unicode"],
                 ["--no-progress", "install", "--unicode=true", "-y", "--color", "always"]):
        invoke(switches, *args, "--dry-run")
        observed = events(switches)
        assert len(observed) == 1, (args, observed)
        results.append(observed)

    (switches / ".npmrc").write_text("audit-level=critical\ninstall-strategy=nested\n")
    for args in (["ci", "--audit-level", "high"], ["--audit-level", "moderate", "install"],
                 ["ci", "--audit-level=bogus"], ["ci", "--audit-level=high", "--audit-level=wrong"],
                 ["ci", "--audit-level=bad", "--audit-level=low"],
                 ["ci", "--install-strategy=other"], ["--install-strategy", "linked", "install"],
                 ["ci", "--install-strategy=invalid", "--install-strategy=hoisted"],
                 ["ci", "--only=bogus"], ["install", "--also=bogus"],
                 ["ci", "--only=false"], ["ci", "--also=false"]):
        out = subprocess.run([*command, *args, "--dry-run", "--no-fund", "--no-audit", "--offline", "--loglevel=warn"],
                             cwd=switches, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0, (args, out)
        results.append((events(switches), out.stderr.replace(b"npm warn", b"mod warn")))

    for args in (["ci", "--omit"], ["ci", "--include="], ["ci", "--audit-level"],
                 ["ci", "--install-strategy"], ["install", "--only"], ["install", "--also"],
                 ["install", "--no-save", "--omit", "--"]):
        out = subprocess.run([*command, "--dry-run", "--no-audit", "--no-fund", "--offline", "--loglevel=warn", *args],
                             cwd=switches, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and len(out.stderr.splitlines()) == 2, (args, out)
        results.append((events(switches), out.stderr.replace(b"npm warn", b"mod warn")))

    for args in (["ci"], ["run", "preinstall"], ["exec", "-c", "node probe.cjs"]):
        for flag in ("--audit-level=false", "--no-audit-level"):
            out = subprocess.run([*command, *args, "--dry-run", "--offline", "--no-fund", "--no-audit",
                                  "--loglevel=warn", flag], cwd=switches, env=env, capture_output=True, timeout=30)
            assert out.returncode == 0 and not out.stderr, (args, flag, out)
            rows = events(switches)
            assert len(rows) == 1 and rows[0][5] == "", (args, flag, rows)
            results.append(rows)

    kinds = root / "reify-kinds"
    (kinds / "dev").mkdir(parents=True)
    (kinds / "dev/package.json").write_text('{"name":"dev","version":"1.0.0"}')
    (kinds / "package.json").write_text(json.dumps(dict(
        manifest, devDependencies={"dev": "file:dev"}, scripts={"preinstall": "node probe.cjs"})))
    (kinds / "probe.cjs").write_text("""
        const row = ["NODE_ENV","npm_config_omit","npm_config_include"].map(key => process.env[key])
        require("fs").appendFileSync("events", JSON.stringify(row) + "\\n")
    """)
    invoke(kinds, "install", "--package-lock-only", "--ignore-scripts")
    for config, args in (("", ["ci", "--omit=prod"]),
                         ("omit[]=dev", ["ci", "--omit=prod"]),
                         ("omit[]=dev", ["install", "--include=invalid"]),
                         ("omit[]=prod", ["ci"]),
                         ("", ["ci", "--omit=dev", "--omit=prod", "--include=bad", "--omit=other"])):
        (kinds / ".npmrc").write_text(config)
        out = subprocess.run([*command, *args, "--dry-run", "--no-fund", "--no-audit", "--offline", "--json",
                              "--loglevel=warn"], cwd=kinds, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not (kinds / "node_modules").exists(), (args, out)
        warning = out.stderr.replace(b"npm warn", b"mod warn").replace(os.fsencode(kinds.resolve()), b"<project>")
        results.append((events(kinds), warning, json.loads(out.stdout)["added"]))

    display = root / "reify-color"
    (display / "local").mkdir(parents=True)
    (display / "node_modules/old").mkdir(parents=True)
    (display / "node_modules/old/package.json").write_text('{"name":"old","version":"0.0.1"}')
    (display / "local/package.json").write_text('{"name":"local","version":"1.0.0"}')
    (display / "package.json").write_text(json.dumps(dict(manifest, dependencies={"local": "file:local"})))
    invoke(display, "install", "--package-lock-only", "--ignore-scripts")
    for args in (["--color", "always", "install"], ["ci", "--color=always"], ["ci", "--color", "true"],
                 ["install", "--color=false"], ["ci", "--color=always", "--no-color"]):
        out = subprocess.run([*command, *args, "--dry-run", "--ignore-scripts", "--no-audit", "--no-fund", "--offline"],
                             cwd=display, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stderr, (args, out)
        message, sep, duration = out.stdout.rpartition(b" in ")
        assert sep and duration.endswith(b"s\n"), (args, out)
        results.append(message)
        assert (display / "node_modules/old/package.json").exists()
        assert not (display / "node_modules/local").exists()

    ordered = root / "ordered-local"
    dependencies = {}
    for name in ("zebra", "alpha", "Zed", "cat", "kilo", "delta"):
        if name in ("kilo", "delta"):
            local = ordered / "packages" / name
        else:
            dependencies[name] = "file:" + name
            local = ordered / name
        local.mkdir(parents=True)
        (local / "package.json").write_text(json.dumps({"name": name, "version": "1.0.0"}))
    (ordered / "package.json").write_text(json.dumps(dict(
        manifest, workspaces=["packages/*"], dependencies=dependencies)))
    preview = subprocess.run([*command, "install", "--dry-run", "--no-color", "--ignore-scripts", "--no-audit",
                              "--no-fund", "--offline"], cwd=ordered, env=env, capture_output=True, timeout=30)
    assert preview.returncode == 0 and not preview.stderr, preview
    actions, sep, duration = preview.stdout.rpartition(b" in ")
    assert sep and duration.endswith(b"s\n"), preview
    results.append(actions)
    for args in (["--dry-run"], []):
        out = subprocess.run([*command, "install", *args, "--json", "--ignore-scripts", "--no-audit", "--no-fund",
                              "--offline"], cwd=ordered, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stderr, (args, out)
        report = json.loads(out.stdout)
        assert report["added"] == 6
        results.append([item["name"] for item in report["add"]])
        if args:
            assert not (ordered / "node_modules").exists()
    results.append([(ordered / name).read_bytes() for name in ("package-lock.json", "node_modules/.package-lock.json")])

    missing = root / "missing-shell"
    missing.mkdir()
    shell = str(missing / "absent")
    (missing / "package.json").write_text(json.dumps(dict(
        manifest, scripts={"preinstall": "echo forbidden > marker", "test": "echo ok"})))
    invoke(missing, "install", "--package-lock-only", "--ignore-scripts")
    for action in ("install", "ci", "it", "cit"):
        out = subprocess.run([*command, action, "--silent", "--offline", "--no-fund",
                              "--no-audit", "--json", "--script-shell", shell],
                             cwd=missing, env=env, capture_output=True, timeout=30)
        assert out.returncode == (0xFFFFF026 if os.name == "nt" else 254), out
        assert not out.stderr and not (missing / "marker").exists(), out
        assert json.loads(out.stdout) == {"error": {
            "code": "ENOENT",
            "summary": f"spawn {shell} ENOENT",
            "detail": f"This is related to {label} not being able to find a file.",
        }}, out
    invoke(missing, "ci", "--ignore-scripts", "--script-shell", shell)
    reset = root / "reset-shell"
    reset.mkdir()
    (reset / "package.json").write_text(json.dumps(dict(
        manifest, scripts={"preinstall": "node log.cjs", "test": "node log.cjs"})))
    (reset / ".npmrc").write_text("script-shell=absent-for-test\n")
    (reset / "log.cjs").write_text("""
        const e = process.env
        const event = [e.npm_lifecycle_event, e.npm_config_script_shell]
        if (e.npm_command === 'exec') event.push(e.npm_config_fund, e.npm_config_audit)
        require('fs').appendFileSync('events', JSON.stringify(event) + "\\n")
    """)
    for action, flag in (("install", "--no-script-shell"), ("ci", "--script-shell="),
                         ("it", "--script-shell=null"), ("cit", "--script-shell=false")):
        out = subprocess.run([*command, action, "--silent", "--offline", "--no-fund",
                              "--no-audit", flag], cwd=reset, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out
        rows = events(reset)
        expected = [["preinstall", ""]]
        if action in ("it", "cit"):
            expected.append(["test", ""])
        assert rows == expected, (action, flag, rows)
        results.append(rows)
    for flag in ("--no-script-shell", "--script-shell=", "--script-shell=null", "--script-shell=false"):
        out = subprocess.run([*command, "exec", "--silent", "--offline", "--no-fund",
                              "--no-audit", "-c", "node log.cjs", flag],
                             cwd=reset, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out
        rows = events(reset)
        assert rows == [["npx", "", "", ""]], (flag, rows)
        results.append(rows)
    for action in ("install", "ci"):
        absent = str(reset / "missing-operand")
        args = [action, "--offline", "--silent", "--json", "--no-fund", "--no-audit",
                "--no-script-shell", absent]
        out = subprocess.run([*command, *args], cwd=reset, env=env,
                             capture_output=True, timeout=30)
        assert out.returncode == (0xFFFFF026 if os.name == "nt" else 254), out
        assert not out.stderr and not (reset / "events").exists(), out
        assert json.loads(out.stdout)["error"]["summary"] == f"spawn {absent} ENOENT", out
    switches = root / "owner-switches"
    switches.mkdir()
    (switches / "package.json").write_text(json.dumps(dict(
        manifest, scripts={"preinstall": "node options.cjs", "test": "node options.cjs"})))
    (switches / "options.cjs").write_text("""
        const e = process.env
        const row = [e.npm_lifecycle_event, e.npm_config_workspaces_update, e.npm_config_update_notifier,
                     e.npm_config_foreground_scripts, e.npm_config_rebuild_bundle]
        require('fs').appendFileSync('events', JSON.stringify(row) + "\\n")
    """)
    settings = dict(env)
    del settings["npm_config_update_notifier"]
    for args, enabled, composite in (
        (["--workspaces-update", "false", "it", "--foreground-scripts=true", "--no-rebuild-bundle",
          "--no-update-notifier"], True, True),
        (["ci", "--", "--foreground-scripts", "--no-workspaces-update"], False, False),
        (["--update-notifier=false", "install", "--no-workspaces-update", "--foreground-scripts",
          "true", "--rebuild-bundle=false"], True, False),
        (["cit", "--", "--foreground-scripts", "--no-workspaces-update"], False, True),
    ):
        out = subprocess.run([*command, "--offline", "--silent", "--no-fund", "--no-audit", *args],
                             cwd=switches, env=settings, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out
        values = ["", "", "true", ""] if enabled else [None] * 4
        hooks = ["preinstall", "test"] if composite else ["preinstall"]
        rows = events(switches)
        assert rows == [[event, *values] for event in hooks], (args, rows)
        results.append(rows)
    layers = root / "omit-layers"
    layers.mkdir()
    (layers / "package.json").write_text(json.dumps(dict(
        manifest, scripts={"preinstall": "node log.cjs", "test": "node log.cjs"})))
    (layers / "log.cjs").write_text("""
        const e = process.env
        const row = [e.npm_lifecycle_event, e.NODE_ENV, e.npm_config_omit, e.npm_config_include]
        require("fs").appendFileSync("events", JSON.stringify(row) + "\\n")
    """)
    (layers / ".npmrc").write_text("omit[]=dev\n")
    for alias in ("it", "cit"):
        invoke(layers, alias, "--include=dev")
        rows = events(layers)
        assert rows == [[e, "production", "dev", "dev"] for e in ("preinstall", "test")], rows
        results.append(rows)
    (layers / ".npmrc").unlink()
    for action in ("exec", "install", "ci"):
        extra = ["-c", "node log.cjs"] if action == "exec" else []
        invoke(layers, action, "--omit=dev", "--omit", "optional", *extra)
        rows = events(layers)
        event = "npx" if action == "exec" else "preinstall"
        assert rows == [[event, "production", "dev\n\noptional", None]], rows
        results.append(rows)
    # The owner environment is selected while flattening every layer. A
    # later --include may change the tree without resetting NODE_ENV.
    for npmrc, flags, expected in (
        ("only=prod", ["--also=dev"], ["production", None, None]),
        ("production=false", ["--omit=dev"], [None, "dev", None]),
        ("omit[]=dev\ninclude[]=dev", ["--only=prod"], [None, "dev", "dev"]),
        ("production=true", ["--no-production"], ["production", None, None]),
        ("also=dev", ["--only=production", "--production"], [None, None, None]),
        ("omit[]=dev\nomit[]=optional", ["--omit=peer", "--omit=peer", "--include=optional"],
         ["production", "peer\n\npeer", "optional"]),
        ("only=prod", ["--no-only"], ["production", None, None]),
        ("production=false", ["--only=prod"], [None, None, None]),
        ("production=false", ["--production"], [None, None, None]),
        ("also=dev", ["--no-also", "--only=prod"], [None, None, None]),
        ("dev=true", ["--no-dev", "--production"], [None, None, None]),
        ("", ["--omit", "dev", "--include", "dev"], [None, "dev", "dev"]),
        ("production=true", ["--production=null", "--omit=peer"], ["production", "peer", None]),
        ("production=true", ["--production", "null", "--omit=peer"], ["production", "peer", None]),
        ("only=prod", ["--only=null", "--omit=peer"], ["production", "peer", None]),
    ):
        (layers / ".npmrc").write_text(npmrc + "\n")
        invoke(layers, "run", "preinstall", *flags)
        rows = events(layers)
        assert rows == [["preinstall", *expected]], (npmrc, flags, rows)
        results.append(rows)
    for section, npmrc, legacy, include in (
        ("devDependencies", "production=false", "--only=prod", "--include=optional"),
        ("optionalDependencies", "optional=true", "--no-optional", "--include=peer"),
    ):
        for replace in (False, True):
            case = root / f"{section}-{replace}"
            local = case / "dep"
            local.mkdir(parents=True)
            (local / "package.json").write_text(json.dumps(dict(manifest, name="dep")))
            (case / "package.json").write_text(json.dumps(dict(
                manifest, **{section: {"dep": "file:dep"}})))
            (case / ".npmrc").write_text(npmrc + "\n")
            flags = [include] if replace else []
            invoke(case, "install", legacy, *flags)
            installed = case / "node_modules/dep"
            assert installed.exists() != replace, (replace, installed)
            if not replace:
                assert installed.samefile(local)
            hidden = case / "node_modules/.package-lock.json"
            results.append((installed.exists(), installed.parent.exists(),
                            (case / "package-lock.json").read_bytes(),
                            hidden.read_bytes() if hidden.exists() else None))
    for key, npmrc, flags in (
        ("only", "only=prod", ["--no-only"]),
        ("production", "production=true", ["--production=null"]),
    ):
        case = root / f"reset-{key}"
        local = case / "dep"
        local.mkdir(parents=True)
        (local / "package.json").write_text(json.dumps(dict(manifest, name="dep")))
        (case / "package.json").write_text(json.dumps(dict(
            manifest, devDependencies={"dep": "file:dep"})))
        (case / ".npmrc").write_text(npmrc + "\n")
        invoke(case, "install", *flags, "--omit=peer")
        assert (case / "node_modules/dep").samefile(local)
        results.append(tuple((case / path).read_bytes() for path in
                             ("package-lock.json", "node_modules/.package-lock.json")))
    legacy = root / "legacy-warnings"
    legacy.mkdir()
    (legacy / "package.json").write_text(json.dumps(dict(manifest, scripts={"test": "echo ok"})))
    (legacy / ".npmrc").write_text("production=false\n")
    for action in ("install", "ci", "it", "cit", "exec"):
        extra = ["-c", "echo ok"] if action == "exec" else []
        for flags, names in ((["--also=dev", "--only=prod"], ["also", "only", "production"]),
                             (["--production=true"], ["production", "production"])):
            args = [action, "--loglevel=warn", "--offline", "--no-fund", "--no-audit", *flags, *extra]
            out = subprocess.run([*command, *args], cwd=legacy, env=env,
                                 capture_output=True, timeout=30)
            warnings = out.stderr.decode().splitlines()
            assert out.returncode == 0 and len(warnings) == len(names), (args, out)
            assert all(line.startswith(f"{label} warn config {name} ") for line, name in zip(warnings, names)), out
            results.append(out.stderr.replace(f"{label} warn config ".encode(), b"npm warn config "))
    (legacy / ".npmrc").unlink()
    for flags, names in (
        (["--global-style", "--legacy-bundling"], ["global-style", "legacy-bundling"]),
        (["--legacy-bundling", "--global-style"], ["legacy-bundling", "global-style"]),
        (["--cache-min=2", "--cache-max=20"], ["cache-min", "cache-max"]),
    ):
        args = ["install", "--loglevel=warn", "--offline", "--no-fund", "--no-audit", *flags]
        out = subprocess.run([*command, *args], cwd=legacy, env=env, capture_output=True, timeout=30)
        warnings = out.stderr.decode().splitlines()
        assert out.returncode == 0 and len(warnings) == len(names), (args, out)
        assert all(line.startswith(f"{label} warn config {name} ") for line, name in zip(warnings, names)), out
        results.append(out.stderr.replace(f"{label} warn config ".encode(), b"npm warn config "))
    (legacy / "package.json").write_text(json.dumps(dict(manifest, scripts={"check": "node probe.cjs"})))
    (legacy / "probe.cjs").write_text("""
        const names = ['global_style', 'legacy_bundling', 'cache_min', 'cache_max',
                       'install_strategy', 'prefer_online', 'prefer_offline']
        require('fs').writeFileSync('aliases', JSON.stringify(names.map(k => process.env['npm_config_' + k])))
    """)
    for action, tail in (("run", ["check"]), ("exec", ["-c", "node probe.cjs"])):
        args = [action, "--loglevel=warn", "--offline", "--global-style", "--legacy-bundling",
                "--cache-min=2", "--cache-max", "20", *tail]
        out = subprocess.run([*command, *args], cwd=legacy, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stdout, (args, out)
        assert json.loads((legacy / "aliases").read_text()) == [None] * 7, args
        (legacy / "aliases").unlink()
        assert len(out.stderr.splitlines()) == 4, out
        results.append(out.stderr.replace(f"{label} warn config ".encode(), b"npm warn config "))
    fetch = root / "leading-fetch-options"
    fetch.mkdir()
    (fetch / "package.json").write_text(json.dumps(dict(manifest, scripts={"preinstall": "node probe.cjs"})))
    (fetch / "probe.cjs").write_text("""
        const e = process.env
        const keys = ['fetch_retries', 'fetch_timeout', 'fetch_retry_factor', 'fetch_retry_mintimeout',
                      'fetch_retry_maxtimeout', 'maxsockets']
        require('fs').writeFileSync('settings', JSON.stringify(keys.map(k => e['npm_config_' + k])))
    """)
    for action in ("install", "ci", "exec"):
        tail = ["-c", "node probe.cjs"] if action == "exec" else []
        invoke(fetch, "--fetch-retries", "0", "--fetch-timeout", "12000",
               "--fetch-retry-factor", "3", "--fetch-retry-mintimeout", "250",
               "--fetch-retry-maxtimeout", "1250", "--maxsockets", "7", action, *tail)
        values = (fetch / "settings").read_bytes()
        assert json.loads(values) == ["0", "12000", "3", "250", "1250", "7"], (action, values)
        (fetch / "settings").unlink()
        results.append(values)
    (fetch / ".npmrc").write_text("fetch-retries=7\n")
    for args, retries in ((["ci", "--fetch-retries=0", "--fetch-retries=bad"], "7"),
                          (["install", "--fetch-retries=bad", "--fetch-retries=5"], "5"),
                          (["install", "--fetch-retries", "foo"], "7"),
                          (["ci", "--fetch-timeout=bad"], "7")):
        out = subprocess.run([*command, *args, "--offline", "--dry-run", "--no-audit", "--no-fund",
                              "--loglevel=warn"], cwd=fetch, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0, (args, out)
        values = (fetch / "settings").read_bytes()
        assert json.loads(values) == [retries, None, None, None, None, None], (args, values)
        (fetch / "settings").unlink()
        results.append((values, out.stderr.replace(b"npm warn", b"mod warn")))
    for action in ("install", "ci", "exec", "run"):
        script = ["-c", "node probe.cjs"] if action == "exec" else ["preinstall"] if action == "run" else []
        for flags, retries in ((["--fetch-retries", "--"], "1"), (["--fetch-retries="], "0")):
            out = subprocess.run([*command, action, "--offline", "--dry-run", "--no-audit", "--no-fund",
                                  "--silent", *script, *flags], cwd=fetch, env=env, capture_output=True, timeout=30)
            assert out.returncode == 0 and not out.stderr, (action, flags, out)
            values = (fetch / "settings").read_bytes()
            assert json.loads(values) == [retries, None, None, None, None, None], (action, flags, values)
            (fetch / "settings").unlink()
            results.append(values)
    (fetch / ".npmrc").write_text("omit[]=dev\ninstall-strategy=nested\n")
    (fetch / "exec-options.cjs").write_text("""
        const keys = ['scope', 'tag', 'install_strategy', 'audit_level', 'fetch_retries', 'omit', 'include']
        console.log(JSON.stringify(keys.map(k => process.env['npm_config_' + k])))
    """)
    for flags in (["--omit=prod"], ["--scope=@demo", "--tag=next", "--fetch-retries=bad"],
                  ["--audit-level=bad", "--audit-level=low"], ["--only=prod", "--only=bad"],
                  ["--also=bad", "--also=dev"], ["--install-strategy=bad", "--install-strategy=linked"],
                  ["--install-strategy=shallow", "--install-strategy=bad"]):
        out = subprocess.run([*command, "exec", "-c", "node exec-options.cjs", *flags, "--offline", "--loglevel=warn"],
                             cwd=fetch, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and len(json.loads(out.stdout)) == 7, (flags, out)
        results.append((out.stdout, out.stderr.replace(b"npm warn", b"mod warn")))
    for flag in ("--omit", "--include", "--only", "--also", "--audit-level", "--install-strategy"):
        out = subprocess.run([*command, "exec", "--offline", "--loglevel=warn", "-c", "node exec-options.cjs",
                              flag, "--"], cwd=fetch, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and len(json.loads(out.stdout)) == 7, (flag, out)
        assert f"{flag[2:]}=true set in command line options".encode() in out.stderr, out
        results.append((out.stdout, out.stderr.replace(b"npm warn", b"mod warn")))
    scope_test = root / "scope-options"
    scope_test.mkdir()
    (scope_test / "package.json").write_text(json.dumps(dict(manifest, scripts={"preinstall": "node scope.cjs"})))
    (scope_test / "package-lock.json").write_text(json.dumps(dict(manifest, lockfileVersion=3, packages={"": manifest})))
    (scope_test / "scope.cjs").write_text("require('fs').writeFileSync('scope', JSON.stringify([process.env.npm_config_scope]))")
    for args, scope in ((["run", "preinstall", "--scope", "demo"], "demo"),
                        (["run", "preinstall", "--scope=@demo"], "@demo"),
                        (["ci", "--scope=demo"], "demo"), (["ci", "--scope", "@demo"], "@demo"),
                        (["install", "--scope=demo"], "demo"), (["install", "--scope", "@demo"], "@demo"),
                        (["ci", "--scope="], None)):
        out = subprocess.run([*command, "--offline", "--no-audit", "--no-fund", "--silent", "--dry-run", *args],
                             cwd=scope_test, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stderr and not out.stdout, (args, out)
        observed = json.loads((scope_test / "scope").read_bytes())
        (scope_test / "scope").unlink()
        assert observed == [scope], (args, observed)
        results.append(observed)
    (scope_test / ".npmrc").write_text("scope=demo\n")
    for action in (["run", "preinstall"], ["ci"], ["exec", "-c", "node scope.cjs"]):
        for flags, scope in (([], "demo"), (["--scope="], "")):
            invoke(scope_test, *action, "--dry-run", *flags)
            observed = json.loads((scope_test / "scope").read_bytes())
            (scope_test / "scope").unlink()
            assert observed == [scope], (action, flags, observed)
            results.append(observed)
    (scope_test / ".npmrc").unlink()
    for action in ("ci", "install"):
        for key in ("--tag", "--scope"):
            invoke(scope_test, action, key, "--ignore-scripts", "--dry-run")
            assert not (scope_test / "scope").exists(), (action, key)
    (scope_test / "scope.cjs").write_text("require('fs').writeFileSync('tag', JSON.stringify([process.env.npm_config_tag]))")
    for arg in ("--tag", "--tag="):
        invoke(scope_test, "ci", "--dry-run", arg)
        observed = json.loads((scope_test / "tag").read_bytes())
        (scope_test / "tag").unlink()
        assert observed == [""], (arg, observed)
        results.append(observed)
    banners = root / "banners"
    banners.mkdir()
    hooks = {event: f"echo {event}" for event in ("preinstall", "install", "postinstall")}
    (banners / "package.json").write_text(json.dumps(dict(manifest, scripts=hooks)))
    for action in ("install", "ci"):
        for level in ("notice", "warn", "silent"):
            out = subprocess.run([*command, action, "--offline", "--no-audit", "--no-fund",
                                  "--loglevel", level], cwd=banners, env=env,
                                 timeout=20, capture_output=True)
            assert out.returncode == 0, out
            expected = "".join(
                f"{label} notice run project@1.0.0 {event}\n{label} notice run {script}\n"
                for event, script in hooks.items()
            ) if level == "notice" else ""
            assert out.stderr == expected.encode(), out
            rows = [line for line in out.stdout.splitlines() if line.decode() in hooks]
            assert rows == [event.encode() for event in hooks], out
    same = {"install": "echo shared", "test": "echo shared"}
    (banners / "package.json").write_text(json.dumps(dict(manifest, scripts=same)))
    for action in ("it", "cit"):
        out = subprocess.run([*command, action, "--offline", "--no-audit", "--no-fund",
                              "--loglevel", "notice"], cwd=banners, env=env,
                             timeout=20, capture_output=True)
        expected = (f"{label} notice run project@1.0.0 install\n"
                    f"{label} notice run echo shared\n"
                    f"{label} notice run project@1.0.0 test\n")
        assert out.returncode == 0 and out.stderr == expected.encode(), out
        assert out.stdout.splitlines().count(b"shared") == 2, out
    plain = root / "plain"
    plain.mkdir()
    (plain / "probe.cjs").write_text(probe)
    (plain / "package.json").write_text(json.dumps(dict(manifest, scripts=scripts)))
    lock = json.dumps({**manifest, "lockfileVersion": 3, "packages": {"": manifest}}).encode()
    (plain / "package-lock.json").write_bytes(lock)
    for alias, name in (("it", "install-test"), ("cit", "install-ci-test")):
        invoke(plain, alias, "--dry-run")
        observed = events(plain)
        assert observed == [["project", name, event, "true", [], ""] for event in scripts], observed
        assert (plain / "package-lock.json").read_bytes() == lock
        assert not (plain / "node_modules").exists()
        results.append(observed)

    for alias in ("ci", "cit"):
        prefix = root / "isolated-store"
        out = subprocess.run(
            [*command, alias, "ignored-package", "--silent", "--offline", "--dry-run",
             "--no-fund", "--no-audit", "--fetch-retries", "0", "--", "--global", "--workspace",
             "missing", "--allow-unused-patches", "--no-dry-run"],
            cwd=plain, env=dict(env, PREFIX=str(prefix), npm_config_prefix=str(prefix)),
            capture_output=True, timeout=20)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out
        if alias == "ci":
            assert not (plain / "events").exists()
        else:
            observed = events(plain)
            assert observed == [["project", "install-ci-test", event, "true", [], ""]
                                for event in scripts], observed
            results.append(observed)
        assert (plain / "package-lock.json").read_bytes() == lock
        assert not (plain / "node_modules").exists() and not prefix.exists()

    for index, (source, flags, section) in enumerate((
        ("project", [], "devDependencies"),
        ("env", [], "devDependencies"),
        ("project", ["--no-save-dev"], "dependencies"),
        ("env", ["--save-prod"], "dependencies"),
        ("project", ["--save-prod", "--json"], None),
    )):
        case = root / f"save-type-{index}"
        (case / "local").mkdir(parents=True)
        raw = json.dumps(manifest, indent=2) + "\n"
        (case / "package.json").write_text(raw)
        (case / "local/package.json").write_text(json.dumps(dict(manifest, name="demo")))
        settings = dict(env)
        if source == "project":
            (case / ".npmrc").write_text("save-dev=true\n")
        else:
            settings["npm_config_save_dev"] = "true"
        out = subprocess.run(
            [*command, "install", "./local", "--silent", "--offline", "--ignore-scripts",
             "--no-audit", "--no-fund", *flags], cwd=case, env=settings,
            capture_output=True, timeout=20)
        if section is None:
            assert out.returncode == 1 and not out.stdout and out.stderr == (
                b"Exit prior to config file resolving\ncause\n"
                b"--save-dev cannot be provided when using --save-prod\n"), out
            assert (case / "package.json").read_text() == raw
            assert not (case / "package-lock.json").exists() and not (case / "node_modules").exists()
        else:
            assert out.returncode == 0 and not out.stdout and not out.stderr, out
            assert json.loads((case / "package.json").read_bytes())[section]["demo"] == "file:local"
            results.append(tuple((case / path).read_bytes() for path in
                                 ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    for index, extra in enumerate(([], ["--ignore-scripts"], ["./local"])):
        case = root / f"self-{index}"
        (case / "local").mkdir(parents=True)
        hooks = {"preinstall": "node probe.cjs", "install": "node probe.cjs"}
        (case / "package.json").write_text(json.dumps(dict(manifest, scripts=hooks), indent=2) + "\n")
        (case / "probe.cjs").write_text(probe)
        (case / "local/package.json").write_text(json.dumps(dict(manifest, name="demo")))
        invoke(case, "i", ".", "./", "missing/..", str(case.resolve()), *extra)
        if extra:
            assert not (case / "events").exists()
        else:
            assert events(case) == [["project", "install", event, None, [], ""] for event in hooks]
        assert not (case / "node_modules/project").exists() and not (case / "missing").exists()
        assert (case / "node_modules/demo").exists() == (extra == ["./local"])
        results.append(tuple((case / path).read_bytes() if (case / path).exists() else None
                             for path in ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    strategy = root / "strategy"
    strategy.mkdir()
    (strategy / "package.json").write_text(json.dumps(dict(manifest, scripts={"test": "node probe.cjs"})))
    (strategy / "package-lock.json").write_bytes(lock)
    (strategy / "probe.cjs").write_text("""
        const e = process.env
        const row = [e.npm_command, e.npm_config_legacy_bundling,
                     e.npm_config_global_style, e.npm_config_install_strategy]
        require("fs").writeFileSync("events", JSON.stringify(row))
    """)
    for alias, name in (("it", "install-test"), ("cit", "install-ci-test")):
        for flags in (["--legacy-bundling", "true"], ["--global-style=true"],
                      ["--legacy-bundling=false"], ["--global-style", "false"]):
            invoke(strategy, alias, "--dry-run", *flags)
            observed = events(strategy)
            assert observed == [[name, None, None, None]], (flags, observed)
            assert (strategy / "package-lock.json").read_bytes() == lock
            assert not (strategy / "node_modules").exists()
            results.append(observed)

    (strategy / "probe.cjs").write_text("""
        const e = process.env
        const row = [e.npm_config_save_dev, e.npm_config_save_bundle,
                     e.npm_config_save, e.npm_config_save_exact]
        require("fs").writeFileSync("events", JSON.stringify(row))
    """)
    for alias in ("it", "cit"):
        for flags in (["--save-dev", "--save-bundle", "--no-save"], ["-D", "-B", "--save=false"]):
            invoke(strategy, alias, "--dry-run", *flags)
            observed = events(strategy)
            assert observed == [["true", "true", "", None]], (flags, observed)
            assert (strategy / "package-lock.json").read_bytes() == lock
            assert not (strategy / "node_modules").exists()
            results.append(observed)

    for alias, name in (("it", "install-test"), ("cit", "install-ci-test")):
        case = root / f"lifecycle-{alias}"
        case.mkdir()
        events_in_order = ("preinstall", "install", "postinstall", "pretest", "test", "posttest")
        hooks = {event: "node probe.cjs" for event in events_in_order}
        (case / "probe.cjs").write_text(probe)
        (case / "package.json").write_text(json.dumps(dict(manifest, scripts=hooks)))
        (case / "package-lock.json").write_text(json.dumps({
            **manifest, "lockfileVersion": 3, "packages": {"": dict(manifest, hasInstallScript=True)}
        }))
        invoke(case, alias)
        observed = events(case)
        assert observed == [["project", name, event, None, [], ""] for event in events_in_order], observed
        results.append(observed)

        for extra in ([], ["--ignore-scripts"]):
            files = ("package-lock.json", "node_modules/.package-lock.json")
            before = {path: (case / path).read_bytes() for path in files if (case / path).exists()}
            invoke(case, alias, "--dry-run", *extra)
            observed = events(case)
            expected_events = ["test"] if extra else events_in_order
            assert observed == [["project", name, event, "true", [], ""]
                                for event in expected_events], observed
            after = {path: (case / path).read_bytes() for path in files if (case / path).exists()}
            assert after == before
            results.append(observed)

    for operation, existing, flags in (
        ("ci", False, []),
        ("ci", True, ["--omit=dev", "--no-package-lock"]),
        ("cit", True, []),
        ("ci", True, ["--dry-run"]),
    ):
        case = root / f"frozen-{operation}-{existing}-{len(flags)}"
        local = case / "local"
        local.mkdir(parents=True)
        modules = case / "node_modules"
        hidden = modules / ".package-lock.json"
        if existing:
            modules.mkdir()
            (modules / "old").write_text("kept")
            hidden.write_bytes(b"previous")
        child = {"name": "local", "version": "1.0.0"}
        (local / "package.json").write_text(json.dumps(dict(child, scripts={"install": "echo bad > ran"})))
        hooks = {key: "node probe.cjs" for key in ("preinstall", "install", "test")}
        package = dict(manifest, devDependencies={"local": "file:local"})
        (case / "package.json").write_text(json.dumps(dict(package, scripts=hooks)))
        (case / "probe.cjs").write_text("""
            const fs = require("fs")
            const seen = ["old", ".package-lock.json", "local"].map(p => fs.existsSync("node_modules/" + p))
            const row = [process.env.npm_lifecycle_event, ...seen]
            fs.appendFileSync("events", JSON.stringify(row) + "\\n")
        """)
        case_lock = case / "package-lock.json"
        before = json.dumps(dict(manifest, lockfileVersion=3, packages={
            "": dict(package, hasInstallScript=True), "local": dict(child, dev=True, hasInstallScript=True),
            "node_modules/local": {"resolved": "local", "link": True},
        })).encode()
        case_lock.write_bytes(before)
        invoke(case, operation, "--package-lock-only", *flags)
        observed = events(case)
        dry = "--dry-run" in flags
        assert observed == [[name, dry, existing and (dry or name != "preinstall"), False]
                            for name in hooks if name != "test" or operation == "cit"], observed
        assert case_lock.read_bytes() == before and not (local / "ran").exists()
        assert modules.exists() == existing
        if existing:
            assert sorted(p.name for p in modules.iterdir()) == ([".package-lock.json", "old"] if dry
                                                                 else [".package-lock.json"])
            if dry:
                assert hidden.read_bytes() == b"previous"
        results.append((observed, hidden.read_bytes() if existing else None))

    for ignored in ("true", "false"):
        case = root / f"lock-only-{ignored}"
        case.mkdir()
        hooks = {key: "node probe.cjs" for key in ("preinstall", "install", "prepare")}
        (case / "package.json").write_text(json.dumps(dict(manifest, scripts=hooks)))
        (case / "probe.cjs").write_text("""
            const fs = require('fs')
            const e = process.env
            const row = [e.npm_command, e.npm_lifecycle_event, fs.existsSync('package-lock.json')]
            fs.appendFileSync('events', JSON.stringify(row) + '\\n')
        """)
        invoke(case, "install", "--package-lock-only", f"--ignore-scripts={ignored}")
        if ignored == "false":
            observed = events(case)
            assert observed == [["install", event, event != "preinstall"] for event in hooks], observed
            results.append(observed)
        else:
            assert not (case / "events").exists()
        assert not (case / "node_modules").exists()
        results.append((case / "package-lock.json").read_bytes())

    generated = root / "generated"
    generated.mkdir()
    hooks = {"preinstall": "node probe.cjs", "install": "node probe.cjs"}
    (generated / "package.json").write_text(json.dumps(dict(
        manifest, dependencies={"demo": "file:vendor"}, scripts=hooks)))
    (generated / "probe.cjs").write_text("""
        const fs = require("fs")
        const event = process.env.npm_lifecycle_event
        if (event === "preinstall") {
            fs.mkdirSync("vendor")
            fs.writeFileSync("vendor/package.json", JSON.stringify({name: "demo", version: "1.0.0"}))
        }
        const row = [event, fs.existsSync("package-lock.json"), fs.existsSync("node_modules/demo/package.json")]
        fs.appendFileSync("events", JSON.stringify(row) + '\\n')
    """)
    invoke(generated, "install")
    observed = events(generated)
    assert observed == [["preinstall", False, False], ["install", True, True]], observed
    assert (generated / "node_modules/demo").samefile(generated / "vendor")
    results.append((observed, (generated / "package-lock.json").read_bytes(),
                    (generated / "node_modules/.package-lock.json").read_bytes()))

    preview = root / "preview"
    vendor = preview / "vendor"
    vendor.mkdir(parents=True)
    (vendor / "package.json").write_text(json.dumps(dict(
        manifest, name="demo", scripts={"install": "node dependency.cjs"})))
    (vendor / "dependency.cjs").write_text("require('fs').writeFileSync('ran', 'unexpected')")
    hooks = {event: "node probe.cjs" for event in ("preinstall", "install", "postinstall", "prepare")}
    (preview / "package.json").write_text(json.dumps(dict(
        manifest, dependencies={"demo": "file:vendor"}, scripts=hooks)))
    (preview / "probe.cjs").write_text(probe)
    invoke(preview, "install", "--ignore-scripts")
    marker = preview / "node_modules/keep"
    marker.write_bytes(b"preserve")
    protected = ("package.json", "package-lock.json", "node_modules/.package-lock.json",
                 "vendor/package.json", "node_modules/keep")
    baseline = tuple((preview / path).read_bytes() for path in protected)
    for operation, flags in (("install", []), ("ci", []), ("install", ["--ignore-scripts"]),
                             ("ci", ["--ignore-scripts"]), ("install", ["./vendor"])):
        invoke(preview, operation, "--dry-run", *flags)
        if flags:
            assert not (preview / "events").exists()
        else:
            observed = events(preview)
            assert observed == [["project", operation, event, "true", [], ""] for event in hooks], observed
            results.append(observed)
        assert not (vendor / "ran").exists()
        assert (preview / "node_modules/demo").samefile(vendor)
        assert tuple((preview / path).read_bytes() for path in protected) == baseline
    results.append(baseline)

    refreshed = root / "refreshed"
    (refreshed / "node_modules").mkdir(parents=True)
    (refreshed / "node_modules/old").write_bytes(b"before")
    stages = {"preinstall": "node probe.cjs seed", "install": "node probe.cjs stale",
              "postinstall": "node probe.cjs stale", "prepare": "node probe.cjs removed"}
    (refreshed / "package.json").write_text(json.dumps(dict(manifest, scripts=stages)))
    frozen = json.dumps({**manifest, "lockfileVersion": 3,
                         "packages": {"": dict(manifest, hasInstallScript=True)}}).encode()
    (refreshed / "package-lock.json").write_bytes(frozen)
    (refreshed / "probe.cjs").write_text("""
        const fs = require("fs")
        const pkg = JSON.parse(fs.readFileSync("package.json"))
        const event = process.env.npm_lifecycle_event
        if (event === "preinstall") {
            if (fs.readdirSync("node_modules").length) process.exit(7)
            pkg.scripts.install = "node probe.cjs new"
        } else if (event === "install") {
            pkg.scripts.postinstall = "node probe.cjs fresh"
            delete pkg.scripts.prepare
        }
        fs.writeFileSync("package.json", JSON.stringify(pkg))
        const row = [event, process.argv[2], process.env.npm_package_name]
        fs.appendFileSync("events", JSON.stringify(row) + '\\n')
    """)
    invoke(refreshed, "ci")
    observed = events(refreshed)
    assert observed == [["preinstall", "seed", "project"], ["install", "new", "project"],
                        ["postinstall", "fresh", "project"]], observed
    assert (refreshed / "package-lock.json").read_bytes() == frozen
    assert not (refreshed / "node_modules/old").exists()
    results.append((observed, (refreshed / "package.json").read_bytes()))

    failed = root / "failed-postinstall"
    (failed / "vendor").mkdir(parents=True)
    (failed / "vendor/package.json").write_text(json.dumps(dict(manifest, name="demo")))
    (failed / "package.json").write_text(json.dumps(dict(
        manifest, dependencies={"demo": "file:vendor"},
        scripts={"postinstall": "exit 7", "test": "echo unexpected > ran"})))
    invoke(failed, "install", "--ignore-scripts")
    files = ("package-lock.json", "node_modules/.package-lock.json")
    frozen = tuple((failed / path).read_bytes() for path in files)
    for alias in ("ci", "cit"):
        marker = failed / "node_modules/old"
        marker.write_bytes(b"obsolete")
        out = subprocess.run(
            [*command, alias, "--json", "--silent", "--offline", "--no-fund", "--no-audit"],
            cwd=failed, env=env, capture_output=True, timeout=20)
        assert out.returncode == 7 and not out.stderr, out
        report = json.loads(out.stdout)
        assert report["error"]["code"] == 7 and report["error"]["summary"] == "command failed"
        if os.name != "nt":
            assert report["error"]["detail"] == "sh -c exit 7", report
        results.append(out.stdout)
        assert not marker.exists() and not (failed / "ran").exists()
        assert (failed / "node_modules/demo").samefile(failed / "vendor")
        assert tuple((failed / path).read_bytes() for path in files) == frozen
    results.append(frozen)

    if os.name == "posix":
        signalled = root / "signalled"
        (signalled / "node_modules").mkdir(parents=True)
        (signalled / "node_modules/old").write_bytes(b"obsolete")
        hooks = {"preinstall": "kill -TERM $$", "install": "echo unexpected > ran"}
        (signalled / "package.json").write_text(json.dumps(dict(manifest, scripts=hooks)))
        (signalled / "package-lock.json").write_bytes(lock)
        out = subprocess.run(
            [*command, "ci", "--json", "--silent", "--offline", "--no-fund", "--no-audit"],
            cwd=signalled, env=env, capture_output=True, timeout=20)
        assert (out.returncode, out.stdout, out.stderr) == (-signal.SIGTERM, b"", b""), out
        assert not (signalled / "node_modules/old").exists() and not (signalled / "ran").exists()
        assert (signalled / "package-lock.json").read_bytes() == lock
        results.append(out.returncode)

    for index, flags in enumerate(([], ["--dry-run"], ["--package-lock-only"])):
        case = root / f"failed-report-{index}"
        case.mkdir()
        (case / "package.json").write_text(json.dumps(dict(manifest, scripts={"postinstall": "exit 7"})))
        out = subprocess.run(
            [*command, "install", "--json", "--offline", "--no-fund", "--no-audit",
             "--loglevel=error", "--logs-max=0", *flags],
            cwd=case, env=env, capture_output=True, timeout=20)
        assert out.returncode == 7 and b"command failed" in out.stderr, out
        report = json.loads(out.stdout)
        assert report["error"]["code"] == 7 and "added" not in report, report
        assert (case / "package-lock.json").exists() == ("--dry-run" not in flags)
        results.append(out.stdout)

    declared = root / "declared"
    declared.mkdir()
    (declared / "package.json").write_text(json.dumps(dict(manifest, scripts={"preinstall": "node declare.cjs"})))
    (declared / "declare.cjs").write_text("""
        const fs = require("fs")
        const pkg = JSON.parse(fs.readFileSync("package.json"))
        fs.mkdirSync("vendor")
        fs.writeFileSync("vendor/package.json", JSON.stringify({name: "demo", version: "1.0.0"}))
        pkg.dependencies = {demo: "file:vendor"}
        fs.writeFileSync("package.json", JSON.stringify(pkg))
    """)
    invoke(declared, "install")
    assert (declared / "node_modules/demo").samefile(declared / "vendor")
    results.append(tuple((declared / path).read_bytes() for path in
                         ("package.json", "package-lock.json", "node_modules/.package-lock.json")))

    literal = root / "literal"
    local = literal / "local"
    local.mkdir(parents=True)
    (literal / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (local / "package.json").write_text(json.dumps(dict(manifest, name="demo")))
    prefix = root / "literal-store"
    modules = (prefix if os.name == "nt" else prefix / "lib") / "node_modules"
    sibling = modules / "unrelated/package.json"
    sibling.parent.mkdir(parents=True)
    sibling.write_text(json.dumps(dict(manifest, name="unrelated")))
    for alias, spec in (("install", "./local"), ("uninstall", "--save"), ("rm", "--save")):
        opts = ["-g", "--prefix", str(prefix)] if alias == "rm" else []
        if alias != "install":
            opts.append("--json")
        out = subprocess.run(
            [*command, alias, *opts, "--silent", "--offline", "--ignore-scripts",
             "--no-audit", "--no-fund", "--", spec],
            cwd=literal, env=dict(env, PREFIX=str(prefix), npm_config_prefix=str(prefix)),
            capture_output=True, timeout=20)
        current = tuple((literal / path).read_bytes() for path in
                        ("package.json", "package-lock.json", "node_modules/.package-lock.json"))
        if alias == "install":
            assert out.returncode == 0 and not out.stdout and not out.stderr, out
            snapshot = current
            results.append(snapshot)
        else:
            assert out.returncode == 1 and not out.stderr, out
            label = "npm" if len(command) == 2 else "mod"
            assert json.loads(out.stdout) == {"error": {
                "code": "ERMARGS", "summary": "Remove arguments must only contain package names, "
                f"eg:\n    {label} rm <pkg>", "detail": "",
            }}, out
            assert current == snapshot
        assert (literal / "node_modules/demo").samefile(local) and sibling.exists()

    project = root / "monorepo"
    member = project / "member"
    member.mkdir(parents=True)
    (project / "package.json").write_text(
        json.dumps(dict(manifest, workspaces=["member"], scripts=scripts)))
    (member / "package.json").write_text(
        json.dumps(dict(manifest, name="member", scripts=scripts)))
    for directory in (project, member):
        (directory / "probe.cjs").write_text(probe)
    for selector in ([], ["-w", "member"]):
        absent = str(project / "missing-shell")
        args = ["exec", "--offline", "--silent", "--json", *selector,
                "--script-shell", absent, "-c", "echo forbidden > marker"]
        out = subprocess.run([*command, *args], cwd=project, env=env,
                             capture_output=True, timeout=30)
        assert out.returncode == (0xFFFFF026 if os.name == "nt" else 254), out
        assert not out.stderr and not any((p / "marker").exists() for p in (project, member)), out
        assert json.loads(out.stdout) == {"error": {
            "code": "ENOENT",
            "summary": f"spawn {absent} ENOENT",
            "detail": f"This is related to {label} not being able to find a file.",
        }}, out
    (member / "options.cjs").write_text("""
        const e = process.env
        const row = [e.npm_config_foreground_scripts, e.npm_config_if_present,
                     e.npm_config_workspaces_update, e.npm_config_workspace, e.npm_lifecycle_event]
        require("fs").writeFileSync("events", JSON.stringify(row))
    """)
    for alias, flags in (("exec", ["--foreground-scripts", "true", "--no-workspaces-update"]),
                         ("x", ["--foreground-scripts=true", "--workspaces-update=false"])):
        invoke(project, alias, "-w", "member", *flags, "--if-present", "-c", "node options.cjs")
        observed = events(member)
        assert observed == [["true", None, "", None, "npx"]], observed
        results.append(observed)
    for alias, name in (("it", "install-test"), ("cit", "install-ci-test")):
        for cwd, selectors, relative in ((project, ["-w", "member"], "member"), (member, [], "")):
            invoke(cwd, alias, *selectors, "--ignore-scripts")
            assert not (project / "events").exists()
            observed = events(member)
            assert observed == [["member", name, "test", None, [], relative]], observed
            results.append((observed, (project / "package-lock.json").read_bytes(),
                            (project / "node_modules/.package-lock.json").read_bytes()))
    (member / "identity.cjs").write_text("""
        const e = process.env
        const relative = require("path").relative
        const identity = [e.npm_package_name, relative(process.cwd(), e.npm_package_json),
                          relative(e.npm_config_local_prefix, process.cwd())]
        console.log(JSON.stringify(identity))
    """)
    for cwd, flags, expected in (
        (project, ["-w", "member"], ["project", "package.json", "member"]),
        (member, [], ["project", "package.json", "member"]),
        (member, ["--no-workspaces"], ["member", "package.json", ""]),
    ):
        out = subprocess.run([*command, "exec", "--offline", "--silent", *flags, "-c", "node identity.cjs"],
                             cwd=cwd, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stderr and json.loads(out.stdout) == expected, out
        results.append(out.stdout)
    (member / ".npmrc").write_text("ignore-scripts=true\n")
    for action, extra in (("test", []), ("exec", ["-c", "echo ok"]),
                          ("it", ["--no-audit", "--no-fund"]), ("cit", ["--no-audit", "--no-fund"])):
        variants = [(member, ["--loglevel=warn"], True), (member, ["--silent"], False),
                    (project, ["-w", "member", "--loglevel=warn"], False)]
        if action in ("test", "exec"):
            variants.append((member, ["--no-workspaces", "--loglevel=warn"], False))
        for cwd, flags, warn in variants:
            args = [*command, action, "--offline", *flags, *extra]
            out = subprocess.run(args, cwd=cwd, env=env, capture_output=True, timeout=30)
            expected = f"{label} warn config ignoring workspace config at {member.resolve() / '.npmrc'}\n" if warn else ""
            assert out.returncode == 0 and out.stderr.decode() == expected, (args, cwd, expected, out)
            if action != "exec":
                (member / "events").unlink()
    (member / ".npmrc").unlink()
    modules = plain / "node_modules"
    modules.mkdir(exist_ok=True)
    marker = modules / "marker"
    marker.write_bytes(b"kept")
    hidden = modules / ".package-lock.json"
    hidden.write_bytes(b'{"lockfileVersion":3,"packages":{}}')
    for alias, override, flags, patch in (
        ("ci", {"npm_config_global": "true"}, [], None),
        ("cit", {"npm_config_location": "global"}, ["--allow-unused-patches"], None),
        ("clean-install-test", {}, ["-g"], None),
        ("ci", {}, ["--no-allow-unused-patches"], "allow-unused-patches"),
        ("cit", {}, ["--ignore-patch-failures=false"], "ignore-patch-failures"),
        ("clean-install-test", {}, ["--ignore-patch-failures", "--no-allow-unused-patches"],
         "allow-unused-patches"),
    ):
        out = subprocess.run([*command, alias, "--silent", "--json", "--no-audit", *flags],
                             cwd=plain, env={**env, **override}, capture_output=True, timeout=20)
        assert out.returncode == 1 and not out.stderr, out
        label = "npm" if len(command) == 2 else "mod"
        assert json.loads(out.stdout) == {"error": {
            "code": "ECIPATCHFLAG" if patch else "ECIGLOBAL",
            "summary": (f"The --{patch} flag is not allowed with `{label} ci`." if patch else
                        f"`{label} ci` does not work for global packages"),
            "detail": "",
        }}, out
        assert marker.read_bytes() == b"kept" and not (plain / "events").exists()
        assert hidden.read_bytes() == b'{"lockfileVersion":3,"packages":{}}'
        assert (plain / "package-lock.json").read_bytes() == lock
    for source, explicit in (("cli", False), ("cli", True), ("global", False),
                             ("location", False), ("global", True)):
        case = root / f"{source}-{'explicit' if explicit else 'inherited'}"
        prefix, cwd = case / "prefix", case / "project"
        for directory, name in ((prefix, "store"), (cwd, "local-project")):
            directory.mkdir(parents=True)
            (directory / "package.json").write_text(
                json.dumps(dict(manifest, name=name, scripts=scripts)))
            (directory / "probe.cjs").write_text("""
                const e = process.env
                const row = [e.npm_command, e.npm_config_global, e.npm_config_location, e.npm_package_name,
                             require('path').relative(e.npm_config_global_prefix, e.EXPECTED_PREFIX)]
                require('fs').writeFileSync('global-event', JSON.stringify(row))
            """)
        inherited = case / "unused" if explicit else prefix
        settings = dict(env, npm_config_prefix=str(inherited), PREFIX=str(inherited),
                        EXPECTED_PREFIX=str(prefix))
        args = ["it", "--offline", "--ignore-scripts", "--silent", "--no-audit", "--no-fund"]
        if source == "cli":
            args.append("-g")
        elif source == "global":
            settings["npm_config_global"] = "true"
        else:
            settings["npm_config_location"] = "global"
        if explicit:
            args.extend(["--prefix", str(prefix)])
        out = subprocess.run([*command, *args], cwd=cwd, env=settings,
                             timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out
        chosen, other = (prefix, cwd) if explicit else (cwd, prefix)
        row = json.loads((chosen / "global-event").read_text())
        assert row[0] == "install-test" and row[3:] == ["store" if explicit else "local-project", ""], row
        if source == "location":
            assert row[2] == "global", row
        else:
            assert row[1] == "true", row
        assert not (other / "global-event").exists() and not (case / "unused").exists()
        modules = (prefix if os.name == "nt" else prefix / "lib") / "node_modules"
        assert (modules / "local-project").samefile(cwd)
        assert not (cwd / "node_modules").exists() and not (cwd / "package-lock.json").exists()
        results.append(row)
    return results


def main():
    mod = [str(Path(sys.argv[1]).resolve(strict=True))]
    npm = ["node", str(Path(sys.argv[2]).resolve(strict=True))]
    assert subprocess.check_output([*npm, "--version"], text=True).strip() == "12.2.3"
    with tempfile.TemporaryDirectory() as temp:
        expected = exercise(Path(temp) / "npm", npm)
        actual = exercise(Path(temp) / "mod", mod)
        assert actual == expected, (actual, expected)
    print("Matched npm it/cit script targets, lifecycle environments, public and hidden locks")


if __name__ == "__main__":
    main()
