"""Compare offline extraction of ordinary tar formats, file modes and ignore rules."""
import base64
from concurrent.futures import ThreadPoolExecutor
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
import zlib

CORRUPT_GZIP = b"\x1f\x8b\x08" + bytes(20)
snapshot = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))["snapshot"]


# Two different full Windows write buffers and one final byte.
BUFFERED_BODY = bytes(range(256)) * 256 + bytes(range(255, -1, -1)) * 256 + b"!"


LAUNCHER = (
    b"#!/usr/bin/env node\r\n"
    b"const path = require('node:path')\r\n"
    b"const real = require('node:fs').realpathSync.native\r\n"
    b"const file = path.relative(real(process.cwd()), real(process.argv[1]))\r\n"
    b"console.log(JSON.stringify([file.split(path.sep).join('/'),"
    b" process.execArgv, ...process.argv.slice(2)]))\r\n"
    b"process.exitCode = 23\r\n"
)


def isolated_env(root):
    env = {k: os.environ[k] for k in ("PATH", "SystemRoot", "PATHEXT", "COMSPEC", "TEMP", "TMP")
           if k in os.environ}
    env.update(HOME=str(root), USERPROFILE=str(root), LANG="C.UTF-8")
    return env


def archive(fmt, compressed, *, special=False, cli=b"#!/usr/bin/env node\nconsole.log('sample')\n"):
    files = [
        ("package.json", b'{"name":"sample","version":"1.0.0","bin":{"sample":"lib/cli.js"}}', 0o644),
        ("lib/cli.js", cli, 0o644),
        ("lib/empty", b"", 0o600),
        ("lib/binary", bytes(range(256)), 0o444),
        ("lib/hello world", b"line\r\n", 0o755),
        ("lib/public", b"public", 0o775),
        ("lib/buffered", BUFFERED_BODY, 0o644),
        ("lib/repeated", b"first version", 0o644),
        ("lib/repeated", BUFFERED_BODY, 0o644),
        ("lib/repeated", b"last", 0o644),
        ("lib/executable-first", b"first", 0o755),
        ("lib/executable-first", b"last", 0o644),
        ("lib/executable-last", b"first", 0o644),
        ("lib/executable-last", b"last", 0o755),
        ("lib/block-boundary", bytes(range(256)) * 2, 0o644),
        ("lib/over-boundary", bytes(range(256)) * 2 + b"!", 0o644),
        ("src/.gitignore", b"renamed", 0o644),
        ("first/.npmignore", b"native", 0o644),
        ("first/.gitignore", b"unused", 0o644),
        ("second/.gitignore", b"unused", 0o644),
        ("second/.npmignore", b"native", 0o644),
        ("docs/./.npmignore", b"first", 0o644),
        ("docs/.gitignore", b"second", 0o644),
        ("repeated-git/.gitignore", b"old", 0o644),
        ("repeated-git/.gitignore", b"new", 0o644),
        ("repeated-npm/.npmignore", b"initial", 0o644),
        ("repeated-npm/.npmignore", b"final", 0o644),
        ("repeated-npm/.gitignore", b"ignored", 0o644),
        ("override/.npmignore", b"explicit", 0o644),
        ("override/.gitignore", b"rejected", 0o644),
        ("docs/café.txt", "text 日本語".encode(), 0o644),
    ]
    if os.name == "nt":
        files.append(("docs|api/guide<>?.txt", b"Windows filename", 0o644))
    if fmt != tarfile.USTAR_FORMAT:
        files.append(("lib/" + "nested/" * 18 + "index.js", b"module.exports=1", 0o640))
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz" if compressed else "w", format=fmt) as tar:
        empty = tarfile.TarInfo("package/unused/")
        empty.type = tarfile.DIRTYPE
        tar.addfile(empty)
        for path, data, mode in files:
            entry = tarfile.TarInfo("package/" + path)
            if fmt == tarfile.PAX_FORMAT and path.startswith("override/"):
                entry.pax_headers["path"] = entry.name
                entry.name = "package/fallback-" + path.split("/")[-1]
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
            # node-tar's OldGnuLongPath overrides just the following header.
            long_path = b"package/" + b"docs/" * 20 + b".gitignore\0"
            # The Pax constructor drops mode and type. The next physical
            # member stays a nonexecutable file even with both records.
            old_pax = (b"18 type=Directory\n12 mode=493\n"
                       b"35 path=package/old=pax/.gitignore\n10 size=9\n")
            # npm/cli 7acc3775 node-tar pax.js counts bytes, splits at
            # the first equals sign and lets the last valid record win.
            repeated = ("28 path=package/unused-name\n29 path=package/日本=a.txt\n"
                        "10 size=1\n12 size=4.0\n").encode()
            for name, kind, data in (("pax-meta", b"X", old_pax),
                                     ("pax-fallback", b"0", b"old rules"),
                                     ("pax-repeated", b"X", repeated),
                                     ("unused-header", b"0", b"last"),
                                     ("after-pax", b"0", b"ordinary"),
                                     ("meta", b"N", long_path),
                                     ("fallback", b"0", b"rules"),
                                     ("after-long-path", b"0", b"next")):
                entry = tarfile.TarInfo("package/" + name)
                entry.type = kind
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
            # After pacote renames .gitignore, node-tar keeps whichever
            # appeared first, the file or a directory containing a file.
            for name, data in (("file-first/.gitignore", b"first"),
                               ("file-first/.npmignore/deep/file", b"skip" * 150),
                               ("dir-first/.npmignore/child", b"child"),
                               ("dir-first/.gitignore", b"skip")):
                entry = tarfile.TarInfo("package/" + name)
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
            # strip: 1 leaves no filename. node-tar keeps the extraction root.
            for name, data in (("README", b"a" * 513), ("NOTICE", b"after")):
                entry = tarfile.TarInfo(name)
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
            # Legacy tar writers used a regular type flag with a trailing slash.
            for name in ("legacy-unused/", "legacy/", "legacy/probe", "legacy/"):
                entry = tarfile.TarInfo("package/" + name)
                entry.type = tarfile.REGTYPE
                data = b"" if name.endswith("/") else b"legacy member"
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
            # node-tar treats D as GNUDumpDir and 7 as ContiguousFile.
            for name, kind, data in (("gnu-unused", b"D", b""), ("gnu", b"D", b""),
                                     ("volume", b"V", b""),
                                     ("acl", b"A", b"a" * 513),
                                     ("inode", b"I", b"inode record"),
                                     ("unknown", b"Z", b"z" * 513),
                                     ("lib/public", b"q", b"q" * 513),
                                     ("lib/public", b"9", b"9" * 513),
                                     ("lib/public", b"!", b"!" * 513),
                                     ("lib/public", b"Q", b"ignored"),
                                     ("lib/public", b"M", b"continuation"),
                                     ("gnu/old", b"0", b"old"), ("gnu", b"D", b"Yguide\0\0"),
                                     ("gnu/guide", b"7", b"contiguous member")):
                entry = tarfile.TarInfo("package/" + name)
                entry.type = kind
                entry.size = len(data)
                tar.addfile(entry, io.BytesIO(data))
            for name, kind in (("pipe", tarfile.FIFOTYPE), ("lib/public", tarfile.CHRTYPE),
                               ("devices/disk", tarfile.BLKTYPE)):
                entry = tarfile.TarInfo("package/" + name)
                entry.type = kind
                tar.addfile(entry)
            # npm/cli 7acc3775 pacote/lib/fetcher.js filters these entries.
            # A nonempty body crosses a block boundary before the next header.
            for kind in (tarfile.FIFOTYPE, tarfile.CHRTYPE, tarfile.BLKTYPE,
                         tarfile.LNKTYPE, tarfile.SYMTYPE):
                entry = tarfile.TarInfo("package/lib/public")
                entry.type = kind
                if kind in (tarfile.LNKTYPE, tarfile.SYMTYPE):
                    entry.linkname = "package/lib/cli.js"
                entry.size = 513
                tar.addfile(entry, io.BytesIO(b"x" * entry.size))
            entry = tarfile.TarInfo("package/after-filter")
            entry.size = 5
            tar.addfile(entry, io.BytesIO(b"after"))
    return buf.getvalue()


