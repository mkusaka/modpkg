"""Count installed manifest opens during a named global conflict repair on Linux.

Run with Python 3.11+, Node and the pinned npm CLI. Both mod binaries must
already implement this repair. No root privileges or tracing tools are needed.
"""
import argparse
import base64
import ctypes
from datetime import datetime, timezone
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import runpy
import shutil
import struct
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory

registry = runpy.run_path(str(Path(__file__).with_name("bench-incremental.py")))["registry"]
OPEN, CLOSE, NO_FOLLOW = 0x20, 0x10, 0x02000000


def count_opens(paths, invoke):
    """Accept only alternating open and close events on the watched files."""
    libc = ctypes.CDLL(None, use_errno=True)
    fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
    if fd < 0:
        raise OSError(ctypes.get_errno(), "inotify_init1")
    events = {name: [] for name in paths}
    names = {}
    try:
        for name, path in paths.items():
            wd = libc.inotify_add_watch(fd, os.fsencode(path), OPEN | CLOSE | NO_FOLLOW)
            if wd < 0:
                raise OSError(ctypes.get_errno(), str(path))
            if wd in names:
                raise RuntimeError("Fixture paths share an inode")
            names[wd] = name
        report = invoke()
        while True:
            try:
                data = os.read(fd, 65536)
            except BlockingIOError:
                break
            offset = 0
            while offset < len(data):
                wd, mask, _, length = struct.unpack_from("iIII", data, offset)
                if wd not in names or mask not in (OPEN, CLOSE):
                    raise RuntimeError(f"Unexpected inotify event or queue overflow: {wd} {mask}")
                events[names[wd]].append(mask)
                offset += 16 + length
        for name, trace in events.items():
            if not trace or trace != [OPEN, CLOSE] * (len(trace) // 2):
                raise RuntimeError(f"Missing or overlapping opens for {name}: {trace}")
        return report, {key: len(trace) // 2 for key, trace in events.items()}
    finally:
        os.close(fd)


def add_direct_version(server, url, name):
    manifest = {"name": name, "version": "2.0.0"}
    buf = io.BytesIO()
    with tarfile.open(mode="w:gz", fileobj=buf) as archive:
        data = json.dumps(manifest).encode()
        entry = tarfile.TarInfo("package/package.json")
        entry.size = len(data)
        archive.addfile(entry, io.BytesIO(data))
    body = buf.getvalue()
    filename = f"{name}-2.tgz"
    server.payloads["/" + filename] = body
    manifest["dist"] = {
        "tarball": url + filename,
        "integrity": "sha512-" + base64.b64encode(hashlib.sha512(body).digest()).decode(),
    }
    pack = json.loads(server.payloads["/" + name])
    pack["versions"]["2.0.0"] = manifest
    pack["dist-tags"]["latest"] = "2.0.0"
    server.payloads["/" + name] = json.dumps(pack).encode()


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def snapshot(root):
    result = {}
    for path in root.rglob("*"):
        value = os.readlink(path) if path.is_symlink() else digest(path) if path.is_file() else None
        result[path.relative_to(root)] = path.lstat().st_mode, value
    return result


def measure(root, url, npm, binaries, repeats):
    prefix = root / "prefix"
    env = {
        "HOME": str(root), "TMPDIR": str(root), "PATH": os.environ["PATH"],
        "NO_PROXY": "*", "npm_config_update_notifier": "false",
    }

    def call(cmd, operation, *flags):
        out = subprocess.run(
            [*cmd, operation, "outer", *flags, "-g", "--prefix", prefix,
             "--registry", url, "--cache", root / operation, "--no-audit", "--no-fund",
             "--fetch-retries=0", "--json", "--long"],
            cwd=root, env=env, check=True, stdout=subprocess.PIPE, timeout=180,
        )
        return json.loads(out.stdout)

    call(npm, "install")
    outer = prefix / "lib/node_modules/outer"
    owner = outer / "node_modules/keep"
    private = owner / "node_modules"
    shutil.rmtree(private / "util")
    for manifest in outer.rglob("package.json"):
        (manifest.parent / "local").write_text("edit")
    paths = {
        "owner": owner / "package.json",
        "private": private / "other/package.json",
        "direct": outer / "node_modules/other/package.json",
    }
    seed = root / "seed"
    shutil.copytree(prefix, seed, symlinks=True)
    before = snapshot(seed)
    expected = call(npm, "update")
    after = snapshot(prefix)
    if (expected["changed"], expected["added"]) != (1, 1):
        raise RuntimeError(f"Unexpected npm report: {expected}")
    rows = []
    for iteration in range(repeats):
        order = list(binaries)
        if iteration % 2:
            order.reverse()
        for label in order:
            shutil.rmtree(prefix)
            shutil.copytree(seed, prefix, symlinks=True)
            row = {"round": iteration + 1, "binary": label}
            for mode, flags in [("preview", ["--dry-run"]), ("write", [])]:
                report, row[mode] = count_opens(
                    paths, lambda: call([binaries[label]], "update", *flags)
                )
                if report != expected or snapshot(prefix) != (before if flags else after):
                    raise RuntimeError(f"npm parity failed for {label} {mode}: {report}")
            rows.append(row)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--npm-cli", type=Path, required=True)
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    if sys.platform != "linux" or args.repeats < 1:
        parser.error("Linux and at least one repetition are required")
    npm = ["node", args.npm_cli.resolve(strict=True)]
    binaries = {key: getattr(args, key).resolve(strict=True) for key in ("baseline", "candidate")}
    hashes = {k: digest(path) for k, path in binaries.items()}
    edges = {"outer": {"keep": "1", "util": "2", "other": "2"}, "keep": {"util": "1", "other": "1"}}
    with registry(["outer", "keep", "util", "other"], 30, shared_edges=edges) as (server, url):
        for name in ("util", "other"):
            add_direct_version(server, url, name)
        with TemporaryDirectory() as tmp:
            rows = measure(Path(tmp).resolve(), url, npm, binaries, args.repeats)
            version = subprocess.check_output(
                [*npm, "--version"], cwd=tmp, text=True,
                env={"HOME": tmp, "PATH": os.environ["PATH"], "npm_config_update_notifier": "false"},
            ).strip()
    if hashes != {k: digest(path) for k, path in binaries.items()}:
        raise RuntimeError("A binary changed during the comparison")
    print(json.dumps({
        "utc": datetime.now(timezone.utc).isoformat(), "linux": platform.release(),
        "node": subprocess.check_output(["node", "--version"], text=True).strip(),
        "npm": version, "sha256": hashes, "opens": rows,
    }, indent=2))


if __name__ == "__main__":
    main()
