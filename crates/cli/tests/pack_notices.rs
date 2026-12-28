//! Compare lib/utils/tar.js notices for the very same archive bytes.
use std::{fs, path::Path, process::Command};

fn isolated(cmd: &mut Command, root: &Path) {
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
        .env("npm_config_userconfig", home.join(".npmrc"))
        .env("npm_config_color", "false")
        .args(["pack", "--offline", "--ignore-scripts", "--no-unicode"]);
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
    let out = seed.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    fs::write(root.join(".npmrc"), "loglevel=notice\n").unwrap();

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
            let result = command
                .args(["--allow-file=all", "--dry-run"])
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
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(lines, report(npm, "npm "), "{env:?} {flags:?}");
        }
    }
}
