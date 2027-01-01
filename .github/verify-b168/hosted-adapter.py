#!/usr/bin/env python3
"""Temporary same-original-artifact hosted comparison adapter. No compilation,
credential handling, external artifact lookup or candidate execution here."""
import base64
import gzip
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
import tarfile
import time
import urllib.parse
import urllib.request
import zipfile

BASE = "b16870d627344b67e92b3078c60d33c9a266870e3a0a260bf2eddc6865aeb911"
TREE = "7e8f6b22ddf262156283bb5036b9c485b693e5fcd2a2b34b003576c4dd3af7c2"
BRANCH = "refs/heads/verify/pkg-order-hosted-official-node-b16870d6"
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
    "guarded-pkg-order.py": "9f6fba67a71799b266e133c50e8e06a1b2e69eb0e25e6435cac10adc62fa2341",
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
NODE_SHA = "33a44002e9325102d5c6b62ded489d780fa5de598991538bc3c83187718ce48f"
NODE_SIZE = 126954960
PREVIOUS_LOCAL_NODE_SHA = "564f3d4289b0ce68b048c6ec3555e7b37154ff4419409c7f1319ab211609d9cd"
PREVIOUS_LOCAL_NODE_SIZE = 129068136
NODE_ARCHIVE_SHA = "dde10a3a9dc4b3a942ecd0aef322dd9ed3ad869eebe7988cfba8101efd6ea937"
NODE_ARCHIVE_BYTES = 58536341
NODE_ARCHIVE_URL = "https://nodejs.org/dist/v24.24.0/node-v24.24.0-linux-x64.tar.gz"
NODE_ARCHIVE_MEMBER = "node-v24.24.0-linux-x64/bin/node"
NODE_STREAM_PROOF_SHA = "107d902c24dbed73663d9ad8b8b0143aa52e0b88b704a5cdc2b00622bd1f5ca3"
NODE_SIGNATURE_PROOF_SHA = "3b4beb342f81787310dd3842c6183fb96173dfcd1eda27df93a68c327a4299a3"
NODE_SIGNER = "5BE8A3F6C8A5C01D106C0AD820B1A390B168D356"
NODE_KEYRING_COMMIT = "aa9c60e03ede6da1e133786ee621a6083b3a5e71"
NODE_SIGNED_FILES = {
    "SHASUMS256.txt": ("https://nodejs.org/dist/v24.24.0/SHASUMS256.txt", 3171, "b32739fdcdf461db1b6a446350f9fbc8fe147e65bc38976015c6553181de21cb"),
    "SHASUMS256.txt.sig": ("https://nodejs.org/dist/v24.24.0/SHASUMS256.txt.sig", 119, "fb4a75d822d095c3aae58b81dec0606aa898f4a0aacbe712d97c4ef5e56759af"),
    "nodejs-release-keyring.kbx": ("https://raw.githubusercontent.com/nodejs/release-keys/" + NODE_KEYRING_COMMIT + "/gpg/pubring.kbx", 96390, "2d5a087531d38843270f5e42961fb930f67f577d9c99028c05afce1c4e2ffe21"),
}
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


