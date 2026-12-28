"""Compare offline process diagnostics and usage pages against the pinned npm CLI."""
from concurrent.futures import ThreadPoolExecutor
import difflib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check_exec_sessions(binary, oracle, root, env):
    """Exercise non-terminal, terminal and offline branches of libnpmexec."""
    if os.name != "posix":
        return
    import pty
    project = root / "exec-sessions"
    member = project / "ws"
    member.mkdir(parents=True)
    (project / "package.json").write_text(json.dumps({
        "name": "host", "version": "1.0.0", "workspaces": ["ws"],
        "dependencies": {"demo": "1.0.0"},
    }))
    (member / "package.json").write_text('{"name":"child","version":"1.0.0"}')
    package = project / "node_modules/demo"
    package.mkdir(parents=True)
    (package / "package.json").write_text(
        '{"name":"demo","version":"1.0.0","bin":{"probe":"probe"}}')
    (package / "probe").write_text("#!/bin/sh\necho demo\n")
    (package / "probe").chmod(0o755)
    bins = package.parent / ".bin"
    bins.mkdir()
    (bins / "probe").symlink_to("../demo/probe")

    def compare(args, expected, terminal=False, ci=False, leading=()):
        results = []
        for command in (["node", oracle], [binary]):
            script = 'probe\necho "$npm_package_name $npm_command $npm_lifecycle_event $npm_lifecycle_script"\nexit 18\n'
            options = {"input": script}
            if terminal:
                master, slave = pty.openpty()
                options = {"stdin": slave}
            try:
                if terminal:
                    os.write(master, b"exit 0\n")
                result = subprocess.run(
                    [*command, *leading, "exec", *args], cwd=project, env=dict(env, CI=str(ci).lower()),
                    text=True, capture_output=True, timeout=30, **options)
            finally:
                if terminal:
                    os.close(master)
                    os.close(slave)
            # Normalize only the log prefix. Preserve the prompt and child output.
            stderr = result.stderr.replace("npm notice ", "mod notice ").replace(
                "npm warn ", "mod warn ").replace("\x1b[1mnpm\x1b[22m ", "\x1b[1mmod\x1b[22m ")
            results.append((result.returncode, result.stdout, stderr))
        if results[0] != results[1] or results[0][0] != expected:
            raise AssertionError((args, results))
        if expected == 1 and json.loads(results[0][1])["error"]["code"] != "ENOTCACHED":
            raise AssertionError((args, results))

    for args in ([], ["--package=demo"], ["--package=demo@1.0.0", "--no"], ["--workspace=child"]):
        compare(args, 18)
    for args in ([], ["--workspace=child"], ["--workspace=child", "--color", "always"]):
        compare(args, 0, terminal=True)
    for leading in (["--color", "always"], ["--no-color"]):
        compare(["--workspace=child"], 0, terminal=True, leading=leading)
    compare([], 0, terminal=True, ci=True)
    for args in (["--yes", "missing-bin"], ["--no", "missing-bin"], ["@demo/missing"]):
        compare(["--silent", "--json", *args], 1)
    print("Matched 13 exec shell and offline metadata cases")


