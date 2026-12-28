//! npm/cli test/bin/windows-shims.js:80,316, adapted to the single mod launcher.
//! npm's bundled/global npm and npx chooser has no native equivalent. Exercise
//! the shipped entry point and the shims produced by Rust BinLinks together.
#![cfg(windows)]

use modpkg_bin_links::BinLinks;
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::Builder::new()
        .prefix("shim test ")
        .tempdir()
        .unwrap();
    let root = tmp.path();
    let scope = root.join("node_modules/@modpkg");
    let cli = scope.join("cli");
    fs::create_dir_all(cli.join("bin")).unwrap();
    let manifest = include_str!("../../../npm/cli/package.json");
    fs::write(cli.join("package.json"), manifest).unwrap();
    fs::write(
        cli.join("bin/mod.cjs"),
        include_bytes!("../../../npm/cli/bin/mod.cjs"),
    )
    .unwrap();
    let pkg: serde_json::Value = serde_json::from_str(manifest).unwrap();
    let arch = Command::new("node")
        .args(["-p", "process.arch"])
        .output()
        .unwrap();
    assert!(arch.status.success(), "{arch:?}");
    let cpu = String::from_utf8(arch.stdout).unwrap();
    assert!(matches!(cpu.trim(), "arm64" | "x64"));
    let native = scope.join(format!("cli-win32-{}-msvc", cpu.trim()));
    fs::create_dir(&native).unwrap();
    let exe = native.join("mod.exe");
    let source = env!("CARGO_BIN_EXE_mod");
    if fs::hard_link(source, &exe).is_err() {
        fs::copy(source, &exe).unwrap();
    }
    let files = BinLinks::default()
        .link(&cli, &pkg, false, false, false)
        .unwrap();
    assert_eq!(files.len(), 3);
    fs::write(
        root.join("package.json"),
        r#"{"name":"test","version":"1.0.0","scripts":{"test":"node args.js"},"bin":"args.js"}"#,
    )
    .unwrap();
    fs::write(
        root.join("args.js"),
        "#!/usr/bin/env node\nfor (const arg of process.argv.slice(2)) console.log(arg)\n",
    )
    .unwrap();
    tmp
}

enum Interpreter {
    Cmd,
    PowerShell,
    Bash,
}

fn exercise(shell: Interpreter, program: &Path) {
    let program = if program.is_absolute() {
        program.to_path_buf()
    } else {
        let path = env::var_os("PATH").unwrap();
        let resolved = env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|file| file.is_file());
        let Some(file) = resolved else {
            assert!(env::var_os("GITHUB_ACTIONS").is_none(), "{program:?}");
            return;
        };
        file
    };
    let tmp = fixture();
    let root = tmp.path();
    let cache = tempfile::tempdir().unwrap();
    let inherited = env::var_os("PATH").unwrap();
    let bin = root.join("node_modules/.bin");
    let node = env::split_paths(&inherited)
        .find(|dir| dir.join("node.exe").is_file())
        .expect("Node must be on PATH");
    let system = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
    let path = env::join_paths([bin, node, system]).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let run = |args: &[&str], full: bool| {
        // Only fixed test literals enter the command. Resolve mod inside
        // the temp package and never interpolate the temporary directory.
        let mut command = Command::new(&program);
        match shell {
            Interpreter::Cmd => {
                let words = args.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>();
                command.args(["/d", "/s", "/c"]);
                command.raw_arg(format!("mod.cmd {}", words.join(" ")));
            }
            Interpreter::PowerShell => {
                let words = args.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>();
                command.args(["-NoProfile", "-NonInteractive", "-Command"]);
                command.arg(format!(
                    "& 'mod.ps1' {}; exit $LASTEXITCODE",
                    words.join(" ")
                ));
            }
            Interpreter::Bash => {
                let entry = if full {
                    r#""$PWD/node_modules/.bin/mod""#
                } else {
                    "mod"
                };
                // Git's usr/bin/bash needs its utilities on PATH without
                // sourcing a user profile or changing the working directory.
                command.args(["--noprofile", "--norc", "-c"]);
                command.arg(format!(
                    r#"export PATH="$PWD/node_modules/.bin:/usr/bin:$PATH"; {entry} "$@""#
                ));
                command.arg("bash").args(args);
            }
        }
        let output = command
            .current_dir(root)
            .env("PATH", &path)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", cache.path())
            .env("npm_config_update_notifier", "false")
            .env("npm_config_offline", "true")
            .env_remove("BASH_ENV")
            .output()
            .unwrap();
        assert!(output.status.success(), "{program:?} {args:?} {output:?}");
        assert!(output.stderr.is_empty(), "{program:?} {args:?} {output:?}");
        String::from_utf8_lossy(&output.stdout)
            .replace("\r\n", "\n")
            .trim()
            .to_owned()
    };

    let help = run(&["help"], false);
    assert!(help.starts_with(&format!("mod {version} ")));
    assert_eq!(run(&["--version"], false), version);
    assert_eq!(run(&["test", "--silent"], false), "");
    let args = [
        "hello",
        "-p1",
        "world",
        "-p2",
        "hello world",
        "--q1=hello",
        "world",
        "--q2=hello world",
    ];
    let mut test = vec!["test", "--silent", "--"];
    test.extend(args);
    assert_eq!(run(&test, false), args.join("\n"));
    let csv = "a=1,b=2,c=3";
    assert_eq!(run(&["test", "--silent", "--", csv], false), csv);
    assert_eq!(run(&["exec", "--offline", "--", ".", csv], false), csv);
    if matches!(shell, Interpreter::Bash) {
        assert_eq!(run(&["help"], true), help);
        assert_eq!(run(&["--version"], true), version);
    }
}

#[test]
fn cmd() {
    exercise(Interpreter::Cmd, Path::new("cmd.exe"));
}

#[test]
fn windows_powershell() {
    exercise(Interpreter::PowerShell, Path::new("powershell.exe"));
}

#[test]
fn pwsh() {
    exercise(Interpreter::PowerShell, Path::new("pwsh.exe"));
}

fn git_shell(relative: &str) {
    let git = PathBuf::from(env::var_os("ProgramFiles").unwrap()).join("Git");
    let program = git.join(relative);
    if program.is_file() || env::var_os("GITHUB_ACTIONS").is_some() {
        exercise(Interpreter::Bash, &program);
    }
}

#[test]
fn git_bash() {
    git_shell("bin/bash.exe");
}

#[test]
fn user_git_bash() {
    git_shell("usr/bin/bash.exe");
}
