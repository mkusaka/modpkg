"""Compare npm's linked install layout and strategy switches on a loopback registry."""
import argparse
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import tarfile
import tempfile
import threading
from urllib.parse import unquote

tree = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
VERSION = "1.0.0"
STEPS = [
    ("install", "linked"),
    ("install", "linked"),
    ("ci", "linked"),
    ("install", "hoisted"),
    ("install", "linked"),
    ("ci", "linked", "--omit=dev", "--omit=optional"),
    ("install", "linked", "--omit=dev", "--omit=optional"),
    ("ci", "hoisted"),
    ("ci", "linked"),
]


def registry(port, *, optional_peer=None):
    routes = {}
    packages = [
        ("leaf", {}), ("tool", {"leaf": VERSION}),
        ("@scope/extra", {}), ("real-package", {}), ("dev-only", {}), ("optional", {}),
        ("plugin", {}), ("host", {}), ("cycle-a", {"cycle-b": VERSION}), ("cycle-b", {"cycle-a": VERSION}),
    ]
    if optional_peer is not None:
        packages.extend([("consumer", {}), ("via", {})])
    for name, deps in packages:
        pkg = {"name": name, "version": VERSION, "license": "MIT"}
        if name == "consumer":
            pkg["optionalDependencies"] = {"via": VERSION}
        elif name == "via":
            pkg["peerDependencies"] = {"kit": "*"}
            if optional_peer:
                pkg["peerDependenciesMeta"] = {"kit": {"optional": True}}
        else:
            pkg["bin"] = {name.split("/")[-1]: "cli.js"}
        if name == "plugin":
            pkg["peerDependencies"] = {"host": VERSION}
        if deps:
            pkg["dependencies"] = deps
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as archive:
            for path, body in [("package.json", json.dumps(pkg)), ("cli.js", f"#!/usr/bin/env node\nconsole.log('{name}')\n")]:
                entry = tarfile.TarInfo("package/" + path)
                entry.size = len(body.encode())
                entry.mode = 0o755 if path == "cli.js" else 0o644
                archive.addfile(entry, io.BytesIO(body.encode()))
        path = f"/{name}/-/{name.split('/')[-1]}-{VERSION}.tgz"
        blob = data.getvalue()
        routes[path] = (blob, "application/octet-stream")
        digest = base64.b64encode(hashlib.sha512(blob).digest()).decode()
        pkg["dist"] = {"integrity": "sha512-" + digest, "tarball": f"http://127.0.0.1:{port}{path}"}
        doc = {"name": name, "dist-tags": {"latest": VERSION}, "versions": {VERSION: pkg}}
        routes["/" + name] = (json.dumps(doc).encode(), "application/json")
    return routes


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if unquote(self.path) not in self.server.routes:
            self.send_error(404)
            return
        data, kind = self.server.routes[unquote(self.path)]
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


def setup(root):
    member = root / "packages/member"
    member.mkdir(parents=True)
    project = {"name": "app", "version": VERSION, "workspaces": ["packages/*"],
               "dependencies": {"tool": VERSION, "member": "*"}}
    project["dependencies"].update({"@scope/extra": VERSION, "renamed": "npm:real-package@1.0.0",
                                    "plugin": VERSION, "host": VERSION, "cycle-a": VERSION})
    project["devDependencies"] = {"dev-only": VERSION}
    project["optionalDependencies"] = {"optional": VERSION}
    child = {"name": "member", "version": VERSION, "dependencies": {"tool": VERSION}}
    for path, pkg in [(root, project), (member, child)]:
        (path / "package.json").write_text(json.dumps(pkg, indent=2) + "\n")


