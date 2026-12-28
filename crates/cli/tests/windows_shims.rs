//! npm/cli test/bin/windows-shims.js:80,291,316, adapted to the single mod launcher.
//! npm's bundled/global npm and npx chooser has no native equivalent. Exercise
//! the shipped entry point and the shims produced by Rust BinLinks together.
#![cfg(windows)]

mod launcher_fixture;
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
    launcher_fixture::install_helpers(&cli);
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

// npm/cli test/bin/windows-shims.js:319. An explicitly requested shell
// matrix must fail on missing programs. CI also requires all five launchers.
fn force_shells(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

fn find_shell(
    program: &Path,
    search: &std::ffi::OsStr,
    required: bool,
) -> Result<Option<PathBuf>, String> {
    let found = if program.is_absolute() {
        program.is_file().then(|| program.to_path_buf())
    } else {
        env::split_paths(search)
            .map(|dir| dir.join(program))
            .find(|file| file.is_file())
    };
    if required && found.is_none() {
        return Err(format!("{} - not installed", program.display()));
    }
    Ok(found)
}

#[test]
fn forced_shell_requires_installed_program() {
    assert!(!force_shells(None));
    assert!(!force_shells(Some(std::ffi::OsStr::new(""))));
    let forced = force_shells(Some(std::ffi::OsStr::new("1")));
    let empty = tempfile::tempdir().unwrap();
    let search = empty.path().as_os_str();
    let file = empty.path().join("bash.exe");
    // Upstream line 321. Unavailable shells skip the nested plan unless
    // WINDOWS_SHIMS_TEST requires all probes to succeed.
    for program in [
        Path::new("cmd.exe"),
        Path::new("powershell.exe"),
        Path::new("pwsh.exe"),
        Path::new("wsl.exe"),
        file.as_path(),
        &empty.path().join("usr/bin/bash.exe"),
        &empty.path().join("cygwin/bin/bash.exe"),
    ] {
        assert_eq!(find_shell(program, search, false), Ok(None));
        assert_eq!(
            find_shell(program, search, forced).unwrap_err(),
            format!("{} - not installed", program.display())
        );
    }
}

fn exercise(shell: Interpreter, program: &Path) {
    let inherited = env::var_os("PATH").unwrap();
    let required = env::var_os("GITHUB_ACTIONS").is_some()
        || force_shells(env::var_os("WINDOWS_SHIMS_TEST").as_deref());
    let Some(program) = find_shell(program, &inherited, required).unwrap() else {
        return;
    };
    let tmp = fixture();
    let root = tmp.path();
    let cache = tempfile::tempdir().unwrap();
    let bin = root.join("node_modules/.bin");
    let node = env::split_paths(&inherited)
        .find(|dir| dir.join("node.exe").is_file())
        .expect("Node must be on PATH");
    let system = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
    let path = env::join_paths([bin, node, system]).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let run = |args: &[&str], alternate: bool| {
        // Only fixed test literals enter the command. Resolve mod inside
        // the temp package and never interpolate the temporary directory.
        let mut command = Command::new(&program);
        match shell {
            Interpreter::Cmd => {
                let words = args.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>();
                command.args(["/d", "/s", "/c"]);
                let entry = if alternate { "mod" } else { "mod.cmd" };
                command.raw_arg(format!("{entry} {}", words.join(" ")));
            }
            Interpreter::PowerShell => {
                let words = args.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>();
                command.args(["-NoProfile", "-NonInteractive", "-Command"]);
                let entry = if alternate { "mod" } else { "mod.ps1" };
                command.arg(format!(
                    "& '{entry}' {}; exit $LASTEXITCODE",
                    words.join(" ")
                ));
            }
            Interpreter::Bash => {
                let entry = if alternate {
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
            .env("COLUMNS", "80")
            .env("npm_config_long", "false")
            .env("npm_config_cache", cache.path())
            .env("npm_config_update_notifier", "false")
            .env("npm_config_offline", "true")
            .env("npm_config_color", "false")
            .env("npm_config_loglevel", "notice")
            .env_remove("FORCE_COLOR")
            .env_remove("BASH_ENV")
            .output()
            .unwrap();
        // A normal zero exit excludes a missing exit code as well.
        assert_eq!(output.status.code(), Some(0), "{args:?} {output:?}");
        // Upstream checks the script output independently of run banners.
        // Keep the strict empty-stderr assertion for silent invocations.
        if args.first() == Some(&"test") && !args.contains(&"--silent") {
            let log = std::str::from_utf8(&output.stderr).unwrap().trim();
            assert!(!log.is_empty(), "{program:?} {args:?}");
            for line in log.lines() {
                assert!(line.starts_with("mod notice run"), "{program:?} {line:?}");
            }
        } else if args.first() == Some(&"exec") && !args.contains(&"--silent") {
            let log = std::str::from_utf8(&output.stderr).unwrap();
            assert_eq!(
                log.lines().collect::<Vec<_>>(),
                [
                    "mod notice run test@1.0.0 npx",
                    r#"mod notice run ^"test^" a=1,b=2,c=3"#
                ],
                "{program:?} {args:?}"
            );
        } else {
            assert!(output.stderr.is_empty(), "{program:?} {args:?} {output:?}");
        }
        String::from_utf8_lossy(&output.stdout)
            .replace("\r\n", "\n")
            .trim()
            .to_owned()
    };

    // Compare the complete help text to a direct invocation of the same
    // native build. The npm-specific title and install root differ for mod.
    let direct = Command::new(env!("CARGO_BIN_EXE_mod"))
        .arg("help")
        .current_dir(root)
        .env("COLUMNS", "80")
        .env("npm_config_long", "false")
        .env("npm_config_color", "false")
        .env_remove("FORCE_COLOR")
        .output()
        .unwrap();
    assert_eq!(direct.status.code(), Some(0), "{direct:?}");
    assert!(direct.stderr.is_empty(), "{direct:?}");
    let expected = String::from_utf8(direct.stdout).unwrap();
    let expected = expected.replace("\r\n", "\n");
    let help = run(&["help"], false);
    assert!(help.starts_with(&format!("mod {version} ")));
    assert_eq!(help, expected.trim());
    assert_eq!(run(&["--version"], false), version);
    assert_eq!(run(&["test"], false), "");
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
    for mut test in [vec!["test", "--"], vec!["test", "--silent", "--"]] {
        test.extend(args);
        assert_eq!(run(&test, false), args.join("\n"));
    }
    let csv = "a=1,b=2,c=3";
    assert_eq!(run(&["test", "--", csv], false), csv);
    assert_eq!(run(&["test", "--silent", "--", csv], false), csv);
    assert_eq!(run(&["exec", "--offline", "--", ".", csv], false), csv);
    let silent = ["exec", "--silent", "--offline", "--", ".", csv];
    assert_eq!(run(&silent, false), csv);
    // Bash also supports absolute paths. On Windows shells, verify that
    // entering the extensionless command finds the same installed launcher.
    assert_eq!(run(&["help"], true), help);
    assert_eq!(run(&["--version"], true), version);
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
    exercise(Interpreter::Bash, &git.join(relative));
}

#[test]
fn git_bash() {
    git_shell("bin/bash.exe");
}

#[test]
fn user_git_bash() {
    git_shell("usr/bin/bash.exe");
}