def fallback_node():
    # One conditional, separately guarded official-source transfer only if the
    # setup-node toolcache bytes disagree with our measured official member.
    cgroup_guard_compatible()
    assert {0, 1} <= os.sched_getaffinity(0)
    subprocess.run([sys.executable, "-B", str(T / "recovered-w14l-admission.py"),
        str(RECEIPTS / "official-node-fallback-admission.resource.json"), "official-node-fallback-admission"], check=True)
    # The original guard's owned-group drain is retained. A distinct process
    # enforces a hard external 120s timeout, not just a clock sampled after
    # synchronous network/decompression calls. No retry on any failure.
    guard = runpy.run_path(str(T / "guarded-pkg-order.py"))
    started = time.monotonic()
    child = None
    timed_out = False
    drained = False
    drain_attempted = False
    stop_reason = None
    status = "FAILED_OR_DEFERRED"
    rc = None
    supervisor_minimum = guard["available"]()
    try:
        child = subprocess.Popen([sys.executable, "-B", str(T / "hosted-adapter.py"), "fallback-node-body"],
                                 stdin=subprocess.DEVNULL, start_new_session=True)
        # Hard monotonic watchdog in the external parent also observes active
        # resource floors during blocked network reads or decompression.
        while child.poll() is None:
            remaining = 120 - (time.monotonic() - started)
            if remaining <= 0:
                timed_out = True
                stop_reason = "hard whole fallback timeout"
                break
            current = guard["available"]()
            for k in supervisor_minimum:
                supervisor_minimum[k] = min(supervisor_minimum[k], current[k])
            if current["effective_memory_bytes"] < 1_400_000_000 or current["tmp_free_bytes"] < 400_000_000 or current["shm_free_bytes"] < 750_000_000 or shutil.disk_usage(ROOT).free < 400_000_000:
                stop_reason = "active resource floor"
                break
            try:
                rc = child.wait(timeout=min(0.25, max(0, 120 - (time.monotonic() - started))))
            except subprocess.TimeoutExpired:
                pass
        # Stop/drain only this owned group even if its leader finished.
        drain_attempted = True
        drained = guard["drain"](child)
        rc = child.poll()
        assert stop_reason is None and not timed_out and drained and rc == 0 and time.monotonic() - started <= 120
        receipt = json.loads((RECEIPTS / "official-node-fallback-resource.json").read_text())
        assert receipt["status"] == "VERIFIED_OFFICIAL_NODE_FALLBACK" and receipt["only_node_member_extracted"]
        binary = ROOT / "official-node-bin/node"
        archive = ROOT / "official-node-proof/node-v24.24.0-linux-x64.tar.gz"
        st = binary.lstat()
        assert stat.S_ISREG(st.st_mode) and stat.S_IMODE(st.st_mode) == 0o500 and st.st_nlink == 1 and st.st_uid == os.getuid()
        assert st.st_size == NODE_SIZE and digest(binary) == NODE_SHA
        assert archive.stat().st_size == NODE_ARCHIVE_BYTES and digest(archive) == NODE_ARCHIVE_SHA
        last = guard["available"]()
        for k in supervisor_minimum:
            supervisor_minimum[k] = min(supervisor_minimum[k], last[k])
        assert last["effective_memory_bytes"] >= 1_400_000_000 and last["tmp_free_bytes"] >= 400_000_000 and last["shm_free_bytes"] >= 750_000_000
        assert shutil.disk_usage(ROOT).free >= 400_000_000
        assert time.monotonic() - started <= 120, "final fallback verification exceeded whole budget"
        status = "PASS"
        return binary
    finally:
        if child is not None and not drain_attempted:
            drain_attempted = True
            drained = guard["drain"](child)
            rc = child.poll()
        elapsed = time.monotonic() - started
        save("official-node-fallback-supervisor.json", {"status":status,"hard_timeout_seconds":120,
            "timed_out":timed_out,"stop_reason":stop_reason,"children_drained":drained,"returncode":rc,"elapsed_seconds":round(elapsed,3),
            "minimum_observed":supervisor_minimum,"owned_group":child.pid if child is not None else None,"candidate_execution":False,"retried":False})


