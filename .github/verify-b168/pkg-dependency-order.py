#!/usr/bin/env python3
"""Strict opt-in ordinary npm pkg dependency-map ordering replay.

Source-only harness prepared against d1deb3d1. No installs, lifecycle scripts,
registry/network operations or credentials. All changed files are in new private
disposable directories. Only successful read/write controls are included.
"""
import argparse
import base64
import hashlib
import json
import os
import pathlib
import re
import stat
import subprocess
import time

SOURCE = "d1deb3d19fb8c5035c3bedd9b4c68ffd76112bf4d12e308fafc503dfbb358b10"
NPM_SOURCE = "7acc37758c66bd6c7fb04d80e21b61c2e886a71a"
NPM_CLI_SHA = "8e5f6f3429f8cdbe693cdc29904e9d5a7b127a494bd15c804bd54c7403bfcbe7"
UPDATE_DEPS_SHA = "3585272de6bc9da718f06c486b8a975c32959b7c4ac46ff7ba76ce400d6b053f"
NAME_VALIDATOR_SHA = "192644713adf00fa530905f1bd598b14c83644b4e4819a809e472cf6c6eb12f3"
TYPES = ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies")
# All are ordinary ASCII lowercase npm names; no leading . or _, reserved
# names, invalid scope, URL, path, special config or prototype-like keys.
VALID_NAME = re.compile(r"^(?:@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*$")
GENERIC = {"ordinary-a": "dash", "ordinary.a": "dot", "ordinary_a": "underscore"}
PUNCT = ("ordinary-a", "ordinary.a", "ordinary_a", "ordinaryb")
SCOPED = ("@fixture/ordinary-a", "@fixture/ordinary.a", "@fixture/ordinary_a", "@fixture/ordinaryb")
PLAIN = ("ordinarya", "ordinaryb", "ordinaryc")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def record_data(data):
    return {"size": len(data), "sha256": sha(data), "base64": base64.b64encode(data).decode("ascii")}


def ordered_map(names, prefix=""):
    out = {}
    for raw in names:
        # Keep names distinct between groups, even when all four maps present.
        name = raw
        if prefix:
            name = raw.replace("ordinary", prefix + "-ordinary")
        assert VALID_NAME.fullmatch(name), name
        out[name] = "1.0.0"
    return out


def manifest(name, deps):
    result = {"name": name, "version": "1.0.0", "description": "before",
              "private": True, "ordinaryData": GENERIC.copy(), "untouched": "keep"}
    for field, value in deps.items():
        result[field] = value
    return result


def write_json(path, value, indentation=2, newline="\n"):
    path.parent.mkdir(parents=True, exist_ok=True)
    data = (json.dumps(value, ensure_ascii=False, indent=indentation) + "\n").replace("\n", newline).encode()
    path.write_bytes(data)
    path.chmod(0o640)


def seed(root, *, maps, workspace=False, indentation=2, newline="\n"):
    name = "ordinary-root"
    root.mkdir(mode=0o700)
    if workspace:
        value = manifest(name, {})
        value["workspaces"] = ["packages/work"]
        write_json(root / "package.json", value)
        target = root / "packages/work/package.json"
        write_json(target, manifest("ordinary-work", maps), indentation, newline)
    else:
        target = root / "package.json"
        write_json(target, manifest(name, maps), indentation, newline)
    write_json(root / "package-lock.json", {"name": name, "version": "1.0.0", "lockfileVersion": 3,
                                            "requires": True, "packages": {"": {"name": name, "version": "1.0.0"}}})
    write_json(root / "node_modules/.package-lock.json", {"name": name, "version": "1.0.0",
                                                           "lockfileVersion": 3, "requires": True, "packages": {}})
    side = root / "node_modules/retained/data.txt"
    side.parent.mkdir(parents=True)
    side.write_bytes(b"unchanged ordinary payload\n")
    side.chmod(0o640)
    return target.relative_to(root).as_posix()


def snapshot(root):
    out = {}
    for path in sorted(root.rglob("*")):
        rel = path.relative_to(root).as_posix()
        mode = path.lstat().st_mode
        if stat.S_ISREG(mode):
            out[rel] = {"mode": stat.S_IMODE(mode), "type": "file", **record_data(path.read_bytes())}
        elif stat.S_ISDIR(mode):
            out[rel] = {"mode": stat.S_IMODE(mode), "type": "directory"}
        else:
            raise RuntimeError(f"non-ordinary fixture output: {rel}")
    return out


def run(command, root, env, args):
    out = subprocess.run([*command, *args], cwd=root, env=env, stdin=subprocess.DEVNULL,
                         capture_output=True, timeout=20, check=False)
    return {"argv": args, "status": out.returncode, "stdout": record_data(out.stdout),
            "stderr": record_data(out.stderr)}


def unchanged_except(before, after, permitted):
    return set(before) == set(after) and all(before[key] == after[key] for key in before if key not in permitted)