def encoded_modes():
    """npm/cli 7acc3775 node-tar header.js octal fallback and GNU base-256 modes."""
    raw = bytearray(archive(tarfile.USTAR_FORMAT, False))
    modes = {"package/lib/empty": bytes(8), "package/lib/binary": b" " * 8,
             "package/lib/hello world": b"88888888",
             "package/lib/buffered": b"abcdefgh",
             "package/lib/public": ((1 << 63) | 0o755).to_bytes(8, "big")}
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as tar:
        for member in tar:
            if member.name not in modes:
                continue
            offset = member.offset
            raw[offset + 100:offset + 108] = modes.pop(member.name)
            raw[offset + 148:offset + 156] = b" " * 8
            raw[offset + 148:offset + 156] = b"%06o\0 " % sum(raw[offset:offset + 512])
    assert not modes, modes
    return gzip.compress(raw, mtime=0)


def v7_archive(compressed):
    # V7 reserves the bytes after linkname. Use the same members as
    # USTAR, stripping the extension and recalculating each checksum.
    raw = bytearray(archive(tarfile.USTAR_FORMAT, False))
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as tar:
        for member in tar:
            offset = member.offset
            raw[offset + 257:offset + 512] = bytes(255)
            raw[offset + 148:offset + 156] = b" " * 8
            checksum = sum(raw[offset:offset + 512])
            raw[offset + 148:offset + 156] = b"%06o\0 " % checksum
    return gzip.compress(raw, mtime=0) if compressed else bytes(raw)


