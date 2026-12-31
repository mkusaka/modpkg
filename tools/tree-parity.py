"""Compare complete installations on pinned GitHub archives (Python 3.12+)."""
import argparse
from collections import Counter
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
HIDDEN = "node_modules/.package-lock.json"
GIT_PROJECT = "socketio/socket.io 14be6b2215da7c359cc3fd4cd7d5b8e0d1850f6f"


def pinned_npm(oracle):
    """Require the same npm entry point and package used for the release comparison."""
    entry = oracle.resolve(strict=True)
    package = entry.parent.parent
    if entry != package / "bin/npm-cli.js" or not entry.is_file():
        raise ValueError(f"Expected npm's bin/npm-cli.js, got {entry}")
    manifest = json.loads((package / "package.json").read_bytes())
    if not isinstance(manifest, dict) or (manifest.get("name"), manifest.get("version")) != ("npm", "12.2.3"):
        raise ValueError(f"Expected npm 12.2.3 in {package}")
    return entry


def corpus_shards(projects):
    # In runs 52397054352, 52403069409 and 52407657324 time to report
    # the Git pin totalled 217-250 seconds over three modes. Reserve ten slots
    # on its runner up front, before assigning the other pins in file order.
    shards = [[] for _ in range(4)]
    weights = [0] * len(shards)
    if GIT_PROJECT in projects:
        owner = projects.index(GIT_PROJECT) % len(shards)
        shards[owner].append(GIT_PROJECT)
        weights[owner] = 10
    for project in projects:
        if project != GIT_PROJECT:
            owner = weights.index(min(weights))
            shards[owner].append(project)
            weights[owner] += 1
    return shards


def scheduled_projects(projects, jobs):
    # The pinned Git dependency still needs network access on warm runs.
    # Begin it alongside other projects instead of leaving one worker at the end.
    if jobs > 1:
        # The three-project smoke run otherwise starts npm/cli only after
        # one worker finishes. Keep the Git pin first in the full corpus.
        return sorted(projects, key=lambda p: (p != GIT_PROJECT, not p.startswith("npm/cli ")))
    return projects


def snapshot(root, *, module_totals=None, allow_missing_hidden=False):
    entries = {}
    module_bytes = 0
    # Millions of small files share one read buffer per snapshot. Keep it
    # local so concurrent project comparisons never share mutable storage.
    buffer = memoryview(bytearray(256 * 1024))
    # Carry the relative prefix and module membership down the traversal.
    # Each directory handle closes before we inspect the next directory.
    pending = [(root, "", False)]
    while pending:
        parent, prefix, in_modules = pending.pop()
        with os.scandir(parent) as children:
            for child in children:
                key = prefix + child.name
                selected = in_modules or child.name == "node_modules"
                if child.is_dir(follow_symlinks=False):
                    pending.append((child.path, key + "/", selected))
                if not selected and key not in ("package.json", "package-lock.json"):
                    continue
                path = child.path
                # Preserve Windows path-based mode checks, including executable extensions.
                info = os.lstat(path) if os.name == "nt" else child.stat(follow_symlinks=False)
                mode = info.st_mode
                if stat.S_ISREG(mode):
                    if module_totals is not None and in_modules:
                        module_bytes += info.st_size
                    digest = hashlib.sha256()
                    with open(path, "rb", buffering=0) as f:
                        while count := f.readinto(buffer):
                            digest.update(buffer[:count])
                    value = digest.hexdigest()
                elif stat.S_ISLNK(mode):
                    value = os.readlink(path)
                elif stat.S_ISDIR(mode):
                    value = None
                else:
                    raise ValueError(f"Unexpected file type: {key}")
                entries[key] = (oct(mode), value)
    for key in ("package.json", "package-lock.json"):
        if key not in entries or not stat.S_ISREG((root / key).lstat().st_mode):
            raise ValueError(f"Missing regular file: {key}")
    if "node_modules" in entries and not (allow_missing_hidden and HIDDEN not in entries):
        if HIDDEN not in entries or not stat.S_ISREG((root / HIDDEN).lstat().st_mode):
            raise ValueError(f"Missing hidden lock in {root.parent.name}")
    if module_totals is not None:
        module_totals["node_modules_bytes"] = module_bytes
    return entries