def run(root, cmd, env, action, strategy, *flags):
    result = subprocess.run([*cmd, action, f"--install-strategy={strategy}", *flags, "--ignore-scripts",
                             "--no-audit", "--no-fund"], cwd=root, env=env,
                            capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise AssertionError((cmd, action, strategy, result.stderr))
    entries = tree["snapshot"](root)
    for key in ("node_modules/.bin/tool", "node_modules/member"):
        if not (root / key).is_symlink() or not (root / key).exists():
            raise AssertionError(f"{cmd}: missing or broken link {key}")
    if not os.access(root / "node_modules/.bin/tool", os.X_OK):
        raise AssertionError(f"{cmd}: tool is not executable")
    for name, group in [("dev-only", "dev"), ("optional", "optional")]:
        if (root / "node_modules" / name).exists() == (f"--omit={group}" in flags):
            raise AssertionError(f"{cmd}: unexpected {name} presence for {flags}")
    if strategy == "linked":
        for key in ("node_modules/tool", "packages/member/node_modules/tool", "node_modules/@scope/extra",
                    "node_modules/renamed", "node_modules/cycle-a", "node_modules/plugin"):
            link = root / key
            if not link.is_symlink() or not link.resolve(strict=True).is_relative_to(root / "node_modules/.store"):
                raise AssertionError(f"{cmd}: expected store link at {key}")
    return entries


def compare(args, base, port):
    roots = [base / name / "app" for name in ("npm", "mod")]
    commands = [["node", str(args.oracle.resolve())], [str(args.binary.resolve())]]
    envs = []
    for root in roots:
        setup(root)
        home = root.parent
        envs.append(dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_cache=str(home / "cache"),
                         npm_config_registry=f"http://127.0.0.1:{port}/", npm_config_update_notifier="false",
                         npm_config_fetch_retries="0", npm_config_userconfig=str(home / ".npmrc")))
    if subprocess.check_output(commands[0] + ["--version"], cwd=roots[0], env=envs[0], text=True).strip() != "12.2.3":
        raise RuntimeError("Expected npm 12.2.3")
    for i, step in enumerate(STEPS, 1):
        a, b = (run(root, cmd, env, *step) for root, cmd, env in zip(roots, commands, envs))
        changes = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
        if changes:
            locks = {key: tree["lock_difference"](*roots, key) for key in ("package-lock.json", tree["HIDDEN"])}
            raise AssertionError((i, step, locks, [(k, a.get(k), b.get(k)) for k in changes[:12]]))
        print(i, *step, tree["summary"](a), flush=True)

    # Only a CLI request authorizes the named sibling. Give it lifecycle
    # scripts but no dependencies or binaries, and verify zero target writes.
    for root in roots:
        sibling = root.parent / "external-pkg"
        sibling.mkdir()
        pkg = {"name": sibling.name, "version": VERSION,
               "scripts": {"prepare": "echo ran > ran", "install": "echo ran > ran"}}
        (sibling / "package.json").write_text(json.dumps(pkg) + "\n")
    for attempt in (1, 2):
        snapshots = []
        for root, cmd, env in zip(roots, commands, envs):
            sibling = root.parent / "external-pkg"
            before = (sibling / "package.json").read_bytes()
            snapshots.append(run(root, cmd, env, "install", "linked", "file:../external-pkg"))
            link = root / "node_modules/external-pkg"
            if not link.is_symlink() or link.resolve(strict=True) != sibling:
                raise AssertionError(f"{cmd}: unexpected external link")
            if list(sibling.iterdir()) != [sibling / "package.json"] or (
                    sibling / "package.json").read_bytes() != before:
                raise AssertionError(f"{cmd}: modified external package")
        a, b = snapshots
        changes = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
        if changes:
            locks = {key: tree["lock_difference"](*roots, key) for key in ("package-lock.json", tree["HIDDEN"])}
            raise AssertionError(("external", attempt, locks, changes[:12]))
        print("external", attempt, tree["summary"](a), flush=True)


