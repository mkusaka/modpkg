//! Executable behavior from npm/cli test/bin/{windows-shims,npm-shim}.js.
//! @modpkg/cli has one entry point. Its companion is a platform-specific
//! native package, never another npm or npx installation.
mod launcher_fixture;
use modpkg_bin_links::BinLinks;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const LAUNCHER: &str = include_str!("../../../npm/cli/bin/mod.cjs");
const MANIFEST: &str = include_str!("../../../npm/cli/package.json");

struct Fixture {
    _temp: tempfile::TempDir,
    project: PathBuf,
    bin: PathBuf,
    launcher: PathBuf,
    modules: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("test project");
        let prefix = temp.path().join("global prefix");
        let (bin, modules) = if cfg!(windows) {
            (prefix.clone(), prefix.join("node_modules"))
        } else {
            (prefix.join("bin"), prefix.join("lib/node_modules"))
        };
        let package = modules.join("@modpkg/cli");
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        let launcher = package.join(manifest["bin"]["mod"].as_str().unwrap());
        fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        fs::write(package.join("package.json"), MANIFEST).unwrap();
        launcher_fixture::install_helpers(&package);
        fs::write(&launcher, LAUNCHER).unwrap();
        BinLinks::default()
            .link(&package, &manifest, true, true, false)
            .unwrap();
        assert!(bin.join("mod").is_file());
        fs::create_dir(&project).unwrap();
        fs::write(
            project.join("package.json"),
            r#"{"name":"test","version":"1.0.0","scripts":{"test":"node args.js"}}"#,
        )
        .unwrap();
        fs::write(
            project.join("args.js"),
            "process.argv.slice(2).forEach(arg => console.log(arg))\n",
        )
        .unwrap();
        Self {
            _temp: temp,
            project,
            bin,
            launcher,
            modules,
        }
    }

    fn command(&self, executable: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new(executable.as_ref());
        let path = std::env::var_os("PATH").unwrap();
        let paths = std::iter::once(self.bin.clone()).chain(std::env::split_paths(&path));
        cmd.current_dir(&self.project)
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .env("HOME", &self.project)
            .env("USERPROFILE", &self.project)
            .env("npm_config_cache", self.project.join("cache"))
            .env("npm_config_offline", "true")
            .env("npm_config_update_notifier", "false")
            .env("npm_config_loglevel", "silent");
        cmd
    }

    fn install_native(&self) {
        // Select the package for the launcher host, including emulated Node.
        let out = self
            .command("node")
            .arg("-e")
            .arg(
                r#"
const { platform, arch } = process
const suffix = platform === 'linux'
  ? (process.report.getReport().header.glibcVersionRuntime ? '-gnu' : '-musl')
  : platform === 'win32' ? '-msvc' : ''
console.log('@modpkg/cli-' + platform + '-' + arch + suffix)
"#,
            )
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let name = String::from_utf8(out.stdout).unwrap();
        let name = name.trim();
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(
            manifest["optionalDependencies"][name],
            env!("CARGO_PKG_VERSION")
        );
        let dir = self.modules.join(name);
        fs::create_dir_all(&dir).unwrap();
        let native = dir.join(if cfg!(windows) { "mod.exe" } else { "mod" });
        let source = env!("CARGO_BIN_EXE_mod");
        if fs::hard_link(source, &native).is_err() {
            fs::copy(source, native).unwrap();
        }
    }
}

#[test]
fn missing_native_fails_without_fallback() {
    let fixture = Fixture::new();
    let out = fixture
        .command("node")
        .arg(&fixture.launcher)
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.starts_with("Missing native binary for @modpkg/cli-"),
        "{error}"
    );
    assert!(
        error
            .trim_end()
            .ends_with("Install with optional dependencies enabled.")
    );
}

fn check(mut invoke: impl FnMut(&[&str]) -> Command) {
    let mut run = |args: &[&str]| {
        let out = invoke(args).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}: {out:?}");
        assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
    };
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(run(&["--version"]).trim(), version);
    let help = run(&["help"]);
    assert!(help.starts_with(&format!("mod {version} ")), "{help}");
    assert!(help.contains("mod --version"));
    assert_eq!(run(&["test"]), "");
    assert_eq!(
        run(&[
            "test",
            "--",
            "hello",
            "-p1",
            "world",
            "-p2",
            "hello world",
            "--q1=hello",
            "world",
            "--q2=hello world",
        ]),
        "hello\n-p1\nworld\n-p2\nhello world\n--q1=hello\nworld\n--q2=hello world\n"
    );
    assert_eq!(run(&["test", "--", "a=1,b=2,c=3"]), "a=1,b=2,c=3\n");
}

#[cfg(unix)]
#[test]
fn installed_symlink() {
    let fixture = Fixture::new();
    fixture.install_native();
    check(|args| {
        let mut cmd = fixture.command(fixture.bin.join("mod"));
        cmd.args(args);
        cmd
    });
}

#[cfg(windows)]
#[test]
fn installed_cmd() {
    use std::os::windows::process::CommandExt;
    let fixture = Fixture::new();
    fixture.install_native();
    assert!(fixture.bin.join("mod.cmd").is_file());
    check(|args| {
        let mut cmd = fixture.command("cmd.exe");
        cmd.args(["/d", "/c"]).raw_arg("mod.cmd");
        for arg in args {
            // Only the fixed literals above are passed through cmd.exe.
            cmd.raw_arg(format!(r#""{arg}""#));
        }
        cmd
    });
}

#[cfg(windows)]
#[test]
fn installed_powershell() {
    let fixture = Fixture::new();
    fixture.install_native();
    let script = fixture.bin.join("mod.ps1");
    assert!(script.is_file());
    for shell in ["powershell.exe", "pwsh.exe"] {
        let probe = fixture
            .command(shell)
            .args(["-NoProfile", "-Command", "exit 0"])
            .output();
        if shell == "pwsh.exe"
            && matches!(&probe, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            continue;
        }
        assert!(probe.unwrap().status.success());
        check(|args| {
            let mut cmd = fixture.command(shell);
            let mut line = String::from("& $env:MOD_TEST_SHIM");
            for arg in args {
                line.push_str(&format!(" '{arg}'"));
            }
            cmd.env("MOD_TEST_SHIM", &script).args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &line,
            ]);
            cmd
        });
    }
}

#[cfg(windows)]
#[test]
fn installed_git_bash() {
    let Some(programs) = std::env::var_os("ProgramFiles") else {
        return;
    };
    let bash = PathBuf::from(programs).join("Git/bin/bash.exe");
    if !bash.is_file() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_native();
    let script = fixture.bin.join("mod").to_string_lossy().replace('\\', "/");
    check(|args| {
        let mut cmd = fixture.command(&bash);
        cmd.args(["--noprofile", "--norc"]).arg(&script).args(args);
        cmd
    });
}
