#!/usr/bin/env python3
"""One assigned exclusive small pkg metadata fixture, bounded by measured guard."""
import argparse
import hashlib
import json
import os
import pathlib
import signal
import subprocess
import sys
import time

FIXTURE_SHA = "483fbfb9a8988079fc1f81539bd41ccd7e8a2f8a2efe66b605977e585ae06cf4"
NODE_SHA = "33a44002e9325102d5c6b62ded489d780fa5de598991538bc3c83187718ce48f"


def digest(path):
    with path.open("rb") as fh:
        return hashlib.file_digest(fh, "sha256").hexdigest()


def available():
    mem = {}
    for line in pathlib.Path("/proc/meminfo").read_text().splitlines():
        key, rest = line.split(":", 1)
        mem[key] = int(rest.split()[0])*1024
    host = mem["MemAvailable"]
    eff = host
    # On this cloud VM the cgroup resource directory is often absent.
    # Use its explicit cap/current when visible; do not assume a larger cap.
    mx = pathlib.Path("/sys/fs/cgroup/memory.max")
    cur = pathlib.Path("/sys/fs/cgroup/memory.current")
    if mx.is_file() and cur.is_file():
        val = mx.read_text().strip()
        if val != "max":
            eff = min(eff, max(0, int(val)-int(cur.read_text().strip())))
    free = lambda p: os.statvfs(p).f_bavail * os.statvfs(p).f_frsize
    return {"effective_memory_bytes": eff, "host_available_bytes": host,
            "tmp_free_bytes": free("/tmp"), "shm_free_bytes": free("/dev/shm")}


def group_exists(pid):
    try:
        os.killpg(pid, 0)
        return True
    except ProcessLookupError:
        return False


def drain(process):
    if group_exists(process.pid):
        os.killpg(process.pid, signal.SIGTERM)
        deadline = time.monotonic()+3
        while group_exists(process.pid) and time.monotonic() < deadline:
            process.poll()
            time.sleep(0.1)
        if group_exists(process.pid):
            os.killpg(process.pid, signal.SIGKILL)
    try:
        process.wait(timeout=3)
    except subprocess.TimeoutExpired:
        return False
    deadline = time.monotonic()+5
    while group_exists(process.pid) and time.monotonic() < deadline:
        time.sleep(0.1)
    return not group_exists(process.pid)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", required=True, type=pathlib.Path)
    p.add_argument("--source-commit", required=True)
    p.add_argument("--native", required=True, type=pathlib.Path)
    p.add_argument("--native-sha256", required=True)
    p.add_argument("--node", required=True, type=pathlib.Path)
    p.add_argument("--npm-cli", required=True, type=pathlib.Path)
    p.add_argument("--start-mem", type=int, default=2_000_000_000)
    p.add_argument("--run-mem", type=int, default=1_400_000_000)
    p.add_argument("--tmp-floor", type=int, default=400_000_000)
    p.add_argument("--shm-floor", type=int, default=750_000_000)
    p.add_argument("--budget-seconds", type=int, default=120)
    a = p.parse_args()
    assert a.start_mem >= 2_000_000_000 and a.run_mem >= 1_400_000_000
    assert a.tmp_floor >= 400_000_000 and a.shm_floor >= 750_000_000
    assert 0 < a.budget_seconds <= 180
    o = a.out.resolve()
    assert o.parent == pathlib.Path("/dev/shm") and o.name.startswith("modpkg-pkg-order-")
    o.mkdir(mode=0o700, exist_ok=False)
    fixture = pathlib.Path(__file__).with_name("pkg-dependency-order.py").resolve(strict=True)
    assert digest(fixture) == FIXTURE_SHA, "fixture digest mismatch"
    assert digest(a.native.resolve(strict=True)) == a.native_sha256
    assert digest(a.node.resolve(strict=True)) == NODE_SHA
    limits = {"start_mem": a.start_mem, "run_mem": a.run_mem, "tmp_floor": a.tmp_floor,
              "shm_floor": a.shm_floor, "budget_seconds": a.budget_seconds}
    initial = available()
    receipt = {"scope": "one exclusive seven-row ordinary pkg dependency order fixture, no install/network/compile",
               "source_commit": a.source_commit, "native_sha256": a.native_sha256,
               "fixture_sha256": FIXTURE_SHA, "node_sha256": NODE_SHA, "limits": limits,
               "initial": initial, "minimum_observed": initial.copy(), "children_drained": True,
               "status": "DEFERRED", "stop_reason": None}
    def write():
        receipt["final"] = available()
        (o / "supervision.json").write_text(json.dumps(receipt, indent=2)+"\n")
    def admitted(sample, minimum):
        return (sample["effective_memory_bytes"] >= minimum and sample["tmp_free_bytes"] >= a.tmp_floor
                and sample["shm_free_bytes"] >= a.shm_floor)
    if not admitted(initial, a.start_mem):
        receipt["stop_reason"] = "admission floor"; write(); return 42
    argv = [sys.executable, str(fixture), "--out", str(o/"fixture"),
            "--native", str(a.native), "--native-sha256", a.native_sha256,
            "--node", str(a.node), "--node-sha256", NODE_SHA, "--npm-cli", str(a.npm_cli)]
    receipt["command"] = argv
    process = None
    start = time.monotonic()
    try:
        with (o/"stdout.log").open("wb") as stdout, (o/"stderr.log").open("wb") as stderr:
            process = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr,
                                       start_new_session=True)
            receipt["owned_group"] = process.pid
            receipt["children_drained"] = False
            while process.poll() is None:
                sample = available()
                for key,value in sample.items():
                    receipt["minimum_observed"][key] = min(receipt["minimum_observed"][key],value)
                if not admitted(sample,a.run_mem):
                    receipt["stop_reason"] = "running resource floor"; break
                if time.monotonic()-start >= a.budget_seconds:
                    receipt["stop_reason"] = "whole-row time budget"; break
                time.sleep(0.25)
        # All children must be gone even if the primary process completed.
    finally:
        if process is not None:
            receipt["children_drained"] = drain(process)
            receipt["returncode"] = process.poll()
        receipt["elapsed_seconds"] = time.monotonic()-start
        summary = o/"fixture/summary.json"
        if receipt["stop_reason"] is not None:
            receipt["status"] = "DEFERRED"
        elif not receipt["children_drained"]:
            receipt["status"] = "INCOMPLETE_CHILD"
        elif summary.is_file():
            obj = json.loads(summary.read_text())
            total, matched = obj.get("rows"), obj.get("matched")
            receipt["summary_sha256"]=digest(summary)
            receipt["rows"] = total; receipt["matched"] = matched
            if total == 7 and len(obj.get("results", [])) == 7 and receipt.get("returncode") == (0 if matched==7 else 1):
                receipt["status"]="PASS" if matched==7 else "COMPLETED_FAIL"
            else:
                receipt["status"]="INCOMPLETE"
        else:
            receipt["status"]="INCOMPLETE"
        write()
    print(json.dumps(receipt))
    return 0 if receipt["status"]=="PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