def check_conflict_log(root, stderr, option):
    # On Linux compare the entire stream, including order and line endings.
    # Only the CLI prefix and the final project directory vary between runs.
    base = root.resolve() / "node_modules/sample"
    prefix = f"{root.name} warn tar TAR_ENTRY_ERROR"
    expected = (
        f"{prefix} EEXIST: file already exists, mkdir '{base}/file-first/.npmignore'\n"
        f"{prefix} ENOTEMPTY: directory not empty, rmdir '{base}/dir-first/.npmignore'\n"
    ).encode() if option == "default" else b""
    if stderr != expected:
        raise AssertionError((root.name, option, "tar warnings", expected, stderr))


def install(root, command, payload, mask, filename, *, invalid=False, bin_links=True, check_report=None,
            conflict_log=None):
    root.mkdir()
    (root / filename).write_bytes(payload)
    manifest = {"name": "app", "version": "1.0.0", "dependencies": {"sample": "file:" + filename}}
    digest = base64.b64encode(hashlib.sha512(payload).digest()).decode()
    dep = {"version": "1.0.0", "resolved": "file:" + filename, "integrity": "sha512-" + digest}
    dep["bin"] = {"sample": "lib/cli.js"}
    lock = {"name": "app", "version": "1.0.0", "lockfileVersion": 3, "requires": True,
            "packages": {"": manifest, "node_modules/sample": dep}}
    originals = {"package.json": json.dumps(manifest).encode(), "package-lock.json": json.dumps(lock).encode()}
    for name, data in originals.items():
        (root / name).write_bytes(data)
    env = isolated_env(root)
    options = [] if bin_links else ["--no-bin-links"]
    if conflict_log not in (None, "default"):
        options.append(conflict_log)
    if check_report:
        options.append("--json")
    result = subprocess.run(
        [*command, "ci", *options, "--offline", "--ignore-scripts", "--no-fund", "--no-audit",
         "--cache", str(root / "cache")], env=env, cwd=root, check=not invalid, umask=mask,
        stdout=subprocess.PIPE if check_report else subprocess.DEVNULL,
        stderr=subprocess.PIPE if invalid or conflict_log else None, timeout=40)
    if conflict_log:
        check_conflict_log(root, result.stderr, conflict_log)
    for name, data in originals.items():
        if (root / name).read_bytes() != data:
            raise AssertionError(f"{command}: ci modified {name} (invalid={invalid})")
    base = root / "node_modules/sample"
    if invalid:
        if result.returncode <= 0 or (base / "package.json").exists():
            raise AssertionError(("expected a rejected archive", command, result.returncode))
        if check_report:
            error = json.loads(result.stdout)["error"]
            code, detail, *summary = check_report
            expected = {"code": code, "detail": detail,
                        "summary": "zlib: " + detail if detail else "TAR_BAD_ARCHIVE: Unrecognized archive format"}
            if summary:
                expected["summary"] = summary[0]
            lines = ["error code " + code, "error " + expected["summary"]]
            if detail:
                errno = "-5" if code == "Z_BUF_ERROR" else "-3"
                lines.extend(["error errno " + errno, "error cause " + detail])
            if error != expected or any(line.encode() not in result.stderr for line in lines):
                raise AssertionError((command, error, result.stderr))
        return result.returncode
    if (base / "lib/buffered").read_bytes() != BUFFERED_BODY:
        raise AssertionError(f"Buffered member changed in {root.name}")
    for name in ("repeated", "executable-first", "executable-last"):
        path = base / "lib" / name
        if path.read_bytes() != b"last":
            raise AssertionError(f"duplicate {path} did not keep final bytes")
        if os.name != "nt":
            expected = (0o777 if name == "executable-first" else 0o666) & ~mask
            mode = path.stat().st_mode & 0o777
            if mode != expected:
                raise AssertionError((root.name, name, oct(mask), oct(mode), oct(expected)))
    if os.name == "nt":
        # npm's bundled node-tar winchars.js maps individual characters.
        encoded = base / "docs\uf07capi/guide\uf03c\uf03e\uf03f.txt"
        if encoded.read_bytes() != b"Windows filename":
            raise AssertionError(f"Incorrect Windows archive filename at {encoded}")
    if any(os.path.lexists(base / name) for name in ("alias", "hard")):
        raise AssertionError("archive links must be omitted")
    for fallback in ("fallback-.npmignore", "fallback-.gitignore"):
        if os.path.lexists(base / fallback):
            raise AssertionError(f"PAX override was not honored for {fallback}")
    for folder, content in (
        ("src", b"renamed"), ("first", b"native"), ("second", b"native"),
        ("docs", b"second"), ("repeated-git", b"new"), ("repeated-npm", b"final"),
        ("override", b"explicit"),
    ):
        if os.path.lexists(base / folder / ".gitignore"):
            raise AssertionError(f"Unexpected .gitignore in {folder}")
        if (base / folder / ".npmignore").read_bytes() != content:
            raise AssertionError(f"Wrong ignore file in {folder}")
    bins = root / "node_modules/.bin"
    if not bin_links:
        if os.path.lexists(bins):
            raise AssertionError(f"Unexpected {bins} with --no-bin-links")
        target = base / "lib/cli.js"
        # pacote's FileFetcher applies execute bits after extraction.
        # Only bin-links should convert CRLF in the hashbang.
        if target.read_bytes() != LAUNCHER:
            raise AssertionError(f"{target}: disabled bin linking changed the archived bytes")
        if os.name != "nt" and (target.stat().st_mode & 0o111) != 0o111:
            raise AssertionError(f"{target}: local archive lost executable bits")
        return snapshot(root)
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
    env = isolated_env(root)
    result = subprocess.run([*command, *args], cwd=root, env=env, capture_output=True, timeout=40)
    if result.returncode <= 0 or b"Z_DATA_ERROR" not in result.stderr:
        raise AssertionError((route, command, result.returncode, result.stderr))
    if (root / "package.json").read_bytes() != manifest or (root / "package-lock.json").exists():
        raise AssertionError(f"{route} wrote project metadata after failed decompression")
    for modules in (root / "node_modules", prefix / "lib/node_modules", prefix / "node_modules"):
        if (modules / "sample").exists():
            raise AssertionError(f"{route} installed a corrupt archive")
    return result.returncode