def environment(home, node):
    home.mkdir(mode=0o700)
    # No inherited credentials, npmrc, proxies, package managers, or script env.
    # Commands are metadata-only; offline is additionally explicit.
    return {
        "HOME": str(home), "USERPROFILE": str(home), "PATH": str(node.parent) + ":/usr/bin:/bin",
        "LC_ALL": "C.UTF-8", "TZ": "UTC", "TERM": "dumb", "NO_COLOR": "1",
        "npm_config_offline": "true", "npm_config_ignore_scripts": "true",
        "npm_config_audit": "false", "npm_config_fund": "false",
        "npm_config_update_notifier": "false", "npm_config_color": "false",
        "npm_config_userconfig": str(home / "nonexistent-user.npmrc"),
        "npm_config_globalconfig": str(home / "nonexistent-global.npmrc"),
        "npm_config_cache": str(home / "cache"), "npm_config_prefix": str(home / "prefix"),
    }


def cases():
    # Existing dependency objects and a metadata edit are distinct from JSON
    # parse/property-order behavior in an unrelated ordinaryData object.
    allmaps = {k: ordered_map(PUNCT, f"group{i}") for i, k in enumerate(TYPES)}
    scopedmaps = {k: ordered_map(SCOPED, f"group{i}") for i, k in enumerate(TYPES)}
    generated = json.dumps(ordered_map(PUNCT), separators=(",", ":"))
    return [
        ("plain-control", {"dependencies": ordered_map(PLAIN)}, False, 2, "\n",
         [["pkg", "set", "description=ordinary control"]]),
        ("new-prod-map", {}, False, 2, "\n",
         [["pkg", "set", "--json", "dependencies=" + generated]]),
        ("existing-all-maps", allmaps, False, 2, "\n",
         [["pkg", "set", "description=ordinary edit"]]),
        ("existing-all-maps-delete", allmaps, False, 2, "\n",
         [["pkg", "delete", "untouched"]]),
        ("scoped-deps", scopedmaps, False, 2, "\n",
         [["pkg", "set", "description=ordinary scoped"]]),
        ("workspace-selected-crlf-tabs", allmaps, True, "\t", "\r\n",
         [["pkg", "set", "description=workspace edit", "-w", "ordinary-work"],
          ["pkg", "delete", "untouched", "-w", "ordinary-work"]]),
        ("read-only-no-sort", allmaps, False, 2, "\n",
         []),
    ]


def checked_file(path, expected):
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if digest != expected:
        raise SystemExit(f"SHA256 mismatch: {path}")
    return {"basename": path.name, "sha256": expected, "size": path.stat().st_size}


def read_manifest(state, path):
    return json.loads(base64.b64decode(state[path]["base64"]))


