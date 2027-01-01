#!/usr/bin/env python3
"""Temporary same-original-artifact hosted comparison adapter. No compilation,
credential handling, external artifact lookup or candidate execution here."""
import base64
import hashlib
import json
import os
import pathlib
import platform
import re
import runpy
import shutil
import stat
import subprocess
import sys
import zipfile

BASE = "b16870d627344b67e92b3078c60d33c9a266870e3a0a260bf2eddc6865aeb911"
TREE = "7e8f6b22ddf262156283bb5036b9c485b693e5fcd2a2b34b003576c4dd3af7c2"
BRANCH = "refs/heads/verify/pkg-order-hosted-runtime-b16870d6"
PARENT = "793d50e45bbf1e3d951335411b22c20b1f8cc05471d47bbf98a1b1bd4fdf39d7"
RUN = 53080776553
JOB = 164369766454
ARTIFACT = 18377477404
ZIP_SHA = "9f2a7935da004bba080afa89744277b0cf4def2439bf51ab75a536fac49d290d"
ZIP_BYTES = 17596963
PRODUCER_RAW = {
    "run": "0483a20efacbd392b06f4bfd5549f2bf258bbe8eae218a6a7652a8fec8d2c03a",
    "job": "a673a1e591a587845001936b38e4e284ece6187034912d5744ad4438b03797f6",
    "artifact": "90139eabd5dd0ef2573d74c3774366ca4a250190e95e0771ef7d86f8930cd154",
    "log": "7ec44d93a8cc3e2695426eb284c4bc1b850bb3539863c2a01ef7a45266912e1e",
}
ORIGINAL = {
    "guarded-pkg-order.py": "85383b646f1dda2838ca028f6acbdc2672b62bdee0e08004266a4945fde84e57",
    "pkg-dependency-order.py": "483fbfb9a8988079fc1f81539bd41ccd7e8a2f8a2efe66b605977e585ae06cf4",
    "recovered-w14l-admission.py": "561e56a9c3cd11f338934ebe8a43fac1c19aaa1bd65ea70b1b3130b243937b29",
}
REFERENCE = {
    "Cargo.lock": "f6fe580c1a3652c604d1ede19a89cea53642856e1671bc94229b5ae6eb32ea92",
    ".github/workflows/corpus.yml": "d06303dcac8c810f306ca13536ba6d3a475c3f986dc80f9da785f0dfd960ba6a",
    ".github/workflows/build-comparison-cli.yml": "29c5f92afb83ab8f5c9b38f59d5f1e7ceed9554b9a4cfac607f5722a04f84f1f",
    "tools/workspace-flags.py": "60b39c92b0d40724005b31fa8ab4d75b215e6375a786d3b9861e5d94ca86b047",
    "tools/cache-url-parity.py": "0af140ccf0d9dc049aa2d275216a685ff2250badbe96468004bd896a3dd701c4",
    "tools/tree-parity.py": "f4226e51792b79cbe18970bf54231acec08efa8582eb07c1e1439cbf619c8e8a",
    "rust-toolchain.toml": "7458b2d74495e6fb1c1edeea4d5a793705476431dadb60627187111f91441e13",
}
NODE_SHA = "564f3d4289b0ce68b048c6ec3555e7b37154ff4419409c7f1319ab211609d9cd"
NPM_DIST_SHA = "fa0711dd513fa1386bbad3962a292cb813461cb57dedf07d6eb7efe76dffe897"
NPM_DIST_SHA1 = "89b6df9d73dd53916e4a0ccbc01d6f9ce8837933"
NPM_DIST_SRI = "sha512-ovmNRRe76Jvcp1E6iOePQ6H9Zr4XMOrqgfaeGNhtRvP3XSl2Lo/a9C1N5/jRlLLrsqCem/omgGdZHpZ5a6yn1Q=="
NPM_DIST_BYTES = 3072353
NPM_PACKAGE_JSON_SHA = "3505d44ebff0d0a0eac3372a0b3bd61d7278e4dab0b5af84c310fe23a8c627cd"
NPM_PINS = {
    "bin/npm-cli.js": "8e5f6f3429f8cdbe693cdc29904e9d5a7b127a494bd15c804bd54c7403bfcbe7",
    "node_modules/@npmcli/package-json/lib/update-dependencies.js": "3585272de6bc9da718f06c486b8a975c32959b7c4ac46ff7ba76ce400d6b053f",
    "node_modules/validate-npm-package-name/lib/index.js": "192644713adf00fa530905f1bd598b14c83644b4e4819a809e472cf6c6eb12f3",
}
TOOLS = tuple(ORIGINAL) + ("hosted-adapter.py", "run-hosted.sh")
WORKFLOW = ".github/workflows/verify-b168-hosted-runtime.yml"
R = pathlib.Path(os.environ["GITHUB_WORKSPACE"]).resolve(strict=True)
ROOT = pathlib.Path(os.environ["RUNNER_TEMP"]).resolve(strict=True) / "modpkg-b168-runtime"
RECEIPTS = ROOT / "receipts"
T = ROOT / "tools"
NPM = pathlib.Path(os.environ["RUNNER_TEMP"]) / "oracle/node_modules/npm"


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def git(*args):
    return subprocess.check_output(["git", "--no-optional-locks", "-C", str(R), *args], text=True).strip()