def exercise_launchers(root, source=LAUNCHER, flags=()):
    """Only execute our generated probe, never a downloaded package bin."""
    target = root / "node_modules/sample/lib/cli.js"
    if target.read_bytes() != source.replace(b"\r\n", b"\n", 1):
        raise AssertionError(f"{target}: expected only the shebang to lose CRLF")
    launcher = root / "node_modules/.bin/sample"
    env = isolated_env(root)
    if os.name == "nt":
        for suffix in ("", ".cmd", ".ps1"):
            if launcher.with_suffix(suffix).is_symlink():
                raise AssertionError(f"Expected a regular Windows shim for sample{suffix}")
        git = Path(os.environ["ProgramFiles"]) / "Git"
        env["PATH"] += os.pathsep + str(git / "usr/bin")
        commands = [
            [env["COMSPEC"], "/d", "/c", r"node_modules\.bin\sample.cmd"],
            ["pwsh.exe", "-NoProfile", "-NonInteractive", "-File", str(launcher.with_suffix(".ps1"))],
            [str(git / "bin/bash.exe"), "--noprofile", "--norc", "node_modules/.bin/sample"],
        ]
    else:
        if not launcher.is_symlink() or launcher.resolve() != target.resolve():
            raise AssertionError(f"Expected a symlink to {target}")
        if not target.stat().st_mode & 0o100:
            raise AssertionError(f"{target}: bin archived as 0644 did not gain owner execute permission")
        commands = [[str(launcher)]]
    args = ["two words", "--literal", "name=value"]
    expected = ["node_modules/sample/lib/cli.js", list(flags), *args]
    for cmd in commands:
        result = subprocess.run([*cmd, *args], cwd=root, env=env, stdin=subprocess.DEVNULL,
                                capture_output=True, text=True, timeout=20)
        if result.returncode != 23 or result.stderr or json.loads(result.stdout) != expected:
            raise AssertionError((cmd, result.returncode, result.stdout, result.stderr))
        print(root.name, Path(cmd[0]).name, "resolved installed bin, preserved argv and exit 23")