def edit_controls(before, after, path, args):
    prior = read_manifest(before, path)
    next_value = read_manifest(after, path)
    mode_unchanged = before[path]["mode"] == after[path]["mode"]
    generic_unchanged = list(prior["ordinaryData"].items()) == list(next_value["ordinaryData"].items())
    # Confirm edits were actually exercised, not just matching no-op commands.
    if args[1] == "delete":
        performed = "untouched" not in next_value and "untouched" in prior
    elif any(arg.startswith("description=") for arg in args[2:]):
        expected = next(arg.split("=", 1)[1] for arg in args[2:] if arg.startswith("description="))
        performed = next_value["description"] == expected and prior["description"] != expected
    else:
        expected = json.loads(next(arg.split("=", 1)[1] for arg in args[2:] if arg.startswith("dependencies=")))
        performed = next_value["dependencies"] == expected and prior.get("dependencies") != expected
    # Ordering within the dependency objects is the only allowed unrequested
    # semantic difference; no top-level unrelated keys or values may change.
    untouched = {k: v for k, v in prior.items() if k not in TYPES and k not in {"description", "untouched"}}
    remain = {k: v for k, v in next_value.items() if k not in TYPES and k not in {"description", "untouched"}}
    return mode_unchanged and generic_unchanged and performed and untouched == remain


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new disposable directory")
    parser.add_argument("--native", type=pathlib.Path, required=True)
    parser.add_argument("--native-sha256", required=True)
    parser.add_argument("--node", type=pathlib.Path, required=True)
    parser.add_argument("--node-sha256", required=True)
    parser.add_argument("--npm-cli", type=pathlib.Path, required=True)
    args = parser.parse_args()
    # Before any invocation pin exact immutable inputs. All paths can be
    # explicit absolute commands; never substitute a system npm.
    native, node, npm_cli = (p.resolve(strict=True) for p in (args.native, args.node, args.npm_cli))
    out = args.out.resolve()
    out.mkdir(mode=0o700, exist_ok=False)
    identities = {k: checked_file(p, h) for k, p, h in (
        ("native", native, args.native_sha256), ("node", node, args.node_sha256),
        ("npm_cli", npm_cli, NPM_CLI_SHA))}
    pkg_dir = npm_cli.parent.parent
    package = json.loads((pkg_dir / "package.json").read_text())
    if package.get("name") != "npm" or package.get("version") != "12.2.3":
        raise SystemExit("expected pinned npm 12.2.3 distribution")
    order_source = pkg_dir / "node_modules/@npmcli/package-json/lib/update-dependencies.js"
    validator = pkg_dir / "node_modules/validate-npm-package-name/lib/index.js"
    identities["npm_package_json_update_dependencies"] = checked_file(order_source, UPDATE_DEPS_SHA)
    identities["npm_package_name_validator"] = checked_file(validator, NAME_VALIDATOR_SHA)
    all_names = sorted({key for _, maps, *_ in cases() for deps in maps.values() for key in deps} |
                       set(PUNCT) | set(SCOPED) | set(PLAIN) | {"ordinary-root", "ordinary-work"})
    validator_home = environment(out / "validator-home", node)
    validate_source = "const v=require(process.argv[1]); console.log(JSON.stringify(Object.fromEntries(process.argv.slice(2).map(x=>[x,v(x)]))))"
    v_result = subprocess.run([str(node), "-e", validate_source, str(validator), *all_names], env=validator_home,
                              cwd=out, stdin=subprocess.DEVNULL, capture_output=True, timeout=10, check=False)
    if v_result.returncode != 0 or v_result.stderr:
        raise SystemExit("pinned package name validator failed")
    valid = json.loads(v_result.stdout)
    if set(valid) != set(all_names) or not all(v["validForNewPackages"] and v["validForOldPackages"] for v in valid.values()):
        raise SystemExit("fixture includes a nonordinary npm package name")
    identities["npm_validated_names"] = valid
    command = {"npm": (str(node), str(npm_cli)), "native": (str(native),)}
    results = []
    began = time.monotonic()
    for name, maps, workspace, indentation, newline, steps in cases():
        root = out / name
        root.mkdir(mode=0o700)
        arms = {}
        for label in ("npm", "native"):
            project = root / label
            target = seed(project, maps=maps, workspace=workspace, indentation=indentation, newline=newline)
            env = environment(root / (label + "-home"), node)
            initial = snapshot(project)
            get = ["pkg", "get", "--json", "dependencies", "devDependencies",
                   "optionalDependencies", "peerDependencies", "ordinaryData"]
            if workspace:
                get += ["-w", "ordinary-work"]
            observations = []
            before_get = snapshot(project)
            observations.append({"phase": "initial-get", "process": run(command[label], project, env, get),
                                 "after": snapshot(project)})
            if before_get != observations[-1]["after"]:
                raise RuntimeError("read-only initial pkg get mutated state")
            for step in steps:
                before = snapshot(project)
                observation = {"phase": "write", "process": run(command[label], project, env, step),
                               "after": snapshot(project)}
                observation["unchanged_others"] = unchanged_except(before, observation["after"], {target})
                observation["edit_controls"] = observation["process"]["status"] == 0 and edit_controls(
                    before, observation["after"], target, step)
                observations.append(observation)
            before_get = snapshot(project)
            observations.append({"phase": "final-get", "process": run(command[label], project, env, get),
                                 "after": snapshot(project)})
            if before_get != observations[-1]["after"]:
                raise RuntimeError("read-only final pkg get mutated state")
            arms[label] = {"initial": initial, "target": target, "observations": observations}
        a, b = arms["npm"], arms["native"]
        if a["initial"] != b["initial"] or a["target"] != b["target"]:
            raise RuntimeError(f"fixture seed differs: {name}")
        paired = list(zip(a["observations"], b["observations"], strict=True))
        expected_statuses = all(x["process"]["status"] == 0 for x in a["observations"])
        safe = all(x.get("unchanged_others", True) and y.get("unchanged_others", True) and
                   x.get("edit_controls", True) and y.get("edit_controls", True) for x, y in paired)
        raw_equal = all(x == y and x["process"]["status"] == y["process"]["status"] == 0 for x, y in paired)
        qualified = expected_statuses and safe and raw_equal
        result = {"name": name, "npm_all_success": expected_statuses, "unrelated_state_unchanged": safe,
                  "matched": qualified, "arms": arms}
        results.append(result)
        # Preserve each result as soon as the bounded case completes.
        (root / "receipt.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps({"name": name, "matched": qualified, "npm_all_success": expected_statuses,
                          "unrelated_state_unchanged": safe}), flush=True)
    summary = {"source_hypothesis": SOURCE, "npm_source": NPM_SOURCE, "identities": identities,
               "rows": len(results), "matched": sum(r["matched"] for r in results),
               "seconds": time.monotonic() - began, "results": results}
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    return 0 if all(r["matched"] for r in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
