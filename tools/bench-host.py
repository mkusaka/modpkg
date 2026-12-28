"""Record the Linux process environment shared by a benchmark job."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess


def optional(path):
    try:
        return Path(path).read_text().strip()
    except FileNotFoundError:
        return None


def version(tool):
    return subprocess.check_output([tool, "--version"], text=True).strip()


def describe(binary, profile):
    cpu = next((line.partition(":")[2].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                if line.startswith("model name")), None)
    with binary.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return dict(binary=binary.name, sha256=digest, profile=profile, commit=os.getenv("GITHUB_SHA"),
                kernel=platform.release(), arch=platform.machine(), cpu_model=cpu,
                logical_cpus=sorted(os.sched_getaffinity(0)),
                cgroup_cpu_max=optional("/sys/fs/cgroup/cpu.max"),
                cgroup_memory_max=optional("/sys/fs/cgroup/memory.max"),
                rust=version("rustc"), cargo=version("cargo"), node=version("node"),
                python=platform.python_version())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("profile")
    args = parser.parse_args()
    print(json.dumps(describe(args.binary, args.profile), sort_keys=True))
