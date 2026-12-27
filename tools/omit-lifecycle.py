"""Check npm ci lifecycle flags and workspace order against local tarballs."""
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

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
    with tarfile.open(file, "w:gz") as tgz:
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
    for omit in [(), ("dev",), ("optional",), ("peer",), ("dev", "peer"), ("dev", "optional")]:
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
        yield omit, installed, events, scripts, records


def verify(command):
    with tempfile.TemporaryDirectory() as tmp:
        observed = list(exercise(Path(tmp), command))
    for omit, installed, events, scripts, records in observed:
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
    print(f"Verified six offline omission cases with npm {version}")
    if len(sys.argv) > 2:
        actual = verify([str(Path(sys.argv[2]).resolve())])
        assert actual == reference, (actual, reference)
        print("Matched lifecycle flags, prepare order and installed and hidden entries")