def fallback_node_body():
    require_source()
    cgroup_guard_compatible()
    authority = json.loads((RECEIPTS / "official-node-fallback-admission.resource.json").read_text())
    assert authority["status"] == "ADMITTED" and authority["exit"] == 0 and len(authority["preflight"]) == 3
    assert not authority["compiler_started"] and all(x["effectiveRam"] >= 2_000_000_000 and x["tmp"] >= 400_000_000 and x["shm"] >= 750_000_000 for x in authority["preflight"])
    proof = ROOT / "official-node-proof"
    for name, (_, length, expected) in NODE_SIGNED_FILES.items():
        assert (proof / name).stat().st_size == length and digest(proof / name) == expected
    signed = (RECEIPTS / "node-signature-status.log").read_text()
    valid = [line.split() for line in signed.splitlines() if line.startswith("[GNUPG:] VALIDSIG ")]
    assert len(valid) == 1 and valid[0][2] == NODE_SIGNER
    sample = runpy.run_path(str(T / "guarded-pkg-order.py"))["available"]
    limits = {"start_mem":2_000_000_000, "run_mem":1_400_000_000, "tmp_floor":400_000_000, "shm_floor":750_000_000}
    initial = sample()
    minima = initial.copy()
    started = time.monotonic()
    archive = ROOT / "official-node-proof/node-v24.24.0-linux-x64.tar.gz"
    binary_dir = ROOT / "official-node-bin"
    binary = binary_dir / "node"
    transfer_bytes = 0
    expanded_bytes = 0
    members = 0
    status = "FAILED_OR_DEFERRED"

    def floor(s, threshold):
        assert s["effective_memory_bytes"] >= threshold and s["tmp_free_bytes"] >= limits["tmp_floor"] and s["shm_free_bytes"] >= limits["shm_floor"], "official Node fallback resource floor"
        assert shutil.disk_usage(ROOT).free >= limits["tmp_floor"], "official Node fallback staging disk floor"

    def progress():
        assert time.monotonic() - started <= 120, "official Node fallback whole transfer/extraction budget"
        now = sample()
        for k in minima:
            minima[k] = min(minima[k], now[k])
        floor(now, limits["run_mem"])

    try:
        floor(initial, limits["start_mem"])
        assert shutil.disk_usage(ROOT).free >= limits["tmp_floor"] + NODE_ARCHIVE_BYTES + NODE_SIZE + 2 * 1024 * 1024
        assert initial["effective_memory_bytes"] >= limits["run_mem"] + NODE_SIZE + 2 * 1024 * 1024
        request = urllib.request.Request(NODE_ARCHIVE_URL, headers={"User-Agent":"Modpkg-official-node-fallback", "Accept-Encoding":"identity"})
        h = hashlib.sha256()
        with urllib.request.urlopen(request, timeout=15) as response:
            u, want = urllib.parse.urlparse(response.geturl()), urllib.parse.urlparse(NODE_ARCHIVE_URL)
            assert (u.scheme,u.hostname,u.path,u.query) == (want.scheme,want.hostname,want.path,want.query)
            assert response.headers.get("Content-Encoding","identity") == "identity"
            assert int(response.headers["Content-Length"]) == NODE_ARCHIVE_BYTES <= 64 * 1024 * 1024
            with os.fdopen(os.open(archive, os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW, 0o600), "wb") as out:
                while part := response.read(1024 * 1024):
                    transfer_bytes += len(part)
                    assert transfer_bytes <= NODE_ARCHIVE_BYTES
                    h.update(part)
                    out.write(part)
                    progress()
        assert transfer_bytes == NODE_ARCHIVE_BYTES == archive.stat().st_size and h.hexdigest() == NODE_ARCHIVE_SHA and digest(archive) == NODE_ARCHIVE_SHA
        progress()
        binary_dir.mkdir(mode=0o700)
        found = 0
        h_node = hashlib.sha256()
        node_bytes = 0
        # No extract/extractall: stream the exact signed archive and write only
        # the single measured regular bin/node member to an owned path.
        with archive.open("rb") as raw, gzip.GzipFile(fileobj=raw, mode="rb") as gz:
            class BoundedGzipReader:
                def __init__(self):
                    self.last_check = 0

                def read(self, n=-1):
                    nonlocal expanded_bytes
                    assert 0 <= n <= 8 * 1024 * 1024
                    part = gz.read(n)
                    expanded_bytes += len(part)
                    assert expanded_bytes <= 384 * 1024 * 1024
                    if expanded_bytes - self.last_check >= 1024 * 1024:
                        progress()
                        self.last_check = expanded_bytes
                    return part
            stream = BoundedGzipReader()
            with tarfile.open(fileobj=stream, mode="r|", bufsize=10240) as t:
                for member in t:
                    members += 1
                    assert members < 100000
                    if member.name != NODE_ARCHIVE_MEMBER:
                        continue
                    found += 1
                    assert found == 1 and member.isreg() and member.size == NODE_SIZE
                    source = t.extractfile(member)
                    assert source is not None
                    with source, os.fdopen(os.open(binary, os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW, 0o600), "wb") as out:
                        while part := source.read(1024 * 1024):
                            node_bytes += len(part)
                            assert node_bytes <= NODE_SIZE
                            h_node.update(part)
                            out.write(part)
                            progress()
            # Complete gzip CRC and decompressed length checks without
            # materializing any other archive member.
            while stream.read(1024 * 1024):
                pass
        assert found == 1 and members == 5889 and expanded_bytes == 207206400
        assert node_bytes == NODE_SIZE == binary.stat().st_size and h_node.hexdigest() == NODE_SHA and digest(binary) == NODE_SHA
        static = subprocess.check_output(["readelf","-h","-l",str(binary)], text=True, env={"PATH":"/usr/bin:/bin","LC_ALL":"C"}, timeout=25)
        assert "ELF64" in static and "Advanced Micro Devices X86-64" in static and os.uname().machine == "x86_64"
        assert "Requesting program interpreter: /lib64/ld-linux-x86-64.so.2" in static and pathlib.Path("/lib64/ld-linux-x86-64.so.2").is_file()
        (RECEIPTS / "official-node-fallback-readelf.txt").write_text(static)
        progress()
        binary.chmod(0o500)
        st = binary.lstat()
        assert stat.S_ISREG(st.st_mode) and stat.S_IMODE(st.st_mode) == 0o500 and st.st_nlink == 1 and st.st_uid == os.getuid() and digest(binary) == NODE_SHA
        progress()
        assert time.monotonic()-started <= 120
        status = "VERIFIED_OFFICIAL_NODE_FALLBACK"
        return binary
    finally:
        save("official-node-fallback-resource.json", {"status":status,"initial":initial,"minimum_observed":minima,
            "limits":limits,"archive_transfer_bytes":transfer_bytes,"expanded_bytes":expanded_bytes,"member_count":members,
            "elapsed_seconds":round(time.monotonic()-started,3),"archive_sha256_expected":NODE_ARCHIVE_SHA,
            "node_sha256_expected":NODE_SHA,"candidate_execution":False,"only_node_member_extracted":status=="VERIFIED_OFFICIAL_NODE_FALLBACK"})