def tree_digest(entries):
    """Hash the sorted path, lstat mode and content hash or literal link target."""
    digest = hashlib.sha256()
    for name in sorted(entries):
        record = json.dumps([name, *entries[name]], separators=(",", ":"), ensure_ascii=True)
        digest.update(record.encode("ascii") + b"\n")
    return digest.hexdigest()


def summary(entries):
    types = Counter(stat.S_IFMT(int(mode, 8)) for mode, _ in entries.values())
    return {"entries": len(entries), "files": types[stat.S_IFREG],
            "directories": types[stat.S_IFDIR], "symlinks": types[stat.S_IFLNK],
            "tree_sha256": tree_digest(entries),
            "public_sha256": entries["package-lock.json"][1],
            "hidden_sha256": entries.get(HIDDEN, (None, None))[1]}


def lock_difference(oracle, native, key):
    left, right = (root / key for root in (oracle, native))
    if not all(path.is_file() and not path.is_symlink() for path in (left, right)):
        return "missing or non-regular lock"
    if left.stat().st_mode != right.stat().st_mode:
        return "different file modes"
    a, b = left.read_bytes(), right.read_bytes()
    if a == b:
        return "identical bytes"
    try:
        old, new = (json.loads(data)["packages"] for data in (a, b))
        changes = sorted(k for k in old.keys() | new.keys() if old.get(k) != new.get(k))
        if changes:
            loc = changes[0]
            fields = sorted(k for k in old.get(loc, {}).keys() | new.get(loc, {}).keys()
                            if old.get(loc, {}).get(k) != new.get(loc, {}).get(k))
            return (f"{len(changes)} changed records, first {loc!r}, fields {fields[:12]}, "
                    f"present npm={loc in old} mod={loc in new}")
    except (ValueError, KeyError, TypeError, AttributeError):
        pass
    offset = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    return f"first byte mismatch at {offset}, lengths {len(a)} and {len(b)}"


def prepare_npm_checkout(projects, checkout, archives):
    """Materialize exactly the validated npm/cli pin for archive and monorepo checks."""
    revision = next((line.split()[1] for line in projects if line.split()[0] == "npm/cli"), None)
    if revision is None:
        return  # A different shard owns npm/cli.
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("Expected a pinned npm/cli commit")
    checkout = checkout.absolute()
    git = ["git", "-C", str(checkout)]
    if not checkout.exists():
        checkout.mkdir()
        subprocess.run([*git, "init", "-q"], check=True)
        subprocess.run([*git, "fetch", "--depth=1", "https://github.com/npm/cli.git", revision],
                       check=True, timeout=600)
        subprocess.run([*git, "checkout", "-q", "--detach", "FETCH_HEAD"], check=True)
    if not (checkout / ".git").exists():
        raise ValueError("Expected a dedicated npm/cli checkout")
    head = subprocess.check_output([*git, "rev-parse", "--verify", "HEAD"], text=True).strip()
    if head != revision:
        raise ValueError(f"Unexpected npm/cli checkout revision: {head}")
    if subprocess.check_output([*git, "status", "--porcelain"]):
        raise ValueError("Expected a clean npm/cli checkout")
    archives.mkdir(parents=True, exist_ok=True)
    archive = archives / "npm_cli.tgz"
    if archive.exists():
        return  # extract_project validates every reuse before unpacking.
    with tempfile.TemporaryDirectory(dir=archives) as staging:
        output = Path(staging).absolute() / "npm_cli.tgz"
        # Archive the commit, not the worktree. Git writes the commit ID as
        # the PAX comment consumed by the same extractor as codeload archives.
        subprocess.run([*git, "archive", "--format=tar.gz", f"--prefix=cli-{revision}/",
                        f"--output={output}", revision], check=True)
        with tarfile.open(output) as source:
            if source.pax_headers.get("comment") != revision:
                raise ValueError("Unexpected git archive revision for npm/cli")
        output.replace(archive)