def replay_launchers(mod, npm, mask):
    probe = archive(tarfile.USTAR_FORMAT, True, cli=LAUNCHER)
    for links in (True, False):
        with tempfile.TemporaryDirectory(prefix="modpkg launcher ") as tmp:
            probe_mask = mask if links or os.name == "nt" else 0o077
            ref = install(Path(tmp) / "npm", npm, probe, probe_mask, "sample.tgz", bin_links=links)
            actual = install(Path(tmp) / "mod", mod, probe, probe_mask, "sample.tgz", bin_links=links)
            if actual != ref:
                raise AssertionError(("launcher tree", links, [k for k in ref.keys() | actual.keys()
                                                               if ref.get(k) != actual.get(k)]))
            if links:
                for name in ("npm", "mod"):
                    exercise_launchers(Path(tmp) / name)
            else:
                print("--no-bin-links preserved archive bytes, matched modes, absent shims and hidden lock")
    if os.name == "nt":
        for header, flags in (
            (b"env -S node ", ["--enable-source-maps", "--trace-warnings"]),
            (b"env\t-S\t node\t", ["--trace-deprecation"]),
            # cmd-shim v9.0.2 accepts JS whitespace after env and -S.
            ("env\u00a0-S\u2003node ".encode(), ["--trace-warnings"]),
        ):
            source = LAUNCHER.replace(b"env node", header + " ".join(flags).encode(), 1)
            flagged = archive(tarfile.USTAR_FORMAT, True, cli=source)
            with tempfile.TemporaryDirectory(prefix="modpkg flagged ") as tmp:
                ref = install(Path(tmp) / "npm", npm, flagged, mask, "sample.tgz")
                actual = install(Path(tmp) / "mod", mod, flagged, mask, "sample.tgz")
                if actual != ref:
                    raise AssertionError(("flagged bin", [k for k in ref.keys() | actual.keys()
                                                         if ref.get(k) != actual.get(k)]))
                for name in ("npm", "mod"):
                    exercise_launchers(Path(tmp) / name, source, flags)


def gzip_samples():
    valid = archive(tarfile.USTAR_FORMAT, True)
    # A gzip member can end in a tar header or part-way through file data.
    raw = archive(tarfile.USTAR_FORMAT, False)
    split = raw.index(BUFFERED_BODY) + 65535
    chunks = (raw[:200], b"", raw[200:1541], raw[1541:split], raw[split:split + 2], raw[split + 2:])
    members = b"".join(gzip.compress(chunk, mtime=0) for chunk in chunks)
    # RFC 1952 FEXTRA, FNAME and FCOMMENT fields precede deflate data.
    optional = (valid[:3] + bytes([28]) + valid[4:10]
                + b"\x04\x00abcdsample.tar\0comment\0" + valid[10:])
    # Include FTEXT and FHCRC and cross the decoder's metadata buffer limit.
    header = (valid[:3] + bytes([31]) + valid[4:10]
              + b"\x04\x00abcd" + b"f" * 66000 + b"\0" + b"c" * 66000 + b"\0")
    crc = zlib.crc32(header) & 0xffff
    checked = header + crc.to_bytes(2, "little") + valid[10:]
    bad_header = header + (crc ^ 1).to_bytes(2, "little") + valid[10:]
    return valid, members, checked, optional, bad_header


def zstd_samples():
    # npm/cli 7acc3775 recognizes the .tgz spec, then node-tar detects
    # the payload by magic. Use CI's Node 24.24.0 for both clients' input.
    raw = archive(tarfile.USTAR_FORMAT, False)
    script = """
        const { zstdCompressSync, constants } = require('node:zlib')
        const data = require('node:fs').readFileSync(0)
        process.stdout.write(zstdCompressSync(data, {
          params: { [constants.ZSTD_c_checksumFlag]: 1 },
        }))
    """

    def frame(data):
        encoded = subprocess.check_output(["node", "-e", script], input=data, timeout=20)
        if not encoded.startswith(b"\x28\xb5\x2f\xfd") or not encoded[4] & 4:
            raise AssertionError("expected a Zstandard frame with checksum")
        return encoded

    split = raw.index(BUFFERED_BODY) + 65535
    note = b"\x50\x2a\x4d\x18\x03\0\0\0npm"
    return (("zstd", frame(raw)),
            ("zstd-multiple", frame(raw[:200]) + note + frame(raw[200:split]) + frame(raw[split:])))


