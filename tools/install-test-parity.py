"""Compare composite lifecycle dispatch and lockfiles with pinned npm offline."""
import json
import os
import signal
from pathlib import Path
import subprocess
import sys
import tempfile


def exercise(root, command):
    home = root / "home"
    home.mkdir(parents=True)
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "ComSpec", "PATHEXT")
           if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), npm_config_cache=str(home / "cache"),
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
