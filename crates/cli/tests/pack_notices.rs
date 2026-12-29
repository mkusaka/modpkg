//! Compare lib/utils/tar.js notices for the very same archive bytes.
use std::{fs, path::Path, process::Command};

fn isolated(cmd: &mut Command, root: &Path) {
    isolated_pack(cmd, root);
    cmd.arg("--ignore-scripts");
}

fn isolated_pack(cmd: &mut Command, root: &Path) {
    isolated_env(cmd, root);
    cmd.args(["pack", "--offline"]);
}

fn isolated_env(cmd: &mut Command, root: &Path) {
    cmd.current_dir(root).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let home = root.parent().unwrap().join("home");
    cmd.env("HOME", &home)
        .env("USERPROFILE", &home)
        // env_clear also removes CI markers. Skip npm's unrelated update check.
        .env("npm_config_update_notifier", "false")
        .env("npm_config_userconfig", home.join(".npmrc"))
        .env("npm_config_color", "false");
}

#[test]
fn npmrc_environment_and_ordered_flags_control_pack_notices() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    let home = dir.path().join("home");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&home).unwrap();
    fs::write(home.join(".npmrc"), "loglevel=silent\n").unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"report","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join("a.txt"), vec![b'a'; 1150]).unwrap();
    fs::write(root.join("b.txt"), vec![b'b'; 1250]).unwrap();
    let native = || Command::new(env!("CARGO_BIN_EXE_mod"));
    let mut seed = native();
    isolated(&mut seed, &root);
    eprintln!("pack notices: creating the local archive");
    let out = seed.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    fs::write(root.join(".npmrc"), "loglevel=notice\n").unwrap();

    // A stalled npm invocation previously consumed Nextest's entire 300s
    // budget. Fail that invocation with diagnostics, without retrying it.
    // Keep the helper outside the packed directory and off the native path.
    let watchdog = dir.path().join("pack-watchdog.cjs");
    if std::env::var_os("MODPKG_NPM_ORACLE").is_some() {
        fs::write(
            &watchdog,
            r#"// Observe only npm's public timer events and resource types. Never log
// environment variables, command arguments, file names or request data.
const active = new Set()
const phases = new Set(['npm', 'npm:load', 'command:pack'])
process.on('time', (action, name) => {
  if (!phases.has(name)) return
  if (action === 'start') active.add(name)
  if (action === 'end') active.delete(name)
})
setTimeout(() => {
  const resources = process.getActiveResourcesInfo()
  const state = JSON.stringify({ active: [...active], resources })
  require('node:fs').writeSync(2, 'npm pack stalled ' + state + '\n')
  process.exit(124)
}, 60000).unref()
"#,
        )
        .unwrap();
    }

    for (env, flags, visible) in [
        (None, &[][..], true),
        (Some("warn"), &[], false),
        (Some("silent"), &["--loglevel", "notice"], true),
        (None, &["--silent", "--loglevel=notice"], true),
        (None, &["--loglevel=notice", "-s"], false),
        (None, &["--quiet"], false),
        (None, &["--loglevel=error"], false),
    ] {
        let report = |mut command: Command, prefix: &str| {
            isolated(&mut command, &root);
            if let Some(level) = env {
                command.env("npm_config_loglevel", level);
            }
            // Keep child stdout and stderr intact for the exact notice checks.
            eprintln!("pack notices: {prefix}loglevel={env:?} flags={flags:?}");
            let result = command
                .args(["--allow-file=all", "--dry-run", "--no-unicode"])
                .args(flags)
                .arg("./report-1.0.0.tgz")
                .output()
                .unwrap();
            assert!(result.status.success(), "{flags:?}: {result:?}");
            assert_eq!(
                String::from_utf8(result.stdout).unwrap().trim(),
                "report-1.0.0.tgz"
            );
            String::from_utf8(result.stderr)
                .unwrap()
                .lines()
                .map(|line| line.strip_prefix(prefix).unwrap_or(line).to_owned())
                .collect::<Vec<_>>()
        };
        let lines = report(native(), "mod ");
        assert_eq!(!lines.is_empty(), visible, "{env:?} {flags:?} {lines:?}");
        if visible {
            assert!(
                lines.iter().any(|line| line == "notice 1.1kB a.txt"),
                "{lines:?}"
            );
            assert!(
                lines.iter().any(|line| line == "notice 1.3kB b.txt"),
                "{lines:?}"
            );
        }
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg("--require").arg(&watchdog);
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(lines, report(npm, "npm "), "{env:?} {flags:?}");
        }
    }
}