def replay_valid(mod, npm, mask, valid, members, checked, optional):
    for kind, payload in (*zstd_samples(), ("concatenated", members), ("zero-padded", members + bytes(32)),
                          ("optional-header", optional), ("large-checked-header", checked),
                          ("encoded-modes", encoded_modes()),
                          ("padding-before-junk", valid + b"\0junk")):
        with tempfile.TemporaryDirectory() as tmp:
            expected = install(Path(tmp) / "npm", npm, payload, mask, "sample.tgz")
            actual = install(Path(tmp) / "mod", mod, payload, mask, "sample.tgz")
            if actual != expected:
                raise AssertionError((kind, [name for name in expected.keys() | actual.keys()
                                             if expected.get(name) != actual.get(name)]))
            if kind == "encoded-modes" and os.name != "nt":
                for client in ("npm", "mod"):
                    lib = Path(tmp) / client / "node_modules/sample/lib"
                    for name, mode in (("empty", 0o644), ("binary", 0o644), ("public", 0o755),
                                       ("hello world", 0o644), ("buffered", 0o644)):
                        assert (lib / name).stat().st_mode & 0o777 == mode, (client, name)
            print(kind, "archive matches including hidden lock")
    for filename, compressed in (("sample.tar", True), ("sample.tgz", False)):
        payload = archive(tarfile.USTAR_FORMAT, compressed, special=True)
        with tempfile.TemporaryDirectory() as tmp:
            log = "default" if sys.platform == "linux" else None
            expected = install(Path(tmp) / "npm", npm, payload, mask, filename, conflict_log=log)
            actual = install(Path(tmp) / "mod", mod, payload, mask, filename, conflict_log=log)
            assert actual == expected, filename
            if log:
                quiet = "--silent" if compressed else "--loglevel=error"
                parent = Path(tmp) / "quiet"
                parent.mkdir()
                for name, command in (("npm", npm), ("mod", mod)):
                    entries = install(parent / name, command, payload, mask, filename, conflict_log=quiet)
                    if entries != expected:
                        raise AssertionError((name, filename, quiet, "warning suppression changed extraction"))
                print(filename, "matched tar conflict warnings and suppression", quiet)
            for name in ("npm", "mod"):
                base = Path(tmp) / name / "node_modules/sample"
                assert not any(os.path.lexists(base / entry) for entry in ("pipe", "devices"))
                assert (base / "lib/public").read_bytes() == b"public"
                assert (base / "after-filter").read_bytes() == b"after"
                assert not any(os.path.lexists(base / entry) for entry in ("README", "NOTICE"))
                assert (base / "file-first/.npmignore").read_bytes() == b"first"
                assert (base / "dir-first/.npmignore/child").read_bytes() == b"child"
                assert not os.path.lexists(base / "legacy-unused")
                old_file = base / "old=pax/.npmignore"
                assert old_file.read_bytes() == b"old rules"
                if os.name != "nt":
                    assert old_file.stat().st_mode & 0o111 == 0
                assert (base / "日本=a.txt").read_bytes() == b"last"
                for unused in ("unused-header", "unused-name", "pax-repeated"):
                    assert not os.path.lexists(base / unused)
                assert (base / "after-pax").read_bytes() == b"ordinary"
                assert not os.path.lexists(base / "pax-fallback")
                assert (base / "legacy/probe").read_bytes() == b"legacy member"
                assert not os.path.lexists(base / "gnu-unused")
                assert not any(os.path.lexists(base / entry) for entry in ("volume", "acl", "inode", "unknown"))
                assert (base / "gnu/old").read_bytes() == b"old"
                assert (base / "gnu/guide").read_bytes() == b"contiguous member"
            print(filename, "compression sniffing and filtered devices match including hidden lock")

    for kind, fmt in (("v7", None), ("ustar", tarfile.USTAR_FORMAT), ("gnu", tarfile.GNU_FORMAT),
                      ("pax", tarfile.PAX_FORMAT)):
        for filename in ("sample.tgz", "sample.tar"):
            compressed = filename.endswith(".tgz")
            payload = v7_archive(compressed) if fmt is None else archive(fmt, compressed)
            for mask in (-1,) if os.name == "nt" else (0o022, 0o077):
                with tempfile.TemporaryDirectory() as tmp:
                    ref = install(Path(tmp) / "npm", npm, payload, mask, filename)
                    actual = install(Path(tmp) / "mod", mod, payload, mask, filename)
                    for name in sorted(ref.keys() | actual.keys()):
                        if ref.get(name) != actual.get(name):
                            raise AssertionError((kind, filename, oct(mask), name, ref.get(name), actual.get(name)))
                    print(kind, filename, oct(mask), len(ref), "entries match including hidden lock")