def blocked_hooks(base, commands):
    # An explicit sibling grant permits a link, never execution. Compare
    # both first install and warm reuse with script review enabled.
    expected = {name: f"echo {name} >> ran"
                for name in ("preinstall", "install", "postinstall", "prepare")}
    runs = []
    for label, cmd in zip(("npm", "mod"), commands):
        home = base / "blocked" / label
        root, source = home / "app", home / "member"
        root.mkdir(parents=True)
        source.mkdir()
        project = {"name": "app", "version": VERSION}
        member = {"name": "member", "version": VERSION, "scripts": expected}
        for folder, data in ((root, project), (source, member)):
            (folder / "package.json").write_text(json.dumps(data, indent=2) + "\n")
        manifest = (source / "package.json").read_bytes()
        env = dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_cache=str(home / "cache"),
                   npm_config_userconfig=str(home / ".npmrc"), npm_config_update_notifier="false")
        install = [*cmd, "install", "--install-strategy=linked", "--offline", "--json",
                   "--no-audit", "--no-fund", "file:../member"]
        strict = subprocess.run([*install, "--strict-allow-scripts"], cwd=root, env=env,
                                capture_output=True, text=True, timeout=60)
        rejection = json.loads(strict.stdout)
        error = rejection["error"]
        if (strict.returncode != 1 or error["code"] != "ESTRICTALLOWSCRIPTS"
                or "prepare: echo prepare >> ran" not in error["summary"]
                or (source / "ran").exists()):
            raise AssertionError((label, strict))
        # Keep diagnostic text intact except for the executable in the advice.
        error["summary"] = error["summary"].replace("`npm install-scripts ", "`mod install-scripts ")
        samples = [rejection]
        for _ in range(2):
            output = subprocess.check_output(install, cwd=root, env=env, timeout=60)
            data = json.loads(output)
            entry, = data["unreviewedScripts"]
            if entry.pop("path") != str(source) or entry != member:
                raise AssertionError((label, data))
            if (list(source.iterdir()) != [source / "package.json"]
                    or (source / "package.json").read_bytes() != manifest
                    or (root / "node_modules/member").resolve(strict=True) != source):
                raise AssertionError(f"{label}: changed the sibling or created the wrong link")
            files = tree["snapshot"](root)
            if "package-lock.json" not in files or tree["HIDDEN"] not in files:
                raise AssertionError(f"{label}: missing installation lock")
            samples.append((data, files))
        runs.append(samples)
    if runs[0] != runs[1]:
        raise AssertionError(("blocked external lifecycle", runs))
    print("Matched both linked installations and four blocked sibling hooks")


def approved_hooks(base, commands):
    runs = []
    for label, cmd in zip(("npm", "mod"), commands):
        home = base / "approved" / label
        root, source = home / "app", home / "member"
        root.mkdir(parents=True)
        source.mkdir()
        project = {"name": "app", "version": VERSION, "allowScripts": {"file:../member": True}}
        events = ("preinstall", "install", "postinstall", "prepare")
        member = {"name": "member", "version": VERSION,
                  "scripts": {event: f"echo {event} >> ran" for event in events}}
        for folder, data in ((root, project), (source, member)):
            (folder / "package.json").write_text(json.dumps(data, indent=2) + "\n")
        env = dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_cache=str(home / "cache"),
                   npm_config_userconfig=str(home / ".npmrc"), npm_config_update_notifier="false")
        samples = []
        for iteration, flags in enumerate(([], ["--strict-allow-scripts"]), 1):
            output = subprocess.check_output(
                [*cmd, "install", "--install-strategy=linked", "--offline", "--json",
                 "--no-audit", "--no-fund", *flags, "file:../member"], cwd=root, env=env, timeout=60)
            log = (source / "ran").read_text().splitlines()
            if log != list(events[:3]) * iteration:
                raise AssertionError((label, log))
            samples.append((json.loads(output), tree["snapshot"](root)))
        runs.append(samples)
    if runs[0] != runs[1]:
        raise AssertionError(("approved external lifecycle", runs))
    print("Matched initial and repeated source-approved sibling lifecycles")