def save(name, data):
    with (RECEIPTS / name).open("x") as f:
        json.dump(data, f, indent=2, sort_keys=True)
        f.write("\n")


def require_source():
    assert os.environ["GITHUB_REPOSITORY"] == "mkusaka/modpkg"
    assert os.environ["GITHUB_REF"] == BRANCH and os.environ["GITHUB_EVENT_NAME"] == "push"
    assert git("rev-parse", "HEAD") == BASE and git("rev-parse", "HEAD^{tree}") == TREE
    assert not git("status", "--porcelain")
    for name, expected in REFERENCE.items():
        assert digest(R / name) == expected, name
    for name, expected in ORIGINAL.items():
        assert digest(T / name) == expected, name


def prepare():
    assert os.environ["GITHUB_REPOSITORY"] == "mkusaka/modpkg"
    assert os.environ["GITHUB_REF"] == BRANCH and os.environ["GITHUB_EVENT_NAME"] == "push"
    child = os.environ["GITHUB_SHA"]
    assert re.fullmatch("[0-9a-f]{64}", child)
    assert git("rev-parse", "HEAD") == child and git("rev-parse", "HEAD^") == BASE
    assert git("rev-parse", BASE + "^{tree}") == TREE and git("rev-parse", BASE + "^") == PARENT
    assert not git("status", "--porcelain")
    names = sorted([WORKFLOW] + [".github/verify-b168/" + p for p in TOOLS])
    assert sorted(git("diff", "--name-status", "--no-renames", BASE, child).splitlines()) == ["A\t" + p for p in names]
    root_tree = git("rev-parse", "HEAD^{tree}")
    for name, expected in ORIGINAL.items():
        assert digest(R / ".github/verify-b168" / name) == expected, name
    ROOT.mkdir(mode=0o700)
    RECEIPTS.mkdir(mode=0o700)
    T.mkdir(mode=0o700)
    monitored = pathlib.Path("/tmp/modpkg-cont-20261231")
    monitored.mkdir(mode=0o700)
    (monitored / "fixtures").mkdir(mode=0o700)
    (ROOT / "oracle-home").mkdir(mode=0o700)
    added = {name: digest(R / name) for name in names}
    for name in TOOLS:
        shutil.copyfile(R / ".github/verify-b168" / name, T / name)
        assert digest(T / name) == added[".github/verify-b168/" + name]
    # Only verification files are outside the exact b168 source tree;
    # retain these reviewed scripts separately and run tracked fixtures at b168.
    subprocess.run(["git", "-C", str(R), "-c", "advice.detachedHead=false", "checkout", "--detach", BASE], check=True)
    require_source()
    save("source-binding.json", {
        "verification_commit": child, "verification_tree": root_tree,
        "source_commit": BASE, "source_tree": TREE, "source_parent": PARENT,
        "branch": BRANCH, "added_verification_only": added,
        "all_other_source_reference_entries_unchanged": True,
        "workflow_run_id": os.environ["GITHUB_RUN_ID"],
        "workflow_run_attempt": os.environ["GITHUB_RUN_ATTEMPT"],
        "local_compilation": False, "candidate_execution": False,
    })


