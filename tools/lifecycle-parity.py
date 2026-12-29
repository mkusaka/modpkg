"""Compare script-enabled clean and incremental installs against a generated local tarball (Python 3.11+)."""
import argparse
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tarfile
import tempfile

snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
ROOT = ["preinstall", "install", "postinstall", "prepublish", "preprepare", "prepare", "postprepare"]
CHANGES = ["predependencies", "dependencies", "postdependencies"]
DEP = ["preinstall", "install", "postinstall"]
VERIFY = ["preverify", "verify", "postverify"]
PROBE = r"""
const fs = require('node:fs')
const path = require('node:path')
const e = process.env
if (e.npm_command === 'ci' && e.npm_package_name === 'hook-app' && e.npm_lifecycle_event === 'preinstall') {
  if (fs.existsSync('node_modules/old')) throw new Error('stale file at preinstall')
  fs.mkdirSync('node_modules', { recursive: true })
  fs.writeFileSync('node_modules/.preinstalled', 'ready')
}
const row = {
  name: e.npm_package_name,
  version: e.npm_package_version,
  event: e.npm_lifecycle_event,
  script: e.npm_lifecycle_script,
  command: e.npm_command,
  manifest: path.relative(process.cwd(), e.npm_package_json),
  prefix: path.relative(e.INIT_CWD, e.npm_config_local_prefix),
}
const line = JSON.stringify(row) + '\n'
fs.appendFileSync('events.jsonl', line)
fs.appendFileSync(path.join(e.INIT_CWD, 'order.jsonl'), line)
"""
BIN = r"""#!/usr/bin/env node
require('node:fs').appendFileSync('bin.log', process.env.npm_lifecycle_event + '\n')
"""


def setup(root, allow):
    root.mkdir()
    dep = {"name": "hook-dep", "version": "1.0.0", "bin": {"hook-bin": "bin.cjs"},
           "scripts": {event: "node probe.cjs" for event in DEP}}
    with tarfile.open(root / "hook-dep.tgz", "w:gz") as tar:
        for name, source in [("package.json", json.dumps(dep)), ("probe.cjs", PROBE), ("bin.cjs", BIN)]:
            data = source.encode()
            info = tarfile.TarInfo("package/" + name)
            info.size = len(data)
            info.mode = 0o755 if name == "bin.cjs" else 0o644
            tar.addfile(info, io.BytesIO(data))
    scripts = {event: "node probe.cjs" for event in ROOT + CHANGES + VERIFY}
    for key in ["install", "verify"]:
        scripts[key] += " && hook-bin"
    project = {"name": "hook-app", "version": "2.0.0", "scripts": scripts,
               "dependencies": {"hook-dep": "file:hook-dep.tgz"},
               "allowScripts": {"file:hook-dep.tgz": allow}}
    (root / "package.json").write_text(json.dumps(project))
    (root / "probe.cjs").write_text(PROBE)


def check(base, npm, mod, allow, action):
    oracle, native = base / "npm", base / "mod"
    setup(oracle, allow)
    env = {k: os.environ[k] for k in ("PATH", "SystemRoot", "ComSpec", "PATHEXT") if k in os.environ}
    env.update(HOME=str(base), PREFIX=str(base), npm_config_offline="true",
               npm_config_update_notifier="false", npm_config_audit="false", npm_config_fund="false")

    def run(cwd, command, *args):
        result = subprocess.run([*command, *args], cwd=cwd, env=dict(env, npm_config_cache=str(base / (cwd.name + "-cache"))),
                                capture_output=True, text=True, timeout=60)
        if result.returncode:
            raise RuntimeError(f"{cwd.name} {args} exited {result.returncode}: {result.stdout}{result.stderr}")

    run(oracle, npm, "install", "--package-lock-only", "--ignore-scripts", "--offline")
    shutil.copytree(oracle, native)
    lock = (oracle / "package-lock.json").read_bytes()
    traces = []
    for cwd, command in [(oracle, npm), (native, [mod])]:
        if action == "ci":
            (cwd / "node_modules").mkdir(exist_ok=True)
            (cwd / "node_modules/old").write_text("stale")
        run(cwd, command, action, "--offline", "--no-audit", "--no-fund")
        if action == "ci" and (cwd / "node_modules/.preinstalled").read_bytes() != b"ready":
            raise ValueError(f"{cwd.name} discarded preinstall output")
        if action == "install":
            run(cwd, command, action, "--offline", "--no-audit", "--no-fund")
        run(cwd, command, "run", "verify")
        if (cwd / "package-lock.json").read_bytes() != lock:
            raise ValueError(f"{cwd.name} changed package-lock.json")
        traces.append([json.loads(line) for line in (cwd / "order.jsonl").read_text().splitlines()])
    expected = [("hook-app", "preinstall")]
    if allow:
        expected.extend(("hook-dep", event) for event in DEP)
    expected.extend(("hook-app", event) for event in CHANGES + ROOT[1:])
    if action == "install":
        expected.extend(("hook-app", event) for event in ROOT)
    expected.extend(("hook-app", event) for event in VERIFY)
    if [(r["name"], r["event"]) for r in traces[0]] != expected:
        raise ValueError(f"Unexpected npm hook order: {traces[0]}")
    if traces[0] != traces[1]:
        for i, pair in enumerate(zip(*traces)):
            if pair[0] != pair[1]:
                raise ValueError(f"Hook {i} differs: {pair}")
        raise ValueError(f"Different hook counts: {list(map(len, traces))}")
    if (oracle / "bin.log").read_text().splitlines() != (["install"] * (2 if action == "install" else 1) + ["verify"]):
        raise ValueError("Expected the dependency bin during install and run")
    for file in ("events.jsonl", "bin.log", "order.jsonl"):
        if (oracle / file).read_bytes() != (native / file).read_bytes():
            raise ValueError(f"Different root script output: {file}")
    left, right = snapshot(oracle), snapshot(native)
    differences = [key for key in sorted(left.keys() | right.keys()) if left.get(key) != right.get(key)]
    if differences:
        raise ValueError(f"Different installation entries: {differences}")
    print(f"{action} allowScripts={allow}: {len(expected)} hooks, {len(left)} matching installation entries")