def external_no_bins(base, commands, *, dependencies=False, installed_version=None):
    # Extend npm/cli isolated-mode.js with an external bin and disabled links.
    samples = []
    case = "external-deps" if dependencies else "no-bins"
    if installed_version:
        case += "-populated-" + installed_version
    refresh = dependencies and not installed_version
    for index, command in enumerate(commands):
        home = base / case / str(index)
        root, sibling = home / "app", home / "member"
        root.mkdir(parents=True)
        sibling.mkdir()
        manifest = {"name": "member", "version": VERSION, "bin": {"probe": "cli.js"}}
        if dependencies:
            manifest.update(dependencies={"shared": VERSION, "other": "file:../other"},
                            devDependencies={"tool": VERSION}, optionalDependencies={"weak": VERSION},
                            peerDependencies={"peer-only": VERSION})
        if installed_version:
            # Only disposable fixtures: npm can prune even a matching dependency
            # and unrelated, locally edited packages outside the consumer.
            seeds = [Path("node_modules") / name for name in ("shared", "unrelated")]
            for seed in seeds:
                package = sibling / seed
                package.mkdir(parents=True)
                data = {"name": seed.name, "version": installed_version}
                (package / "package.json").write_text(json.dumps(data))
                (package / "local-edit.txt").write_bytes(b"edited")
            cache = sibling / "node_modules/.cache"
            cache.mkdir()
            (cache / "keep").write_bytes(b"owned")
        (root / "package.json").write_text(json.dumps({"name": "app", "version": VERSION}) + "\n")
        (sibling / "package.json").write_text(json.dumps(manifest) + "\n")
        (sibling / "cli.js").write_bytes(b"#!/usr/bin/env node\r\n")

        def source():
            return {p.relative_to(sibling): (p.lstat().st_mode, None if p.is_dir() else p.read_bytes())
                    for p in sibling.rglob("*")}

        env = dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_cache=str(home / "cache"),
                   npm_config_userconfig=str(home / ".npmrc"), npm_config_update_notifier="false")
        history = []
        for attempt in range(4 if refresh else 2):
            # Keep the first warm replay. Then change only a dependency in
            # the external manifest, once with both locks and once with just
            # the hidden lock. Each invocation must explicitly grant the link.
            if attempt >= 2:
                if attempt == 3:
                    (root / "package-lock.json").rename(home / "previous-lock.json")
                manifest["dependencies"]["shared"] = f"{attempt}.0.0"
                (sibling / "package.json").write_text(json.dumps(manifest) + "\n")
            before = source()
            subprocess.run([*command, "install", "--install-strategy=linked", "--offline", "--no-bin-links",
                            "--ignore-scripts", "--no-fund", "--no-audit", "file:../member"],
                           env=env, cwd=root, check=True, timeout=60)
            link = root / "node_modules/member"
            if not link.is_symlink() or link.resolve(strict=True) != sibling:
                raise AssertionError("Missing external member link")
            after = source()
            if installed_version and index == 0:
                # Compare each attempt to its own baseline. A package lost on
                # the first install is not a second change on a warm replay.
                removed = [seed for seed in seeds if seed in before and seed not in after]
                expected = {k: v for k, v in before.items()
                            if not any(k.is_relative_to(seed) for seed in removed)}
                if after != expected:
                    raise AssertionError("Unexpected external edits beyond whole npm package removals")
                print(json.dumps({"attempt": attempt + 1, "installed_version": installed_version,
                                  "external_source_changed_by_npm": before != after,
                                  "removed_by_npm": [seed.as_posix() for seed in removed],
                                  "shared_retained": seeds[0] in after}), flush=True)
            elif before != after:
                changed = sorted(str(k) for k in before.keys() | after.keys() if before.get(k) != after.get(k))
                raise AssertionError(("Modified external source", index, attempt + 1, changed))
            if (root / "node_modules/.bin").exists():
                raise AssertionError("Unexpected bin directory")
            if dependencies:
                for path in (root / "package-lock.json", root / tree["HIDDEN"]):
                    packages = json.loads(path.read_bytes())["packages"]
                    if set(packages) - {"", "../member", "node_modules/member"}:
                        raise AssertionError(("external dependency followed", sorted(packages)))
                    for field in ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies"):
                        if packages["../member"].get(field) != manifest[field]:
                            raise AssertionError((command, attempt, path, field, manifest[field],
                                                  packages["../member"].get(field)))
            history.append(tree["snapshot"](root))
        samples.append(history)
    if samples[0] != samples[1]:
        raise AssertionError(("external --no-bin-links", samples))
    print(json.dumps({"external_consumer_trees_matched": len(samples[0]), "dependencies": dependencies,
                      "preinstalled_sibling": bool(installed_version), "installed_version": installed_version}))