#[test]
fn locale_precedence_and_explicit_unicode_select_the_package_label() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    fs::create_dir(&root).unwrap();
    fs::create_dir(dir.path().join("home")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"locale","version":"1.0.0"}"#,
    )
    .unwrap();
    for (all, ctype, lang, flags, unicode) in [
        ("C", "C.utf8", "en_US.UTF-8", &[][..], false),
        ("", "C.utf8", "C", &[], true),
        ("", "", "en_US.UTF-8", &[], true),
        ("UTF-16", "", "en_US.UTF-8", &[], false),
        ("C", "", "C", &["--unicode"], true),
        ("C.utf8", "", "C", &["--no-unicode"], false),
        ("C.utf8", "", "C", &["--unicode", "false"], false),
    ] {
        let check = |mut command: Command, prefix: &str| {
            isolated(&mut command, &root);
            let out = command
                .env("LC_ALL", all)
                .env("LC_CTYPE", ctype)
                .env("LANG", lang)
                .arg("--dry-run")
                .args(flags)
                .output()
                .unwrap();
            assert!(out.status.success(), "{flags:?}: {out:?}");
            let stderr = String::from_utf8(out.stderr).unwrap();
            let label = if unicode { "📦 " } else { "package:" };
            let expected = format!("{prefix} notice {label} locale@1.0.0");
            assert_eq!(
                stderr.lines().nth(1),
                Some(expected.as_str()),
                "{all:?} {ctype:?} {lang:?} {flags:?}: {stderr}"
            );
        };
        check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            check(npm, "npm");
        }
    }
}

#[test]
fn forced_color_distinguishes_titles_from_message_text_on_piped_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    fs::create_dir(&root).unwrap();
    fs::create_dir(dir.path().join("home")).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"paint","version":"1.0.0","scripts":{"prepack":"echo packed"}}"#,
    )
    .unwrap();
    fs::write(root.join(".gitignore"), "*.tmp\n").unwrap();
    for (flags, color) in [
        (&["--color=always"][..], true),
        (&["--color", "always"], true),
        (&["--color=always", "--no-color"], false),
        (&["--color=true"], false),
        (&[], false),
    ] {
        let check = |mut cmd: Command, name: &str| {
            isolated_pack(&mut cmd, &root);
            let out = cmd
                .env_remove("npm_config_color")
                .env("NO_COLOR", "1")
                .args(["--no-unicode", "--dry-run"])
                .args(flags)
                .output()
                .unwrap();
            assert!(out.status.success(), "{flags:?}: {out:?}");
            let stdout = String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n");
            assert_eq!(stdout, "packed\npaint-1.0.0.tgz\n");
            let stderr = String::from_utf8(out.stderr).unwrap().replace("\r\n", "\n");
            let heading = if color {
                format!("\x1b[1m{name}\x1b[22m")
            } else {
                name.to_string()
            };
            let lines = stderr
                .lines()
                .map(|line| {
                    line.strip_prefix(&heading)
                        .unwrap_or_else(|| panic!("{line}"))
                        .to_owned()
                })
                .collect::<Vec<_>>();
            if color {
                assert!(
                    lines
                        .iter()
                        .any(|s| s == " \x1b[96mnotice\x1b[39m \x1b[94mTarball Contents\x1b[39m")
                );
                assert!(
                    lines
                        .iter()
                        .any(|s| s == " \x1b[96mnotice\x1b[39m package: paint@1.0.0")
                );
                assert!(
                    lines
                        .iter()
                        .any(|s| s == " \x1b[96mnotice\x1b[39m \x1b[94mrun\x1b[39m echo packed")
                );
                assert!(lines.iter().any(|s| {
                    s.starts_with(" \x1b[33mwarn\x1b[39m \x1b[94mgitignore-fallback\x1b[39m ")
                }));
            } else {
                assert!(!stderr.contains('\x1b'));
            }
            lines
        };
        let actual = check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(actual, check(npm, "npm"), "{flags:?}");
        }
    }
}

#[test]
fn explicit_local_config_paths_bind_before_and_after_pack() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    let home = dir.path().join("home");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&home).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"local-config","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(home.join("global file"), "loglevel=silent\n").unwrap();
    fs::write(home.join("user file"), "loglevel=notice\n").unwrap();
    for (before, after, visible) in [
        (
            &["--globalconfig", "../home/global file"][..],
            &[][..],
            false,
        ),
        (&[], &["--globalconfig", "../home/global file"], false),
        (
            &["--userconfig", "../home/user file"],
            &["--globalconfig", "../home/global file"],
            true,
        ),
        (
            &["--globalconfig=../home/global file"],
            &["--userconfig", "../home/user file"],
            true,
        ),
        (
            &["--userconfig=../home/user file"],
            &["--loglevel=warn"],
            false,
        ),
    ] {
        let check = |mut cmd: Command, name: &str| {
            isolated_env(&mut cmd, &root);
            let out = cmd
                .args(before)
                .args([
                    "pack",
                    "--no-unicode",
                    "--dry-run",
                    "--offline",
                    "--ignore-scripts",
                ])
                .args(after)
                .output()
                .unwrap();
            assert!(out.status.success(), "{before:?} {after:?}: {out:?}");
            assert_eq!(
                String::from_utf8(out.stdout).unwrap().trim(),
                "local-config-1.0.0.tgz"
            );
            let stderr = String::from_utf8(out.stderr).unwrap();
            if visible {
                assert!(
                    stderr.contains(&format!("{name} notice package: local-config@1.0.0")),
                    "{stderr}"
                );
            } else {
                assert!(stderr.is_empty(), "{before:?} {after:?}: {stderr}");
            }
            assert!(!root.join("local-config-1.0.0.tgz").exists());
        };
        check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            check(npm, "npm");
        }
    }
}