def check_local_archives(base, npm, mod):
    """Resolve a child next to its requesting archive while preserving raw edge specs."""
    oracle, native = base / "npm", base / "mod"
    vendor = oracle / "vendor"
    vendor.mkdir(parents=True)
    (oracle / "package.json").write_text(json.dumps({
        "name": "root", "version": "1.0.0", "dependencies": {"parent": "file:vendor/parent.tgz"},
    }))
    for name, deps in [("leaf", {}), ("parent", {"leaf": "file:leaf.tgz"})]:
        manifest = json.dumps({"name": name, "version": "1.0.0", "dependencies": deps}).encode()
        with tarfile.open(vendor / f"{name}.tgz", "w:gz") as archive:
            entry = tarfile.TarInfo("package/package.json")
            entry.size = len(manifest)
            archive.addfile(entry, io.BytesIO(manifest))
    shutil.copytree(oracle, native)
    for stage, action in [("initial", "install"), ("incremental", "install"), ("clean", "ci")]:
        for cwd, command in [(oracle, npm), (native, [mod])]:
            if stage == "incremental":
                modules = cwd / "node_modules"
                (modules / ".cache").mkdir()
                (modules / ".cache/asset").write_bytes(b"cached")
                (modules / ".marker").write_bytes(b"user output")
                manifest = cwd / "package.json"
                data = json.loads(manifest.read_text())
                data["dependencies"]["leaf"] = "file:vendor/leaf.tgz"
                manifest.write_text(json.dumps(data))
            subprocess.run([*command, action, "--offline", "--ignore-scripts", "--no-audit",
                            "--no-fund", "--cache", str(cwd / "cache")],
                           cwd=cwd, check=True, timeout=60, stdout=subprocess.PIPE)
        left, right = snapshot(oracle), snapshot(native)
        changes = [k for k in sorted(left.keys() | right.keys()) if left.get(k) != right.get(k)]
        for name in [".cache/asset", ".marker"]:
            if (f"node_modules/{name}" in left) != (stage == "incremental"):
                raise ValueError(f"Unexpected npm {stage} state for {name}")
        if changes or "node_modules/leaf/package.json" not in left:
            raise ValueError(f"Transitive archive {stage} {action} failed: {changes}")
        print(f"Transitive archive {stage} {action}: {len(left)} matching installation entries")