def optional_workspace_links(base, commands):
    # A root dependency keeps node_modules and its hidden lock present even
    # when every peer is omitted. Each omit policy starts with a clean project.
    members = {
        "kit": {},
        "regular": {"dependencies": {"kit": "*"}},
        "peer": {"peerDependencies": {"kit": "*"}},
        "optional": {"optionalDependencies": {"kit": "*"}},
        "optional-peer": {"peerDependencies": {"kit": "*"},
                          "peerDependenciesMeta": {"kit": {"optional": True}}},
    }
    policies = [(), ("peer",), ("optional",), ("peer", "optional")]
    steps = [(omit, "install", False) for omit in policies]
    steps.extend((omit, "ci", True) for omit in policies)
    # Switching back must remove the old peer symlinks from both members.
    steps.append((("peer", "optional"), "ci", False))
    for omit, action, legacy in steps:
        expected = {"node_modules/regular": "ws/regular", "ws/regular/node_modules/kit": "ws/kit"}
        # npm/cli 7acc3775 isolated-reifier.js #assignCommonProperties:
        # legacy mode resolves already present peer providers as ordinary
        # dependencies after omit filtering, even for an optional peer.
        if legacy or "peer" not in omit:
            expected["ws/peer/node_modules/kit"] = "ws/kit"
        if legacy:
            expected["ws/optional-peer/node_modules/kit"] = "ws/kit"
        roots, snapshots = [], []
        for label, command in zip(("npm", "mod"), commands):
            home = base / "optional-workspace" / ("-".join(omit) or "all") / label
            root = home / "proj"
            roots.append(root)
            if action == "install":
                project = {"workspaces": ["ws/*"], "dependencies": {"regular": "*"}}
                for name, fields in {"proj": project, **members}.items():
                    path = root if name == "proj" else root / "ws" / name
                    path.mkdir(parents=True)
                    manifest = {"name": name, "version": VERSION, **fields}
                    (path / "package.json").write_text(json.dumps(manifest) + "\n")
            lock = root / "package-lock.json"
            before = lock.read_bytes() if action == "ci" else None
            env = dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_cache=str(home / "cache"),
                       npm_config_userconfig=str(home / ".npmrc"), npm_config_update_notifier="false")
            flags = ["--legacy-peer-deps"] if legacy else []
            subprocess.run([*command, action, "--install-strategy=linked", "--offline", *flags,
                            "--ignore-scripts", "--no-fund", "--no-audit", *(f"--omit={k}" for k in omit)],
                           cwd=root, env=env, check=True, timeout=60)
            if before is not None and lock.read_bytes() != before:
                raise AssertionError((label, omit, legacy, "ci changed the public lock"))
            # snapshot walks actual member node_modules as well as the root,
            # recording file hashes, modes and symlink text without following links.
            entries = tree["snapshot"](root)
            snapshots.append(entries)
            for key, links in (("package-lock.json", {f"node_modules/{n}": f"ws/{n}" for n in members}),
                               (tree["HIDDEN"], expected)):
                packages = json.loads((root / key).read_bytes())["packages"]
                actual = {k: v["resolved"] for k, v in packages.items() if v.get("link")}
                if actual != links:
                    raise AssertionError((label, action, legacy, omit, key, links, actual))
            for member in members:
                slot = f"ws/{member}/node_modules/kit"
                if (slot in entries) != (slot in expected):
                    raise AssertionError((label, action, legacy, omit, slot, entries.get(slot)))
            for slot, target in expected.items():
                path = root / slot
                if not path.is_symlink() or path.resolve(strict=True) != root / target:
                    raise AssertionError((label, action, legacy, omit, slot, target))
        a, b = snapshots
        changes = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
        if changes:
            locks = {key: tree["lock_difference"](*roots, key) for key in ("package-lock.json", tree["HIDDEN"])}
            raise AssertionError(("optional workspace", action, legacy, omit, locks, changes[:12]))
        print("optional workspace", action, legacy, omit, tree["summary"](a), flush=True)


