"""Check npm ci lifecycle flags and workspace order against local tarballs."""
import base64
import gzip
import hashlib
import io
import json
from itertools import combinations
import os
import runpy
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]
SHARED = ("prod-mix", "peer-mix", "dev-mix")
NAMES = (*SHARED, "dev-peer", "opt-only", "dev-only")
FLAGS = ("dev", "optional", "peer", "devOptional")
PROBE = """
const fs = require('node:fs')
const keys = ['dev', 'optional', 'peer', 'dev_optional']
const flags = keys.map(k => process.env['npm_package_' + k] || '')
fs.writeFileSync('observed.json', JSON.stringify([process.env.NODE_ENV, ...flags]))
"""
PREPARE = """
const fs = require('node:fs')
const files = fs.readdirSync('../../node_modules').filter(name =>
    fs.existsSync('../../node_modules/' + name + '/observed.json'))
fs.appendFileSync('prepared', JSON.stringify(files.sort()) + '\\n')
"""


def archive(root, name):
    manifest = {"name": name, "version": "1.0.0", "scripts": {"install": "node probe.cjs"}}
    file = root / (name + ".tgz")
    # Keep the integrity strings identical across independent fixture roots.
    with (gzip.GzipFile(filename=file, mode="wb", mtime=0) as compressed,
          tarfile.open(fileobj=compressed, mode="w") as tgz):
        for path, contents in [("package.json", json.dumps(manifest)), ("probe.cjs", PROBE)]:
            entry = tarfile.TarInfo("package/" + path)
            payload = contents.encode()
            entry.size = len(payload)
            tgz.addfile(entry, io.BytesIO(payload))
    digest = base64.b64encode(hashlib.sha512(file.read_bytes()).digest()).decode()
    return {"version": "1.0.0", "resolved": "file:" + file.name, "hasInstallScript": True,
            "integrity": "sha512-" + digest}


def fixture(root):
    member = root / "packages" / "member"
    member.mkdir(parents=True)
    project = {
        "name": "project", "version": "1.0.0", "workspaces": ["packages/*"],
        "optionalDependencies": {n: f"file:{n}.tgz" for n in (*SHARED, "opt-only")},
        "devDependencies": {"dev-only": "file:dev-only.tgz", "dev-peer": "file:dev-peer.tgz"},
    }
    workspace = {"version": "1.0.0",
                 "dependencies": {"prod-mix": "file:../../prod-mix.tgz"},
                 "devDependencies": {"dev-mix": "file:../../dev-mix.tgz"},
                 "peerDependencies": {"peer-mix": "1.0.0", "dev-peer": "1.0.0"},
                 "peerDependenciesMeta": {"dev-peer": {"optional": True}}}
    packages = {"": project, "packages/member": workspace,
                "node_modules/member": {"resolved": "packages/member", "link": True}}
    for name in NAMES:
        packages["node_modules/" + name] = archive(root, name)
    for name, flag in [("dev-peer", "devOptional"), ("dev-mix", "devOptional"),
                       ("opt-only", "optional"), ("dev-only", "dev")]:
        packages["node_modules/" + name][flag] = True
    lock = {"name": "project", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
            "packages": packages}
    (root / "package-lock.json").write_text(json.dumps(lock))
    policy = {f"file:{n}.tgz": True for n in NAMES}
    (root / "package.json").write_text(json.dumps({**project, "allowScripts": policy}))
    (member / "package.json").write_text(json.dumps({
        **workspace, "name": "member", "scripts": {"prepare": "node prepare.cjs"}}))
    (member / "prepare.cjs").write_text(PREPARE)
    return member


def exercise(root, command):
    member = fixture(root)
    lock = root / "package-lock.json"
    original = lock.read_bytes()
    env = {**os.environ, "HOME": str(root), "USERPROFILE": str(root), "NODE_ENV": "fixture",
           "npm_config_offline": "true", "npm_config_cache": str(root / "cache"),
           "npm_config_ignore_scripts": "false"}
    kinds = ("dev", "optional", "peer")
    for omit in (group for n in range(len(kinds) + 1) for group in combinations(kinds, n)):
        options = ["ci", "--offline", "--no-audit", "--no-fund", "--foreground-scripts"]
        options.extend("--omit=" + kind for kind in omit)
        run = subprocess.run(command + options, cwd=root, env=env, timeout=30,
                             text=True, capture_output=True)
        assert run.returncode == 0, (command, omit, run.stdout, run.stderr)
        assert lock.read_bytes() == original
        modules = root / "node_modules"
        hidden = json.loads((modules / ".package-lock.json").read_text())["packages"]
        installed = sorted(n for n in NAMES if (modules / n / "package.json").is_file())
        events = [json.loads(row) for row in (member / "prepared").read_text().splitlines()]
        (member / "prepared").unlink()
        scripts = {n: json.loads((modules / n / "observed.json").read_text()) for n in installed}
        records = {n: [flag for flag in FLAGS if hidden["node_modules/" + n].get(flag)]
                   for n in NAMES if "node_modules/" + n in hidden}
        yield omit, installed, events, scripts, records, snapshot(root)


