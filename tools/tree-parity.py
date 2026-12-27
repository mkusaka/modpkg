"""Compare complete installations on pinned GitHub archives (Python 3.12+)."""
import argparse
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
HIDDEN = "node_modules/.package-lock.json"


def snapshot(root):
    entries = {}
    def fail(error):
        raise error
    for parent, dirs, files in os.walk(root, onerror=fail):
        for name in dirs + files:
            path = Path(parent, name)
            key = path.relative_to(root)
            if "node_modules" not in key.parts and str(key) not in ("package.json", "package-lock.json"):
                continue
            mode = path.lstat().st_mode
            if stat.S_ISREG(mode):
                with path.open("rb") as f:
                    value = hashlib.file_digest(f, "sha256").hexdigest()
            elif stat.S_ISLNK(mode):
                value = os.readlink(path)
            elif stat.S_ISDIR(mode):
                value = None
            else:
                raise ValueError(f"Unexpected file type: {key}")
            entries[key.as_posix()] = (oct(mode), value)
    for key in ("package.json", "package-lock.json"):
        if key not in entries or not stat.S_ISREG((root / key).lstat().st_mode):
            raise ValueError(f"Missing regular file: {key}")
    if "node_modules" in entries and (HIDDEN not in entries or not stat.S_ISREG((root / HIDDEN).lstat().st_mode)):
        raise ValueError(f"Missing hidden lock in {root.parent.name}")
    return entries


def compare(args, project):
    repo, revision = project.split()
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        archive = base / "source.tar.gz"
        if args.archives:
            archive = args.archives / (repo.replace("/", "_") + ".tgz")
        if not archive.exists():
            subprocess.run(["curl", "-fsSL", "--retry", "3", "--max-time", "120",
                            f"https://codeload.github.com/{repo}/tar.gz/{revision}",
                            "-o", archive], check=True)
        with tarfile.open(archive) as source:
            if source.pax_headers.get("comment") != revision:
                raise ValueError(f"Unexpected revision for {repo}")
            source.extractall(base / "src", filter="data")
        root, = (base / "src").iterdir()
        oracle = base / "npm/app"
        native = base / "mod/app"
        shutil.copytree(root, native, symlinks=True)
        oracle.parent.mkdir()
        root.rename(oracle)
        command_name = "install" if args.install else "ci"
        originals = {name: (oracle / name).read_bytes() for name in ("package.json", "package-lock.json")}
        flags = [command_name, "--ignore-scripts", "--no-audit", "--no-fund", "--cache", args.cache]
        # These two revisions each pin one integrity-checked Microsoft
        # feed URL. npm 12 requires an explicit opt-in for remote tarballs.
        if project in {
            "actions/setup-node ebcb37d84df9ac7f6d8499870d7b519060d3c7f1",
            "actions/setup-java b56ac6b525152af1c4d92b3c8b41a3d9746ef98c",
        }:
            flags.append("--allow-remote=all")
        # Socket.IO pins a direct Git dependency. Both clients need
        # network access because the npm tarball cache is insufficient.
        native_flags = ["--offline"]
        if project == "socketio/socket.io 14be6b2215da7c359cc3fd4cd7d5b8e0d1850f6f":
            flags.append("--allow-git=root")
            native_flags = []
        if args.production:
            flags.append("--omit=dev")
        for cwd, command in [(oracle, ["node", args.npm, *flags, "--prefer-offline"]),
                             (native, [args.mod, *flags, *native_flags])]:
            result = subprocess.run(command, cwd=cwd, capture_output=True, timeout=360)
            if result.returncode:
                msg = (result.stdout + result.stderr).decode(errors="replace")
                raise ValueError(f"{cwd.parent.name} {command_name} exited {result.returncode}: {msg[-1100:]}")
            if not args.install:
                for name, data in originals.items():
                    if (cwd / name).read_bytes() != data:
                        raise ValueError(f"{cwd.parent.name} ci modified {name}")
        expected, actual = snapshot(oracle), snapshot(native)
        changes = [k for k in sorted(expected.keys() | actual.keys())
                   if expected.get(k) != actual.get(k)]
        if changes:
            if args.diffs:
                folder = args.diffs / repo
                folder.mkdir(parents=True, exist_ok=True)
                for tree in (oracle, native):
                    if (tree / HIDDEN).is_file():
                        shutil.copyfile(tree / HIDDEN, folder / (tree.parent.name + ".json"))
                (folder / "diff.json").write_text(json.dumps({
                    k: [expected.get(k), actual.get(k)] for k in changes}, indent=2))
            raise ValueError(f"{len(changes)} differences: {changes[:8]}")
        return {"entries": len(expected), "hidden_sha256": expected.get(HIDDEN, (None, None))[1]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mod", type=Path)
    parser.add_argument("npm", type=Path)
    parser.add_argument("--cache", type=Path, default=Path.home() / ".npm")
    parser.add_argument("--projects", type=Path, default=HERE / "projects.txt")
    parser.add_argument("--archives", type=Path)
    parser.add_argument("--diffs", type=Path)
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--install", action="store_true", help="Run install instead of ci")
    parser.add_argument("--production", action="store_true")
    parser.add_argument("--all", action="store_true", help="Include the extended corpus")
    args = parser.parse_args()
    args.mod, args.npm, args.cache = args.mod.resolve(), args.npm.resolve(), args.cache.resolve()
    projects = args.projects.read_text().splitlines()
    if not args.all:
        projects = projects[:3]
    if not projects or len(set(line.split()[0] for line in projects)) != len(projects):
        parser.error("Expected a non-empty list of distinct repositories")

    def check(line):
        try:
            result = compare(args, line)
        except Exception as error:
            result = {"error": str(error)}
        print(json.dumps({"project": line, **result}), flush=True)
        return "error" in result

    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        failures = sum(pool.map(check, projects))
    print(f"{len(projects) - failures}/{len(projects)} identical")
    raise SystemExit(int(bool(failures)))


if __name__ == "__main__":
    main()