def check(binary, oracle, root):
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               npm_config_registry="http://127.0.0.1:1/", npm_config_cache=str(root / ".cache"))
    (root / "package.json").write_text('{"name":"usage-fixture","private":true}')
    check_exec_sessions(binary, oracle, root, env)
    source = oracle.parents[1] / "lib/utils/cmd-list.js"
    script = """
        const {commands, aliases} = require(process.argv[1])
        const path = require('node:path')
        const nested = []
        for (const group of ['stage', 'trust']) {
          const parent = require(path.resolve(path.dirname(process.argv[1]), '../commands', group))
          for (const action of Object.keys(parent.subcommands)) nested.push([group, action])
        }
        console.log(JSON.stringify([commands, Object.keys(aliases), nested]))
    """
    commands, aliases, nested = json.loads(subprocess.check_output(
        ["node", "-e", script, str(source)], cwd=root, env=env, timeout=15))
    if not commands or not aliases or len(set(commands)) != len(commands):
        raise ValueError("Invalid pinned command inventory")

    def run(args, cwd=root):
        return subprocess.run(args, cwd=cwd, env=env, capture_output=True, timeout=30, text=True)

    explore = root / "explore"
    demo = explore / "node_modules/demo"
    demo.mkdir(parents=True)
    (explore / "package.json").write_text("{}")
    (demo / "package.json").write_text(json.dumps({
        "name": "demo", "version": "1.2.3", "scripts": {"_explore": "exit 99"},
    }))
    (demo / "event.cjs").write_text(
        "console.log(process.env.npm_command, process.env.npm_lifecycle_event, process.argv[2])")
    for options in ([], ["--silent"], ["--loglevel=warn"]):
        for child, status in ((["node", "event.cjs", "--silent"], 0), (["exit", "7"], 7)):
            args = ["explore", "demo", "--logs-max=0", *options,
                    *(["--json"] if status else []), "--", *child]
            npm = run(["node", oracle, *args], cwd=explore)
            native = run([binary, *args], cwd=explore)
            err = npm.stderr.replace("npm notice run ", "mod notice run ").replace(
                "npm error ", "mod error ")
            if (npm.returncode != status or native.returncode != status
                    or (npm.stdout, err) != (native.stdout, native.stderr)):
                raise AssertionError((args, npm, native))
    print("Matched 6 explore lifecycle notices, environments and failure reports")

    for parts in (["root"], ["prefix"], ["pkg", "get", "name"], ["list", "--json"]):
        for args in (
            ["--offline", *parts, "--ignore-scripts", "--no-audit", "--no-fund"],
            ["--offline", "false", *parts, "--prefer-offline=false", "--no-ignore-scripts", "false"],
            [*parts, "--no-prefer-online=false", "--ignore-scripts", "false", "--fund", "true"],
        ):
            npm = run(["node", oracle, *args])
            native = run([binary, *args])
            expected = npm.returncode, npm.stdout, npm.stderr
            actual = native.returncode, native.stdout, native.stderr
            if expected != actual or npm.returncode or not npm.stdout:
                raise AssertionError((args, expected, actual))
    print("Matched 12 local commands with shared offline, script and report options")

    for parts in (["root"], ["prefix"], ["pkg", "get", "name"]):
        for args in (["--no-bin-links", *parts, "--foreground-scripts", "true"],
                     ["--strict-peer-deps", "false", *parts, "--legacy-peer-deps=true"],
                     [*parts, "--no-package-lock", "false", "--bin-links=false"]):
            npm = run(["node", oracle, *args])
            native = run([binary, *args])
            expected = npm.returncode, npm.stdout, npm.stderr
            actual = native.returncode, native.stdout, native.stderr
            if actual != expected or npm.returncode or not npm.stdout:
                raise AssertionError((args, expected, actual))
    print("Matched 9 local commands with bin, script, lock and peer options")

    for command in ("root", "prefix"):
        for args in (["--color", "always", command],
                     [command, "--color=always", "--include-workspace-root"],
                     ["--no-color", command, "--include-workspace-root", "false"],
                     [command, "--color", "false", "--no-include-workspace-root"]):
            npm = run(["node", oracle, *args])
            native = run([binary, *args])
            expected = npm.returncode, npm.stdout, npm.stderr
            actual = native.returncode, native.stdout, native.stderr
            if actual != expected or npm.returncode or not npm.stdout:
                raise AssertionError((args, expected, actual))
    print("Matched 8 root and prefix display options")

    for parts in (["root"], ["prefix"], ["pkg", "get", "name"]):
        for args in (["-f", *parts], [*parts, "--force", "true"], ["--force", *parts, "--no-force"],
                     [*parts, "--force", "--silent"], [*parts, "--force", "--loglevel=error"]):
            npm = run(["node", oracle, *args])
            native = run([binary, *args])
            expected = npm.returncode, npm.stdout, npm.stderr.replace("npm warn", "mod warn")
            actual = native.returncode, native.stdout, native.stderr
            if actual != expected or npm.returncode or not npm.stdout:
                raise AssertionError((args, expected, actual))
    print("Matched 15 force warning, override and logging combinations")

    manifest = root / "package.json"
    original = manifest.read_bytes()
    manifest.write_text(json.dumps({
        "name": "usage-fixture", "scripts": {"build": "x" * 70, "test": "node test.js"},
        "keywords": ["one", "two", "red", "test", "abc", "dev", "x", "four", "six"],
        "wide": ["雪", "rust", "e\u0301", "a", "猫", "東京", "abc", "🦀", "end"],
        "indexed": {"z": 1.0, "10": 1000.0, "02": 2, "4294967295": 3, "0": 4, "2": 5, "+1": 6,
                    "4294967294": 7, "-0": 8, "a": 9},
        "numbers": [100, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], "many": list(range(102)),
        "meta": {"a": {"b": {"c": {"d": 1}}}}, "labels": {"$custom": True, "a-b": False},
        "contributors": [{"name": f"Contributor {i}", "url": "https://example.test/"} for i in range(3)],
        "short": {"a": "🦀" * 31}, "long": {"a": "🦀" * 32},
    }))
    try:
        for fields in (["scripts"], ["meta"], ["labels"], ["contributors"], ["short", "long"],
                       ["indexed"], ["indexed", "--json"], ["indexed", "labels"],
                       ["keywords"], ["wide"], ["numbers"], ["many"], ["many", "numbers"],
                       ["meta", "labels"], ["scripts", "contributors"], []):
            args = ["pkg", "get", *fields]
            npm = run(["node", oracle, *args])
            native = run([binary, *args])
            expected = npm.returncode, npm.stdout, npm.stderr
            actual = native.returncode, native.stdout, native.stderr
            if actual != expected or npm.returncode or not npm.stdout:
                raise AssertionError((args, expected, actual))
        for args in (["--color", "always", "pkg", "get", "labels"],
                     ["pkg", "get", "meta", "--color=always"],
                     ["pkg", "--color", "always", "get", "short", "long", "labels", "numbers", "wide"],
                     ["pkg", "get", "--color=always", "--json", "labels"],
                     ["pkg", "--color=always", "get", "--no-color", "labels"],
                     ["pkg", "get", "--color", "false", "labels"]):
            npm = run(["node", oracle, *args])
            native = run([binary, *args])
            expected = npm.returncode, npm.stdout, npm.stderr
            actual = native.returncode, native.stdout, native.stderr
            if actual != expected or npm.returncode or not npm.stdout:
                raise AssertionError((args, expected, actual))
    finally:
        manifest.write_bytes(original)
    print("Matched npm pkg get object layout, field quoting, color and depth")

    project = root / "custom-prefix"
    project.mkdir()
    (project / "package.json").write_text('{"name":"child"}')
    (root / "set").write_text("json=true\n")
    (root / "delete").write_text("json=false\nforce=true\n")
    for args in (["--userconfig", "set", "pkg", "get", "name", "--prefix", project.name],
                 ["pkg", "--globalconfig", "delete", "--userconfig", "set", "get", "name"],
                 ["pkg", "get", "name", "--userconfig=set", "--globalconfig=delete", "--no-force"],
                 ["--globalconfig", "delete", "root", "--prefix", project.name],
                 ["prefix", "--globalconfig=delete", "--prefix", project.name]):
        npm = run(["node", oracle, *args])
        native = run([binary, *args])
        expected = npm.returncode, npm.stdout, npm.stderr.replace("npm warn", "mod warn")
        actual = native.returncode, native.stdout, native.stderr
        if actual != expected or npm.returncode or not npm.stdout:
            raise AssertionError((args, expected, actual))
    print("Matched relative user and global config paths with command-shaped filenames")

    registry = "http://127.0.0.1:9/"
    for args in (["--cache", "fix", "pkg", "get", "name"],
                 ["pkg", "--cache", "get", "--registry", registry, "get", "name"],
                 ["pkg", "get", "name", "--cache=fix", f"--registry={registry}"],
                 ["--registry", registry, "prefix", "--cache", "fix"],
                 ["root", "--cache=fix", "--registry", registry, "--prefix", project.name],
                 ["pkg", "get", "--", "--cache", "name"]):
        npm = run(["node", oracle, *args])
        native = run([binary, *args])
        expected = npm.returncode, npm.stdout, npm.stderr
        actual = native.returncode, native.stdout, native.stderr
        if actual != expected or npm.returncode or not npm.stdout:
            raise AssertionError((args, expected, actual))
    print("Matched cache and registry operands on local package commands")

    for version in ("1.0.0", "2.0.0"):
        package = root / version
        package.mkdir()
        (package / "package.json").write_text(json.dumps({"name": "demo", "version": version}))
        (package / "image.png").write_text(f"pixel-{version}\n")
    for flag in ("-a", "--a", "--all", "--all=false", "--no-all", "--diff-text"):
        args = ["diff", "--diff=./1.0.0", "--diff=./2.0.0", flag]
        npm = run(["node", oracle, *args])
        native = run([binary, *args])
        if (npm.returncode or native.returncode or npm.stdout != native.stdout
                or npm.stderr != native.stderr or "image.png" not in npm.stdout
                or "+pixel-2.0.0" in npm.stdout):
            raise AssertionError((args, npm.stdout, native.stdout, npm.stderr, native.stderr))
    print("Matched six binary diff option combinations")

    # The version-only path exits before log rotation even with a log directory.
    for command, label in ((["node", oracle], "npm"), ([binary], "mod")):
        folder = root / f"{label}-version-logs"
        folder.mkdir()
        name = "2025-01-01T00_00_00_000Z-debug-0.log" if label == "npm" else "mod-1700000000000000001-7-debug-0.log"
        existing = folder / name
        existing.write_bytes(b"original")
        result = run([*command, "--logs-dir", folder, "--logs-max=1", "--version"])
        if result.returncode or list(folder.iterdir()) != [existing] or existing.read_bytes() != b"original":
            raise AssertionError((label, "version command changed log files", result.returncode))

    probe = root / "script-config"
    probe.mkdir()
    (probe / "package.json").write_text(json.dumps({
        "name": "script-config", "version": "1.0.0", "scripts": {"test": "node probe.cjs"}}))
    (probe / "probe.cjs").write_text("console.log(process.env.npm_config_node_gyp)\n")
    for command in (["node", oracle], [binary]):
        result = subprocess.run([*command, "--node-gyp", "custom.js", "-s", "tst"],
                                cwd=probe, env=env, text=True, capture_output=True, timeout=30)
        if result.returncode or result.stdout != str(probe / "custom.js") + "\n" or result.stderr:
            raise AssertionError((command, result.returncode, result.stdout, result.stderr))
    print("Matched absolute node-gyp script path through the test alias")

    # Missing scripts must not run a lifecycle or create project metadata.
    def missing(command, args, limit=0, cwd=root):
        result = run([*command, *args, f"--logs-max={limit}"], cwd=cwd)
        return result.returncode, result.stdout, result.stderr

    for command in ("root", "prefix"):
        for flags in (["-w", "demo"], ["--workspace=demo", "--json"], ["--workspaces", "-s", "--json"],
                      ["--no-workspaces", "--workspace", "demo"], ["--global", "-w", "demo"]):
            args = [command, *flags]
            code, out, err = missing(["node", oracle], args)
            expected = (code, out, err.replace("npm error", "mod error"))
            actual = missing([binary], args)
            if actual != expected or code != 1:
                raise AssertionError((args, expected, actual))
    print("Matched 10 workspace rejection diagnostics for root and prefix")

    manifest = root / "package.json"
    original = manifest.read_bytes()
    empty = root / "missing-manifest"
    empty.mkdir()
    def expected_missing_file(args, cwd=root):
        code, out, err = missing(["node", oracle], args, cwd=cwd)
        detail = "This is related to npm not being able"
        return (code, out.replace(detail, detail.replace("npm", "mod")),
                err.replace("npm error", "mod error").replace(detail, detail.replace("npm", "mod")))

    (explore / "node_modules/empty").mkdir()
    for name in ("absent", "empty"):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["explore", name, *flags, "--logs-max=0", "--", "echo", "ok"]
            npm = run(["node", oracle, *args], cwd=explore)
            native = run([binary, *args], cwd=explore)
            detail = "This is related to npm not being able"
            out = npm.stdout.replace(detail, detail.replace("npm", "mod"))
            err = npm.stderr.replace("npm error", "mod error").replace(
                detail, detail.replace("npm", "mod"))
            if (npm.returncode != 254 or native.returncode != 254
                    or (out, err) != (native.stdout, native.stderr)):
                raise AssertionError((args, npm, native))
    print("Matched 6 missing explore manifest diagnostics")

    for action in (["get", "name"], ["set", "name=demo"], ["delete", "name"], ["delete", ""], ["fix"]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["--prefix", str(empty), "pkg", *action, *flags]
            expected = expected_missing_file(args)
            actual = missing([binary], args)
            if (expected[0] != 254 or actual != expected or (empty / "package.json").exists()
                    or manifest.read_bytes() != original):
                raise AssertionError((args, expected, actual))
    print("Matched 15 missing manifest errors and verified no file was created")

    for action in (["run"], ["run-script", "missing", "--if-present"], ["t", "--if-present"],
                   ["start"], ["stop"], ["restart"], ["run", "-w", "missing"],
                   ["run", "--workspaces"], ["test", "-w", "missing", "--if-present"]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["--prefix", str(empty), *action, *flags]
            expected = expected_missing_file(args)
            actual = missing([binary], args)
            if (expected[0] != 254 or actual != expected or (empty / "package.json").exists()
                    or manifest.read_bytes() != original):
                raise AssertionError((args, expected, actual))
    print("Matched 27 missing lifecycle manifest errors including optional scripts")

    absent = empty / "absent"
    for action in (["run"], ["test"], ["start", "--if-present"]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["--prefix", str(absent), *action, *flags]
            expected = expected_missing_file(args)
            actual = missing([binary], args)
            if expected[0] != 254 or actual != expected or absent.exists():
                raise AssertionError((args, expected, actual))
    print("Matched 9 absent script prefix errors without creating directories")

    for action in (["exec", "--call", "echo unexpected"], ["exec", "--workspaces", "-c", "echo unexpected"],
                   ["pkg", "get", "name"], ["pkg", "delete", "name"]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["--prefix", str(absent / "nested"), *action, *flags]
            expected = expected_missing_file(args)
            actual = missing([binary], args)
            if (expected[0] != 254 or actual != expected or absent.exists()
                    or manifest.read_bytes() != original):
                raise AssertionError((args, expected, actual))
    print("Matched 12 absent exec and pkg prefix errors without changing the caller")

    clean = root / "missing-lock"
    kept = clean / "node_modules/untouched"
    kept.parent.mkdir(parents=True)
    kept.write_text("kept")
    (clean / "package.json").write_text('{"name":"missing-lock"}')

    def clean_usage(text):
        return (text.replace("npm error", "mod error").replace("`npm ", "`mod ")
                .replace("npm ci", "mod ci").replace("npm help ci", "mod help ci"))

    for action in (["ci"], ["cit"], ["--prefix", str(absent), "ic"],
                   ["--prefix", str(empty), "ci"]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = [*action, *flags]
            code, out, err = missing(["node", oracle], args, cwd=clean)
            expected = (code, clean_usage(out), clean_usage(err))
            actual = missing([binary], args, cwd=clean)
            if code != 1 or actual != expected or absent.exists() or kept.read_text() != "kept":
                raise AssertionError((args, expected, actual))
    print("Matched 12 missing lockfile usage errors and preserved node_modules")

    local = clean / "local"
    local.mkdir()
    (clean / "package.json").write_text(json.dumps({
        "name": "app", "version": "1.0.0", "dependencies": {"local": "file:local"},
    }))
    stale = json.dumps({"name": "app", "lockfileVersion": 3,
                        "packages": {"": {"name": "app", "version": "1.0.0"}}})
    lock = clean / "package-lock.json"

    def check_stale(content, flag):
        lock.write_text(content)
        for mode in ([], ["--silent", "--json"]):
            args = ["ci", "--ignore-scripts", "--no-fund", "--no-audit", flag, *mode]
            code, out, err = missing(["node", oracle], args, cwd=clean)
            expected = (code, clean_usage(out), clean_usage(err))
            actual = missing([binary], args, cwd=clean)
            if code != 1 or actual != expected or lock.read_text() != content or kept.read_text() != "kept":
                raise AssertionError((args, expected, actual))

    for version in ({"version": "1.0.0"}, {}):
        (local / "package.json").write_text(json.dumps({"name": "local", **version}))
        for flag in ("--no-install-links", "--install-links"):
            check_stale(stale, flag)
    for content in (
        "{",
        json.dumps({"lockfileVersion": 99, "packages": {"": {}}}),
        json.dumps({"lockfileVersion": 3, "packages": {"": {}, "node_modules/demo": None}}),
        json.dumps({"lockfileVersion": 3, "packages": 42}),
    ):
        check_stale(content, "--dry-run")
    print("Matched 16 malformed and stale local lock errors before cleanup")

    (clean / "package.json").unlink()
    lock.unlink()
    (clean / "npm-shrinkwrap.json").write_text(stale)
    for content, extra, status in (
        (None, [], 1),
        ("{", [], 1),
        (stale, [], 1),
        ('{"lockfileVersion":3,"packages":{"":{}}}', [], 254),
        ('{"lockfileVersion":3,"packages":{"":{}}}', ["--dry-run"], 0),
    ):
        if content is not None:
            lock.write_text(content)
        for flags in (["--json"], ["--json", "--silent"]):
            args = ["ci", "--ignore-scripts", "--no-fund", "--no-audit", *extra, *flags]
            code, out, err = expected_missing_file(args, cwd=clean)
            expected = (code, clean_usage(out), clean_usage(err))
            actual = missing([binary], args, cwd=clean)
            if code != status or actual != expected or kept.read_text() != "kept":
                raise AssertionError((args, expected, actual))
            assert not (clean / "package.json").exists()
            assert (lock.read_text() if lock.exists() else None) == content
    print("Matched 10 manifest-free ci diagnostics and previews before cleanup")

    shell_root = root / "absent-shell"
    shell_root.mkdir()
    (shell_root / "package.json").write_text(json.dumps({
        "name": "demo", "version": "1.2.3", "scripts": {"test": "echo ok"},
    }))
    for flags in ([], ["--json"], ["--silent", "--json"]):
        args = ["test", "--script-shell", str(shell_root / "missing-shell"), *flags]
        code, out, err = expected_missing_file(args, cwd=shell_root)
        expected = (code, out, err.replace("npm notice run ", "mod notice run "))
        actual = missing([binary], args, cwd=shell_root)
        if code != 254 or actual != expected:
            raise AssertionError((args, expected, actual))
    print("Matched 3 missing lifecycle shell diagnostics")

    for prefix in (["node", oracle], [binary]):
        for selector, baseline in (("--silent", []), ("--version", ["--version"])):
            expected = run([*prefix, *baseline], cwd=shell_root)
            actual = run([*prefix, "--no-script-shell", "test", selector], cwd=shell_root)
            if ((expected.returncode, expected.stdout, expected.stderr)
                    != (actual.returncode, actual.stdout, actual.stderr)
                    or expected.returncode != int(not baseline) or not expected.stdout):
                raise AssertionError((prefix, selector, expected, actual))
    args = ["--no-script-shell", str(shell_root / "missing-shell"), "test", "--silent", "--json"]
    expected = expected_missing_file(args, cwd=shell_root)
    actual = missing([binary], args, cwd=shell_root)
    if expected[0] != 254 or actual != expected:
        raise AssertionError((args, expected, actual))
    print("Matched 3 negated shell cases before command discovery")

    (shell_root / "package.json").write_text(json.dumps({
        "name": "root", "workspaces": ["demo", "other"],
    }))
    for name in ("demo", "other"):
        member = shell_root / name
        member.mkdir()
        (member / "package.json").write_text(json.dumps({
            "name": name, "version": "1.0.0", "scripts": {"test": "echo ok"},
        }))
    for selector in (["-w", "demo"], ["--workspaces"]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["run", "test", "--script-shell", str(shell_root / "missing-shell"),
                    *selector, *flags]
            code, out, err = expected_missing_file(args, cwd=shell_root)
            expected = (code, out, err.replace("npm notice run ", "mod notice run "))
            actual = missing([binary], args, cwd=shell_root)
            if code != 254 or out or actual != expected:
                raise AssertionError((args, expected, actual))
    print("Matched 6 workspace lifecycle shell failures")

    demo = shell_root / "demo"
    (demo / "package.json").write_text(json.dumps({
        "name": "demo", "scripts": {"test": "node event.cjs"},
    }))
    (demo / "event.cjs").write_text(
        "console.log(JSON.stringify([process.env.npm_config_script_shell, ...process.argv.slice(2)]))")
    for configured in (False, True):
        if configured:
            (shell_root / ".npmrc").write_text("script-shell=absent-for-test\n")
        for flag in ("--no-script-shell", "--script-shell=null", "--script-shell=false", "--script-shell="):
            forwarded = [] if flag == "--no-script-shell" else ["--", "--script-shell=child"]
            args = ["test", "-w", "demo", "--silent", flag, *forwarded]
            npm = run(["node", oracle, *args], cwd=shell_root)
            native = run([binary, *args], cwd=shell_root)
            value = "" if configured or flag == "--script-shell=" else None
            if (npm.returncode or native.returncode or npm.stderr or native.stderr
                    or json.loads(npm.stdout) != [value, *forwarded[1:]]
                    or native.stdout != npm.stdout):
                raise AssertionError((args, configured, npm, native))
    print("Matched 8 workspace script shell resets and child argument lists")
    for operand in ("--offline", "--", str(shell_root / "absent")):
        args = ["test", "-w", "demo", "--logs-max=0", "--no-script-shell", operand]
        npm = run(["node", oracle, *args], cwd=shell_root)
        native = run([binary, *args], cwd=shell_root)
        expected = npm.stderr.replace("npm notice run ", "mod notice run ").replace(
            "npm error ", "mod error ").replace("related to npm ", "related to mod ")
        if (npm.returncode != 254 or native.returncode != 254 or npm.stdout
                or native.stdout or native.stderr != expected):
            raise AssertionError((args, npm, native))
    print("Matched 3 workspace negated script shell operands")

    index = empty / "index.js"
    try:
        for version in ("1.0.0", "latest"):
            data = '/**package ' + json.dumps({"name": "demo", "version": version}) + " **/\nthrow Error('unexpected execution')\n"
            index.write_text(data)
            args = ["--prefix", str(empty), "pkg", "fix"]
            code, out, err = missing(["node", oracle], args)
            expected = (code, out, err.replace("npm error", "mod error"))
            actual = missing([binary], args)
            if (code != 1 or actual != expected or "unexpected execution" in err
                    or (empty / "package.json").exists() or index.read_text() != data):
                raise AssertionError((args, expected, actual))
    finally:
        index.unlink()
    print("Matched read-only package comments for pkg fix")

    # With no operands a global install reads the project from cwd, even
    # when --prefix points at a different, pre-existing global store.
    with tempfile.TemporaryDirectory() as scratch:
        project = Path(scratch) / "empty"
        project.mkdir()
        prefix = Path(scratch) / "global"
        modules = prefix / "lib/node_modules"
        modules.mkdir(parents=True)
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["install", "-g", "--prefix", str(prefix), "--offline", "--ignore-scripts",
                    "--no-audit", "--no-fund", "--dry-run", *flags]
            expected = expected_missing_file(args, cwd=project)
            actual = missing([binary], args, cwd=project)
            if (expected[0] != 254 or actual != expected
                    or any(project.iterdir()) or any(modules.iterdir())):
                raise AssertionError((args, expected, actual))
    print("Matched 3 missing cwd manifest errors for global install without operands")

    # Reuse the pinned pkg.js fix fixture, then edit with several formats.
    # Each client starts from the same bytes and advances its own manifest.
    edits = [
        ["fix"],
        ["set", "scripts[test.unit]=./node_modules/.bin/tap test", "description=one=two"],
        ["set", "contributors[].name=Ada", "contributors[].name=Bob"],
        ["set", "--json", "private=true", "counts=[1.0,1e3,-0,2.5]"],
        ["set", "--json", 'indexed={"z":1.0,"10":1e3,"02":2,"0":4,"2":5}'],
        ["fix", "--json"],
        ["delete", "contributors[0]", "counts[-1]"],
        ["delete", "description", "scripts[test.unit]", "--json"],
        ["fix"],
    ]

    def pkg_edits(command, initial):
        manifest.write_bytes(initial)
        states = []
        for edit in edits:
            result = run([*command, "pkg", *edit])
            if result.returncode:
                raise AssertionError((edit, result.returncode, result.stdout, result.stderr))
            states.append((result.stdout, result.stderr, manifest.read_bytes()))
        return states

    try:
        for initial in (b'{"name":"foo ","version":"v1.1.1"}',
                        b'{\r\n\t"name": "foo ",\r\n\t"version": "v1.1.1"\r\n}\r\n'):
            expected = pkg_edits(["node", oracle], initial)
            actual = pkg_edits([binary], initial)
            for edit, npm, native in zip(edits, expected, actual, strict=True):
                if npm != native:
                    raise AssertionError((edit, npm, native))
    finally:
        manifest.write_bytes(original)
    print("Matched 18 pkg edits including output, compact JSON and CRLF manifest bytes")

    try:
        for version in (0, 42, True, {"private": "do-not-print"}, ["invalid", 4]):
            initial = json.dumps({"name": 0 if version == 0 else "demo", "version": version}).encode()
            results = []
            for client in (["node", oracle], [binary]):
                manifest.write_bytes(initial)
                code, out, err = missing(client, ["pkg", "fix"])
                results.append((code, out, err.replace("npm error", "mod error"), manifest.read_bytes()))
            if results[0] != results[1] or results[0][0] != int(version != 0):
                raise AssertionError((version, results))
    finally:
        manifest.write_bytes(original)
    print("Matched numeric zero and invalid version diagnostics for pkg fix")

    for args in (["-g", "pkg", "get", "name"], ["pkg", "get", "name", "--global", "--json"],
                 ["--global", "pkg", "set", "name=changed", "--json", "-s"],
                 ["pkg", "delete", "name", "--location=global", "--json"]):
        code, out, err = missing(["node", oracle], args)
        expected = (code, out, err.replace("npm error", "mod error"))
        actual = missing([binary], args)
        if actual != expected or code != 1 or manifest.read_bytes() != original:
            raise AssertionError((args, expected, actual))
    print("Matched global pkg errors without modifying the manifest")

    # npm/cli test/lib/commands/token.js:50,205 only use public command
    # words and missing operands. No token list, secret or write is needed.
    def token_usage(text):
        return (text.replace("npm error", "mod error").replace("npm help token", "mod help token")
                .replace("npm token list", "mod token list")
                .replace("npm token revoke", "mod token revoke")
                .replace("npm token create", "mod token create"))

    for action in ("foobar", "rm", "revoke", "remove", "delete"):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["token", action, *flags]
            code, out, err = missing(["node", oracle], args)
            expected = code, token_usage(out), token_usage(err)
            actual = missing([binary], args)
            if actual != expected or code != 1:
                raise AssertionError((args, expected, actual))
    print("Matched 15 offline token command usage errors without credentials")

    # The pinned create command checks CIDR syntax before any prompt or
    # registry action. Only invalid inputs with no credentials are tested.
    for invalid in (["--cidr", "::1/128"], ["--cidr=apple/cider"], ["--cidr=192.0.2.0/33"]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["token", "create", *invalid, *flags, "--logs-max=0"]
            results = []
            for client in (["node", oracle], [binary]):
                out = subprocess.run([*client, *args], cwd=root, env=env, stdin=subprocess.DEVNULL,
                                     timeout=15, text=True, capture_output=True)
                assert out.returncode == 1 and "EINVALIDCIDR" in out.stdout + out.stderr
                err = out.stderr.replace("npm error", "mod error") if client[0] == "node" else out.stderr
                results.append((out.stdout, err))
            if results[0] != results[1]:
                raise AssertionError(("invalid CIDR preflight", invalid, flags))
    print("Matched 9 offline invalid CIDR diagnostics without prompting")

    def pkg_usage(text):
        text = text.replace("npm error", "mod error").replace("npm help pkg", "mod help pkg")
        for syntax in ("set <", "set [", "get [", "delete <", "fix"):
            text = text.replace("npm pkg " + syntax, "mod pkg " + syntax)
        return text

    for parts in ([], ["unknown"], ["set"], ["set", "malformed"], ["set", "name="], ["delete"],
                  ["delete", "name", ""]):
        for flags in ([], ["--json"], ["--silent", "--json"]):
            args = ["pkg", *parts, *flags]
            code, out, err = missing(["node", oracle], args)
            expected = code, pkg_usage(out), pkg_usage(err)
            actual = missing([binary], args)
            if actual != expected or code != 1 or manifest.read_bytes() != original:
                raise AssertionError((args, expected, actual))
    print("Matched 21 pkg usage errors and verified no manifest edits")

    data = b'{"name":"demo","keywords":["a"],"scripts":{"test":"echo test"}}'
    manifest.write_bytes(data)
    try:
        for action, field in (("get", "keywords[]"), ("set", "name.extra=1"), ("set", "keywords.style=1"),
                              ("set", "scripts[]=1"), ("set", "constructor=1")):
            for flags in ([], ["--json"]):
                args = ["pkg", action, *(["first=1"] if action == "set" else []), field, *flags]
                code, out, err = missing(["node", oracle], args)
                expected = (code, out, err.replace("npm error", "mod error"))
                actual = missing([binary], args)
                if actual != expected or code != 1 or manifest.read_bytes() != data:
                    raise AssertionError((args, expected, actual))
    finally:
        manifest.write_bytes(original)
    print("Matched 10 invalid package projection errors and verified no partial edits")

    try:
        manifest.write_text('{"name":"demo","scripts":{"test[unit":"node test"},"list":[1]}')
        for fields in (["missing[]", "name"], ["list[4].value[]", "name"], ["scripts.test[unit"]):
            args = ["pkg", "get", "--json", *fields]
            npm = run(["node", oracle, *args])
            native = run([binary, *args])
            expected = npm.returncode, npm.stdout, npm.stderr
            actual = native.returncode, native.stdout, native.stderr
            if actual != expected or npm.returncode or not npm.stdout:
                raise AssertionError((args, expected, actual))
    finally:
        manifest.write_bytes(original)
    print("Matched missing package paths and unpaired literal brackets")

    env["npm_config_userconfig"] = str(root / "user.npmrc")
    project_rc = root / ".npmrc"
    project_rc.write_text("unrecognized-option=private-value\n")
    try:
        for command in ("root", "prefix"):
            for flags in ([], ["--strict-npmrc"], ["--strict-npmrc", "--unknown-key=private-value", "--json"],
                          ["--no-strict-npmrc", "--silent"], ["--workspaces", "--unknown-key"]):
                args = [command, *flags]
                code, out, err = missing(["node", oracle], args)
                expected = (code, out, err.replace("npm error", "mod error").replace("npm warn", "mod warn"))
                actual = missing([binary], args)
                if actual != expected or "private-value" in actual[1] + actual[2]:
                    raise AssertionError((args, expected, actual))
        for args in (["pkg", "get", "name"], ["--strict-npmrc", "true", "pkg", "set", "name=changed"],
                     ["pkg", "get", "name", "--strict-npmrc", "--unknown-key=private-value", "--json"],
                     ["pkg", "--no-strict-npmrc", "get", "name", "-s"]):
            code, out, err = missing(["node", oracle], args)
            expected = (code, out, err.replace("npm error", "mod error").replace("npm warn", "mod warn"))
            actual = missing([binary], args)
            if actual != expected or "private-value" in actual[1] + actual[2] or manifest.read_bytes() != original:
                raise AssertionError((args, expected, actual))
    finally:
        project_rc.unlink()
        del env["npm_config_userconfig"]
    print("Matched 14 config warnings, errors and workspace precedence checks")

    for alias in ("run", "run-script", "rum"):
        for flags in ([], ["--json"], ["--json", "--silent"], ["--if-present"]):
            args = [alias, "not-a-script", *flags]
            code, out, err = missing(["node", oracle], args)
            expected = (code, out.replace("  npm run", "  mod run"),
                        err.replace("npm error", "mod error").replace("  npm run", "  mod run"))
            actual = missing([binary], args)
            if actual != expected or code != int("--if-present" not in flags):
                raise AssertionError((args, expected, actual))
    for command, prefix in ((["node", oracle], "npm"), ([binary], "mod")):
        status, _, stderr = missing(command, ["run", "not-a-script"], -2)
        footer = f"{prefix} error Log files were not written due to the config logs-max=-2\n"
        if status != 1 or not stderr.endswith(footer):
            raise AssertionError((prefix, status, stderr))
    print("Matched missing script diagnostics and exit status for 12 forms")

    scripts = {key: "exit 7" for key in ("123x", "1239", "1232", "1230", "🦀b", "ab", "posttest")}
    manifest = root / "package.json"
    original = manifest.read_bytes()
    manifest.write_text(json.dumps({"name": "suggestions", "scripts": scripts}))
    try:
        for event in ("1234", "🦀a", "aa", "sttest"):
            args = ["run", event, "--json"]
            code, out, err = missing(["node", oracle], args)
            expected = (code, out.replace("  npm ", "  mod "),
                        err.replace("npm error", "mod error").replace("  npm ", "  mod "))
            actual = missing([binary], args)
            if actual != expected or code != 1:
                raise AssertionError((args, expected, actual))
    finally:
        manifest.write_bytes(original)
    print("Matched numeric, Unicode, threshold and lifecycle suggestions")

    def compare_usage(parts):
        errors = []
        forms = [[*parts, "--usage"], [*parts, "--help"]]
        if parts == ["pkg"]:
            forms.append(["-g", "pkg", "--help"])
        if len(parts) == 2:
            parent, action = parts
            forms.extend([[parent, "--help", "true", action], [parent, "-h=true", action]])
        for form in forms:
            name = " ".join(form)
            npm = run(["node", oracle, *form])
            # Keep the complete output, including the final guidance and newline.
            expected = npm.stdout.replace("\nnpm ", "\nmod ").replace('"npm ', '"mod ').replace("`npm ", "`mod ")
            variants = [form]
            if form == [*parts, "--help"]:
                variants.extend([["--help", *parts], [*parts, "-?"], [*parts, "-h"], [*parts, "-H"]])
            for args in variants:
                native = run([binary, *args])
                if (npm.returncode or native.returncode or not expected
                        or native.stdout != expected or native.stderr != npm.stderr):
                    errors.append((name, args, npm, expected, native))
        return errors

    # Only help and usage probes run concurrently, after all mutations.
    # Keep flag variants sequential and report differences in command order.
    failed = []
    names = [[name] for name in commands + aliases] + nested
    with ThreadPoolExecutor(max_workers=2) as pool:
        for errors in pool.map(compare_usage, names):
            for name, args, npm, expected, native in errors:
                failed.append(args)
                print(name, args, "exit", npm.returncode, native.returncode)
                for stream, left, right in (("stdout", expected, native.stdout),
                                            ("stderr", npm.stderr, native.stderr)):
                    print("".join(difflib.unified_diff(left.splitlines(True), right.splitlines(True),
                                                       f"npm/{stream}", f"mod/{stream}", n=1)))
    if failed:
        raise SystemExit(f"Usage differs for {len(failed)} invocations: {failed}")
    print(f"Matched complete npm --usage and --help for {len(commands)} commands, {len(aliases)} aliases and {len(nested)} subcommands")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(directory))
