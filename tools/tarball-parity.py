"""Compare offline extraction of ordinary tar formats, file modes and ignore rules."""
import base64
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tarfile
import tempfile

CORRUPT_GZIP = b"\x1f\x8b\x08" + bytes(20)
snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]


def archive(fmt, compressed, *, special=False):
    files = [
        ("package.json", b'{"name":"sample","version":"1.0.0","bin":{"sample":"lib/cli.js"}}', 0o644),
        ("lib/cli.js", b"#!/usr/bin/env node\nconsole.log('sample')\n", 0o644),
        ("lib/empty", b"", 0o600),
        ("lib/binary", bytes(range(256)), 0o444),
        ("lib/hello world", b"line\r\n", 0o755),
        ("lib/public", b"public", 0o775),
        ("lib/repeated", b"first version", 0o644),
        ("lib/repeated", b"last", 0o644),
        ("lib/block-boundary", bytes(range(256)) * 2, 0o644),
        ("lib/over-boundary", bytes(range(256)) * 2 + b"!", 0o644),
        ("src/.gitignore", b"renamed", 0o644),
        ("first/.npmignore", b"native", 0o644),
        ("first/.gitignore", b"unused", 0o644),
        ("second/.gitignore", b"unused", 0o644),
        ("second/.npmignore", b"native", 0o644),
        ("docs/café.txt", "text 日本語".encode(), 0o644),
    ]
    if fmt != tarfile.USTAR_FORMAT:
        files.append(("lib/" + "nested/" * 18 + "index.js", b"module.exports=1", 0o640))
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz" if compressed else "w", format=fmt) as tar:
        empty = tarfile.TarInfo("package/unused/")
        empty.type = tarfile.DIRTYPE
        tar.addfile(empty)
        for path, data, mode in files:
            entry = tarfile.TarInfo("package/" + path)
            entry.size = len(data)
            entry.mode = mode
            tar.addfile(entry, io.BytesIO(data))
        for name, kind, target in (("alias", tarfile.SYMTYPE, "lib/public"),
                                   ("hard", tarfile.LNKTYPE, "package/lib/public")):
            entry = tarfile.TarInfo("package/" + name)
            entry.type = kind
            entry.linkname = target
            tar.addfile(entry)
        if special:
            for name, kind in (("pipe", tarfile.FIFOTYPE), ("lib/public", tarfile.CHRTYPE),
                               ("devices/disk", tarfile.BLKTYPE)):
                entry = tarfile.TarInfo("package/" + name)
                entry.type = kind
                tar.addfile(entry)
    return buf.getvalue()


def install(root, command, payload, mask, filename, *, invalid=False):
    root.mkdir()
    (root / filename).write_bytes(payload)
    manifest = {"name": "app", "version": "1.0.0", "dependencies": {"sample": "file:" + filename}}
    digest = base64.b64encode(hashlib.sha512(payload).digest()).decode()
    dep = {"version": "1.0.0", "resolved": "file:" + filename, "integrity": "sha512-" + digest}
    dep["bin"] = {"sample": "lib/cli.js"}
    lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
            "packages": {"": manifest, "node_modules/sample": dep}}
    (root / "package.json").write_text(json.dumps(manifest))
    (root / "package-lock.json").write_text(json.dumps(lock))
    env = {k: os.environ[k] for k in ("PATH", "SystemRoot", "PATHEXT", "COMSPEC", "TEMP", "TMP")
           if k in os.environ}
    env.update(HOME=str(root), USERPROFILE=str(root), LANG="C.UTF-8")
    result = subprocess.run(
        [*command, "ci", "--offline", "--ignore-scripts", "--no-fund", "--no-audit",
         "--cache", str(root / "cache")], env=env, cwd=root, check=not invalid, umask=mask,
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE if invalid else None, timeout=40)
    base = root / "node_modules/sample"
    if invalid:
        if result.returncode <= 0 or (base / "package.json").exists():
            raise AssertionError(("expected a rejected archive", command, result.returncode))
        if (root / "package-lock.json").read_bytes() != json.dumps(lock).encode():
            raise AssertionError("ci modified the lock after a rejected archive")
        return result.returncode
    if (base / "lib/repeated").read_bytes() != b"last":
        raise AssertionError("duplicate file did not keep final bytes")
    if any(os.path.lexists(base / name) for name in ("alias", "hard")):
        raise AssertionError("archive links must be omitted")
    for folder, content in (("src", b"renamed"), ("first", b"native"), ("second", b"native")):
        if (base / folder / ".npmignore").read_bytes() != content:
            raise AssertionError(f"Wrong ignore file in {folder}")
    bins = root / "node_modules/.bin"
    for suffix in ("", ".cmd", ".ps1") if os.name == "nt" else ("",):
        if not (bins / ("sample" + suffix)).is_file():
            raise AssertionError(f"Missing sample{suffix}")
    return snapshot(root)