def official_node():
    require_source()
    cached = pathlib.Path(shutil.which("node") or "").resolve(strict=True)
    cached_actual = {"sha256": digest(cached), "size_bytes": cached.stat().st_size}
    print("OFFICIAL_NODE_OBSERVED " + json.dumps(cached_actual, sort_keys=True), flush=True)
    save("official-node-observed.json", {"cached":cached_actual, "expected":{"sha256":NODE_SHA,"size_bytes":NODE_SIZE},
        "candidate_execution":False})
    fallback = cached_actual != {"sha256":NODE_SHA, "size_bytes":NODE_SIZE}
    bundled_npm = pathlib.Path(shutil.which("npm") or "").resolve(strict=True)
    expected_npm = cached.parent.parent / "lib/node_modules/npm/bin/npm-cli.js"
    assert bundled_npm == expected_npm.resolve(strict=True)
    bundled = json.loads((bundled_npm.parent.parent / "package.json").read_text())
    assert (bundled["name"], bundled["version"]) == ("npm", "11.21.3")
    # Verify the exact small signed official release checksum metadata. The
    # complete archive and sole member bytes were independently stream-hashed
    # before this proposal; hosted equality to that exact member is mandatory.
    # No second large archive retrieval, no token or unpinned metadata.
    proof = ROOT / "official-node-proof"
    proof.mkdir(mode=0o700)
    for name, (url, length, expected) in NODE_SIGNED_FILES.items():
        request = urllib.request.Request(url, headers={"User-Agent": "Modpkg-official-release-proof", "Accept-Encoding": "identity"})
        with urllib.request.urlopen(request, timeout=15) as response:
            u, want = urllib.parse.urlparse(response.geturl()), urllib.parse.urlparse(url)
            assert (u.scheme, u.hostname, u.path, u.query) == (want.scheme, want.hostname, want.path, want.query)
            assert response.headers.get("Content-Encoding", "identity") == "identity"
            data = response.read(length + 1)
        assert len(data) == length and hashlib.sha256(data).hexdigest() == expected, name
        (proof / name).write_bytes(data)
    lines = (proof / "SHASUMS256.txt").read_text().splitlines()
    assert [line for line in lines if line.endswith("  node-v24.24.0-linux-x64.tar.gz")] == [
        NODE_ARCHIVE_SHA + "  node-v24.24.0-linux-x64.tar.gz"]
    gnupg = proof / "gnupg"
    gnupg.mkdir(mode=0o700)
    result = subprocess.run(["gpg", "--batch", "--no-auto-key-retrieve", "--no-default-keyring",
        "--keyring", str(proof / "nodejs-release-keyring.kbx"), "--status-fd=1", "--verify",
        str(proof / "SHASUMS256.txt.sig"), str(proof / "SHASUMS256.txt")],
        env={"PATH":"/usr/bin:/bin", "LC_ALL":"C", "GNUPGHOME":str(gnupg)}, stdin=subprocess.DEVNULL,
        capture_output=True, text=True, timeout=30, check=False)
    status = result.stdout
    (RECEIPTS / "node-signature-status.log").write_text(status)
    (RECEIPTS / "node-signature-stderr.log").write_text(result.stderr)
    valid = [line.split() for line in status.splitlines() if line.startswith("[GNUPG:] VALIDSIG ")]
    assert result.returncode == 0 and len(valid) == 1 and valid[0][2] == NODE_SIGNER and valid[0][3] == "2026-12-09"
    assert any(line.startswith("[GNUPG:] GOODSIG ") for line in status.splitlines())
    for name, (_, length, expected) in NODE_SIGNED_FILES.items():
        assert (proof / name).stat().st_size == length and digest(proof / name) == expected
    assert not re.search(r"(?m)^\[GNUPG:\] (?:BADSIG|ERRSIG|NO_PUBKEY|EXPKEYSIG|REVKEYSIG|KEYEXPIRED|SIGEXPIRED)\b", status)
    node = fallback_node() if fallback else cached
    actual = {"sha256":digest(node),"size_bytes":node.stat().st_size}
    assert actual == {"sha256":NODE_SHA,"size_bytes":NODE_SIZE}
    assert subprocess.check_output([str(node), "--version"], text=True).strip() == "v24.24.0"
    if fallback:
        with pathlib.Path(os.environ["GITHUB_PATH"]).open("a") as path_file:
            path_file.write(str(node.parent) + "\n")
    save("official-node-identity.json", {"status":"VERIFIED_OFFICIAL_NODE_MEMBER_DISTINCT_FROM_PREVIOUS_LOCAL",
        "cached_observed":cached_actual,"selected_node_path":str(node),"fallback_used":fallback,
        "bootstrap_npm_cli":str(bundled_npm),"bootstrap_npm_cli_sha256":digest(bundled_npm),"bundled_npm_version":"11.21.3",
        "node_version":"24.24.0", "actual":actual, "previous_local":{"sha256":PREVIOUS_LOCAL_NODE_SHA,"size_bytes":PREVIOUS_LOCAL_NODE_SIZE},
        "archive_sha256":NODE_ARCHIVE_SHA, "archive_bytes":NODE_ARCHIVE_BYTES, "archive_member":NODE_ARCHIVE_MEMBER,
        "prior_actual_stream_proof_sha256":NODE_STREAM_PROOF_SHA, "prior_actual_signature_proof_sha256":NODE_SIGNATURE_PROOF_SHA,
        "signer_fingerprint":NODE_SIGNER, "signed_date":"2026-12-09", "keyring_git_commit":NODE_KEYRING_COMMIT,
        "signed_files":{name:{"bytes":length,"sha256":expected} for name,(_,length,expected) in NODE_SIGNED_FILES.items()},
        "signature_exit":result.returncode, "signature_status_sha256":digest(RECEIPTS / "node-signature-status.log"),
        "historical_stock_raw_equality_required":True, "local_host_equivalence":False, "candidate_execution":False})