def replay_errors(mod, npm, mask, valid, members, bad_header):
    # V7 lacks USTAR magic. A damaged first header or padding after an
    # ordinary string must not be enough to identify a package archive.
    legacy = v7_archive(False)
    bad_sum = bytes([legacy[0] ^ 1]) + legacy[1:512] + bytes(1024)
    # node-tar parse.js MAYBEEND counts the remaining padded body.
    # Keep gzip complete to exercise the tar diagnostic in both readers.
    header = tarfile.TarInfo("package/package.json")
    header.size = 1025
    block = header.tobuf(format=tarfile.USTAR_FORMAT)
    corrupt_block = bytes([block[0] ^ 1]) + block[1:] + bytes(1024)
    nameless = tarfile.TarInfo("").tobuf(format=tarfile.USTAR_FORMAT) + bytes(1024)
    for size, have, needed, buffered in ((1025, 16, 1536, 16), (1025, 513, 1023, 0),
                                         (1025, 1025, 511, 0), (4, 511, 512, 511)):
        header.size = size
        truncated = header.tobuf(format=tarfile.USTAR_FORMAT) + bytes(have)
        summary = f"TAR_BAD_ARCHIVE: Truncated input (needed {needed} more bytes, only {buffered} available)"
        for payload in (truncated, gzip.compress(truncated, mtime=0)):
            with tempfile.TemporaryDirectory() as tmp:
                codes = [install(Path(tmp) / name, command, payload, mask, "sample.tgz", invalid=True,
                                 check_report=("TAR_BAD_ARCHIVE", "", summary))
                         for name, command in (("npm", npm), ("mod", mod))]
                if codes != [1, 1]:
                    raise AssertionError((summary, codes))
                print(summary, "matched rejection and unchanged lock")
    damaged = bytearray(members)
    damaged[-8] ^= 1
    corrupt = bytearray(valid)
    corrupt[-8] ^= 1
    size = bytearray(valid)
    size[-4] ^= 1
    # npm/cli 7acc3775 node-tar defers TAR_BAD_ARCHIVE until gunzip has
    # checked the end of the member, even for an invalid first tar header.
    malformed = gzip.compress(b"malformed header" * 80, mtime=0)
    malformed_crc = bytearray(malformed)
    malformed_crc[-8] ^= 1
    malformed_size = bytearray(malformed)
    malformed_size[-4] ^= 1
    data_errors = {"reserved-gzip-flag": "unknown header flags set",
                   "bad-gzip-header-crc": "header crc mismatch",
                   "bad-gzip-method": "unknown compression method",
                   "bad-member-magic": "incorrect header check",
                   "malformed-crc": "incorrect data check",
                   "malformed-size": "incorrect length check",
                   "bad-gzip-crc": "incorrect data check",
                   "bad-final-member-crc": "incorrect data check",
                   "invalid-gzip": "invalid stored block lengths",
                   "bad-stored-member": "invalid stored block lengths",
                   "reserved-block": "invalid block type",
                   "fixed-286": "invalid literal/length code",
                   "fixed-287": "invalid literal/length code",
                   "missing-end": "invalid code -- missing end-of-block",
                   "initial-repeat": "invalid bit length repeat",
                   "short-alphabet": "invalid code lengths set",
                   "overfull-alphabet": "invalid code lengths set",
                   "distance-30": "invalid distance code",
                   "distance-31": "invalid distance code",
                   "distance-before-start": "invalid distance too far back",
                   "distance-extra-bits": "invalid distance too far back",
                   "excess-lengths": "too many length or distance symbols",
                   "excess-distances": "too many length or distance symbols",
                   "bad-gzip-size": "incorrect length check"}
    for kind, invalid in [("not-tar", b"not a package archive" * 40),
                          ("bad-v7-checksum", bad_sum),
                          ("short-v7-header", legacy[:300]),
                          ("bad-ustar-checksum", corrupt_block),
                          ("bad-ustar-checksum-gzip", gzip.compress(corrupt_block, mtime=0)),
                          ("short-ustar-header", block[:300]),
                          ("short-ustar-gzip", gzip.compress(block[:300], mtime=0)),
                          ("nameless", nameless),
                          ("nameless-gzip", gzip.compress(nameless, mtime=0)),
                          ("malformed-crc", bytes(malformed_crc)),
                          ("malformed-size", bytes(malformed_size)),
                          ("malformed-truncated", malformed[:-5]),
                          ("not-tar-gzip", gzip.compress(b"garbage" * 150, mtime=0)),
                          ("nul-padded-text", b"not a package" + bytes(2048)),
                          ("empty-gzip", gzip.compress(b"", mtime=0)),
                          ("end-blocks-only", gzip.compress(bytes(1024), mtime=0)),
                          ("reserved-gzip-flag", valid[:3] + bytes([32]) + valid[4:]),
                          ("invalid-gzip", CORRUPT_GZIP),
                          ("bad-stored-member", gzip.compress(b"", mtime=0) + CORRUPT_GZIP),
                          ("reserved-block", CORRUPT_GZIP[:10] + bytes([7]) + bytes(12)),
                          ("fixed-286", CORRUPT_GZIP[:10] + bytes([27, 3])),
                          ("fixed-287", CORRUPT_GZIP[:10] + bytes([27, 7])),
                          # npm/cli 7acc3775 pacote extraction through node:zlib.
                          # Complete and partial extra bits must fail differently.
                          ("missing-end", CORRUPT_GZIP[:10] + bytes([5]) + bytes(35)),
                          ("partial-empty-table", CORRUPT_GZIP[:10] + bytes([5]) + bytes(34)),
                          ("initial-repeat", CORRUPT_GZIP[:10] + bytes([5, 0, 18, 0])),
                          ("short-alphabet", CORRUPT_GZIP[:10] + bytes([5, 0, 2, 0])),
                          ("overfull-alphabet", CORRUPT_GZIP[:10] + bytes([5, 0, 146, 0])),
                          ("truncated-alphabet", CORRUPT_GZIP[:10] + bytes([5, 0, 146])),
                          ("distance-30", CORRUPT_GZIP[:10] + bytes([3, 62])),
                          ("distance-31", CORRUPT_GZIP[:10] + bytes([3, 126])),
                          ("distance-before-start", CORRUPT_GZIP[:10] + bytes([3, 2])),
                          ("distance-extra-bits", CORRUPT_GZIP[:10] + bytes([3, 94, 0, 0])),
                          ("truncated-distance", CORRUPT_GZIP[:10] + bytes([3, 94, 0])),
                          ("truncated-fixed", CORRUPT_GZIP[:10] + bytes([27])),
                          ("truncated-stored", CORRUPT_GZIP[:14]),
                          ("excess-lengths", CORRUPT_GZIP[:10] + bytes([245, 0, 0])),
                          ("excess-distances", CORRUPT_GZIP[:10] + bytes([5, 30, 0])),
                          ("truncated-counts", CORRUPT_GZIP[:10] + bytes([245, 0])),
                          ("bad-gzip-header-crc", bad_header),
                          ("bad-gzip-method", valid[:2] + bytes([9]) + valid[3:]),
                          ("bad-member-magic", valid + b"junk"),
                          ("bad-gzip-crc", bytes(corrupt)),
                          ("bad-gzip-size", bytes(size)),
                          ("bad-final-member-crc", bytes(damaged)),
                          ("truncated-name", bytes([31, 139, 8, 8, 0, 0, 0, 0, 0, 255, 65])),
                          ("truncated-zstd", b"\x28\xb5\x2f\xfd\x20"),
                          ("truncated-gzip", valid[:-4])]:
        if kind in ("not-tar", "bad-v7-checksum", "short-v7-header", "nul-padded-text",
                    "bad-ustar-checksum", "bad-ustar-checksum-gzip", "short-ustar-header",
                    "short-ustar-gzip", "nameless", "nameless-gzip", "not-tar-gzip",
                    "empty-gzip", "end-blocks-only"):
            report = ("TAR_BAD_ARCHIVE", "")
        elif kind in ("partial-empty-table", "malformed-truncated", "truncated-name", "truncated-gzip", "truncated-zstd", "truncated-stored",
                      "truncated-fixed", "truncated-counts", "truncated-distance", "truncated-alphabet"):
            report = ("Z_BUF_ERROR", "unexpected end of file")
        else:
            report = ("Z_DATA_ERROR", data_errors[kind])
        with tempfile.TemporaryDirectory() as tmp:
            codes = [install(Path(tmp) / name, command, invalid, mask, "sample.tgz", invalid=True,
                             check_report=report)
                     for name, command in [("npm", npm), ("mod", mod)]]
            if codes[0] != codes[1]:
                raise AssertionError((kind, codes))
            print(kind, "both rejected, exit", codes[0], "and public locks unchanged")


