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


def cache_listing(binary, oracle, root, env, expected, tracer):
    modules = root / "node_modules"
    cache = modules / ".package-lock.json"
    public = root / "package-lock.json"
    entries = {f"node_modules/{name}": dict(version="1.0.0", resolved=f"https://example.invalid/{name}.tgz")
               for name in expected}
    leaf = None
    for name, (_, children) in expected.items():
        parent = f"node_modules/{name}"
        if children:
            entries[parent]["dependencies"] = dict.fromkeys(children, "1.0.0")
        for child in children:
            path = f"{parent}/node_modules/{child}"
            entries[path] = dict(version="1.0.0", resolved=f"https://example.invalid/{child}.tgz")
            leaf = root / path
    manifest = json.loads((root / "package.json").read_bytes())
    source = json.dumps(dict(lockfileVersion=3, packages={"": manifest, **entries})).encode()
    public.write_bytes(source)
    entries["node_modules/package-000"]["resolved"] = "https://example.invalid/hidden.tgz"
    hidden = json.dumps(dict(lockfileVersion=3, packages=entries)).encode()
    cache.write_bytes(hidden)
    stamps = {"valid": int(time.time()) + 60, "stale": 1_600_000_000}
    if leaf:
        # Leave node_modules and the hidden file fresh. Only the final
        # nested package changes, invalidating the entire hidden lock.
        stamps["stale-leaf"] = stamps["valid"]
    # Switch one location without changing the record count, file size
    # or timestamp. A cache keyed by those properties would miss the edit.
    last = next(reversed(entries))
    absent = last[:-1] + "x"
    if absent in entries or (root / absent).exists():
        raise RuntimeError("Expected an absent package for the hidden lock control")
    shifted = hidden.replace(json.dumps(last).encode(), json.dumps(absent).encode())
    if len(shifted) != len(hidden) or shifted == hidden:
        raise RuntimeError("Invalid same-size hidden lock control")
    stamps["changed-location"] = stamps["valid"]
    # PERF-015: modify just the source URL without moving any package or
    # changing the lock size or mtime. Exercise both paths in loadActual:
    # a fresh hidden lock and a public fallback after a stale hidden lock.
    changed_hidden = hidden.replace(b"/hidden.tgz", b"/edited.tgz")
    changed_public = source.replace(b"/package-000.tgz", b"/package-new.tgz")
    for before, after in ((hidden, changed_hidden), (source, changed_public)):
        if before == after or len(before) != len(after):
            raise RuntimeError("Invalid same-size resolved URL control")
    public_stamp = public.stat().st_mtime_ns
    stamps["changed-hidden-url"] = stamps["valid"]
    stamps["changed-public-url"] = stamps["stale"]
    samples = {state: [] for state in stamps}

    def listing(command, state):
        content = shifted if state == "changed-location" else hidden
        if state == "changed-hidden-url":
            content = changed_hidden
        published = changed_public if state == "changed-public-url" else source
        if public.read_bytes() != published:
            public.write_bytes(published)
            os.utime(public, ns=(public_stamp, public_stamp))
        if cache.read_bytes() != content:
            cache.write_bytes(content)
        os.utime(cache, (stamps[state], stamps[state]))
        if leaf:
            stamp = stamps["valid"] + 60 if state == "stale-leaf" else stamps["valid"] - 30
            os.utime(leaf, (stamp, stamp))
        start = time.perf_counter_ns()
        result = subprocess.check_output([*command, "ls", "--all", "--json"], cwd=root, env=env, timeout=60)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        tree = json.loads(result)
        url = tree["dependencies"]["package-000"].get("resolved")
        wanted = {"valid": "hidden", "changed-hidden-url": "edited",
                  "changed-public-url": "package-new"}.get(state, "package-000")
        if dependencies(tree) != expected or url != f"https://example.invalid/{wanted}.tgz":
            raise RuntimeError(f"{state}: unexpected dependencies or source {url}")
        if cache.read_bytes() != content or public.read_bytes() != published:
            raise RuntimeError("Listing changed lock contents")
        return elapsed

    for state in stamps:
        listing(["node", oracle], state)
        listing([binary], state)
    for i in range(8):
        for state in reversed(stamps) if i % 2 else stamps:
            samples[state].append(listing([binary], state))
    for state, times in samples.items():
        record = dict(layout=root.name, cache=state, packages=len(entries), samples_ms=times,
                      median_ms=statistics.median(times), traced=bool(tracer))
        if tracer:
            log = root.parent / "opens.log"
            listing([tracer, "-qq", "-f", "-e", "trace=open,openat,openat2", "-o", log, "--", binary], state)
            opens = sum(f'"{cache}"' in line and " = -1" not in line for line in log.read_text().splitlines())
            if opens != int(stamps[state] != stamps["stale"]):
                raise RuntimeError(f"{state}: unexpected hidden lock open count {opens}")
            record["hidden_opens"] = opens
        print(json.dumps(record))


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
            cache_listing(binary, oracle, root, env, expected, tracer)


if __name__ == "__main__":
    run(*(Path(arg).resolve() for arg in sys.argv[1:]))
