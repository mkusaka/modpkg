"""Compare workspace Git installs and pinned replay against local npm 12.2.3."""
import difflib
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile


TREE = runpy.run_path(str(Path(__file__).with_name("tree-parity.py")))
MEMBER = "packages/member/package.json"
LOCK = "package-lock.json"
HIDDEN = TREE["HIDDEN"]
FILES = {
    "package.json": b'{"name":"demo","version":"1.0.0","files":["index.js","lib"]}\n',
    "index.js": b"module.exports = 1\n",
    "lib/data.json": b'{"source":"fixture"}\n',
}


def environment(home):
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "COMSPEC", "PATHEXT",
                                            "TMPDIR", "TEMP", "TMP") if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), npm_config_update_notifier="false",
               npm_config_userconfig=str(home / "user.npmrc"),
               npm_config_globalconfig=str(home / "global.npmrc"),
               npm_config_fetch_retries="0", npm_config_fetch_timeout="5000",
               GIT_CONFIG_NOSYSTEM="1", GIT_ALLOW_PROTOCOL="file", GIT_TERMINAL_PROMPT="0")
    return env


def git(repo, *args):
    return subprocess.run(
        ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
         "-c", "commit.gpgSign=false", "-c", "core.autocrlf=false", *args],
        cwd=repo, env=environment(repo.parent), check=True, timeout=15,
        stdout=subprocess.PIPE, text=True,
    ).stdout.strip()


def seed(repo):
    repo.mkdir()
    git(repo, "init", "--quiet", "--template=")
    for name, contents in FILES.items():
        (repo / name).parent.mkdir(parents=True, exist_ok=True)
        (repo / name).write_bytes(contents)
    (repo / "excluded.txt").write_bytes(b"tracked but not packed\n")
    git(repo, "add", "--force", ".")
    git(repo, "commit", "-qm", "initial fixture")
    return git(repo, "rev-parse", "HEAD")


def snapshot(project, url):
    entries = TREE["snapshot"](project)
    data = {name: (project / name).read_bytes()
            for name in ("package.json", MEMBER, LOCK, HIDDEN)}
    member = project / MEMBER
    assert member.is_file() and not member.is_symlink()
    entries[MEMBER] = (oct(member.lstat().st_mode), hashlib.sha256(data[MEMBER]).hexdigest())
    assert "dependencies" not in json.loads(data["package.json"])
    assert json.loads(data[MEMBER])["dependencies"] == {"demo": url}
    packages = json.loads(data[LOCK])["packages"]
    assert "dependencies" not in packages[""]
    assert packages["packages/member"]["dependencies"] == {"demo": url}
    for key in (LOCK, HIDDEN):
        node = json.loads(data[key])["packages"]["node_modules/demo"]
        assert node["resolved"] == url, node
    modules = project / "node_modules"
    assert (modules / "member").samefile(member.parent)
    for name, contents in FILES.items():
        assert (modules / "demo" / name).read_bytes() == contents
    for name in ("excluded.txt", ".git"):
        assert not (modules / "demo" / name).exists()
    return entries, data


def run(root, label, command, action, url):
    # Preserve identical paths even on systems using absolute workspace links.
    home = root / label
    project = root / "project"
    if action == "install":
        home.mkdir()
        (project / MEMBER).parent.mkdir(parents=True)
        (project / "package.json").write_bytes(
            b'{"name":"app","version":"1.0.0","workspaces":["packages/*"]}\n'
        )
        (project / MEMBER).write_bytes(b'{\n  "name": "member",\n  "version": "1.0.0"\n}\n')
        args = ["--allow-git=all", "-w", "member", url]
    else:
        (home / "saved").rename(project)
        args = ["--allow-git=root"]
    result = subprocess.run(
        [*command, action, "--cache", home / "cache", "--registry=http://127.0.0.1:1/",
         "--no-fund", "--no-audit", "--ignore-scripts", *args],
        cwd=project, env=environment(home), timeout=45, capture_output=True,
    )
    if result.returncode:
        raise RuntimeError(f"{label} {action}: {result.stderr[:1500]!r}")
    state = snapshot(project, url)
    shutil.rmtree(project / "node_modules")
    project.rename(home / "saved")
    return state


def main():
    binary, oracle = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
    metadata = json.loads((oracle.parent.parent / "package.json").read_bytes())
    assert (metadata["name"], metadata["version"]) == ("npm", "12.2.3")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        repo = root / "fixture"
        sha = seed(repo)
        url = f"git+{repo.as_uri()}#{sha}"
        npm, native = {}, {}
        for action in ("install", "ci"):
            if action == "ci":
                (repo / "index.js").write_bytes(b"module.exports = 2\n")
                git(repo, "commit", "-qam", "advance HEAD")
                assert git(repo, "rev-parse", "HEAD") != sha
            npm[action] = run(root, "npm", ["node", oracle], action, url)
            native[action] = run(root, "mod", [binary], action, url)
        for states in (npm, native):
            for name in ("package.json", MEMBER, LOCK):
                assert states["ci"][1][name] == states["install"][1][name], name
    differences = []
    for action in ("install", "ci"):
        expected, left = npm[action]
        actual, right = native[action]
        changed = sorted(key for key in expected.keys() | actual.keys()
                         if expected.get(key) != actual.get(key))
        for key in left:
            if left[key] != right[key]:
                differences.extend(difflib.unified_diff(
                    left[key].decode().splitlines(keepends=True),
                    right[key].decode().splitlines(keepends=True),
                    f"npm/{action}/{key}", f"mod/{action}/{key}"))
        if changed:
            differences.append(f"{action} differing paths: {changed}\n")
        else:
            print(f"Workspace Git {action}: {len(actual)} entries match including both locks")
    if differences:
        raise SystemExit("".join(differences))


if __name__ == "__main__":
    main()