def replay_install_errors(mod, npm):
    for route in ("direct", "declared", "global"):
        with tempfile.TemporaryDirectory() as tmp:
            codes = [reject_install(Path(tmp) / name, command, route)
                     for name, command in [("npm", npm), ("mod", mod)]]
            if codes[0] != codes[1]:
                raise AssertionError((route, codes))
            print(route, "install rejected corrupt gzip, matching exit", codes[0])


def replay(mod, npm):
    mask = -1 if os.name == "nt" else 0o022
    valid, members, checked, optional, bad_header = gzip_samples()
    # The two suites share immutable bytes only. Each install owns its own
    # home, cache and work tree. Keep each npm/mod comparison sequential.
    with ThreadPoolExecutor(max_workers=2) as pool:
        errors = pool.submit(replay_errors, mod, npm, mask, valid, members, bad_header)
        replay_launchers(mod, npm, mask)
        replay_valid(mod, npm, mask, valid, members, checked, optional)
        replay_install_errors(mod, npm)
        errors.result()


if __name__ == "__main__":
    oracle = ["node", str(Path(sys.argv[2]).resolve())]
    if subprocess.check_output([*oracle, "--version"], text=True).strip() != "12.2.3":
        raise RuntimeError("Expected npm 12.2.3")
    replay([str(Path(sys.argv[1]).resolve())], oracle)
