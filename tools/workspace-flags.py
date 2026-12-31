"""Compare npm's newly generated workspace lock with native ci omission behavior."""
import argparse
import base64
import difflib
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import itertools
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tarfile
import tempfile
from threading import Thread


TREE = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
FLAGS = ("dev", "optional", "peer", "devOptional", "extraneous")
VERSION = "1.0.0"


def deps(*names):
    return dict.fromkeys(names, VERSION)


ROOT = {
    "name": "root", "version": VERSION, "workspaces": ["packages/*"],
    "dependencies": deps("shared-prod"),
    "devDependencies": deps("mixed", "dev-peer-opt", "dev-parent", "dual"),
    "optionalDependencies": deps("shared-peer", "weak", "opt-parent"),
}
ALPHA = {
    "name": "alpha", "version": VERSION, "dependencies": deps("beta"),
    "peerDependencies": deps("peer-only", "dev-peer-opt", "weak", "absent"),
    "peerDependenciesMeta": {key: {"optional": True} for key in ("dev-peer-opt", "weak", "absent")},
}
BETA = {
    "name": "beta", "version": VERSION, "devDependencies": deps("ws-dev"),
    "peerDependencies": deps("shared-peer"),
    "optionalDependencies": deps("mixed", "shared-prod"),
    "dependencies": {"dual": "2.0.0"},
}
EXTRA = {
    "mixed": {"dependencies": deps("mixed-child")},
    "peer-only": {"dependencies": deps("peer-child")},
    "dev-parent": {"peerDependencies": deps("dev-peer")},
    "opt-parent": {"dependencies": deps("opt-child")},
}
EXPECTED = {
    "shared-prod": (), "shared-peer": (),
    "dev-peer-opt": ("devOptional",), "mixed": ("devOptional",),
    "mixed-child": ("devOptional",), "dev-parent": ("dev",),
    "dev-peer": ("dev", "peer"), "ws-dev": ("dev",),
    "weak": ("optional",), "opt-parent": ("optional",), "opt-child": ("optional",),
    "peer-only": ("peer",), "peer-child": ("peer",), "dual": ("dev",),
}
NESTED = "packages/beta/node_modules/dual"


def registry(origin, packages=None):
    if packages is None:
        packages = {name: EXTRA.get(name, CYCLE.get(name, {})) for name in (*EXPECTED, *CYCLE)}
    files = {}
    for name, fields in packages.items():
        versions = {}
        for version in ([VERSION, "2.0.0"] if name == "dual" else [VERSION]):
            package = {"name": name, "version": version, **fields}
            path = f"/{name}/-/{name}-{version}.tgz"
            stream = io.BytesIO()
            with tarfile.open(fileobj=stream, mode="w:gz") as archive:
                data = json.dumps(package).encode()
                entry = tarfile.TarInfo("package/package.json")
                entry.size = len(data)
                archive.addfile(entry, io.BytesIO(data))
            payload = files[path] = stream.getvalue()
            integrity = "sha512-" + base64.b64encode(hashlib.sha512(payload).digest()).decode()
            versions[version] = dict(package, dist={"tarball": origin + path, "integrity": integrity})
        times = {v: "2020-01-01T00:00:00Z" for v in versions}
        files["/" + name] = json.dumps({
            "name": name, "dist-tags": {"latest": VERSION}, "versions": versions, "time": times,
        }).encode()
    return files


