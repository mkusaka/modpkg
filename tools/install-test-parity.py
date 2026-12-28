"""Compare composite lifecycle dispatch and lockfiles with pinned npm offline."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def exercise(root, command):
    home = root / "home"
    home.mkdir(parents=True)
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "ComSpec", "PATHEXT")
           if key in os.environ}
    env.update(HOME=str(home), USERPROFILE=str(home), npm_config_cache=str(home / "cache"),
               npm_config_offline="true", npm_config_update_notifier="false")
    scripts = {event: "node probe.cjs" for event in ("pretest", "test", "posttest")}
    probe = """
        const e = process.env
        const row = [e.npm_package_name, e.npm_command, e.npm_lifecycle_event,
                     e.npm_config_dry_run, process.argv.slice(2)]
        require("fs").appendFileSync("events", JSON.stringify(row) + "\\n")
    """
    manifest = {"name": "project", "version": "1.0.0"}

    def invoke(cwd, *args):
        out = subprocess.run([*command, *args, "--silent", "--offline", "--no-fund", "--no-audit"],
                             cwd=cwd, env=env, capture_output=True, timeout=30)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out

    def events(cwd):
        rows = (cwd / "events").read_bytes()
        (cwd / "events").unlink()
        return [json.loads(line) for line in rows.splitlines()]

    results = []
    plain = root / "plain"
    plain.mkdir()
    (plain / "probe.cjs").write_text(probe)
    (plain / "package.json").write_text(json.dumps(dict(manifest, scripts=scripts)))
    lock = json.dumps({**manifest, "lockfileVersion": 3, "packages": {"": manifest}}).encode()
    (plain / "package-lock.json").write_bytes(lock)
    for alias, name in (("it", "install-test"), ("cit", "install-ci-test")):
        invoke(plain, alias, "--dry-run")
        observed = events(plain)
        assert observed == [["project", name, event, "true", []] for event in scripts], observed
        assert (plain / "package-lock.json").read_bytes() == lock
        assert not (plain / "node_modules").exists()
        results.append(observed)

    project = root / "monorepo"
    member = project / "member"
    member.mkdir(parents=True)
    (project / "package.json").write_text(
        json.dumps(dict(manifest, workspaces=["member"], scripts=scripts)))
    (member / "package.json").write_text(
        json.dumps(dict(manifest, name="member", scripts=scripts)))
    for directory in (project, member):
        (directory / "probe.cjs").write_text(probe)
    for alias, name in (("it", "install-test"), ("cit", "install-ci-test")):
        invoke(project, alias, "-w", "member", "--ignore-scripts")
        assert not (project / "events").exists()
        observed = events(member)
        assert observed == [["member", name, "test", None, []]], observed
        results.append((observed, (project / "package-lock.json").read_bytes(),
                        (project / "node_modules/.package-lock.json").read_bytes()))
    return results


def main():
    mod = [str(Path(sys.argv[1]).resolve(strict=True))]
    npm = ["node", str(Path(sys.argv[2]).resolve(strict=True))]
    assert subprocess.check_output([*npm, "--version"], text=True).strip() == "12.2.3"
    with tempfile.TemporaryDirectory() as temp:
        expected = exercise(Path(temp) / "npm", npm)
        actual = exercise(Path(temp) / "mod", mod)
        assert actual == expected, (actual, expected)
    print("Matched npm it/cit script targets, lifecycle environments, public and hidden locks")


if __name__ == "__main__":
    main()
