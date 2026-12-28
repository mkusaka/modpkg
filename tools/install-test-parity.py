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
                     e.npm_config_dry_run, process.argv.slice(2),
                     require('path').relative(e.INIT_CWD, process.cwd())]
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
        assert observed == [["project", name, event, "true", [], ""] for event in scripts], observed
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
        for cwd, selectors, relative in ((project, ["-w", "member"], "member"), (member, [], "")):
            invoke(cwd, alias, *selectors, "--ignore-scripts")
            assert not (project / "events").exists()
            observed = events(member)
            assert observed == [["member", name, "test", None, [], relative]], observed
            results.append((observed, (project / "package-lock.json").read_bytes(),
                            (project / "node_modules/.package-lock.json").read_bytes()))
    modules = plain / "node_modules"
    modules.mkdir(exist_ok=True)
    marker = modules / "marker"
    marker.write_bytes(b"kept")
    hidden = modules / ".package-lock.json"
    hidden.write_bytes(b'{"lockfileVersion":3,"packages":{}}')
    for alias, override, flags in (
        ("ci", {"npm_config_global": "true"}, []),
        ("cit", {"npm_config_location": "global"}, []),
        ("clean-install-test", {}, ["-g"]),
    ):
        out = subprocess.run([*command, alias, "--silent", "--json", "--no-audit", *flags],
                             cwd=plain, env={**env, **override}, capture_output=True, timeout=20)
        assert out.returncode == 1 and not out.stderr, out
        label = "npm" if len(command) == 2 else "mod"
        assert json.loads(out.stdout) == {"error": {
            "code": "ECIGLOBAL", "summary": f"`{label} ci` does not work for global packages",
            "detail": "",
        }}, out
        assert marker.read_bytes() == b"kept" and not (plain / "events").exists()
        assert hidden.read_bytes() == b'{"lockfileVersion":3,"packages":{}}'
        assert (plain / "package-lock.json").read_bytes() == lock
    for explicit in (False, True):
        case = root / ("explicit" if explicit else "inherited")
        prefix, cwd = case / "prefix", case / "project"
        for directory, name in ((prefix, "store"), (cwd, "local-project")):
            directory.mkdir(parents=True)
            (directory / "package.json").write_text(
                json.dumps(dict(manifest, name=name, scripts=scripts)))
            (directory / "probe.cjs").write_text("""
                const e = process.env
                const row = [e.npm_command, e.npm_config_global, e.npm_package_name,
                             require('path').relative(e.npm_config_global_prefix, e.EXPECTED_PREFIX)]
                require('fs').writeFileSync('global-event', JSON.stringify(row))
            """)
        inherited = case / "unused" if explicit else prefix
        settings = dict(env, npm_config_prefix=str(inherited), PREFIX=str(inherited),
                        EXPECTED_PREFIX=str(prefix))
        args = ["it", "-g", "--offline", "--ignore-scripts", "--silent", "--no-audit", "--no-fund"]
        if explicit:
            args.extend(["--prefix", str(prefix)])
        out = subprocess.run([*command, *args], cwd=cwd, env=settings,
                             timeout=20, capture_output=True)
        assert out.returncode == 0 and not out.stdout and not out.stderr, out
        chosen, other = (prefix, cwd) if explicit else (cwd, prefix)
        row = json.loads((chosen / "global-event").read_text())
        assert row == ["install-test", "true", "store" if explicit else "local-project", ""], row
        assert not (other / "global-event").exists() and not (case / "unused").exists()
        modules = (prefix if os.name == "nt" else prefix / "lib") / "node_modules"
        assert (modules / "local-project").samefile(cwd)
        assert not (cwd / "node_modules").exists() and not (cwd / "package-lock.json").exists()
        results.append(row)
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
