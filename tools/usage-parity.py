"""Check the npm reference portion of each native command's --usage output."""
import difflib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(binary, oracle, root):
    env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
               npm_config_offline="true", npm_config_update_notifier="false",
               npm_config_registry="http://127.0.0.1:1/", npm_config_cache=str(root / ".cache"))
    (root / "package.json").write_text('{"name":"usage-fixture","private":true}')
    source = oracle.parents[1] / "lib/utils/cmd-list.js"
    script = """
        const {commands, aliases} = require(process.argv[1])
        console.log(JSON.stringify([commands, Object.keys(aliases)]))
    """
    commands, aliases = json.loads(subprocess.check_output(
        ["node", "-e", script, str(source)], cwd=root, env=env, timeout=15))
    if not commands or not aliases or len(set(commands)) != len(commands):
        raise ValueError("Invalid pinned command inventory")
    notice = "\nnpm reference options are shown above. Native support is partial.\n"

    def run(args):
        return subprocess.run(args, cwd=root, env=env, capture_output=True, timeout=30, text=True)

    failed = []
    names = commands + aliases
    for name in names:
        npm = run(["node", oracle, name, "--usage"])
        native = run([binary, name, "--usage"])
        # Only rename command invocations. Keep option order, aliases, default
        # values, documentation URLs, line wrapping and whitespace intact.
        expected = npm.stdout.replace("\nnpm ", "\nmod ").replace('"npm ', '"mod ').replace("`npm ", "`mod ")
        reference, marker, _ = native.stdout.partition(notice)
        if (npm.returncode or native.returncode or not marker or not expected
                or reference != expected or native.stderr != npm.stderr):
            failed.append(name)
            print(name, "exit", npm.returncode, native.returncode, "notice", bool(marker))
            for stream, left, right in (("stdout", expected, reference), ("stderr", npm.stderr, native.stderr)):
                print("".join(difflib.unified_diff(left.splitlines(True), right.splitlines(True),
                                                   f"npm/{stream}", f"mod/{stream}", n=1)))
    if failed:
        raise SystemExit(f"Usage differs for {len(failed)}/{len(names)} commands: {failed}")
    print(f"Matched pinned npm usage for {len(commands)} commands and {len(aliases)} aliases before native guidance")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(directory))