def check_member(base, npm, mod):
    """Workspace scripts are owner code. Repeat installs after a clean workspace."""
    oracle, native = base / "npm", base / "mod"
    member = Path("packages/app")
    (oracle / member).mkdir(parents=True)
    (oracle / "package.json").write_text(json.dumps({
        "name": "workspace-root", "version": "1.0.0", "workspaces": ["packages/*"],
    }))
    manifest = {"name": "app", "version": "1.0.0", "bin": {"workspace-probe": "generated.cjs"}}
    path = oracle / member / "package.json"
    path.write_text(json.dumps(manifest))
    flags = ["--offline", "--no-audit", "--no-fund", "--strict-allow-scripts"]
    subprocess.run([*npm, "install", "--package-lock-only", "--ignore-scripts", *flags],
                   cwd=oracle, check=True, timeout=60, stdout=subprocess.PIPE)
    events = ["preinstall", "prepare", "install", "postinstall"]
    manifest["scripts"] = {key: "node record.cjs" for key in events}
    manifest["scripts"]["postinstall"] = 'workspace-probe "from workspace"'
    path.write_text(json.dumps(manifest))
    probe = Path(__file__).resolve().parents[1] / "crates/cli/tests/fixtures/workspace-bin.cjs"
    shutil.copyfile(probe, oracle / member / "record.cjs")
    modules = oracle / member / "node_modules"
    modules.mkdir()
    modules.chmod(0o700)
    (modules / ".marker").write_bytes(b"old")
    shutil.copytree(oracle, native)
    for step, action in enumerate(["ci", "install", "ci"], start=1):
        for cwd, command in [(oracle, npm), (native, [mod])]:
            subprocess.run([*command, action, *flags, "--cache", str(cwd / "cache")],
                           cwd=cwd, check=True, timeout=60, stdout=subprocess.PIPE)
            recorded = [json.loads(line) for line in (cwd / member / "events").read_text().splitlines()]
            if [row[0] for row in recorded] != events * step:
                raise ValueError(f"{cwd.name} {action} member hooks: {recorded}")
            link = cwd / "node_modules/.bin/workspace-probe"
            if os.name != "nt" and os.readlink(link) != "../app/generated.cjs":
                raise ValueError(f"{cwd.name} {action} unexpected workspace bin target")
        for name in ("events", "generated.cjs"):
            first, second = (root / member / name for root in (oracle, native))
            if first.read_bytes() != second.read_bytes() or first.stat().st_mode != second.stat().st_mode:
                raise ValueError(f"Workspace step {step} {action} {name}: "
                                 f"npm {first.read_text()!r} mod {second.read_text()!r}")
        left, right = snapshot(oracle), snapshot(native)
        changes = [k for k in sorted(left.keys() | right.keys()) if left.get(k) != right.get(k)]
        if changes or "packages/app/node_modules" not in left:
            raise ValueError(f"Workspace step {step} {action}: {changes}")
        print(f"Workspace step {step} {action}: {len(left)} matching installation entries")


def check_workspace_run(base, npm, mod):
    """Only the selected member runs, even when a child argument names its sibling."""
    oracle, native = base / "npm", base / "mod"
    probe = r"""
const path = require('node:path')
const e = process.env
console.log(JSON.stringify([
  e.npm_package_name, e.npm_lifecycle_event, e.npm_command,
  path.relative(e.INIT_CWD, process.cwd()).split(path.sep).join('/'),
  process.argv.slice(2)
]))
"""
    for name, folder in [("root", "."), ("client", "packages/client"), ("server", "packages/server")]:
        target = oracle / folder
        target.mkdir(parents=True)
        manifest = {"name": name, "version": "1.0.0",
                    "scripts": {event: "node record.cjs" for event in VERIFY}}
        if name == "root":
            manifest["workspaces"] = ["packages/*"]
        (target / "package.json").write_text(json.dumps(manifest))
        (target / "record.cjs").write_text(probe)

    def invoke(cwd, command, *args):
        env = {k: os.environ[k] for k in ("PATH", "SystemRoot", "ComSpec", "PATHEXT") if k in os.environ}
        env.update(HOME=str(base), USERPROFILE=str(base), npm_config_offline="true",
                   npm_config_cache=str(base / (cwd.name + "-cache")), npm_config_audit="false",
                   npm_config_update_notifier="false", npm_config_fund="false")
        return subprocess.run([*command, *args], cwd=cwd, env=env, timeout=60,
                              capture_output=True, check=True)

    invoke(oracle, npm, "install", "--package-lock-only", "--ignore-scripts")
    shutil.copytree(oracle, native)
    manifests = {path.relative_to(oracle): path.read_bytes() for path in oracle.glob("packages/*/package.json")}
    lock = (oracle / "package-lock.json").read_bytes()
    child = ["--workspace=server", "two words", "--ignore-scripts"]
    traces = []
    for cwd, command in [(oracle, npm), (native, [mod])]:
        invoke(cwd, command, "ci", "--strict-allow-scripts")
        before = snapshot(cwd)
        if (cwd / "package-lock.json").read_bytes() != lock:
            raise ValueError(f"{cwd.name} changed workspace lock during ci")
        if not all((cwd / "node_modules" / name).is_symlink() for name in ("client", "server")):
            raise ValueError(f"{cwd.name} missing workspace links")
        outputs = []
        for flags, events in [([], VERIFY), (["--ignore-scripts"], ["verify"])]:
            out = invoke(cwd, command, "run", "verify", "--silent", "-w", "client", *flags, "--", *child)
            expected = [["client", event, "run", "packages/client", child if event == "verify" else []]
                        for event in events]
            if [json.loads(line) for line in out.stdout.splitlines()] != expected or out.stderr:
                raise ValueError(f"{cwd.name} workspace run {flags}: {out.stdout!r} {out.stderr!r}")
            outputs.append(out.stdout)
        if before != snapshot(cwd) or any((cwd / path).read_bytes() != data for path, data in manifests.items()):
            raise ValueError(f"{cwd.name} workspace run mutated the installation")
        traces.append((before, outputs))
    if traces[0] != traces[1]:
        raise ValueError("Workspace run output or installation differs from npm")
    print(f"Selected workspace run: 4 matching hook outputs, {len(traces[0][0])} matching entries")