def require_official_node():
    m = json.loads((RECEIPTS / "official-node-identity.json").read_text())
    assert m["status"] == "VERIFIED_OFFICIAL_NODE_MEMBER_DISTINCT_FROM_PREVIOUS_LOCAL"
    assert m["actual"] == {"sha256":NODE_SHA,"size_bytes":NODE_SIZE}
    assert m["archive_sha256"] == NODE_ARCHIVE_SHA and m["archive_bytes"] == NODE_ARCHIVE_BYTES
    assert m["signer_fingerprint"] == NODE_SIGNER and m["signature_exit"] == 0
    assert m["historical_stock_raw_equality_required"] is True
    assert digest(RECEIPTS / "node-signature-status.log") == m["signature_status_sha256"]
    n = pathlib.Path(shutil.which("node") or "").resolve(strict=True)
    assert str(n) == m["selected_node_path"] and digest(n) == NODE_SHA and n.stat().st_size == NODE_SIZE
    if m["fallback_used"]:
        f = json.loads((RECEIPTS / "official-node-fallback-resource.json").read_text())
        assert f["status"] == "VERIFIED_OFFICIAL_NODE_FALLBACK" and f["only_node_member_extracted"]
        supervisor = json.loads((RECEIPTS / "official-node-fallback-supervisor.json").read_text())
        assert supervisor["status"] == "PASS" and supervisor["returncode"] == 0 and supervisor["children_drained"] and not supervisor["timed_out"] and not supervisor["retried"] and supervisor["elapsed_seconds"] <= 120
        archive = ROOT / "official-node-proof/node-v24.24.0-linux-x64.tar.gz"
        assert archive.stat().st_size == NODE_ARCHIVE_BYTES and digest(archive) == NODE_ARCHIVE_SHA
        assert stat.S_IMODE(n.lstat().st_mode) == 0o500 and n.lstat().st_nlink == 1
    return m