def extract_project(repo, revision, archive, destination):
    def unpack(path):
        with tarfile.open(path) as source:
            if source.pax_headers.get("comment") != revision:
                raise ValueError(f"Unexpected revision for {repo}")
            source.extractall(destination, filter="data")

    if archive.exists():
        unpack(archive)
        return
    # The next comparison shares this archive. A timeout must never publish
    # partial bytes, and a successful HTTP response must still match the pin.
    with tempfile.TemporaryDirectory(dir=archive.parent) as staging:
        download = Path(staging) / "download.tgz"
        # The pinned npm archive is nearly 94 MB. Allow a slow, progressing
        # transfer to finish, but bound stalled and repeated requests.
        large = repo == "npm/cli"
        subprocess.run(["curl", "-fsSL", "--retry", "3", "--connect-timeout", "20",
                        "--speed-limit", "1024", "--speed-time", "60",
                        "--retry-max-time", "660" if large else "300",
                        "--max-time", "600" if large else "120",
                        f"https://codeload.github.com/{repo}/tar.gz/{revision}",
                        "-o", download], check=True)
        unpack(download)
        download.replace(archive)


def describe_changes(oracle, native, expected, actual, changes):
    """Classify every mismatch. Never log file bodies or dereference link targets."""
    kinds = Counter()
    samples = {}
    for key in changes:
        if key not in expected:
            kinds["extra"] += 1
        elif key not in actual:
            kinds["missing"] += 1
        else:
            before, a = expected[key]
            after, b = actual[key]
            if before != after:
                kinds["mode_or_type"] += 1
            if a == b:
                continue
            if "/.bin/" not in key:
                kinds["other_content"] += 1
                continue
            kinds["bin_content"] += 1
            ext = Path(key).suffix
            group = ext if ext in (".cmd", ".ps1") else "other"
            if group in samples:
                continue
            left, right = oracle / key, native / key
            if not all(stat.S_ISREG(path.lstat().st_mode) and path.stat().st_size <= 65536
                       for path in (left, right)):
                continue
            x, y = left.read_bytes(), right.read_bytes()
            offset = next((i for i, pair in enumerate(zip(x, y)) if pair[0] != pair[1]),
                          min(len(x), len(y)))
            samples[group] = dict(path=key, sizes=[len(x), len(y)], offset=offset,
                                  line=x.count(b"\n", 0, offset) + 1,
                                  crlf_only=x.replace(b"\r\n", b"\n") == y.replace(b"\r\n", b"\n"))
    return dict(counts=dict(kinds), bin_samples=samples)


def compare(args, project):
    repo, revision = project.split()
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        archive = base / "source.tar.gz"
        if args.archives:
            archive = args.archives / (repo.replace("/", "_") + ".tgz")
        extract_project(repo, revision, archive, base / "src")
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
        flags.append("--prefer-offline")
        if project == GIT_PROJECT:
            flags.append("--allow-git=root")
        if args.production:
            flags.append("--omit=dev")
        for cwd, command in [(oracle, ["node", args.npm, *flags]),
                             (native, [args.mod, *flags])]:
            # Cold npm ci on the Windows jQuery fixture can exceed six minutes.
            # Apply the same bounded timeout to both clients.
            timeout = 600 if sys.platform == "win32" else 360
            started = time.monotonic()
            result = subprocess.run(command, cwd=cwd, capture_output=True, timeout=timeout)
            if getattr(args, "timings", None) is not None:
                args.timings[cwd.parent.name] = time.monotonic() - started
            if result.returncode:
                msg = (result.stdout + result.stderr).decode(errors="replace")
                raise ValueError(f"{cwd.parent.name} {command_name} exited {result.returncode}: {msg[-1100:]}")
            if not args.install:
                for name, data in originals.items():
                    if (cwd / name).read_bytes() != data:
                        raise ValueError(f"{cwd.parent.name} ci modified {name}")
        started = time.monotonic()
        expected, actual = snapshot(oracle), snapshot(native)
        if getattr(args, "timings", None) is not None:
            args.timings["snapshots"] = time.monotonic() - started
        changes = [k for k in sorted(expected.keys() | actual.keys())
                   if expected.get(k) != actual.get(k)]
        if changes:
            if args.diffs:
                folder = args.diffs / repo
                folder.mkdir(parents=True, exist_ok=True)
                for tree in (oracle, native):
                    for key, suffix in ((HIDDEN, ".json"), ("package-lock.json", "-public.json")):
                        lock = tree / key
                        if lock.is_file() and not lock.is_symlink():
                            shutil.copyfile(lock, folder / (tree.parent.name + suffix))
                (folder / "diff.json").write_text(json.dumps({
                    k: [expected.get(k), actual.get(k)] for k in changes}, indent=2))
            details = {key: lock_difference(oracle, native, key)
                       for key in ("package-lock.json", HIDDEN) if key in changes}
            details.update(describe_changes(oracle, native, expected, actual, changes))
            raise ValueError(f"{len(changes)} differences: {changes[:8]} {details}")
        return summary(expected)