def compare_local_directories(base, commands, manifests, group, check):
    for omit in (False, True):
        flags = [f"--omit={group}"] if omit else []
        roots = [base / f"{group}-directory" / str(omit) / label / "proj" for label in ("npm", "mod")]
        for root in roots:
            for folder, manifest in manifests.items():
                path = root / folder
                path.mkdir(parents=True)
                (path / "package.json").write_text(json.dumps(manifest) + "\n")
        for action in ("install", "ci"):
            snapshots = []
            for root, command in zip(roots, commands):
                home = root.parent
                env = dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_cache=str(home / "cache"),
                           npm_config_userconfig=str(home / ".npmrc"), npm_config_update_notifier="false")
                lock = root / "package-lock.json"
                before = lock.read_bytes() if action == "ci" else None
                subprocess.run([*command, action, "--install-strategy=linked", "--no-install-links",
                                "--offline", "--ignore-scripts", "--no-fund", "--no-audit", *flags],
                               cwd=root, env=env, check=True, timeout=60)
                if before is not None and lock.read_bytes() != before:
                    raise AssertionError((command, flags, "ci changed the public lock"))
                public = json.loads(lock.read_bytes())["packages"]
                hidden = json.loads((root / tree["HIDDEN"]).read_bytes())["packages"]
                entries = tree["snapshot"](root)
                expected = check(public, hidden, omit)
                links = {slot for slot in entries if (root / slot).is_symlink()}
                if links != expected.keys():
                    raise AssertionError((command, action, flags, "local directory links", links, expected))
                for slot, target in expected.items():
                    if (root / slot).resolve(strict=True) != root / target:
                        raise AssertionError((command, action, flags, slot, target))
                snapshots.append(entries)
            a, b = snapshots
            changes = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
            if changes:
                locks = {key: tree["lock_difference"](*roots, key) for key in ("package-lock.json", tree["HIDDEN"])}
                raise AssertionError((group + " directory", action, flags, locks, changes[:12]))
            print(group + " directory", action, flags, tree["summary"](a), flush=True)


def optional_workspace_directory(base, commands):
    # npm/cli 7acc3775 isolated-reifier.js: local is an fsChild in the
    # isolated tree, but an optional store edge has no physical target.
    project = {"name": "proj", "version": VERSION, "workspaces": ["ws/*"], "dependencies": {"app": "*"}}
    app = {"name": "app", "version": VERSION, "optionalDependencies": {"kit": "file:../../local"}}
    kit = {"name": "kit", "version": VERSION}

    manifests = {"": project, "ws/app": app, "local": kit}

    # #processDeps resolves an optional alias via the store, where a local
    # target has no slot. Its ordinary alias must still link at its owner.
    shared = [
        ("root-both", "", ""),
        ("app-both", "ws/app", "ws/app"),
        ("root-prod", "", "ws/app"),
        ("app-prod", "ws/app", ""),
    ]
    for name, prod, optional in shared:
        folder = name + "-src"
        manifests[folder] = {"name": name, "version": VERSION}
        for owner, field, prefix in [(prod, "dependencies", "prod-"), (optional, "optionalDependencies", "opt-")]:
            spec = ("file:../../" if owner else "file:") + folder
            manifests[owner].setdefault(field, {})[prefix + name] = spec

    def check(public, hidden, omit):
        if (public.get("local") != {**kit, "optional": True}
                or public.get("node_modules/kit") != {"resolved": "local", "link": True}
                or hidden.get("local") != kit):
            raise AssertionError(("optional directory metadata", omit, public, hidden))
        links = {"node_modules/app": "ws/app"}
        targets = {"local", "ws/app"}
        for name, prod, _ in shared:
            folder = name + "-src"
            targets.add(folder)
            if public.get(folder) != manifests[folder] or hidden.get(folder) != manifests[folder]:
                raise AssertionError(("shared directory flags", omit, folder, public, hidden))
            link = {"resolved": folder, "link": True}
            for prefix in ("prod-", "opt-"):
                if public.get("node_modules/" + prefix + name) != link:
                    raise AssertionError(("logical alias", omit, prefix, name, public))
            slot = (Path(prod) / "node_modules" / name).as_posix()
            if hidden.get(slot) != link:
                raise AssertionError(("shared directory link", omit, slot, hidden))
            links[slot] = folder
        if set(hidden) != targets | links.keys():
            raise AssertionError(("unexpected directory metadata", omit, hidden))
        return links

    compare_local_directories(base, commands, manifests, "optional", check)