def bootstrap_npm():
    require_source()
    m = require_official_node()
    node = pathlib.Path(m["selected_node_path"])
    npm_cli = pathlib.Path(m["bootstrap_npm_cli"])
    assert digest(npm_cli) == m["bootstrap_npm_cli_sha256"]
    # The setup-node bundled npm JS is invoked explicitly by the verified
    # selected official Node, never by a mismatching toolcache executable.
    subprocess.run([str(node), str(npm_cli), "install", "--prefix", str(NPM.parent.parent),
        "--cache", str(ROOT/"oracle-cache"), "--userconfig="+str(ROOT/"oracle-home/absent-user.npmrc"),
        "--globalconfig="+str(ROOT/"oracle-home/absent-global.npmrc"), "--registry=https://registry.npmjs.org/",
        "--ignore-scripts", "--no-audit", "--no-fund", "npm@12.2.3"],
        env={"HOME":str(ROOT/"oracle-home"),"PATH":str(node.parent)+":/usr/bin:/bin"},
        stdin=subprocess.DEVNULL, timeout=180, check=True)


def oracle():
    require_source()
    official = require_official_node()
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
        "official_node_identity_receipt_sha256": digest(RECEIPTS / "official-node-identity.json"),
        "fixture_tmp_root": "/tmp/modpkg-cont-20261231/fixtures", "seven_tmp_root": "/dev/shm",

    })


def artifact():
    require_source()
    require_official_node()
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
    require_official_node()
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


# Strict output boundary for authorized public job logs. The exact source
# produces only these synthetic fixture, guard, source and provenance files.
# On failures some files legitimately do not exist; never infer a pass.
RECEIPT_SUCCESS_FILES = (
    "artifact-admission.resource.json",
    "artifact-intake-start.json",
    "artifact-verification.json",
    "cache-url.log",
    "cache-url.resource.json",
    "final-integrity.json",
    "hosted-binary.sha256",
    "node-signature-status.log",
    "node-signature-stderr.log",
    "official-node-identity.json",
    "official-node-observed.json",
    "oracle-host.json",
    "readelf.txt",
    "seven-admission.resource.json",
    "seven-status.txt",
    "seven-stderr.log",
    "seven-stdout.log",
    "seven-summary.json",
    "seven-supervision.json",
    "source-binding.json",
    "standalone-seven-path.txt",
    "standalone-seven.log",
    "workspace-default.log",
    "workspace-default.resource.json",
    "workspace-joint.log",
    "workspace-joint.resource.json",
    "workspace-peer.log",
    "workspace-peer.resource.json",
)
RECEIPT_OPTIONAL_FAILURE_FILES = ("artifact-intake-guard-stop.json", "official-node-fallback-admission.resource.json", "official-node-fallback-resource.json", "official-node-fallback-readelf.txt", "official-node-fallback-supervisor.json")
RECEIPT_MAX_FILE = 2 * 1024 * 1024
RECEIPT_MAX_TOTAL = 5 * 1024 * 1024
RECEIPT_CHUNK = 4096