def validate_projects(projects):
    if not projects:
        raise ValueError("Expected at least one pinned project")
    seen = set()
    for number, line in enumerate(projects, start=1):
        match = re.fullmatch(r"([A-Za-z0-9-]+/[A-Za-z0-9_.-]+) +[a-f0-9]{40}", line)
        if not match or match[1].split("/")[1] in (".", ".."):
            raise ValueError(f"Line {number}: expected owner/repository and a full commit SHA")
        key = match[1].lower()
        if key in seen:
            raise ValueError(f"Line {number}: duplicate repository {match[1]}")
        seen.add(key)


def totals(results):
    matched = [row for row in results if "error" not in row]
    hidden = sum(row["hidden_sha256"] is not None for row in matched)
    return dict(identical=len(matched), failures=len(results) - len(matched),
                entries=sum(row["entries"] for row in matched),
                hidden=hidden, absent=len(matched) - hidden)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mod", type=Path)
    parser.add_argument("npm", type=Path)
    parser.add_argument("--cache", type=Path, default=Path.home() / ".npm")
    parser.add_argument("--projects", type=Path, default=HERE / "projects.txt")
    parser.add_argument("--archives", type=Path)
    parser.add_argument("--npm-checkout", type=Path,
                        help="Reuse a clean npm/cli checkout or fetch its pin at a new path")
    parser.add_argument("--diffs", type=Path)
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--install", action="store_true", help="Run install instead of ci")
    parser.add_argument("--production", action="store_true")
    parser.add_argument("--all", action="store_true", help="Include the extended corpus")
    parser.add_argument("--shard", type=int, choices=range(4),
                        help="Run one of the four balanced --all comparison groups")
    args = parser.parse_args()
    if args.shard is not None and not args.all:
        parser.error("--shard requires --all")
    args.mod, args.cache = args.mod.resolve(), args.cache.resolve()
    projects = args.projects.read_text().splitlines()
    if not args.all:
        projects = projects[:3]
    if args.jobs < 1:
        parser.error("Expected a positive job count")
    try:
        validate_projects(projects)
        if args.shard is not None:
            projects = corpus_shards(projects)[args.shard]
            if not projects:
                parser.error("Empty comparison shard")
        args.npm = pinned_npm(args.npm)
    except (OSError, ValueError) as error:
        parser.error(str(error))

    if args.npm_checkout:
        if not args.archives:
            parser.error("--npm-checkout requires --archives")
        prepare_npm_checkout(projects, args.npm_checkout, args.archives)

    reporting = threading.Lock()

    def check(line):
        started = time.monotonic()
        try:
            result = compare(args, line)
        except Exception as error:
            result = {"error": str(error)}
        command = "install" if args.install else "ci"
        omit = ["dev"] if args.production else []
        elapsed = time.monotonic() - started
        with reporting:
            if args.shard is not None:
                # Include archive fetch, both installs and snapshots. Keep
                # timing out of result JSON and exclude thread queue time.
                timing = {"shard": args.shard, "project": line.split()[0],
                          "command": command, "omit": omit, "seconds": round(elapsed, 3)}
                print("Project duration " + json.dumps(timing), file=sys.stderr, flush=True)
            print(json.dumps({"project": line, "command": command, "omit": omit, **result}), flush=True)
        return result

    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        counts = totals(list(pool.map(check, scheduled_projects(projects, args.jobs))))
    print(f"Matched entries {counts['entries']}, hidden locks {counts['hidden']}, "
          f"hidden locks absent on both sides {counts['absent']}")
    print(f"{counts['identical']}/{len(projects)} identical")
    raise SystemExit(int(bool(counts["failures"])))


if __name__ == "__main__":
    main()