def linked_directory_aliases(base, commands):
    # npm/cli 7acc3775 createIsolatedTree and #saveLinkedHiddenLockfile.
    # The logical alias is only present in the public lock. A retained link
    # takes the manifest name and is placed under the requesting owner.
    cases = [
        ("", "tool", "tool", False),
        ("", "test-kit", "test-source", True),
        ("ws/app", "lib", "lib-source", False),
        ("ws/app", "helper", "helper", True),
    ]
    manifests = {
        "": {"name": "proj", "version": VERSION, "workspaces": ["ws/*"], "dependencies": {"app": "*"}},
        "ws/app": {"name": "app", "version": VERSION},
    }
    for owner, name, folder, dev in cases:
        field = "devDependencies" if dev else "dependencies"
        spec = ("file:../../" if owner else "file:") + folder
        manifests[owner].setdefault(field, {})["alias-" + name] = spec
        manifests[folder] = {"name": name, "version": VERSION}

    def check(public, hidden, omit):
        expected = {"node_modules/app": "ws/app"}
        for owner, name, folder, dev in cases:
            alias = f"node_modules/alias-{name}"
            target = {**manifests[folder], **({"dev": True} if dev else {})}
            if public.get(alias) != {"resolved": folder, "link": True} or public.get(folder) != target:
                raise AssertionError(("public alias", omit, alias, public))
            physical = {"version": VERSION} if name == folder else manifests[folder]
            if hidden.get(folder) != physical:
                raise AssertionError(("hidden alias target", omit, folder, hidden))
            if not (omit and dev):
                expected[(Path(owner) / "node_modules" / name).as_posix()] = folder
        actual = {slot: row["resolved"] for slot, row in hidden.items() if row.get("link")}
        if actual != expected:
            raise AssertionError(("hidden alias links", omit, expected, actual))
        return expected

    compare_local_directories(base, commands, manifests, "dev", check)


