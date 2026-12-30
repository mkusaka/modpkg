"""Measure retained package files during offline development dependency edits."""
import argparse
import base64
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import statistics
import subprocess
import sys
import tarfile
import tempfile
import threading

TOOLS = Path(__file__).resolve().parent
snapshot = runpy.run_path(str(TOOLS / "tree-parity.py"))["snapshot"]


class Registry(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        data = self.server.payloads.get(self.path)
        if data is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream" if self.path.endswith(".tgz")
                         else "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Listener(ThreadingHTTPServer):
    connections = 0
    request_queue_size = 64

    def get_request(self):
        stream = super().get_request()
        self.connections += 1
        return stream


@contextmanager
def registry(names, size, asset="asset.bin", *, commands=False, empty_maps=False,
             shared_edges=None, nested_leaf=None):
    with Listener(("127.0.0.1", 0), Registry) as server:
        origin = f"http://127.0.0.1:{server.server_port}/"
        server.payloads = {}
        sources = [(name, "1.0.0", name) for name in names]
        if nested_leaf:
            sources.append((nested_leaf, "2.0.0", nested_leaf + "-v2"))
        for name, version, archive in sources:
            manifest = {"name": name, "version": version}
            if shared_edges and name in shared_edges:
                manifest["dependencies"] = shared_edges[name]
            if empty_maps:
                manifest.update(dependencies={}, optionalDependencies={},
                                peerDependencies={}, peerDependenciesMeta={})
            if commands:
                manifest["scripts"] = {"test": 'node -e "process.exit(91)"', "lint": "eslint ."}
            buf = io.BytesIO()
            with tarfile.open(mode="w:gz", fileobj=buf) as tgz:
                for file, data in [("package.json", json.dumps(manifest).encode()),
                                   (asset, hashlib.shake_256(archive.encode()).digest(size))]:
                    member = tarfile.TarInfo("package/" + file)
                    member.size = len(data)
                    tgz.addfile(member, io.BytesIO(data))
            body = buf.getvalue()
            sri = "sha512-" + base64.b64encode(hashlib.sha512(body).digest()).decode()
            manifest["dist"] = {"tarball": origin + archive + ".tgz", "integrity": sri}
            server.payloads["/" + archive + ".tgz"] = body
            pack = json.loads(server.payloads.get("/" + name, b"{}"))
            pack.setdefault("versions", {})[version] = manifest
            pack["name"] = name
            pack["dist-tags"] = {"latest": version}
            server.payloads["/" + name] = json.dumps(pack).encode()
            if name.startswith("@"):
                for separator in ("%2f", "%2F"):
                    server.payloads["/" + name.replace("/", separator)] = server.payloads["/" + name]
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield server, origin
        finally:
            server.shutdown()
            thread.join()


def fingerprint(path):
    st = path.stat()
    return st.st_dev, st.st_ino, st.st_mtime_ns, st.st_size


def directory_ids(root, retained):
    # Keep directory identity separate from the file and lock counters.
    # A new directory can contain the very same files after a rename.
    return [fingerprint(root / "node_modules" / name)[:2] for name in retained]


def observed(root, retained, asset):
    paths = [root / "node_modules" / name / file for name in retained
             for file in (asset, "package.json")]
    paths.extend([root / "package-lock.json", root / "node_modules" / ".package-lock.json"])
    return [fingerprint(path) for path in paths]


def retained_state(root, retained, asset, *, locks=False):
    files = observed(root, retained, asset)
    return directory_ids(root, retained), files if locks else files[:-2]


def check_alias_manifest(root, targets, name, development, asset, cache, binary, env, server):
    """Exercise identity checks after SRI and installed bytes already agree."""
    target = targets[name]
    public = root / "package-lock.json"
    hidden = root / "node_modules" / ".package-lock.json"
    package = root / "node_modules" / name
    manifest = package / "package.json"
    originals = {path: path.read_bytes() for path in (public, hidden, manifest)}
    connections = server.connections
    command = [binary, "install", "--offline", "--ignore-scripts", "--cache", str(cache)]
    for actual, version in [(name, "1.0.0"), (target, "1.0.1"), (target, "1.0.0")]:
        body = json.dumps(dict(name=actual, version=version, description="alias identity")).encode()
        buffer = io.BytesIO()
        with tarfile.open(mode="w:gz", fileobj=buffer) as archive:
            for leaf, data in (("package.json", body), (asset, (package / asset).read_bytes())):
                entry = tarfile.TarInfo(f"package/{leaf}")
                entry.size = len(data)
                archive.addfile(entry, io.BytesIO(data))
        archive_bytes = buffer.getvalue()
        digest = hashlib.sha512(archive_bytes).digest()
        key = digest.hex()
        path = cache / "_cacache" / "content-v2" / "sha512" / key[:2] / key[2:4] / key[4:]
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as output:
            output.write(archive_bytes)
        manifest.write_bytes(body)
        for lock in (public, hidden):
            data = json.loads(originals[lock])
            entry = data["packages"][f"node_modules/{name}"]
            if entry.get("name") != target or entry.get("version") != "1.0.0":
                raise RuntimeError("Alias identity was missing from a generated lock")
            entry["integrity"] = "sha512-" + base64.b64encode(digest).decode()
            lock.write_text(json.dumps(data, indent=2) + "\n")
        before = snapshot(root)
        observed_before = retained_state(root, targets, asset, locks=True)
        retained = retained_state(root, [name], asset)
        result = subprocess.run([*command, "--omit=dev"], cwd=root, env=env, capture_output=True, timeout=60)
        if (actual, version) != (target, "1.0.0"):
            if result.returncode == 0 or b"EINVALIDPACKAGEDATA" not in result.stderr:
                raise RuntimeError(f"Unexpected result for {actual}@{version}: {result.stderr!r}")
            if before != snapshot(root) or observed_before != retained_state(root, targets, asset, locks=True):
                raise RuntimeError("Rejecting an alias identity replaced directories, files or locks")
        else:
            # The same fixture with the target identity must actually reuse
            # its files. A fallback that always rejects aliases would fail.
            result.check_returncode()
            if ((root / "node_modules" / development).exists()
                    or retained != retained_state(root, [name], asset)):
                raise RuntimeError("Valid alias control did not retain its verified files")
            subprocess.run([*command, "--include=dev"], cwd=root, env=env, check=True, timeout=60,
                           capture_output=True)
        if (server.connections != connections or list(root.glob(".modpkg-stage-*"))
                or list(root.glob(".modpkg-restore-*"))):
            raise RuntimeError("Alias check left staged data or accessed the network")
        path.unlink()
    for path, body in originals.items():
        path.write_bytes(body)


def run(args, *, nested=False, scoped=False, aliases=False, last_child=False, commands=False,
        empty_maps=False, shared=False, hoisted=False, leaves=1, cycle=False, chain=False,
        dev_parent=False, conflict=False, batch=False, mixed=False, combined=False):
    asset = "lib/data/asset.bin" if nested else "asset.bin"
    spec = "^1.0.0" if nested else "1.0.0"
    names = [f"stable-{i:04}" for i in range(min(args.count, 4) if nested else args.count)]
    shared_edges = {}
    if shared:
        # Direct production parents request every shared leaf.
        names = [f"stable-{i:04}" for i in range(max(2 + leaves, args.count))]
        shared_edges = {parent: dict.fromkeys(names[-leaves:], "^1.0.0") for parent in names[:-leaves]}
        if chain:
            # Both direct parents enter at one end. Reversed lexical order
            # makes an accidental dependency on inventory order observable.
            path = names[-leaves:][::-1]
            shared_edges = {parent: {path[0]: "^1.0.0"} for parent in names[:-leaves]}
            for parent, child in zip(path, path[1:]):
                shared_edges[parent] = {child: "^1.0.0"}
        elif cycle:
            # Only the first hoist has an incoming request from the project parents.
            for deps in shared_edges.values():
                del deps[names[-1]]
            shared_edges[names[-2]] = {names[-1]: "^1.0.0"}
            shared_edges[names[-1]] = {names[-2]: "^1.0.0"}
    if nested and not last_child:
        names[-1] = "@fixture/" + names[-1]
    development = ["only-development", "other-development"] if nested else ["only-development"]
    if last_child:
        development = ["only-development"]
    if batch:
        development.append("extra-development")
    if dev_parent:
        # The first development parent may require its own nested copy.
        shared_edges = {development[0]: {names[0]: "2.0.0" if conflict else "^1.0.0"}}
        if combined:
            shared_edges[development[0]][names[1]] = "^1.0.0"
        if mixed:
            shared_edges[development[1]] = {names[0]: "^1.0.0"}
    if scoped:
        development = ["@fixture/" + name for name in development]
    manifest = dict(name="incremental", version="1.0.0", dependencies=dict.fromkeys(names, spec),
                    devDependencies=dict.fromkeys(development, "~1.0.0" if nested else spec))
    if hoisted:
        for leaf in names[-leaves:]:
            del manifest["dependencies"][leaf]
    binary = str(args.binary.resolve())
    tools = {"npm": ["node", str(args.oracle.resolve())], "mod": [binary], "mod-serial": [binary]}
    targets = {name: name for name in [*names, *development]}
    variants = ("mod", "mod-serial")
    if aliases or shared:
        # Compare the same npm-generated graph with a forced native
        # restage. A single wrong mode makes the retained payload ineligible.
        tools["mod-restage"] = tools.pop("mod-serial")
        variants = ("mod", "mod-restage")
    if aliases:
        for index, name in enumerate(targets):
            targets[name] = f"source-{index:04}"
            section = "devDependencies" if name in development else "dependencies"
            manifest[section][name] = f"npm:{targets[name]}@^1.0.0"

    with tempfile.TemporaryDirectory() as tmp, registry(
            targets.values(), args.bytes, asset, commands=commands, empty_maps=empty_maps,
            shared_edges=shared_edges, nested_leaf=names[0] if conflict else None) as (server, url):
        work = Path(tmp)
        env = dict(PATH=os.environ["PATH"], HOME=tmp, TMPDIR=tmp, NO_PROXY="127.0.0.1",
                   npm_config_userconfig=str(work / "empty-user.npmrc"),
                   npm_config_globalconfig=str(work / "empty-global.npmrc"),
                   npm_config_registry=url, npm_config_update_notifier="false",
                   npm_config_audit="false", npm_config_fund="false", npm_config_fetch_retries="0")

        def invoke(label, command, *options, trace=False):
            root = work / label
            cli = [*tools[label], command, "--cache", str(work / (label + "-cache")),
                   "--ignore-scripts", *options]
            if label == "mod-serial":
                cli.append("--maxsockets=1")
            if trace:
                # Trace only the final untimed scoped edit. Include descriptor
                # metadata and closing calls omitted from the pathname probe.
                tracer = shutil.which("strace") if sys.platform == "linux" else None
                summary = work / f"{label}.trace"
                trace_env = dict(env, LC_ALL="C")
                if tracer:
                    prefix = [tracer, "-qq", "-f", "-c", "-e", "trace=%%stat,openat,close,renameat2",
                              "-o", str(summary), "--"]
                    if subprocess.run([*prefix, "true"], cwd=root, env=trace_env,
                                      timeout=10, capture_output=True).returncode == 0:
                        subprocess.check_output([*prefix, *cli], env=trace_env, cwd=root, timeout=190)
                        parse = runpy.run_path(str(TOOLS / "bench-syscalls.py"))["parse_summary"]
                        report = parse(summary.read_text())
                        moves = report["syscalls"].get("renameat2", {})
                        if moves.get("calls", 0) < 4 or moves.get("errors"):
                            raise RuntimeError(f"{label}: expected both edits and the lock exchange")
                        print("Scoped publication calls", label, json.dumps(report), file=sys.stderr)
                        return None
                print(f"{label}: scoped publication trace unavailable", file=sys.stderr)
            output = subprocess.check_output([sys.executable, TOOLS / "measure-command.py", *cli],
                                             env=env, cwd=root, timeout=190)
            return json.loads(output)

        # npm generates the canonical lock. Each variant seeds a separate cache.
        npm = work / "npm"
        native = work / "mod"
        npm.mkdir()
        (npm / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        invoke("npm", "install")
        if shared:
            locked = json.loads((npm / "package-lock.json").read_text())["packages"]
            if conflict:
                child = f"node_modules/{development[0]}/node_modules/{names[0]}"
                if (locked[f"node_modules/{names[0]}"]["version"] != "1.0.0"
                        or locked.get(child, {}).get("version") != "2.0.0"
                        or not locked[child].get("dev")):
                    raise RuntimeError("npm did not create the nested development conflict")
            if hoisted:
                for leaf in names[-leaves:]:
                    if leaf in locked[""]["dependencies"] or f"node_modules/{leaf}" not in locked:
                        raise RuntimeError(f"npm did not hoist {leaf}")
            for parent, deps in shared_edges.items():
                if locked[f"node_modules/{parent}"].get("dependencies") != deps:
                    raise RuntimeError(f"Missing shared production edge on {parent}")
        if aliases:
            locked = json.loads((npm / "package-lock.json").read_text())["packages"]
            for name, package in targets.items():
                if locked[f"node_modules/{name}"].get("name") != package:
                    raise RuntimeError(f"Missing alias identity for {name}")
        oracle = snapshot(npm)
        for label in variants:
            root = work / label
            root.mkdir()
            for name in ("package.json", "package-lock.json"):
                shutil.copyfile(npm / name, root / name)
            invoke(label, "ci")
            if snapshot(root) != oracle:
                raise RuntimeError(f"{label}: seeded trees or locks differ")
        connections = server.connections
        if aliases:
            check_alias_manifest(native, targets, names[0], development[0], asset,
                                 work / "mod-cache", binary, env, server)
            if snapshot(native) != oracle:
                raise RuntimeError("The alias identity fixture did not restore the npm seed")
        records = {}
        for trial in range(1 if nested else args.runs):
            # Rotate the first client. Each occupies each position once per three trials.
            labels = list(tools)
            offset = trial % len(labels)
            labels = labels[offset:] + labels[:offset]
            phases = [("omit-one", "--omit=dev"), ("restore-one", "--include=dev")]
            if not (aliases or shared):
                phases[:0] = [("unchanged", "--include=dev"), ("version", "--include=dev")]
            for phase, flag in phases:
                trees = {}
                for label in labels:
                    root = work / label
                    if phase == "version":
                        # Simulate npm version updating the manifest and public lock.
                        version = f"1.0.{trial + 1}"
                        manifest["version"] = version
                        (root / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
                        lock = root / "package-lock.json"
                        data = json.loads(lock.read_text())
                        data["version"] = data["packages"][""]["version"] = version
                        lock.write_text(json.dumps(data, indent=2) + "\n")
                    parent = root / "node_modules" / "@fixture"
                    scope_id = fingerprint(parent)[:2] if scoped else None
                    if label == "mod-restage":
                        (root / "node_modules" / names[0] / asset).chmod(0o600)
                    original_dirs = directory_ids(root, names)
                    before = observed(root, names, asset)
                    sample = invoke(label, "install", "--offline", flag)
                    after = observed(root, names, asset)
                    current_dirs = directory_ids(root, names)
                    replaced = sum(a != b for a, b in zip(original_dirs, current_dirs, strict=True))
                    if replaced != (len(names) if label == "mod-restage" else 0):
                        raise RuntimeError(f"{label} {phase}: {replaced} retained package directories replaced")
                    trees[label] = snapshot(root)
                    if conflict:
                        leaf = root / child
                        if phase == "omit-one":
                            if leaf.exists():
                                raise RuntimeError(f"{label}: nested child survived omission")
                        elif json.loads((leaf / "package.json").read_text())["version"] != "2.0.0":
                            raise RuntimeError(f"{label}: nested child was not restored")
                    present = [(root / "node_modules" / name / asset).is_file() for name in development]
                    if any(flagged != (phase != "omit-one") for flagged in present) or server.connections != connections:
                        raise RuntimeError(f"{label} {phase}: unexpected dependency or network activity")
                    changed = [a != b for a, b in zip(before, after)]
                    if phase == "version":
                        hidden = root / "node_modules" / ".package-lock.json"
                        if json.loads(hidden.read_text())["version"] != version or any(changed[:-2]):
                            raise RuntimeError(f"{label}: stale version or replaced dependency files")
                    if scoped:
                        sample["scope_replaced"] = int(fingerprint(parent)[:2] != scope_id)
                        if sample["scope_replaced"]:
                            raise RuntimeError(f"{label}: replaced the retained scope during {phase}")
                    if label == "mod-restage":
                        if any(a[:2] == b[:2] for a, b in zip(before[:-2], after[:-2])):
                            raise RuntimeError(f"{label}: restage retained files during {phase}")
                    elif phase in ("omit-one", "restore-one") and any(changed[:-2]):
                        raise RuntimeError(f"{label}: retained package files changed during {phase}")
                    sample.update(replaced_directories=replaced, changed_files=sum(changed[:-2]),
                                  changed_bytes=sum(info[-1] for info, new in zip(after[:-2], changed) if new),
                                  public_lock_replaced=int(changed[-2]), hidden_lock_replaced=int(changed[-1]))
                    records.setdefault((label, phase), []).append(sample)
                for label in variants:
                    if trees["npm"] != trees[label]:
                        diff = sorted(k for k in trees["npm"].keys() | trees[label].keys()
                                      if trees["npm"].get(k) != trees[label].get(k))
                        raise RuntimeError(f"{label} {phase}: output differs at {diff[:8]}")

        def report():
            for (label, phase), samples in records.items():
                median = {key: statistics.median(row[key] for row in samples) for key in samples[0]}
                if aliases:
                    phase = "alias-" + phase
                if batch:
                    prefix = "dev-parent-mixed-" if mixed else "dev-parent-batch-"
                    if combined:
                        prefix = "dev-parent-combined-"
                    phase = prefix + phase.replace("-one", "-two")
                elif conflict:
                    phase = "dev-parent-nested-" + phase
                elif shared:
                    phase = ("hoisted-" if hoisted else "shared-") + phase
                    if dev_parent:
                        phase = "dev-parent-" + phase
                    elif chain:
                        phase = f"{leaves}-chain-" + phase
                    elif cycle:
                        phase = "cycle-" + phase
                    elif leaves > 1:
                        phase = f"{leaves}-leaves-{phase}"
                print(json.dumps(dict(cli=label, phase=phase, runs=len(samples), retained_files=len(names) * 2,
                                      connections=server.connections - connections, median=median, samples=samples)))

        if conflict:
            report()
            return
        if commands or empty_maps:
            case = "Empty dependency maps" if empty_maps else "Non-install scripts"
            for (label, phase), samples in records.items():
                if phase in ("omit-one", "restore-one"):
                    print(case, label, phase, json.dumps(samples), file=sys.stderr)
            return
        if scoped:
            for (label, phase), samples in records.items():
                if phase in ("omit-one", "restore-one"):
                    print("Scoped edits", label, phase, json.dumps(samples), file=sys.stderr)
        if last_child:
            # npm retains even an empty scope after omitting its last child.
            # The checks above compare its inode, full trees and both locks
            # before and after restoration, including the single-worker path.
            print("Last-child omission and restoration retained the scope", file=sys.stderr)
            # A first install with --omit=dev has no scope at all. Remove
            # only the empty directory to reproduce that state offline.
            for label in tools:
                root = work / label
                invoke(label, "install", "--offline", "--omit=dev")
                (root / "node_modules" / "@fixture").rmdir()
                before = retained_state(root, names, asset)
                invoke(label, "install", "--offline", "--include=dev")
                after = retained_state(root, names, asset)
                if before != after or server.connections != connections:
                    raise RuntimeError(f"{label}: scope creation changed a retained directory or file, or used the network")
                if snapshot(root) != snapshot(npm):
                    raise RuntimeError(f"{label}: creating a new scope differs from npm")
            print("Scope creation matched npm with all production identities retained", file=sys.stderr)
            return
        # Keep these mutation checks out of the timed samples. A matching
        # package.json is not proof that its archive payload remains safe.
        target = native / "node_modules" / (names[-1] if shared else names[0]) / asset
        payload = target.read_bytes()
        external = work / "outside"
        external.write_bytes(payload)
        mutations = ["same-length", "executable", "hardlink", "symlink"]
        outside = work / "outside-dir"
        if nested:
            mutations += ["directory-mode", "directory-link"]
        for i, change in enumerate(mutations):
            if change == "same-length":
                target.write_bytes(bytes([payload[0] ^ 1]) + payload[1:])
            elif change == "executable":
                target.chmod(0o755)
            elif change == "directory-mode":
                target.parent.chmod(0o700)
            elif change == "directory-link":
                target.parent.rename(outside)
                target.parent.symlink_to(outside, target_is_directory=True)
            else:
                target.unlink()
                if change == "hardlink":
                    target.hardlink_to(external)
                else:
                    target.symlink_to(external)
            for label in tools:
                invoke(label, "install", "--offline", "--omit=dev" if i % 2 == 0 else "--include=dev")
            if (target.is_symlink() or target.stat().st_nlink != 1 or target.read_bytes() != payload
                    or external.read_bytes() != payload or external.stat().st_nlink != 1
                    or any(snapshot(work / label) != snapshot(npm) for label in variants)
                    or server.connections != connections):
                raise RuntimeError(f"A {change} mutation survived or affected the offline edit")
        def reject_corrupt_edit(label, package):
            archive = server.payloads[f"/{targets[package]}.tgz"]
            digest = hashlib.sha512(archive).hexdigest()
            root = work / label
            before = snapshot(root)
            retained = retained_state(root, names, asset, locks=True)
            cache = work / (label + "-cache")
            content = cache / "_cacache" / "content-v2" / "sha512" / digest[:2] / digest[2:4] / digest[4:]
            if content.read_bytes() != archive:
                raise RuntimeError("The seeded archive does not match the registry body")
            content.unlink()
            content.write_bytes(bytes([archive[0] ^ 1]) + archive[1:])
            command = [*tools[label], "install", "--offline", "--omit=dev", "--ignore-scripts",
                       "--cache", cache]
            if label == "mod-serial":
                command.append("--maxsockets=1")
            result = subprocess.run(command, env=env, cwd=root, capture_output=True, timeout=60)
            if result.returncode == 0 or b"EINTEGRITY" not in result.stderr:
                raise RuntimeError(f"{label}: corrupt required cache entry did not fail with EINTEGRITY")
            if (before != snapshot(root) or retained != retained_state(root, names, asset, locks=True)
                    or server.connections != connections or list(root.glob(".modpkg-stage-*"))
                    or list(root.glob(".modpkg-restore-*"))):
                raise RuntimeError(f"{label}: failed integrity check changed project or left staged data")
            content.write_bytes(archive)

        # Intact installed files cannot replace proof of integrity from the
        # archive. Corrupt one required cache body after the include phase.
        for label in variants:
            reject_corrupt_edit(label, names[0])
            invoke(label, "install", "--offline", "--omit=dev")
        invoke("npm", "install", "--offline", "--omit=dev")
        if any(snapshot(work / label) != snapshot(npm) for label in variants) or server.connections != connections:
            raise RuntimeError("Restoring the verified archive did not recover the offline install")
        # Replay a checkout whose incoming manifest and public lock promote
        # a previously omitted package. Only this direct addition needs files.
        promoted = development[0]
        manifest["dependencies"][promoted] = manifest["devDependencies"].pop(promoted)
        if not manifest["devDependencies"]:
            del manifest["devDependencies"]
        (npm / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        invoke("npm", "install", "--offline", "--omit=dev")
        oracle = snapshot(npm)
        lock = json.loads((npm / "node_modules" / ".package-lock.json").read_bytes())
        if lock["packages"][f"node_modules/{promoted}"].get("dev"):
            raise RuntimeError("npm did not promote the dependency")
        for label in variants:
            root = work / label
            if (root / "node_modules" / promoted).exists():
                raise RuntimeError("Promotion input already has the package installed")
            for file in ("package.json", "package-lock.json"):
                shutil.copyfile(npm / file, root / file)
            before = retained_state(root, names, asset)
            reject_corrupt_edit(label, promoted)
            invoke(label, "install", "--offline", "--omit=dev")
            after = retained_state(root, names, asset)
            if before != after or snapshot(root) != oracle or server.connections != connections:
                raise RuntimeError(f"{label}: production addition changed retained directories or files, or diverged from npm")
        if nested:
            if (outside / "asset.bin").read_bytes() != payload or target.parent.is_symlink():
                raise RuntimeError("The edit altered an external directory or retained its symlink")
            # Start from a checkout containing only the second development
            # package. The incoming public lock adds one production package
            # while --omit=dev retires the other. Both locks come from npm.
            files = ("package.json", "package-lock.json")
            incoming = {file: (npm / file).read_bytes() for file in files}
            previous = json.loads(incoming["package.json"])
            del previous["dependencies"][promoted]
            retired = development[1]
            (npm / "package.json").write_text(json.dumps(previous, indent=2) + "\n")
            invoke("npm", "install", "--offline", "--include=dev")
            seed = snapshot(npm)
            if ((npm / "node_modules" / promoted).exists()
                    or not (npm / "node_modules" / retired / asset).is_file()):
                raise RuntimeError("npm did not produce the mixed edit input")
            for label in variants:
                root = work / label
                for file in files:
                    shutil.copyfile(npm / file, root / file)
                invoke(label, "ci", "--offline", "--include=dev")
                if snapshot(root) != seed:
                    raise RuntimeError(f"{label}: mixed edit starting tree differs")
            for label in tools:
                for file, data in incoming.items():
                    (work / label / file).write_bytes(data)
            invoke("npm", "install", "--offline", "--omit=dev")
            mixed = snapshot(npm)
            if ((npm / "node_modules" / retired).exists()
                    or not (npm / "node_modules" / promoted / asset).is_file()):
                raise RuntimeError("npm did not perform both edits")
            for label in variants:
                root = work / label
                before = retained_state(root, names, asset)
                reject_corrupt_edit(label, promoted)
                scope = root / "node_modules" / "@fixture"
                identity = fingerprint(scope)[:2]
                invoke(label, "install", "--offline", "--omit=dev", trace=scoped)
                if fingerprint(scope)[:2] != identity:
                    raise RuntimeError(f"{label}: mixed edit replaced the retained scope")
                after = retained_state(root, names, asset)
                if (before != after or snapshot(root) != mixed
                        or server.connections != connections or list(root.glob(".modpkg-stage-*"))
                        or list(root.glob(".modpkg-restore-*"))):
                    raise RuntimeError(f"{label}: mixed edit diverged or replaced retained files")
            print(f"Mixed edits matched npm with {len(names) * 2} retained files per variant"
                  f" (scoped={scoped})", file=sys.stderr)
            return
        report()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("oracle", type=Path)
    parser.add_argument("--count", type=int, default=24)
    parser.add_argument("--bytes", type=int, default=65536)
    parser.add_argument("--runs", type=int, default=3)
    shape = parser.add_mutually_exclusive_group()
    shape.add_argument("--dev-parent", action="store_true",
                       help="Omit and restore a development package requesting a stable production dependency")
    shape.add_argument("--chain", type=int, metavar="DEPTH",
                        help="Run only the reverse-ordered hoisted chain comparison")
    args = parser.parse_args()
    if min(args.runs, args.count, args.bytes) < 1:
        parser.error("runs, count and bytes must be positive")
    if args.dev_parent:
        run(args, shared=True, dev_parent=True)
        run(args, shared=True, dev_parent=True, conflict=True)
        run(args, shared=True, dev_parent=True, conflict=True, batch=True)
        run(args, shared=True, dev_parent=True, conflict=True, batch=True, mixed=True)
        run(args, shared=True, dev_parent=True, conflict=True, batch=True, mixed=True, combined=True)
        raise SystemExit(0)
    if args.chain is not None:
        if args.chain < 2:
            parser.error("chain depth must be at least two")
        run(args, shared=True, hoisted=True, leaves=args.chain, chain=True)
        raise SystemExit(0)
    run(args)
    # Additional untimed assertions for nested payloads and semver declarations.
    run(args, nested=True)
    run(args, nested=True, scoped=True)
    run(args, nested=True, scoped=True, last_child=True)
    run(args, nested=True, commands=True)
    run(args, nested=True, empty_maps=True)
    run(args, aliases=True)
    run(args, shared=True)
    run(args, shared=True, hoisted=True)
    run(args, shared=True, hoisted=True, leaves=2)
    run(args, shared=True, hoisted=True, leaves=2, cycle=True)