class Registry(BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?", 1)[0]
        body = self.server.files.get(path)
        if body is None:
            if hasattr(self.server, "missing_requests"):
                self.server.missing_requests.append(path)
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream" if path.endswith(".tgz") else "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def flags(lock):
    return {key: tuple(k for k in FLAGS if value.get(k))
            for key, value in lock["packages"].items() if key}


def check_graph(lock, promoted=False):
    expected = {"node_modules/" + name: group for name, group in EXPECTED.items()}
    if promoted:
        expected["node_modules/ws-dev"] = ()
    for name in ("alpha", "beta"):
        location = "packages/" + name
        link = "node_modules/" + name
        assert lock["packages"][link] == {"resolved": location, "link": True}
        expected[location] = expected[link] = ()
    expected[NESTED] = ()
    assert lock["packages"][NESTED]["version"] == "2.0.0"
    assert lock["packages"]["node_modules/dual"]["version"] == VERSION
    observed = flags(lock)
    assert observed == expected, (observed, expected)
    return expected


def check_omission(expected, options, lock):
    omit = {arg[7:] for arg in options if arg.startswith("--omit=")}
    omit -= {arg[10:] for arg in options if arg.startswith("--include=")}

    def included(group):
        if omit.intersection(group):
            return False
        return "devOptional" not in group or not {"dev", "optional"} <= omit

    wanted = {key: group for key, group in expected.items() if included(group)}
    observed = flags(lock)
    assert observed == wanted, (options, observed, wanted)


# npm/cli 7acc3775: build-ideal-tree.js #checkEngineAndPlatform runs
# optional-set.js before diff.js applies omit. Reproduce the graph in
# crates/arborist/tests/ideal_engines.rs using the actual npm CLI.
CYCLE = {
    "anchor": {},  # Ensure a hidden lock even when all other packages are omitted.
    "left": {"dependencies": deps("shared")},
    "broken-os": {"os": ["unsupported-test-os"], "dependencies": deps("shared", "private")},
    "broken-engine": {"engines": {"node": "4.0.0"}, "dependencies": deps("shared", "private")},
    "shared": {"dependencies": deps("tail")},
    "tail": {"dependencies": deps("shared")},
    "private": {},
}


def seed_cycles(root, npm, seed, common, env, *, joint=False):
    sections = ("dependencies", "devDependencies", "peerDependencies")
    failures = ("broken-os", "broken-engine")
    # Joint failures exercise two independently removed optional roots.
    # Without a surviving consumer, their entire shared cycle must go.
    cases = (itertools.product((None, *sections), (failures,)) if joint else
             itertools.product(sections, ((failures[0],), (failures[1],))))
    fixtures = []
    for section, broken in cases:
        manifest = {"name": "cycle-root", "version": VERSION, "dependencies": deps("anchor"),
                    "optionalDependencies": deps(*broken)}
        if section:
            manifest.setdefault(section, {}).update(deps("left"))
        source = root / f"{section or 'no-survivor'}-{'-'.join(broken)}"
        source.mkdir()
        (source / "package.json").write_text(json.dumps(manifest))
        subprocess.run([*npm, "install", "--cache", seed, *common], cwd=source,
                       env=env, check=True, timeout=45)
        lock = json.loads((source / "package-lock.json").read_bytes())
        expected = {"node_modules/anchor": ()}
        if section:
            expected["node_modules/left"] = {"dependencies": (), "devDependencies": ("dev",),
                                            "peerDependencies": ("peer",)}[section]
        removed = [*broken, "private"]
        expected.update(("node_modules/" + name, ("optional",)) for name in removed)
        shared = {None: ("optional",), "devDependencies": ("devOptional",)}.get(section, ())
        for name in ("shared", "tail"):
            expected["node_modules/" + name] = shared
        assert flags(lock) == expected, (source.name, flags(lock), expected)
        if not section:
            removed.extend(("shared", "tail"))
        for name in removed:
            expected.pop("node_modules/" + name)
        fixtures.append((source, lock, expected))
    assert len(fixtures) == (4 if joint else 6)
    return fixtures


def compare_cycles(root, npm, binary, seed, common, env, fixtures):
    comparisons = 0
    for source, lock, expected in fixtures:
        entries = lock["packages"]
        for reverse, mask in itertools.product((False, True), range(8)):
            # Keep the root first and change only the dependency traversal order.
            packages = {"": entries[""]}
            packages.update((key, entries[key]) for key in sorted(entries, reverse=reverse) if key)
            public = (json.dumps(dict(lock, packages=packages), indent=2) + "\n").encode()
            options = ["--omit=" + flag for bit, flag in enumerate(FLAGS[:3]) if mask & (1 << bit)]
            case = (source.name, reverse, options)
            with tempfile.TemporaryDirectory(dir=root) as trial:
                results = []
                for label, command in [("npm", npm), ("mod", [binary])]:
                    project = Path(trial) / label
                    project.mkdir()
                    shutil.copyfile(source / "package.json", project / "package.json")
                    (project / "package-lock.json").write_bytes(public)
                    cache = Path(trial) / (label + "-cache")
                    shutil.copytree(seed / "_cacache", cache / "_cacache")
                    args = [*command, "ci", "--offline", "--cache", cache, *common, *options]
                    proc = subprocess.run(args, cwd=project, env=env, capture_output=True, timeout=30)
                    if proc.returncode:
                        raise RuntimeError(f"{label} {case}: {proc.stderr[:1000]!r}")
                    assert (project / "package-lock.json").read_bytes() == public, (label, case)
                    hidden = json.loads((project / TREE["HIDDEN"]).read_bytes())
                    try:
                        check_omission(expected, options, hidden)
                    except AssertionError as error:
                        raise AssertionError((label, case, error.args)) from error
                    results.append(TREE["snapshot"](project))
                want, got = results
                changes = sorted(key for key in want.keys() | got.keys() if want.get(key) != got.get(key))
                assert not changes, (case, changes[:20])
                comparisons += 1
        print(f"Matched 16 shared-cycle installs for {source.name}", flush=True)
    assert comparisons == 16 * len(fixtures)
    return comparisons


def compare_nested_init(root, npm, binary, env):
    """Exercise init's cwd template, project prefix and relative config on reify."""
    def run(base, command, include, implicit):
        project = base / "project"
        member = project / "packages/a"
        cwd = (member if implicit else project) / "nested"
        cwd.mkdir(parents=True)
        root_manifest = {"name": "root", "version": VERSION}
        if implicit:
            root_manifest["workspaces"] = ["packages/*"]
            (member / "package.json").write_text(json.dumps({"name": "a", "version": VERSION}))
        (project / "package.json").write_text(json.dumps(root_manifest))
        (project / ".npmrc").write_text("init-version=2.3.4\n")
        # Both template generation and the subsequent install must see this file.
        (cwd / "start").write_text("init-license=MIT\nlockfile-version=2\n")
        options = ["--include-workspace-root"] if include else []
        selector = [] if implicit else ["-w", "packages/a"]
        args = [*command, "init", "-y", *selector, "--userconfig=start",
                "--offline", "--ignore-scripts", "--cache", base / "cache", *options]
        isolated = dict(env, HOME=str(base), USERPROFILE=str(base))
        proc = subprocess.run(args, cwd=cwd, env=isolated, capture_output=True, timeout=30)
        if proc.returncode:
            raise RuntimeError(f"{args}: {proc.stderr[:1000]!r}")
        assert (cwd / "package.json").exists() == include, args
        for name in ("packages", "package-lock.json", "node_modules"):
            assert not (cwd / name).exists(), (args, name)
        link = project / "node_modules/a"
        assert link.is_symlink() and link.resolve(strict=True) == (project / "packages/a").resolve(), args
        paths = ["package.json", "packages/a/package.json", "package-lock.json", TREE["HIDDEN"]]
        if include:
            paths.append((cwd / "package.json").relative_to(project).as_posix())
        return {path: json.loads((project / path).read_bytes()) for path in paths}

    for include, implicit in itertools.product((False, True), repeat=2):
        with tempfile.TemporaryDirectory(dir=root) as trial:
            want = run(Path(trial) / "npm", npm, include, implicit)
            member = want["packages/a/package.json"]
            assert (member["version"], member["license"]) == (VERSION if implicit else "2.3.4", "MIT")
            assert want["package.json"]["workspaces"] == ["packages/*" if implicit else "packages/a"]
            lock = want["package-lock.json"]
            assert lock["lockfileVersion"] == 2
            assert lock["packages"]["node_modules/a"] == {"resolved": "packages/a", "link": True}
            actual = run(Path(trial) / "mod", [binary], include, implicit)
            for path, expected in want.items():
                assert actual[path] == expected, (include, implicit, path, expected, actual[path])
    print("Matched nested workspace init manifests, links and both locks", flush=True)


def compare_peer_aliases(root, npm, binary, env, common, server, origin):
    # The root and the holder depend on the same install name but on two
    # versions of its underlying registry identity. There is no registry
    # package named "shared": a wrong fetch cannot silently succeed.
    count = 0
    for aliased, optional in itertools.product((False, True), repeat=2):
        plugin = {"peerDependencies": {"shared": "npm:dual@2.0.0" if aliased else "2.0.0"}}
        if optional:
            plugin["peerDependenciesMeta"] = {"shared": {"optional": True}}
        server.files = registry(origin, {
            "dual": {}, "plugin": plugin,
            "holder": {"dependencies": {"plugin": VERSION, "shared": "npm:dual@2.0.0"}},
        })
        for section, omit in itertools.product(("dependencies", "devDependencies",
                                                "optionalDependencies"), (False, True)):
            app = {"name": "root", "version": VERSION, "workspaces": ["ws"],
                   "dependencies": {"shared": "npm:dual@1.0.0"}}
            workspace = {"name": "ws", "version": VERSION, section: {"holder": VERSION}}
            case = (aliased, optional, section, omit)
            runs = []
            for label, cmd in [("npm", npm), ("native", [binary])]:
                with tempfile.TemporaryDirectory(dir=root) as temp:
                    project = Path(temp) / "project"
                    (project / "ws").mkdir(parents=True)
                    app_bytes, ws_bytes = (json.dumps(obj).encode() for obj in (app, workspace))
                    (project / "package.json").write_bytes(app_bytes)
                    (project / "ws/package.json").write_bytes(ws_bytes)
                    omission = ["--omit=dev", "--omit=peer", "--omit=optional"] if omit else []
                    server.missing_requests = []
                    proc = subprocess.run([*cmd, "install", *common, *omission, "--cache", Path(temp) / "cache"],
                                          cwd=project, env=env, capture_output=True, timeout=45)
                    if proc.returncode or server.missing_requests:
                        raise AssertionError((label, case, proc.returncode, server.missing_requests, proc.stderr))
                    assert (project / "package.json").read_bytes() == app_bytes
                    assert (project / "ws/package.json").read_bytes() == ws_bytes
                    pkgs = json.loads((project / "package-lock.json").read_bytes())["packages"]
                    for prefix, version in [("", VERSION), ("node_modules/holder/", "2.0.0")]:
                        node = pkgs[prefix + "node_modules/shared"]
                        assert (node["name"], node["version"]) == ("dual", version), case
                    expected = {"dependencies": (), "devDependencies": ("dev",),
                                "optionalDependencies": ("optional",)}[section]
                    plugins = [key for key in pkgs if key.endswith("/node_modules/plugin")
                               or key == "node_modules/plugin"]
                    assert len(plugins) == 1, case
                    if not optional:
                        assert plugins == ["node_modules/holder/node_modules/plugin"], case
                    for name in ["node_modules/holder", plugins[0],
                                 "node_modules/holder/node_modules/shared"]:
                        assert tuple(key for key in FLAGS if pkgs[name].get(key)) == expected, case
                        assert (project / name).is_dir() == (not omit or not expected), case
                    runs.append(TREE["snapshot"](project))
            if runs[0] != runs[1]:
                changed = sorted(k for k in runs[0].keys() | runs[1].keys() if runs[0].get(k) != runs[1].get(k))
                raise AssertionError((case, changed))
            count += 1
    print(f"Matched {count} fresh alias/peer workspace graph trees and both locks")



def compare_sibling_alias_ranges(root, npm, binary, env, common, server, origin):
    # Same install name and version, but two distinct registry identities.
    # The disjoint peer range is a control: the root dual@2 satisfies it.
    specs = [("^1", "^1"), ("~1.0.0", "^1.0.0"), ("^1", "1.0.0"),
             ("latest", "1.0.0"), ("*", "1.0.0"), ("^1", "2.0.0")]
    control_probes = {}
    for declared, peer in specs:
        registry_pkgs = {"dual": {}, "first": {}, "second": {}}
        app = {"name": "root", "version": VERSION, "dependencies": {"shared": "npm:dual@2.0.0"}}
        for letter, alias in [("a", "first"), ("b", "second")]:
            parent, plugin = "holder-" + letter, "plugin-" + letter
            app["dependencies"][parent] = "1"
            registry_pkgs[parent] = {"dependencies": {plugin: "1", "shared": f"npm:{alias}@{declared}"}}
            registry_pkgs[plugin] = {"peerDependencies": {"shared": peer}}
        server.files = registry(origin, registry_pkgs)
        snapshots = []
        for label, cmd in [("npm", npm), ("native", [binary])]:
            with tempfile.TemporaryDirectory(dir=root) as temp:
                project = Path(temp) / "project"
                project.mkdir()
                (project / "package.json").write_text(json.dumps(app))
                server.missing_requests = []
                proc = subprocess.run([*cmd, "install", *common, "--cache", Path(temp) / "cache"],
                                      cwd=project, env=env, capture_output=True, timeout=45)
                misses = server.missing_requests
                if proc.returncode:
                    raise AssertionError((label, declared, peer, proc.returncode, misses, proc.stderr))
                if peer == "2.0.0":
                    # npm probes the absent literal package once per sibling
                    # on this disjoint edge, then succeeds with the root slot.
                    # Count a complete tree match separately from HTTP parity.
                    allowed = (["/shared", "/shared"],) if label == "npm" else ([], ["/shared", "/shared"])
                    assert misses in allowed, (label, declared, peer, misses)
                    control_probes[label] = len(misses)
                elif misses:
                    raise AssertionError((label, declared, peer, misses))
                pkgs = json.loads((project / "package-lock.json").read_bytes())["packages"]
                for prefix, name, version in [("", "dual", "2.0.0"), ("node_modules/holder-a/", "first", VERSION),
                                              ("node_modules/holder-b/", "second", VERSION)]:
                    node = pkgs[prefix + "node_modules/shared"]
                    assert (node["name"], node["version"]) == (name, version)
                snapshots.append(TREE["snapshot"](project))
        if snapshots[0] != snapshots[1]:
            raise AssertionError((declared, peer, sorted(k for k in snapshots[0].keys() | snapshots[1].keys()
                                                        if snapshots[0].get(k) != snapshots[1].get(k))))
    print(f"Matched {len(specs)} additional two-branch alias range/tag trees and both locks")
    print("Disjoint control literal-name HTTP 404 probes: "
          f"npm={control_probes['npm']}, native={control_probes['native']}")



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("oracle", type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--joint-optional", action="store_true",
                        help="only compare simultaneous optional platform and engine failures")
    modes.add_argument("--peer-aliases", action="store_true",
                       help="only compare nested alias providers and workspace peer flags")
    args = parser.parse_args()
    joint = args.joint_optional
    binary, oracle = (path.resolve(strict=True) for path in (args.binary, args.oracle))
    npm = ["node", oracle]
    metadata = json.loads((oracle.parent.parent / "package.json").read_bytes())
    assert (metadata["name"], metadata["version"]) == ("npm", "12.2.3")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        source = root / "source"
        for folder, manifest in [("", ROOT), ("packages/alpha", ALPHA), ("packages/beta", BETA)]:
            location = source / folder
            location.mkdir(parents=True)
            (location / "package.json").write_text(json.dumps(manifest))
        env = {"PATH": os.environ["PATH"], "HOME": tmp, "npm_config_update_notifier": "false",
               "npm_config_fetch_retries": "0",
               "npm_config_userconfig": str(root / "user.npmrc"),
               "npm_config_globalconfig": str(root / "global.npmrc")}
        common = ["--no-fund", "--no-audit", "--ignore-scripts"]
        if not joint and not args.peer_aliases:
            compare_nested_init(root, npm, binary, env)
        seed = root / "seed"
        with ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
            origin = f"http://127.0.0.1:{server.server_port}"
            server.files = registry(origin)
            common.append("--registry=" + origin + "/")
            thread = Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                if args.peer_aliases:
                    compare_peer_aliases(root, npm, binary, env, common, server, origin)
                    return compare_sibling_alias_ranges(root, npm, binary, env, common, server, origin)
                if not joint:
                    subprocess.run([*npm, "install", "--cache", seed, *common], cwd=source,
                                   env=env, check=True, timeout=45)
                fixtures = seed_cycles(root, npm, root / "cycle-seed", common, env, joint=joint)
            finally:
                server.shutdown()
                thread.join()
        if joint:
            count = compare_cycles(root, npm, binary, root / "cycle-seed", common, env, fixtures)
            assert count == 64
            print(f"Matched {count} joint optional-failure trees and both locks")
            return
        public = (source / "package-lock.json").read_bytes()
        expected = check_graph(json.loads(public))
        check_graph(json.loads((source / TREE["HIDDEN"]).read_bytes()))
        print("Verified npm 12.2.3 public and hidden dependency flags", flush=True)

        def prepare(trial):
            project = trial / "project"
            shutil.copytree(source, project, ignore=shutil.ignore_patterns("node_modules"))
            cache = trial / "cache"
            shutil.copytree(seed / "_cacache", cache / "_cacache")
            return project, cache

        def install(label, command, action, options, state):
            project, cache = state
            args = [*command, action, "--offline", "--cache", cache, *common, *options]
            proc = subprocess.run(args, cwd=project, env=env, capture_output=True, timeout=30)
            if proc.returncode:
                raise RuntimeError(f"{label} {action} {options} {proc.stderr[:1000]!r}")
            lock = (project / "package-lock.json").read_bytes()
            if action == "ci":
                assert lock == public
            hidden = (project / TREE["HIDDEN"]).read_bytes()
            return TREE["snapshot"](project), lock, hidden

        failures = []
        comparisons = 0

        def compare(action, options, pair, phase, edits=None):
            nonlocal comparisons
            want, npm_lock, npm_hidden = install("npm", npm, action, options, pair[0])
            graph = json.loads(npm_lock)
            check_graph(graph, promoted=bool(edits and "ws-dev" in edits[1]["dependencies"]))
            if edits:
                for manifest, names in zip(edits, [("beta", "shared-prod"), ("ws-dev",)], strict=True):
                    owner = "packages/" + manifest["name"]
                    saved = graph["packages"][owner]
                    for group in ("dependencies", "devDependencies"):
                        assert saved.get(group, {}) == manifest.get(group, {}), (phase, owner, saved)
                    for name in names:
                        path = pair[0][0] / owner / "node_modules" / name
                        if name in manifest.get("dependencies", {}):
                            assert path.is_symlink() and path.is_dir(), (phase, path)
                        else:
                            assert not path.is_symlink() and not path.exists(), (phase, path)
            if "--workspaces=false" in options and "--install-strategy=linked" in options:
                project = pair[0][0]
                for member in ("alpha", "beta"):
                    assert "node_modules/" + member not in want
                    assert "packages/" + member + "/node_modules" not in want
                assert (project / "node_modules/shared-prod").is_symlink()
                assert (project / "node_modules/shared-prod/package.json").is_file()
            elif "--workspaces=false" in options:
                assert npm_lock == public
                # npm reattaches out-of-filter actual records even after
                # retiring the corresponding packages on disk.
                if "--omit=dev" not in options:
                    assert npm_hidden == (source / TREE["HIDDEN"]).read_bytes()
                omitted = {"node_modules/dual", "node_modules/dev-parent", "node_modules/dev-peer"}
                keep = {key: value for key, value in expected.items()
                        if "--omit=dev" not in options or key not in omitted}
                assert flags(json.loads(npm_hidden)) == keep
            elif "--workspace=beta" in options and "--install-strategy=linked" in options:
                assert any(key.startswith("node_modules/.store/") for key in want)
                assert json.loads(npm_hidden)["packages"][NESTED]["link"] is True
                assert (pair[0][0] / NESTED).is_symlink()
            elif "--workspace=beta" in options:
                # Including the root adds its dependency edges, while
                # unrelated root entries remain outside the filter.
                selected = dict(expected)
                selected["node_modules/root-extra"] = ("extraneous",)
                if "--include-workspace-root" in options:
                    check_omission(selected, options, json.loads(npm_hidden))
                else:
                    if "--omit=dev" in options:
                        del selected["node_modules/ws-dev"]
                    actual = flags(json.loads(npm_hidden))
                    assert actual == selected, (phase, options, actual, selected)
            elif "--install-strategy=linked" not in options:
                check_omission(expected, options, json.loads(npm_hidden))
            else:
                assert any(key.startswith("node_modules/.store/") for key in want)
            try:
                got, mod_lock, mod_hidden = install("mod", [binary], action, options, pair[1])
            except (RuntimeError, FileNotFoundError) as error:
                print(error, flush=True)
                failures.append((phase, options))
                return False
            comparisons += 1
            changed = sorted(key for key in got.keys() | want.keys() if want.get(key) != got.get(key))
            print(json.dumps({"phase": phase, "options": options, "entries": len(want),
                              "differences": changed[:25]}), flush=True)
            if changed:
                if len(failures) < 3:
                    for key in changed[:5]:
                        print(key, "npm", want.get(key), "mod", got.get(key))
                    for before, after in [(npm_lock, mod_lock), (npm_hidden, mod_hidden)]:
                        delta = difflib.unified_diff(before.decode().splitlines(), after.decode().splitlines(),
                                                     fromfile="npm", tofile="mod")
                        print("\n".join(itertools.islice(delta, 120)))
                failures.append((phase, options))
            return not changed

        cases = [[f"--omit={k}" for k in keys] for n in range(4)
                 for keys in itertools.combinations(FLAGS[:3], n)]
        cases += [cases[-1] + ["--include=" + k] for k in FLAGS[:3]]
        linked = "--install-strategy=linked"
        cases += [[linked, *options] for options in cases]
        # Scope the physical linked diff while retaining npm's full ideal
        # graph in the public lockfile. Check both root-inclusion policies.
        for extra in ([], ["--include-workspace-root"]):
            selected = [linked, "--workspace=beta", *extra]
            cases.append(selected)
            cases.extend([*selected, f"--omit={kind}"] for kind in FLAGS[:3])
        cases.append([linked, "--workspaces=false"])
        for action in ("ci", "install"):
            for options in cases:
                with tempfile.TemporaryDirectory(dir=root) as trial:
                    pair = [prepare(Path(trial) / name) for name in ("expected", "actual")]
                    compare(action, options, pair, action)

        # Give both commands the same npm installation, including real
        # workspace links. The untracked packages are absent from both seed locks.
        extras = ("node_modules/root-extra", "packages/beta/node_modules/member-extra")
        selections = [[], ["--workspace=beta"], ["--workspace=beta", "--include-workspace-root"]]
        for selection, omission in itertools.product(selections, [[], ["--omit=dev"]]):
            options = selection + omission
            with tempfile.TemporaryDirectory(dir=root) as trial:
                pair = [prepare(Path(trial) / name) for name in ("expected", "actual")]
                for project, _ in pair:
                    shutil.copytree(source, project, dirs_exist_ok=True, symlinks=True)
                    for location in extras:
                        directory = project / location
                        directory.mkdir()
                        manifest = {"name": directory.name, "version": VERSION}
                        (directory / "package.json").write_text(json.dumps(manifest))
                compare("prune", options, pair, "workspace prune")
                oracle_project = pair[0][0]
                assert not (oracle_project / extras[1]).exists()
                assert (oracle_project / extras[0]).is_dir() == ("--workspace=beta" in options)
                assert (oracle_project / NESTED / "package.json").is_file()

        # Disabled workspace members lose their links and private packages.
        # The directories backing the links stay outside the removal set.
        for options in (["--workspaces=false"], ["--workspaces=false", "--omit=dev"]):
            with tempfile.TemporaryDirectory(dir=root) as trial:
                pair = [prepare(Path(trial) / name) for name in ("expected", "actual")]
                for project, _ in pair:
                    shutil.copytree(source, project, dirs_exist_ok=True, symlinks=True)
                if not compare("prune", options, pair, "prune without workspaces"):
                    # compare records the failure for the final summary. Keep
                    # running the other cases on their independent projects.
                    continue
                for project, _ in pair:
                    assert (project / "node_modules/shared-prod/package.json").is_file()
                    assert (project / "node_modules/dev-parent").is_dir() == ("--omit=dev" not in options)
                    for member in ("alpha", "beta"):
                        assert not (project / "node_modules" / member).is_symlink()
                        assert (project / "packages" / member / "package.json").is_file()
                    for path in [NESTED, "node_modules/ws-dev", "node_modules/peer-only"]:
                        assert not (project / path).exists(), path

        # Change omission policy without resetting the installed store,
        # lockfiles or cache. Stop this chain if the starting trees diverge.
        pair = [prepare(root / name) for name in ("npm-replay", "mod-replay")]
        for omit in [(), ("peer",), ("peer", "optional"), ("dev",), FLAGS[:3], (), ()]:
            options = [linked, *("--omit=" + key for key in omit)]
            if not compare("install", options, pair, "linked replay"):
                break
        else:
            # Preserve existing root links when a workspace consumes the same
            # store package. The preceding chain ended at a full linked install.
            for extra in ([], ["--include-workspace-root"]):
                options = [linked, "--workspace=beta", *extra]
                if not compare("install", options, pair, "linked workspace replay"):
                    break
                for project, _ in pair:
                    for name in ("mixed", "shared-peer", "shared-prod"):
                        link = project / "node_modules" / name
                        assert link.is_symlink() and link.is_dir(), link
        # Exercise include precedence on an installed tree in both argument
        # orders. Restore all three classes before repeating the initial state.
        omit_all = ["--omit=" + key for key in FLAGS[:3]]
        includes = [["--include=" + key for key in keys]
                    for keys in itertools.combinations(FLAGS[:3], 2)]
        includes.append(["--include=" + key for key in FLAGS[:3]])
        for layout in ([], [linked]):
            with tempfile.TemporaryDirectory(dir=root) as trial:
                pair = [prepare(Path(trial) / name) for name in ("expected", "actual")]
                replay = [omit_all]
                for selected in includes:
                    replay.extend([selected + omit_all, omit_all + selected])
                replay += [omit_all, []]
                previous = None
                for index, options in enumerate(replay):
                    if not compare("install", layout + options, pair, f"include replay {index}"):
                        break
                    oracle = TREE["snapshot"](pair[0][0])
                    if 0 < index <= 2 * len(includes) and index % 2 == 0:
                        assert oracle == previous, (layout, index, "include precedence")
                    previous = oracle

        # Replay manifest edits under a fixed omit policy. The registry is
        # already stopped and each chain starts with its own warm cache.
        extra = dict(ALPHA, dependencies=deps("beta", "shared-prod"))
        removed = {k: v for k, v in ALPHA.items() if k != "dependencies"}
        promoted = {k: v for k, v in BETA.items() if k != "devDependencies"}
        promoted["dependencies"] = {**BETA["dependencies"], **deps("ws-dev")}
        chains = {
            "registry link": [(ALPHA, BETA), (extra, BETA), (ALPHA, BETA)],
            "workspace link": [(ALPHA, BETA), (removed, BETA), (ALPHA, BETA)],
            "dev promotion": [(ALPHA, BETA), (ALPHA, promoted), (ALPHA, BETA)],
        }
        for label, chain in chains.items():
            with tempfile.TemporaryDirectory(dir=root) as trial:
                pair = [prepare(Path(trial) / name) for name in ("expected", "actual")]
                for index, edits in enumerate(chain):
                    for project, _ in pair:
                        for manifest in edits:
                            path = project / "packages" / manifest["name"] / "package.json"
                            path.write_text(json.dumps(manifest))
                    phase = f"{label} step {index}"
                    if not compare("install", [linked, "--omit=dev"], pair, phase, edits):
                        break

        comparisons += compare_cycles(root, npm, binary, root / "cycle-seed", common, env, fixtures)
        if failures:
            raise SystemExit(f"Workspace flag comparison failed in {len(failures)} cases: {failures}")
        print(f"Matched {comparisons} complete offline trees and public and hidden locks")


if __name__ == "__main__":
    main()