def workspace_cycle(base, commands, server):
    # npm/cli 7acc3775 isolated-reifier.js getKey walks the complete cycle
    # before omission. Its inputs include this run's loopback registry port.
    origin = f"http://127.0.0.1:{server.server_port}"

    def store_path(order, optional_peer):
        branch, records = [], []
        for name in order:
            version = "undefined" if name == "kit" and not optional_peer else VERSION
            branch.append(f"{name}@{version}")
            resolved = "null" if name == "kit" else f"{origin}/{name}/-/{name}-{VERSION}.tgz"
            records.append("->".join(branch) + "::" + resolved)
        digest = hashlib.shake_256(",".join(sorted(records)).encode()).digest(16)
        key = base64.urlsafe_b64encode(digest).decode().rstrip("=")
        return f"node_modules/.store/{order[0]}@{VERSION}-{key}/node_modules"

    for optional_peer in (False, True):
        server.routes = registry(server.server_port, optional_peer=optional_peer)
        consumer = store_path(["consumer", "via", "kit"], optional_peer)
        via = store_path(["via", "kit", "consumer"], optional_peer)
        for omit in (False, True):
            links = {"node_modules/consumer": f"{consumer}/consumer",
                     "ws/kit/node_modules/consumer": f"{consumer}/consumer"}
            if not omit:
                links[f"{consumer}/via"] = f"{via}/via"
                if not optional_peer:
                    links[f"{via}/kit"] = "ws/kit"
            roots, snapshots = [], []
            for label, command in zip(("npm", "mod"), commands):
                home = base / "workspace-cycle" / str(optional_peer) / str(omit) / label
                root = home / "app"
                roots.append(root)
                member = root / "ws/kit"
                member.mkdir(parents=True)
                for name, path in [("app", root), ("kit", member)]:
                    pkg = {"name": name, "version": VERSION, "dependencies": {"consumer": VERSION}}
                    if path == root:
                        pkg["workspaces"] = ["ws/*"]
                    (path / "package.json").write_text(json.dumps(pkg) + "\n")
                env = dict(PATH=os.environ["PATH"], HOME=str(home), npm_config_cache=str(home / "cache"),
                           npm_config_registry=origin + "/", npm_config_update_notifier="false",
                           npm_config_fetch_retries="0", npm_config_userconfig=str(home / ".npmrc"))
                flags = ["--omit=optional"] if omit else []
                subprocess.run([*command, "install", "--install-strategy=linked", "--ignore-scripts",
                                "--no-fund", "--no-audit", *flags], cwd=root, env=env, check=True, timeout=60)
                snapshots.append(tree["snapshot"](root))
                public = json.loads((root / "package-lock.json").read_bytes())["packages"]
                hidden = json.loads((root / tree["HIDDEN"]).read_bytes())["packages"]
                provider = public["node_modules/via"]
                peer_meta = {"kit": {"optional": True}} if optional_peer else {}
                if (provider.get("optional") is not True or provider["peerDependencies"] != {"kit": "*"}
                        or provider.get("peerDependenciesMeta", {}) != peer_meta
                        or public["node_modules/consumer"]["optionalDependencies"] != {"via": VERSION}
                        or public["ws/kit"]["dependencies"] != {"consumer": VERSION}):
                    raise AssertionError((label, "lost cycle declaration", provider))
                actual = {k: v["resolved"] for k, v in hidden.items() if v.get("link")}
                if actual != links or f"{consumer}/consumer" not in hidden or (f"{via}/via" in hidden) == omit:
                    raise AssertionError((label, optional_peer, omit, "hidden cycle", links, actual))
                physical = {slot for slot in snapshots[-1] if (root / slot).is_symlink()}
                if physical != links.keys():
                    raise AssertionError((label, optional_peer, omit, "cycle links", physical))
                for slot, target in links.items():
                    path = root / slot
                    if path.resolve(strict=True) != root / target:
                        raise AssertionError((label, optional_peer, omit, slot, target))
                if (root / via / "via").is_dir() == omit:
                    raise AssertionError((label, omit, "unexpected via presence"))
            a, b = snapshots
            changes = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
            if changes:
                locks = {key: tree["lock_difference"](*roots, key) for key in ("package-lock.json", tree["HIDDEN"])}
                raise AssertionError(("workspace cycle", optional_peer, omit, locks, changes[:12]))
            print("workspace cycle", optional_peer, omit, tree["summary"](a), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("oracle", type=Path)
    parser.add_argument("--local-directories", action="store_true",
                        help="run only offline directory alias and omission cases")
    args = parser.parse_args()
    try:
        args.oracle = tree["pinned_npm"](args.oracle)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    commands = [["node", str(args.oracle.resolve())], [str(args.binary.resolve())]]
    if args.local_directories:
        with tempfile.TemporaryDirectory() as tmp:
            optional_workspace_directory(Path(tmp), commands)
            linked_directory_aliases(Path(tmp), commands)
        return
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.routes = registry(server.server_port)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            compare(args, Path(tmp), server.server_port)
            optional_workspace_links(Path(tmp), commands)
            optional_workspace_directory(Path(tmp), commands)
            linked_directory_aliases(Path(tmp), commands)
            blocked_hooks(Path(tmp), commands)
            approved_hooks(Path(tmp), commands)
            external_no_bins(Path(tmp), commands)
            external_no_bins(Path(tmp), commands, dependencies=True)
            for installed in (VERSION, "2.0.0"):
                external_no_bins(Path(tmp), commands, dependencies=True, installed_version=installed)
            workspace_cycle(Path(tmp), commands, server)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