def cgroup_guard_compatible():
    # The original immutable guards read root cgroup v2 memory.max/current.
    # A stricter nested limit would be unmonitored; refuse those hosts rather
    # than claim the unchanged floor protects an unseen cap. Dedicated Linux
    # hosted runner only, with its actual cgroup mapping observed.
    root = pathlib.Path("/sys/fs/cgroup")
    rows = pathlib.Path("/proc/self/cgroup").read_text().splitlines()
    matches = [x.removeprefix("0::") for x in rows if x.startswith("0::")]
    assert len(matches) == 1 and root.is_dir()
    own = root / matches[0].lstrip("/")
    assert own.resolve(strict=True).is_relative_to(root) and own.is_dir()
    limits = []
    for p in [own, *own.parents]:
        if not p.is_relative_to(root):
            break
        cap = p / "memory.max"
        if cap.is_file():
            value = cap.read_text().strip()
            limits.append({"path": str(p.relative_to(root)), "memory_max": value})
            if p != root:
                assert value == "max", "nested finite memory limit outside original guard"
    assert (root / "cgroup.controllers").is_file()
    return {"self_cgroup": matches[0], "observed_memory_limits": limits, "unmonitored_finite_nested_limit": False}


def oracle_archive():
    # npm's fresh, explicit private cache must contain the actual verified
    # public npm distribution returned during the pinned install.
    expected = base64.b64decode(NPM_DIST_SRI.removeprefix("sha512-"), validate=True).hex()
    p = ROOT / "oracle-cache/_cacache/content-v2/sha512" / expected[:2] / expected[2:4] / expected[4:]
    assert p.is_file() and not p.is_symlink() and p.stat().st_size == NPM_DIST_BYTES
    with p.open("rb") as f:
        actual_sha512 = hashlib.file_digest(f, "sha512").hexdigest()
    with p.open("rb") as f:
        actual_sha1 = hashlib.file_digest(f, "sha1").hexdigest()
    assert actual_sha512 == expected and actual_sha1 == NPM_DIST_SHA1 and digest(p) == NPM_DIST_SHA
    assert digest(NPM / "package.json") == NPM_PACKAGE_JSON_SHA
    return {"archive_bytes": NPM_DIST_BYTES, "sha256": NPM_DIST_SHA, "sha1": NPM_DIST_SHA1, "integrity": NPM_DIST_SRI, "installed_package_json_sha256": NPM_PACKAGE_JSON_SHA}


def oracle():
    require_source()
    node = pathlib.Path(shutil.which("node") or "").resolve(strict=True)
    assert digest(node) == NODE_SHA, "hosted Node binary differs from original fixture pin"
    assert subprocess.check_output([str(node), "--version"], text=True).strip() == "v24.24.0"
    p = json.loads((NPM / "package.json").read_text())
    assert (p["name"], p["version"]) == ("npm", "12.2.3")
    for name, expected in NPM_PINS.items():
        assert digest(NPM / name) == expected, name
    assert {0, 1} <= os.sched_getaffinity(0), "original CPU affinity unavailable"
    capacity_scope = cgroup_guard_compatible()
    archive = oracle_archive()
    save("oracle-host.json", {
        "node_version": "24.24.0", "node_sha256": NODE_SHA, "node_path": str(node),
        "npm_version": "12.2.3", "npm_file_hashes": NPM_PINS,
        "platform": platform.system(), "machine": platform.machine(), "kernel": platform.release(),
        "os_release": platform.freedesktop_os_release().get("PRETTY_NAME"),
        "glibc": os.confstr("CS_GNU_LIBC_VERSION"), "python": sys.version.split()[0],
        "cpu_affinity": sorted(os.sched_getaffinity(0)), "old_local_host_equivalence": False,
        "cgroup_scope": capacity_scope, "npm_distribution": archive,
        "fixture_tmp_root": "/tmp/modpkg-cont-20261231/fixtures", "seven_tmp_root": "/dev/shm",

    })


