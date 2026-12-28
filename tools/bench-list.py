"""Count Linux pathname operations when listing complete, local dependency trees."""
import json
import os
from pathlib import Path
import runpy
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

syscalls = runpy.run_path(str(Path(__file__).with_name("bench-syscalls.py")))


def project(root, nested):
    def write(folder, name, dependencies):
        folder.mkdir(parents=True, exist_ok=True)
        data = dict(name=name, version="1.0.0", dependencies=dict.fromkeys(dependencies, "1.0.0"))
        (folder / "package.json").write_text(json.dumps(data))

    expected = {}
    for i in range(128):
        name = f"package-{i:03d}"
        folder = root / "node_modules" / name
        children = {}
        if nested and i % 4 == 0:
            child = f"leaf-{i:03d}"
            write(folder / "node_modules" / child, child, {})
            children[child] = ("1.0.0", {})
        write(folder, name, children)
        expected[name] = ("1.0.0", children)
    write(root, "local-inventory", expected)
    return expected


def dependencies(node):
    if node.get("problems"):
        raise RuntimeError(node["problems"])
    return {name: (child["version"], dependencies(child))
            for name, child in node.get("dependencies", {}).items()}


def run(binary, oracle):
    tracer = shutil.which("strace")
    flags = ["-qq", "-f", "-c", "-e", "trace=%file"]
    if tracer and subprocess.run([tracer, *flags, "-o", os.devnull, "--", "true"]).returncode:
        tracer = None
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        env = dict(PATH=os.environ["PATH"], HOME=tmp, LC_ALL="C",
                   npm_config_offline="true", npm_config_update_notifier="false",
                   npm_config_userconfig=str(work / "empty.npmrc"),
                   npm_config_globalconfig=str(work / "empty-global.npmrc"))
        for nested in (False, True):
            root = work / ("nested" if nested else "flat")
            expected = project(root, nested)

            def listing(command):
                start = time.perf_counter_ns()
                output = subprocess.check_output([*command, "ls", "--all", "--json"],
                                                 cwd=root, env=env, timeout=60)
                elapsed = (time.perf_counter_ns() - start) / 1e6
                if dependencies(json.loads(output)) != expected:
                    raise RuntimeError(f"{root.name}: unexpected listed dependency tree")
                return elapsed

            listing(["node", oracle])
            listing([binary])
            elapsed = [listing([binary]) for _ in range(7)]
            record = dict(layout=root.name, packages=len(expected) + sum(len(v[1]) for v in expected.values()),
                          median_ms=statistics.median(elapsed), samples_ms=elapsed, traced=bool(tracer))
            if tracer:
                summary = work / "syscalls.log"
                listing([tracer, *flags, "-o", summary, "--", binary])
                counts = syscalls["parse_summary"](summary.read_text())
                record.update(path_calls=counts["calls"], errors=counts["errors"],
                              metadata=syscalls["metadata_count"](counts, "calls"),
                              openat2=counts["syscalls"].get("openat2", {}).get("calls", 0),
                              openat2_errors=counts["syscalls"].get("openat2", {}).get("errors", 0),
                              readlinks=sum(counts["syscalls"].get(call, {}).get("calls", 0)
                                            for call in ("readlink", "readlinkat")))
            print(json.dumps(record))


if __name__ == "__main__":
    run(*(Path(arg).resolve() for arg in sys.argv[1:]))
