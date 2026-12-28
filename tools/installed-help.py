"""Compare manual viewer behavior without invoking any external viewer."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def installed_help(binary, oracle, root, env):
    """Compare real viewer exits without opening any system viewer."""
    if os.name != "posix":
        return
    node = shutil.which("node")
    assert node
    package = oracle.parents[1]
    install = root / 'manuals with "quotes"'
    pages = install / "share/mod/man/man1"
    pages.mkdir(parents=True)
    tools = install / "bin"
    tools.mkdir()
    native = tools / "mod"
    try:
        os.link(binary, native)
    except OSError:
        shutil.copy2(binary, native)
    for name in ("npm-whoami.1", "npm-publish.1", "npm-unpublish.1"):
        assert (package / "man/man1" / name).is_file(), name
        (pages / name).write_text("fixture")
    isolated = dict(env, PATH=str(tools))

    def compare(args, status, signalled):
        streams = []
        for cmd in ([node, oracle], [native]):
            out = subprocess.run([*cmd, "help", *args, "--logs-max=0"], cwd=root, env=isolated,
                                 capture_output=True, text=True, timeout=20)
            assert out.returncode == status, (args, out)
            err = out.stderr.replace("npm error", "mod error") if cmd[0] == node else out.stderr
            stdout = out.stdout
            if signalled:
                directory = package / "man/man1" if cmd[0] == node else pages
                path = str(directory.resolve())
                escaped = json.dumps(path, ensure_ascii=False)[1:-1]
                if "--silent" not in args:
                    assert f"mod error command man {path}/npm-whoami.1\n" in err, err
                if "--json" in args or "--json=true" in args:
                    assert json.loads(stdout)["error"]["detail"] == f"SIGTERM\nman {path}/npm-whoami.1"
                stdout = stdout.replace(escaped, "<MAN_DIR>")
                err = err.replace(path, "<MAN_DIR>")
            streams.append((stdout, err))
        assert streams[0] == streams[1], (args, streams)

    man = tools / "man"
    for script, mode in ((None, None), ("exit 0", 0o644), ("exit 7", 0o755), ("kill -TERM $$", 0o755)):
        if script:
            man.write_text("#!/bin/sh\n" + script + "\n")
            man.chmod(mode)
        for flags in ([], ["--json"], ["--json=true"], ["--json=false"], ["--silent", "--json"]):
            compare(["--viewer=man", *flags, "whoami"], 1, script == "kill -TERM $$")

    # Both launchers can only call this recorder. It never evaluates its arguments.
    recorder = tools / "emacsclient"
    recorder.write_text('#!/bin/sh\nprintf "%s\\0" "$@" > viewer.args\n')
    recorder.chmod(0o755)
    recorded = root / "viewer.args"
    for cmd, directory in (([node, oracle], package / "man/man1"), ([native], pages)):
        recorded.unlink(missing_ok=True)
        out = subprocess.run([*cmd, "help", "--viewer=woman", "--", "?(un)publish"],
                             cwd=root, env=isolated, capture_output=True, timeout=20)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out
        argv = recorded.read_bytes().decode().split("\0")
        assert len(argv) == 3 and argv[0] == "-e" and not argv[2]
        page = str(directory / "npm-publish.1")
        literal = "'" + page + "'" if cmd[0] == node else json.dumps(page, ensure_ascii=False)
        assert argv[1] == "(woman-find-file " + literal + ")"
    recorded.unlink()
    print("Matched 20 viewer failures and checked inert optional-prefix manual arguments")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        env = dict(PATH=os.environ["PATH"], HOME=str(root), USERPROFILE=str(root),
                   npm_config_offline="true", npm_config_update_notifier="false",
                   npm_config_registry="http://127.0.0.1:1/", npm_config_cache=str(root / ".cache"))
        (root / "package.json").write_text('{"name":"manual-fixture","private":true}')
        installed_help(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), root, env)