def verify_script_numbers(root, command):
    # Check root manifest values in a separate run. During ci a dependency
    # can have only the metadata from its lock record available to scripts.
    values = [1.0, -0.0, 1e-6, 1e-7, 1e20, -1e21, 9007199254740993]
    manifest = {"name": "numbers", "version": "1.0.0", "config": {"values": values},
                "scripts": {"probe": "node numbers.cjs"}}
    (root / "package.json").write_text(json.dumps(manifest))
    (root / "numbers.cjs").write_text("""
const values = Array.from({length: 7}, (_, i) => process.env['npm_package_config_values_' + i])
require('node:fs').writeFileSync('values.json', JSON.stringify(values))
""")
    subprocess.run(command + ["run", "probe", "--offline"], cwd=root, check=True,
                   env={**os.environ, "HOME": str(root), "USERPROFILE": str(root)},
                   stdout=subprocess.PIPE, timeout=30)
    actual = json.loads((root / "values.json").read_text())
    assert actual == ["1", "0", "0.000001", "1e-7", "100000000000000000000",
                      "-1e+21", "9007199254740992"], actual


def optional_link(root, command, condition, versioned, seed=None, omit=None):
    """npm/cli 7acc3775 test/shrinkwrap.js skip inert nodes in commit, with a shared leaf."""
    project = dict(name="project", version="1.0.0", dependencies={"leaf": "file:leaf"},
                   optionalDependencies={"lib": "file:lib"})
    lib = dict(name="lib", dependencies={"leaf": "file:../leaf"}, **condition)
    if omit == "dev":
        project["devDependencies"] = project.pop("optionalDependencies")
    if versioned:
        lib["version"] = "1.0.0"
    for folder, data in [("", project), ("lib", lib), ("leaf", dict(name="leaf", version="1.0.0"))]:
        (root / folder).mkdir(parents=True, exist_ok=True)
        (root / folder / "package.json").write_text(json.dumps(data))
    public = root / "package-lock.json"
    if seed is not None:
        public.write_bytes(seed)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_cache=str(root / "cache"), npm_config_update_notifier="false")
    action = "install" if seed is None else "ci"
    flags = [f"--omit={omit}"] if omit else []
    result = subprocess.run([*command, action, *flags, "--offline", "--ignore-scripts", "--no-audit", "--no-fund"],
                            cwd=root, env=env, timeout=30, capture_output=True)
    assert result.returncode == 0, (command, condition, versioned, result)
    if seed is not None:
        assert public.read_bytes() == seed
    modules = root / "node_modules"
    assert not os.path.lexists(modules / "lib")
    assert (modules / "leaf").resolve(strict=True) == (root / "leaf").resolve()
    hidden = json.loads((modules / ".package-lock.json").read_bytes())["packages"]
    expected = {"leaf", "node_modules/leaf"}
    if versioned or omit:
        expected.add("lib")
    assert set(hidden) == expected, hidden
    if versioned or omit:
        assert hidden["lib"][omit or "optional"] is True
    return public.read_bytes(), snapshot(root)


def compare_optional_links(npm, native):
    for condition in (dict(os=["unsupported-test-os"]), dict(engines={"node": "<0.0.1"})):
        for versioned in (True, False):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                seed, expected = optional_link(root / "npm", npm, condition, versioned)
                _, actual = optional_link(root / "native", native, condition, versioned)
                delta = sorted(k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k))
                assert not delta, ("install", condition, versioned, delta)
                # npm drops the versionless target from its public lock, so only
                # the two versioned installs produce a valid frozen input.
                for name in ("lib", "node_modules/lib"):
                    assert (name in json.loads(seed)["packages"]) == versioned, (condition, name)
                if versioned:
                    _, expected = optional_link(root / "npm-ci", npm, condition, versioned, seed)
                    _, actual = optional_link(root / "native-ci", native, condition, versioned, seed)
                    delta = sorted(k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k))
                    assert not delta, ("ci", condition, versioned, delta)
    # An omitted versionless target is still present on disk. Unlike a
    # failed optional install, only the logical link leaves the public lock.
    for omit in ("dev", "optional"):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            seed, expected = optional_link(root / "npm", npm, {}, False, omit=omit)
            _, actual = optional_link(root / "native", native, {}, False, omit=omit)
            packages = json.loads(seed)["packages"]
            assert "lib" in packages and "node_modules/lib" not in packages, packages
            delta = sorted(k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k))
            assert not delta, ("omit", omit, delta)
    print("Matched local link trees and both locks in six installs and two frozen replays")