def check_restart(base, npm, mod):
    # The default restart runs npm twice. Pin the nested CLI as well.
    oracle = Path(npm[1]).resolve()
    bindir = base / "bin"
    bindir.mkdir()
    if os.name == "nt":
        (bindir / "npm.cmd").write_text(f'@node "{oracle}" %*\n')
    else:
        (bindir / "npm").symlink_to(oracle)
    probe = r"""
const e = process.env
if (e.EXPECT_NPM && require('node:fs').realpathSync(e.npm_execpath) !== e.EXPECT_NPM)
  throw new Error('restart ran a different npm')
const settings = e.npm_config_foreground_scripts ? [e.npm_config_foreground_scripts] : []
console.log(JSON.stringify([e.npm_lifecycle_event, ...settings, ...process.argv.slice(2)]))
"""
    hooks = ["stop", "prestart", "start", "poststart", "postrestart"]
    cases = [
        (["--ignore-scripts=1", "--silent", "--", "--ignore-scripts=0"],
         [["stop"], ["start", "1", "--ignore-scripts=0"], ["postrestart"]]),
        (["--ignore-scripts", "--silent", "--", "--if-present", "a b"],
         [["stop"], ["start", "--if-present", "a b"], ["postrestart"]]),
        (["--foreground-scripts", "--", "--foreground-scripts"],
         [["stop"], ["prestart", "true"], ["start", "true", "--foreground-scripts"],
          ["poststart", "true"], ["postrestart"]]),
        (["before", "---", "--ignore-scripts", "--"],
         [["stop"], ["prestart"], ["start", "before", "--ignore-scripts", "--"],
          ["poststart"], ["postrestart"]]),
    ]
    for label, command in [("npm", npm), ("mod", [mod])]:
        cwd = base / label
        cwd.mkdir()
        env = dict(PATH=str(bindir) + os.pathsep + os.environ["PATH"], HOME=str(cwd),
                   USERPROFILE=str(cwd), npm_config_update_notifier="false", npm_config_offline="true")
        if label == "npm":
            env["EXPECT_NPM"] = str(oracle)
        (cwd / "probe.cjs").write_text(probe)
        scripts = dict.fromkeys(hooks, "node probe.cjs")
        (cwd / "package.json").write_text(json.dumps({"name": "app", "scripts": scripts}))
        for arguments, expected in cases:
            result = subprocess.run([*command, "restart", "--loglevel=notice", "--", *arguments],
                                    cwd=cwd, env=env, capture_output=True, text=True, timeout=60)
            if result.returncode:
                raise ValueError((label, arguments, result.stderr[:1000]))
            events = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("[")]
            if events != expected:
                raise ValueError((label, arguments, events, expected))
    print("Implicit restart hook order and nested arguments matched npm")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mod", type=Path)
    parser.add_argument("npm", type=Path, help="Path to the pinned npm-cli.js")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        check_restart(Path(temp), ["node", args.npm.resolve()], args.mod.resolve())
    with tempfile.TemporaryDirectory() as temp:
        check_local_archives(Path(temp), ["node", args.npm.resolve()], args.mod.resolve())
    with tempfile.TemporaryDirectory() as temp:
        check_member(Path(temp), ["node", args.npm.resolve()], args.mod.resolve())
    with tempfile.TemporaryDirectory() as temp:
        check_workspace_run(Path(temp), ["node", args.npm.resolve()], args.mod.resolve())
    for allow in [True, False]:
        for action in ["ci", "install"]:
            with tempfile.TemporaryDirectory() as temp:
                check(Path(temp), ["node", args.npm.resolve()], args.mod.resolve(), allow, action)


if __name__ == "__main__":
    main()
