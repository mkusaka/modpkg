"""Replay pack → install → dedupe with shared npm options, entirely offline.

    python3 tools/pack-dedupe-replay.py /path/to/mod /path/to/npm/bin/npm-cli.js

The host must provide Node 24.24.0 and npm 12.2.3. Both clients get the literal
invocation from crates/cli/tests/dedupe.rs::hoisted_dedupe_reconciles_omission_without_any_logical_moves.
Each client starts from an empty cache at the same absolute working path. This
keeps absolute action paths directly comparable, without rewriting reports.
See also dedupe-omission-replay.py for the registry-backed flag matrix.
"""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tarfile
import tempfile

TREE = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
STEPS = [
    (["--omit=dev", "--dry-run"], True, 0, 1),
    (["--omit=dev"], False, 0, 1),
    (["--omit=dev"], False, 0, 0),
    (["--include=dev"], True, 1, 0),
    ([], True, 0, 0),
]
MODULE = b'{"name":"tool","version":"1.0.0"}'
ROOT = b'{"name":"app","version":"1.0.0","devDependencies":{"tool":"file:tool-1.0.0.tgz"}}'
ARCHIVE = "tool-1.0.0.tgz"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def setup(project):
    (project / "source").mkdir(parents=True)
    (project / "source/package.json").write_bytes(MODULE)
    (project / "package.json").write_bytes(ROOT)


def invoke(project, command, args, *, failure=None):
    keep = ("PATH", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "TEMP", "TMP", "TMPDIR")
    env = {k: v for k, v in os.environ.items() if k.upper() in keep}
    env.update(HOME=str(project), USERPROFILE=str(project), TZ="UTC",
               npm_config_cache=str(project / "cache"), npm_config_offline="true",
               npm_config_update_notifier="false",
               npm_config_globalconfig=str(project / "absent-global.npmrc"),
               npm_config_userconfig=str(project / "absent-user.npmrc"))
    result = subprocess.run([*command, *args], cwd=project, env=env, capture_output=True, timeout=45)
    if failure is None:
        require(result.returncode == 0, f"{args}: exit {result.returncode}: "
                + result.stderr.decode(errors="replace")[-1000:])
    else:
        require(result.returncode != 0 and failure in result.stderr,
                f"{args}: expected failure containing {failure!r}, got {result.returncode}")
    return result


def transitions(project, command):
    setup(project)
    flags = ["--offline", "--no-audit", "--no-fund", "--ignore-scripts", "--cache", str(project / "cache")]
    result = invoke(project, command, ["pack", "./source", *flags])
    require(result.stdout.strip() == ARCHIVE.encode(), "pack wrote an unexpected filename")
    archive = (project / ARCHIVE).read_bytes()
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tar:
        require(tar.getnames() == ["package/package.json"], "unexpected tar entries")
        require(tar.extractfile("package/package.json").read() == MODULE, "tar manifest differs")
    invoke(project, command, ["install", *flags])
    lock = (project / "package-lock.json").read_bytes()
    installed = project / "node_modules/tool/package.json"
    require(installed.read_bytes() == MODULE, "missing initial installed package")
    results = []
    trees = [TREE["snapshot"](project)]
    for extra, present, added, removed in STEPS:
        args = ["dedupe", "--json", *extra, *flags]
        obj = json.loads(invoke(project, command, args).stdout)
        require((obj["added"], obj["removed"]) == (added, removed), f"{extra}: wrong action counts")
        require(installed.is_file() == present, f"{extra}: wrong physical installation")
        if present:
            require(installed.read_bytes() == MODULE, f"{extra}: installed package changed")
        require((project / "package-lock.json").read_bytes() == lock, f"{extra}: public lock changed")
        results.append(obj)
        trees.append(TREE["snapshot"](project))
    return archive, lock, results, trees


def controls(root, clients, archive):
    forms = [(["--no-audit", "--no-fund"], True),
             (["--audit=false", "--fund=false"], False),
             (["--audit", "false", "--fund", "false"], False),
             (["--no-audit=false", "--no-fund", "false"], True)]
    for i, (switches, dry) in enumerate(forms):
        for client, cmd in clients.items():
            project = root / f"flags-{i}-{client}"
            setup(project)
            args = ["pack", "./source", *switches, "--offline", "--ignore-scripts"]
            if dry:
                args.append("--dry-run")
            result = invoke(project, cmd, args)
            out = project / ARCHIVE
            require(result.stdout.strip() == ARCHIVE.encode(), f"{client} {switches}: wrong output")
            require(out.is_file() == (not dry), f"{client} {switches}: unexpected archive state")
            if not dry:
                require(out.read_bytes() == archive, f"{client} {switches}: different archive bytes")
    # These three are native fail-closed controls, not claims about npm's
    # permissive argument handling. No denied source or lifecycle hook runs.
    project = root / "native-guards"
    setup(project)
    (project / "input.tgz").write_bytes(archive)
    for options, code in [
        (["./source", "--fund=not-a-boolean"], b"EUSAGE"),
        (["./input.tgz", "--allow-file=none"], b"EALLOWFILE"),
        (["./source", "--unknown-option=synthetic-marker"], b"EUNKNOWNCONFIG"),
    ]:
        args = ["pack", "--no-audit", "--no-fund", *options, "--offline", "--ignore-scripts"]
        result = invoke(project, clients["native"], args, failure=code)
        require(not (project / ARCHIVE).exists(), f"{options}: generated archive despite error")
        require(b"synthetic-marker" not in result.stdout + result.stderr, "unexpected unredacted value")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("oracle", type=Path)
    args = parser.parse_args()
    try:
        binary = args.binary.resolve(strict=True)
        require(binary.is_file(), "Expected a compiled native mod executable")
        oracle = TREE["pinned_npm"](args.oracle)
        require(subprocess.check_output(["node", "--version"]).strip() == b"v24.24.0",
                "Expected Node 24.24.0 on PATH")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project = root / "replay"
            clients = {"npm": ["node", str(oracle)], "native": [str(binary)]}
            npm = transitions(project, clients["npm"])
            shutil.rmtree(project)
            native = transitions(project, clients["native"])
            for label, left, right in zip(("tarball bytes", "lock bytes", "full action JSON",
                                           "installed trees / public and hidden locks"), npm, native):
                require(left == right, f"npm and native differ: {label}")
            controls(root, clients, npm[0])
            print(json.dumps({"transitions": len(STEPS), "matched_trees": len(npm[3]),
                              "boolean_forms_per_client": 4, "native_guard_cases": 3,
                              "archive_sha256": hashlib.sha256(npm[0]).hexdigest(),
                              "public_lock_sha256": hashlib.sha256(npm[1]).hexdigest()}))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"pack/dedupe replay failed: {error}\n")


if __name__ == "__main__":
    main()