def emit_receipts():
    assert os.environ["GITHUB_REPOSITORY"] == "mkusaka/modpkg"
    assert os.environ["GITHUB_REF"] == BRANCH and os.environ["GITHUB_EVENT_NAME"] == "push"
    assert RECEIPTS.is_dir() and RECEIPTS.resolve(strict=True) == RECEIPTS
    expected = set(RECEIPT_SUCCESS_FILES)
    allowed = expected | set(RECEIPT_OPTIONAL_FAILURE_FILES)
    paths = sorted(RECEIPTS.iterdir(), key=lambda p: p.name)
    assert all(p.name in allowed for p in paths), "unexpected receipt filename, refusing log emission"
    assert len(paths) <= len(allowed)
    total = 0
    manifest_files = []
    # Validate complete fixed set, file metadata and total size before any
    # file content is output. No recursive walk or broad environment access.
    for p in paths:
        st = p.lstat()
        assert stat.S_ISREG(st.st_mode) and st.st_nlink == 1 and st.st_uid == os.getuid() and p.resolve(strict=True) == p
        assert 0 <= st.st_size <= RECEIPT_MAX_FILE
        total += st.st_size
        assert total <= RECEIPT_MAX_TOTAL
        # These reviewed synthetic-only receipts contain no credential
        # inputs. A supplementary obvious credential-marker refusal is
        # fail-closed, not used as the sole authorization to emit data.
        b = p.read_bytes()
        assert len(b) == st.st_size
        assert not re.search(rb"(?i)(?:github_pat_[a-z0-9_]{12,}|gh[pousr]_[a-z0-9]{16,}|-----BEGIN [A-Z ]*PRIVATE KEY-----|authorization:[ \t]*bearer[ \t]+[a-z0-9_\-]{12,})", b)
        manifest_files.append({"name": p.name, "bytes": len(b), "sha256": hashlib.sha256(b).hexdigest(),
                               "chunks": (len(b) + RECEIPT_CHUNK - 1) // RECEIPT_CHUNK})
    observed = {f["name"] for f in manifest_files}
    manifest = {"schema":"modpkg-synthetic-receipts-v2", "verification_commit":os.environ["GITHUB_SHA"],
        "source_commit":BASE, "branch":BRANCH, "run_id":os.environ["GITHUB_RUN_ID"], "attempt":os.environ["GITHUB_RUN_ATTEMPT"],
        "files":manifest_files, "missing_expected_success":sorted(expected-observed), "total_raw_bytes":total,
        "max_file_bytes":RECEIPT_MAX_FILE, "max_total_bytes":RECEIPT_MAX_TOTAL, "chunk_raw_bytes":RECEIPT_CHUNK}
    encoded = json.dumps(manifest, sort_keys=True, separators=(",", ":"))
    print("MODPKG_SYNTHETIC_RECEIPTS_V2_BEGIN " + encoded, flush=True)
    for f in manifest_files:
        p = RECEIPTS / f["name"]
        b = p.read_bytes()
        assert len(b) == f["bytes"] and hashlib.sha256(b).hexdigest() == f["sha256"]
        for i in range(f["chunks"]):
            part = b[i*RECEIPT_CHUNK:(i+1)*RECEIPT_CHUNK]
            print("MODPKG_SYNTHETIC_RECEIPT_V2_CHUNK " + f["name"] + " " + str(i+1) + "/" +
                  str(f["chunks"]) + " " + base64.b64encode(part).decode("ascii"), flush=True)
    print("MODPKG_SYNTHETIC_RECEIPTS_V2_END " + hashlib.sha256(encoded.encode()).hexdigest(), flush=True)


if __name__ == "__main__":
    assert sys.argv[1:] in (["prepare"], ["official-node"], ["fallback-node-body"], ["bootstrap-npm"], ["oracle"], ["artifact"], ["final"], ["emit-receipts"])
    {"prepare": prepare, "official-node": official_node, "fallback-node-body": fallback_node_body, "bootstrap-npm": bootstrap_npm, "oracle": oracle, "artifact": artifact, "final": final, "emit-receipts": emit_receipts}[sys.argv[1]]()