def shared_link_rebuild(root, command, production, npm):
    """npm/cli 7acc3775 test/arborist/rebuild.js dependency flags on link targets."""
    child = root / "lib"
    child.mkdir(parents=True)
    project = dict(name="project", devDependencies={"dev": "file:lib"},
                   optionalDependencies={"opt": "file:lib"}, allowScripts={"file:lib": True})
    if production:
        project["dependencies"] = {"prod": "file:lib"}
    (root / "package.json").write_text(json.dumps(project))
    package = dict(name="lib", version="1.0.0", scripts={"postinstall": "node env.js"})
    (child / "package.json").write_text(json.dumps(package))
    (child / "env.js").write_text(r"""
const env = process.env
const keys = ['dev', 'optional', 'dev_optional', 'peer']
const active = keys.filter(k => env['npm_package_' + k])
const manifest = require('node:path').join(process.cwd(), 'package.json')
const record = [active, env.npm_package_json === manifest, env.npm_package_resolved, env.npm_package_integrity]
require('node:fs').appendFileSync('records', JSON.stringify(record) + '\n')
""")
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false")
    subprocess.run([*npm, "install", "--ignore-scripts", "--no-fund", "--no-audit"],
                   cwd=root, env=env, check=True, capture_output=True, timeout=30)
    before = snapshot(root)
    out = subprocess.run([*command, "rebuild", "--foreground-scripts"], cwd=root, env=env,
                         timeout=30, capture_output=True)
    assert out.returncode == 0 and (child / "records").exists(), out
    events = [json.loads(line) for line in (child / "records").read_text().splitlines()]
    entry = [[] if production else ["dev_optional"], True, "null", "null"]
    assert events == [entry] * (3 if production else 2), (command, events)
    assert before == snapshot(root), command
    return events, before


def verify(command):
    with tempfile.TemporaryDirectory() as tmp:
        verify_script_numbers(Path(tmp), command)
    with tempfile.TemporaryDirectory() as tmp:
        observed = list(exercise(Path(tmp), command))
    for omit, installed, events, scripts, records, tree in observed:
        assert 'node_modules/.package-lock.json' in tree
        wanted = {"prod-mix": [], "peer-mix": []}
        if "dev" not in omit:
            wanted["dev-only"] = ["dev"]
        if "optional" not in omit:
            wanted["opt-only"] = ["optional"]
        if not {"dev", "optional"}.issubset(omit):
            wanted["dev-mix"] = ["devOptional"]
            wanted["dev-peer"] = ["devOptional"]
        assert installed == sorted(wanted), (omit, installed)
        assert records == wanted, (omit, records)
        assert events == [installed], (omit, events)
        for name, flags in wanted.items():
            expected = ["production" if "dev" in omit else "fixture"]
            expected.extend("1" if flag in flags else "" for flag in FLAGS)
            assert scripts[name] == expected, (omit, name, scripts[name])
    return observed


if __name__ == "__main__":
    npm = ["node", str(Path(sys.argv[1]).resolve())]
    version = subprocess.check_output([*npm, "--version"], text=True).strip()
    reference = verify(npm)
    print(f"Verified {len(reference)} offline omission cases with npm {version}")
    if len(sys.argv) > 2:
        native = [str(Path(sys.argv[2]).resolve())]
        compare_optional_links(npm, native)
        for production in (False, True):
            with tempfile.TemporaryDirectory() as tmp:
                expected = shared_link_rebuild(Path(tmp) / "oracle", npm, production, npm)
                actual = shared_link_rebuild(Path(tmp) / "native", native, production, npm)
                assert expected == actual, (production, expected, actual)
        actual = verify(native)
        for expected, result in zip(reference, actual, strict=True):
            assert expected[:-1] == result[:-1], (expected[:-1], result[:-1])
            a, b = expected[-1], result[-1]
            delta = sorted(key for key in a.keys() | b.keys() if a.get(key) != b.get(key))
            if delta:
                raise AssertionError((expected[0], delta[:5], a.get(delta[0]), b.get(delta[0])))
        print("Matched lifecycle flags, prepare order and complete module trees and both locks")
