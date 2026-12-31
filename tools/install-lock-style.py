"""Compare saved and frozen public lock bytes against offline npm 12.2.3."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


STYLES = {"two": (2, "\n"), "four": (4, "\n"), "tab": ("\t", "\n"),
          "crlf": (2, "\r\n"), "tabcrlf": ("\t", "\r\n"), "compact": (None, "")}


def encode(data, style):
    indent, newline = STYLES[style]
    text = json.dumps(data, indent=indent, separators=(",", ":") if indent is None else None)
    return (text.replace("\n", newline) + newline).encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("oracle", type=Path)
    args = parser.parse_args()
    native = [args.binary.resolve(strict=True)]
    npm = ["node", args.oracle.resolve(strict=True)]
    meta = json.loads((npm[1].parent.parent / "package.json").read_bytes())
    assert (meta["name"], meta["version"]) == ("npm", "12.2.3")
    pkg = {"name": "demo", "version": "1.0.0"}
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        env = {"PATH": os.environ["PATH"], "HOME": temp, "npm_config_fetch_retries": "0",
               "npm_config_update_notifier": "false", "npm_config_userconfig": str(root / "user"),
               "npm_config_globalconfig": str(root / "global")}
        common = ["--offline", "--ignore-scripts", "--no-audit", "--no-fund", "--silent"]

        def invoke(cmd, cwd, action, flags):
            result = subprocess.run([*cmd, action, *flags, *common, "--cache", cwd / "cache"],
                                    cwd=cwd, env=env, capture_output=True, timeout=45)
            return result

        (root / "package.json").write_bytes(encode(pkg, "two"))
        invoke(npm, root, "install", []).check_returncode()
        canonical = (root / "package-lock.json").read_bytes()
        table = json.loads(canonical)
        variants = [("canonical", canonical), ("missing-final-LF", canonical.rstrip(b"\n")),
                    ("BOM", b"\xef\xbb\xbf" + canonical),
                    ("reordered", encode(dict(reversed(list(table.items()))), "two"))]
        variants.extend((style, encode(table, style)) for style in ("compact", "four", "tab", "crlf"))
        cases = [("two", name, lock, action, []) for name, lock in variants for action in ("ci", "install")]
        controls = [("install", []), ("install", ["--no-save"]), ("install", ["--dry-run"]),
                    ("install", ["--package-lock-only"]), ("install", ["--package-lock=false"]),
                    ("install", ["--format-package-lock=false"]), ("ci", ["--package-lock-only"])]
        for manifest, style in [("two", "tabcrlf"), ("tabcrlf", "two"), ("tab", "crlf"),
                                ("compact", "four"), ("four", "compact"), ("compact", "compact")]:
            cases.extend((manifest, style, encode(table, style), action, flags) for action, flags in controls)
        failures = []
        for index, (manifest, name, lock, action, flags) in enumerate(cases):
            expected_manifest = encode(pkg, manifest)
            outputs = []
            for label, cmd in (("npm", npm), ("native", native)):
                work = root / f"{index}-{label}"
                work.mkdir()
                (work / "package.json").write_bytes(expected_manifest)
                path = work / "package-lock.json"
                path.write_bytes(lock)
                proc = invoke(cmd, work, action, flags)
                if label == "npm":
                    proc.check_returncode()
                result = path.read_bytes()
                assert json.loads(result) == table, (label, index, "public lock values changed")
                assert (work / "package.json").read_bytes() == expected_manifest
                outputs.append((proc.returncode, result))
            if outputs[0] != outputs[1]:
                failures.append((manifest, name, action, flags))
        print(f"Matched {len(cases)-len(failures)}/{len(cases)} public locks and unchanged manifests")
        if failures:
            raise SystemExit(f"Formatting differences: {failures}")


if __name__ == "__main__":
    main()