def reject_install(root, command, route):
    """Exercise manifest extraction before a lock or installed tree exists."""
    root.mkdir()
    project = {"name": "fixture", "version": "1.0.0"}
    prefix = root / "isolated"
    args = ["install", "--offline", "--ignore-scripts", "--no-audit", "--no-fund",
            "--cache", str(root / "cache"), "--fetch-retries=0"]
    if route == "declared":
        project["dependencies"] = {"sample": "file:sample.tgz"}
    else:
        if route == "global":
            args.extend(["--global", "--prefix", str(prefix)])
        args.append("./sample.tgz")
    (root / "sample.tgz").write_bytes(CORRUPT_GZIP)
    manifest = json.dumps(project).encode()
    (root / "package.json").write_bytes(manifest)
    env = {k: os.environ[k] for k in ("PATH", "SystemRoot", "PATHEXT", "COMSPEC", "TEMP", "TMP")
           if k in os.environ}
    env.update(HOME=str(root), USERPROFILE=str(root), LANG="C.UTF-8")
    result = subprocess.run([*command, *args], cwd=root, env=env, capture_output=True, timeout=40)
    if result.returncode <= 0 or b"Z_DATA_ERROR" not in result.stderr:
        raise AssertionError((route, command, result.returncode, result.stderr))
    if (root / "package.json").read_bytes() != manifest or (root / "package-lock.json").exists():
        raise AssertionError(f"{route} wrote project metadata after failed decompression")
    for modules in (root / "node_modules", prefix / "lib/node_modules", prefix / "node_modules"):
        if (modules / "sample").exists():
            raise AssertionError(f"{route} installed a corrupt archive")
    return result.returncode


def replay(mod, npm):
    mask = -1 if os.name == "nt" else 0o022
    valid = archive(tarfile.USTAR_FORMAT, True)
    # A gzip member can end in a tar header or part-way through file data.
    raw = archive(tarfile.USTAR_FORMAT, False)
    members = b"".join(gzip.compress(chunk, mtime=0)
                       for chunk in (raw[:200], b"", raw[200:1541], raw[1541:]))
    for kind, payload in (("concatenated", members), ("zero-padded", members + bytes(32))):
        with tempfile.TemporaryDirectory() as tmp:
            expected = install(Path(tmp) / "npm", npm, payload, mask, "sample.tgz")
            actual = install(Path(tmp) / "mod", mod, payload, mask, "sample.tgz")
            if actual != expected:
                raise AssertionError((kind, [name for name in expected.keys() | actual.keys()
                                             if expected.get(name) != actual.get(name)]))
            print(kind, "gzip members match including hidden lock")
    for filename, compressed in (("sample.tar", True), ("sample.tgz", False)):
        payload = archive(tarfile.USTAR_FORMAT, compressed, special=True)
        with tempfile.TemporaryDirectory() as tmp:
            expected = install(Path(tmp) / "npm", npm, payload, mask, filename)
            actual = install(Path(tmp) / "mod", mod, payload, mask, filename)
            assert actual == expected, filename
            for name in ("npm", "mod"):
                base = Path(tmp) / name / "node_modules/sample"
                assert not any(os.path.lexists(base / entry) for entry in ("pipe", "devices"))
                assert (base / "lib/public").read_bytes() == b"public"
            print(filename, "compression sniffing and filtered devices match including hidden lock")
    damaged = bytearray(members)
    damaged[-8] ^= 1
    corrupt = bytearray(valid)
    corrupt[-8] ^= 1
    size = bytearray(valid)
    size[-4] ^= 1
    for kind, invalid in [("not-tar", b"not a package archive" * 40),
                          ("invalid-gzip", CORRUPT_GZIP),
                          ("bad-gzip-crc", bytes(corrupt)),
                          ("bad-gzip-size", bytes(size)),
                          ("bad-final-member-crc", bytes(damaged)),
                          ("truncated-gzip", valid[:-4])]:
        with tempfile.TemporaryDirectory() as tmp:
            codes = [install(Path(tmp) / name, command, invalid, mask, "sample.tgz", invalid=True)
                     for name, command in [("npm", npm), ("mod", mod)]]
            if codes[0] != codes[1]:
                raise AssertionError((kind, codes))
            print(kind, "both rejected, exit", codes[0], "and public locks unchanged")
    for route in ("direct", "declared", "global"):
        with tempfile.TemporaryDirectory() as tmp:
            codes = [reject_install(Path(tmp) / name, command, route)
                     for name, command in [("npm", npm), ("mod", mod)]]
            if codes[0] != codes[1]:
                raise AssertionError((route, codes))
            print(route, "install rejected corrupt gzip, matching exit", codes[0])
    for kind, fmt in (("ustar", tarfile.USTAR_FORMAT), ("gnu", tarfile.GNU_FORMAT),
                      ("pax", tarfile.PAX_FORMAT)):
        for filename in ("sample.tgz", "sample.tar"):
            payload = archive(fmt, filename.endswith(".tgz"))
            for mask in (-1,) if os.name == "nt" else (0o022, 0o077):
                with tempfile.TemporaryDirectory() as tmp:
                    ref = install(Path(tmp) / "npm", npm, payload, mask, filename)
                    actual = install(Path(tmp) / "mod", mod, payload, mask, filename)
                    for name in sorted(ref.keys() | actual.keys()):
                        if ref.get(name) != actual.get(name):
                            raise AssertionError((kind, filename, oct(mask), name, ref.get(name), actual.get(name)))
                    print(kind, filename, oct(mask), len(ref), "entries match including hidden lock")


if __name__ == "__main__":
    oracle = ["node", str(Path(sys.argv[2]).resolve())]
    if subprocess.check_output([*oracle, "--version"], text=True).strip() != "12.2.3":
        raise RuntimeError("Expected npm 12.2.3")
    replay([str(Path(sys.argv[1]).resolve())], oracle)
