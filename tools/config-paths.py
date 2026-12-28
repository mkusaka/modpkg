"""Check exact, native paths with npm on the current host platform."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def compare(root, mod, oracle):
    project = root / "project"
    home = root / "home"
    home.mkdir(parents=True)
    project.mkdir()
    (project / "package.json").write_text("{}")
    env = {key: os.environ[key] for key in ("PATH", "SYSTEMROOT", "COMSPEC", "TEMP", "TMP")
           if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), npm_config_offline="true",
               npm_config_update_notifier="false")

    def query(fields, options, expected):
        for command in (oracle, mod):
            out = subprocess.run([*command, "config", "get", *fields, *options],
                                 cwd=project, env=env, capture_output=True, text=True, timeout=15)
            assert (out.returncode, out.stdout, out.stderr) == (0, expected, ""), (out, expected)

    bases = [("./missing/../", project), ("~/missing/../", home), ("../missing/../", root)]
    if os.name == "nt":
        bases.append(("~\\missing\\../", home))
    count = 0
    for key in ("cache", "cafile", "edit-dir", "global-ignore-file", "globalconfig",
                "init-module", "node-gyp", "prefix", "provenance-file", "userconfig"):
        target = key + "-target"
        for raw, base in bases:
            query([key], ["--" + key, raw + target], str(base / target) + "\n")
            count += 1
    prefix = root / "custom prefix"
    prefix.mkdir()
    fields = ["globalconfig", "global-ignore-file"]
    expected = (f"globalconfig={prefix / 'etc' / 'npmrc'}\n"
                f"global-ignore-file={prefix / 'etc' / 'npmignore'}\n")
    query(fields, ["--prefix", "../custom prefix"], expected)
    print(f"Matched npm resolution of {count} paths and two global prefix defaults", flush=True)


if __name__ == "__main__":
    npm = ["node", str(Path(sys.argv[2]).resolve())]
    if subprocess.check_output([*npm, "--version"], text=True).strip() != "12.2.3":
        raise RuntimeError("Expected npm 12.2.3")
    with tempfile.TemporaryDirectory() as tmp:
        compare(Path(tmp).resolve(), [str(Path(sys.argv[1]).resolve())], npm)