def artifact():
    require_source()
    cgroup_guard_compatible()
    authority = json.loads((RECEIPTS / "artifact-admission.resource.json").read_text())
    assert authority["status"] == "ADMITTED" and authority["exit"] == 0
    assert len(authority["preflight"]) == 3 and not authority["compiler_started"]
    assert all(x["effectiveRam"] >= 2_000_000_000 and x["tmp"] >= 400_000_000 and x["shm"] >= 750_000_000 for x in authority["preflight"])
    guard = runpy.run_path(str(T / "guarded-pkg-order.py"))
    sample = guard["available"]
    limits = {"start_mem": 2_000_000_000, "run_mem": 1_400_000_000,
              "tmp_floor": 400_000_000, "shm_floor": 750_000_000}
    initial = sample()
    minimum = initial.copy()

    def floor(s, mem):
        assert s["effective_memory_bytes"] >= mem and s["tmp_free_bytes"] >= limits["tmp_floor"] and s["shm_free_bytes"] >= limits["shm_floor"], "artifact intake floor"

    def progress():
        s = sample()
        for k in minimum:
            minimum[k] = min(minimum[k], s[k])
        try:
            floor(s, limits["run_mem"])
        except AssertionError:
            save("artifact-intake-guard-stop.json", {"status":"GUARD_STOP", "actual_sample":s, "minima":minimum, "candidate_execution":False})
            raise

    save("artifact-intake-start.json", {"actual_initial": initial, "limits": limits, "candidate_execution": False})
    floor(initial, limits["start_mem"])
    archive_dir = ROOT / "archive"
    assert archive_dir.is_dir() and not archive_dir.is_symlink()
    entries = list(archive_dir.iterdir())
    assert len(entries) == 1
    archive = entries[0]
    st = archive.lstat()
    assert stat.S_ISREG(st.st_mode) and st.st_nlink == 1 and st.st_size == ZIP_BYTES
    assert digest(archive) == ZIP_SHA, "wrong byte-for-byte original ZIP"
    with zipfile.ZipFile(archive) as z:
        items = z.infolist()
        assert len(items) == 1
        member = items[0]
        mode = member.external_attr >> 16
        assert member.filename == "mod" and not member.is_dir() and stat.S_IFMT(mode) in (0, stat.S_IFREG) and not (member.external_attr & 16) and not (member.flag_bits & 1)
        assert 0 < member.file_size <= 256 * 1024 * 1024
        assert shutil.disk_usage(ROOT).free >= limits["shm_floor"] + member.file_size + 2 * 1024 * 1024
        assert initial["effective_memory_bytes"] >= limits["run_mem"] + member.file_size + 2 * 1024 * 1024
        dest = ROOT / "executable"
        dest.mkdir(mode=0o700)
        binary = dest / "mod"
        h = hashlib.sha256()
        count = 0
        with z.open(member) as src, os.fdopen(os.open(binary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600), "wb") as dst:
            while part := src.read(1024 * 1024):
                count += len(part)
                assert count <= member.file_size
                h.update(part)
                dst.write(part)
                progress()
        progress()
        assert count == member.file_size == binary.stat().st_size and digest(binary) == h.hexdigest()
    # ZIP read consumes the complete member (including CRC). No candidate run/ldd.
    static = subprocess.check_output(["readelf", "-h", "-l", "-d", "-V", str(binary)], text=True, env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"}, timeout=25)
    assert "ELF64" in static and "Advanced Micro Devices X86-64" in static and "DYN (Position-Independent Executable file)" in static
    assert os.uname().machine == "x86_64" and "Requesting program interpreter: /lib64/ld-linux-x86-64.so.2" in static and pathlib.Path("/lib64/ld-linux-x86-64.so.2").is_file()
    libs = set(re.findall(r"Shared library: \[([^\]]+)\]", static))
    assert libs and libs <= {"libc.so.6", "libgcc_s.so.1", "ld-linux-x86-64.so.2", "libm.so.6", "libpthread.so.0", "libdl.so.2", "librt.so.1"}
    assert "(RPATH)" not in static and "(RUNPATH)" not in static
    host = re.fullmatch(r"glibc (\d+)\.(\d+)", os.confstr("CS_GNU_LIBC_VERSION") or "")
    assert host
    required = sorted(set(re.findall(r"\bGLIBC_\d+(?:\.\d+)+\b", static)), key=lambda v: tuple(map(int, v[6:].split("."))))
    assert required and max(tuple(map(int, v[6:].split("."))) for v in required) <= tuple(map(int, host.groups()))
    progress()
    binary.chmod(0o500)
    st = binary.lstat()
    assert stat.S_ISREG(st.st_mode) and stat.S_IMODE(st.st_mode) == 0o500 and st.st_nlink == 1 and st.st_uid == os.getuid() and digest(binary) == h.hexdigest()
    (RECEIPTS / "readelf.txt").write_text(static)
    save("artifact-verification.json", {
        "status": "HOSTED_ORIGINAL_ARTIFACT_VERIFIED_NOT_EXECUTED",
        "source_commit": BASE, "source_tree": TREE, "producer_run": RUN,
        "producer_job": JOB, "producer_attempt": 1, "producer_raw_sha256": PRODUCER_RAW,
        "artifact_id": ARTIFACT, "artifact_name": "mod-linux-" + BASE,
        "archive_sha256": ZIP_SHA, "archive_bytes": ZIP_BYTES, "archive_path": str(archive),
        "elf_sha256": h.hexdigest(), "elf_bytes": count, "elf_mode": "0o500",
        "elf_mtime_ns": st.st_mtime_ns, "elf_path": str(binary),
        "readelf_sha256": digest(RECEIPTS / "readelf.txt"),
        "host_glibc": host.group(0), "required_glibc": required, "dynamic_needed": sorted(libs),
        "resource_initial": initial, "resource_minimum_observed": minimum, "resource_limits": limits,
        "candidate_execution": False, "local_compilation": False,
    })


def final():
    require_source()
    cgroup_guard_compatible()
    oracle_archive()
    node = pathlib.Path(shutil.which("node") or "").resolve(strict=True)
    assert digest(node) == NODE_SHA
    for name, expected in NPM_PINS.items():
        assert digest(NPM / name) == expected, name
    m = json.loads((RECEIPTS / "artifact-verification.json").read_text())
    binary = ROOT / "executable/mod"
    st = binary.lstat()
    assert st.st_size == m["elf_bytes"] and stat.S_IMODE(st.st_mode) == 0o500 and st.st_nlink == 1 and st.st_uid == os.getuid() and st.st_mtime_ns == m["elf_mtime_ns"] and digest(binary) == m["elf_sha256"]
    archive = pathlib.Path(m["archive_path"])
    assert archive.stat().st_size == ZIP_BYTES and digest(archive) == ZIP_SHA
    save("final-integrity.json", {"source_commit":BASE, "source_tree":TREE, "elf_sha256":m["elf_sha256"], "archive_sha256":ZIP_SHA, "original_fixture_and_oracle_unchanged":True, "local_compilation":False, "hosted_runtime_scope_only":True})


if __name__ == "__main__":
    assert sys.argv[1:] in (["prepare"], ["oracle"], ["artifact"], ["final"])
    {"prepare": prepare, "oracle": oracle, "artifact": artifact, "final": final}[sys.argv[1]]()
