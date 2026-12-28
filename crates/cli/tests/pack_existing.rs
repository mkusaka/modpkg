//! Compare the directory packlist before libnpmpack replaces its destination.
use serde_json::Value;
use std::{fs, process::Command};

fn isolate(command: &mut Command, root: &std::path::Path, home: &std::path::Path) {
    command.current_dir(root).env_clear();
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
            command.env(key, value);
        }
    }
    command
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("npm_config_userconfig", home.join(".npmrc"))
        .env("npm_config_color", "false");
}

fn run(mut command: Command, ignored: bool, dry: bool) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let root = dir.path().join("root");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&root).unwrap();
    let filename = "demo-1.0.0.tgz";
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(root.join(filename), b"OLD").unwrap();
    if ignored {
        fs::write(root.join(".npmignore"), "*.tgz\n").unwrap();
    }
    isolate(&mut command, &root, &home);
    command.args(["pack", "--ignore-scripts", "--offline", "--json"]);
    if dry {
        command.arg("--dry-run");
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let files = report["demo"]["files"].as_array().unwrap();
    assert_eq!(files.len(), if ignored { 1 } else { 2 });
    let old = files.iter().find(|file| file["path"] == filename);
    assert_eq!(
        old.map(|file| file["size"].as_u64().unwrap()),
        (!ignored).then_some(3)
    );
    let data = fs::read(root.join(filename)).unwrap();
    if dry {
        assert_eq!(data, b"OLD");
    } else {
        let unpacked = dir.path().join("unpacked");
        fs::create_dir(&unpacked).unwrap();
        modpkg_pacote::extract(&data, &unpacked).unwrap();
        if ignored {
            assert!(!unpacked.join(filename).exists());
        } else {
            assert_eq!(fs::read(unpacked.join(filename)).unwrap(), b"OLD");
        }
    }
}

#[test]
fn existing_destination_is_selected_by_the_packlist() {
    for ignored in [false, true] {
        for dry in [false, true] {
            run(Command::new(env!("CARGO_BIN_EXE_mod")), ignored, dry);
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(fs::canonicalize(oracle).unwrap());
                run(npm, ignored, dry);
            }
        }
    }
}

#[test]
fn packlist_warnings_respect_loglevel_even_in_json_mode() {
    for (patched, warning) in [
        (
            false,
            "gitignore-fallback No .npmignore file found, using .gitignore for file exclusion. Consider creating a .npmignore file to explicitly control published files.",
        ),
        (
            true,
            "patched-dependencies excluding \"demo.patch\" from the package tarball: patch files in patchedDependencies must not be published",
        ),
    ] {
        for level in ["notice", "warn", "error", "silent"] {
            let check = |mut command: Command, prefix: &str| {
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path().join("app");
                let home = dir.path().join("home");
                fs::create_dir(&root).unwrap();
                fs::create_dir(&home).unwrap();
                let mut manifest = serde_json::json!({"name": "demo", "version": "1.0.0"});
                if patched {
                    manifest["files"] = serde_json::json!(["demo.patch"]);
                    manifest["patchedDependencies"] = serde_json::json!({"dep": "demo.patch"});
                } else {
                    fs::write(root.join(".gitignore"), "demo.patch\n").unwrap();
                }
                fs::write(root.join("package.json"), manifest.to_string()).unwrap();
                fs::write(root.join("demo.patch"), "patch").unwrap();
                isolate(&mut command, &root, &home);
                let out = command
                    .args([
                        "pack",
                        "--json",
                        "--offline",
                        "--ignore-scripts",
                        "--dry-run",
                        "--loglevel",
                        level,
                    ])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
                let report: Value = serde_json::from_slice(&out.stdout).unwrap();
                let files = report["demo"]["files"].as_array().unwrap();
                assert_eq!(files.len(), 1);
                assert_eq!(files[0]["path"], "package.json");
                let stderr = String::from_utf8(out.stderr).unwrap().replace("\r\n", "\n");
                let expected = if matches!(level, "silent" | "error") {
                    String::new()
                } else {
                    format!("{prefix} warn {warning}\n")
                };
                assert_eq!(stderr, expected, "{level}: {patched}");
            };
            check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(fs::canonicalize(oracle).unwrap());
                check(npm, "npm");
            }
        }
    }
}

#[test]
fn numeric_package_keys_follow_the_buffered_json_display_order() {
    for (names, keys) in [
        (&["0"][..], None),
        (&["0", "1"], None),
        (&["1", "0"], Some(&["0", "1"][..])),
        (&["0", "0"], Some(&["0"][..])),
        (
            &[
                "ten",
                "10",
                "2",
                "01",
                "0",
                "1",
                "4294967295",
                "after",
                "4294967294",
            ],
            Some(
                &[
                    "0",
                    "1",
                    "2",
                    "10",
                    "4294967294",
                    "ten",
                    "01",
                    "4294967295",
                    "after",
                ][..],
            ),
        ),
    ] {
        let run = |mut command: Command| {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("app");
            let home = dir.path().join("home");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&home).unwrap();
            isolate(&mut command, &root, &home);
            command.args([
                "pack",
                "--offline",
                "--ignore-scripts",
                "--dry-run",
                "--json",
            ]);
            for (i, name) in names.iter().enumerate() {
                let child = format!("./member-{i}");
                let manifest = serde_json::json!({"name": name, "version": format!("1.0.{i}")});
                fs::create_dir(root.join(&child)).unwrap();
                fs::write(root.join(&child).join("package.json"), manifest.to_string()).unwrap();
                command.arg(child);
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(output.stderr.is_empty(), "{output:?}");
            output.stdout
        };
        let stdout = run(Command::new(env!("CARGO_BIN_EXE_mod")));
        let report: Value = serde_json::from_slice(&stdout).unwrap();
        if let Some(keys) = keys {
            let fields = report.as_object().unwrap();
            assert_eq!(fields.keys().map(String::as_str).collect::<Vec<_>>(), keys);
            for key in keys {
                let last = names.iter().rposition(|name| name == key).unwrap();
                assert_eq!(fields[*key]["version"], format!("1.0.{last}"));
            }
        } else {
            let entries = report.as_array().unwrap();
            assert_eq!(entries.len(), names.len());
            for (entry, name) in entries.iter().zip(names) {
                assert_eq!(entry["name"], *name);
            }
        }
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(fs::canonicalize(oracle).unwrap());
            assert_eq!(
                String::from_utf8(stdout).unwrap(),
                String::from_utf8(run(npm)).unwrap(),
                "{names:?}"
            );
        }
    }
}

#[test]
fn invalid_destination_reports_the_tarball_path_unless_dry_run() {
    for is_file in [false, true] {
        for dry in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("app");
            let home = dir.path().join("home");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&home).unwrap();
            fs::write(
                root.join("package.json"),
                r#"{"name":"@local/pkg","version":"1.0.0"}"#,
            )
            .unwrap();
            // The Windows runner's TEMP can use an 8.3 alias. Start both
            // processes from the long drive path used in the expected error.
            #[cfg(windows)]
            let root = {
                let full = root.canonicalize().unwrap();
                let name = full.to_str().unwrap();
                std::path::PathBuf::from(name.strip_prefix(r"\\?\").unwrap_or(name))
            };
            let dest = root.join("not a directory");
            if is_file {
                fs::write(&dest, b"keep").unwrap();
            }
            let check = |mut cmd: Command, name: &str| {
                isolate(&mut cmd, &root, &home);
                cmd.args([
                    "pack",
                    "--json",
                    "--ignore-scripts",
                    "--offline",
                    "--pack-destination",
                    "not a directory",
                ]);
                if dry {
                    cmd.arg("--dry-run");
                }
                let out = cmd.output().unwrap();
                let report: Value = serde_json::from_slice(&out.stdout).unwrap();
                let filename = "local-pkg-1.0.0.tgz";
                if dry {
                    assert!(out.status.success(), "{out:?}");
                    assert_eq!(report["@local/pkg"]["filename"], filename);
                    assert!(out.stderr.is_empty(), "{out:?}");
                } else {
                    let (code, errno, message, detail) = if is_file {
                        (
                            "ENOTDIR",
                            if cfg!(windows) { -4052 } else { -20 },
                            "not a directory",
                            String::new(),
                        )
                    } else {
                        (
                            "ENOENT",
                            if cfg!(windows) { -4058 } else { -2 },
                            "no such file or directory",
                            format!("This is related to {name} not being able to find a file."),
                        )
                    };
                    assert_eq!(
                        out.status.code(),
                        Some(if cfg!(windows) { errno } else { 256 + errno }),
                        "{out:?}"
                    );
                    let target = root
                        .canonicalize()
                        .unwrap()
                        .join("not a directory")
                        .join(filename);
                    let raw = target.to_string_lossy();
                    let path = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
                    let summary = format!("{code}: {message}, open '{path}'");
                    assert_eq!(
                        report,
                        serde_json::json!({"error":{"code":code,"summary":summary,"detail":detail}})
                    );
                    let stderr = String::from_utf8(out.stderr).unwrap();
                    for field in [
                        format!("code {code}"),
                        "syscall open".into(),
                        format!("path {path}"),
                        format!("errno {errno}"),
                    ] {
                        let expected = format!("{name} error {field}");
                        assert!(stderr.lines().any(|s| s == expected), "{stderr}");
                    }
                }
                assert!(!root.join(filename).exists());
                if is_file {
                    assert_eq!(fs::read(&dest).unwrap(), b"keep");
                } else {
                    assert!(!dest.exists());
                }
            };
            check(Command::new(env!("CARGO_BIN_EXE_mod")), "mod");
            if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                let mut npm = Command::new("node");
                npm.arg(fs::canonicalize(oracle).unwrap());
                check(npm, "npm");
            }
        }
    }
}

#[test]
fn missing_local_sources_fail_before_any_group_member_is_packed() {
    for spec in ["./missing", "./empty", "./missing.tgz"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        let home = dir.path().join("home");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&home).unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        fs::create_dir(root.join("one")).unwrap();
        fs::write(
            root.join("one/package.json"),
            r#"{"name":"one","version":"1.0.0","scripts":{"prepack":"echo ran > marker"}}"#,
        )
        .unwrap();
        let check = |mut cmd: Command, name: &str| {
            isolate(&mut cmd, &root, &home);
            let out = cmd
                .args([
                    "pack",
                    "--offline",
                    "--json",
                    "--allow-file=all",
                    "./one",
                    spec,
                ])
                .output()
                .unwrap();
            assert_eq!(
                out.status.code(),
                Some(if cfg!(windows) { -4058 } else { 254 }),
                "{out:?}"
            );
            assert!(!root.join("one/marker").exists());
            assert!(!root.join("one-1.0.0.tgz").exists());
            let mut target = root
                .canonicalize()
                .unwrap()
                .join(spec.trim_start_matches("./"));
            let context = if spec.ends_with(".tgz") {
                ""
            } else {
                target.push("package.json");
                "Could not read package.json: Error: "
            };
            let raw = target.to_string_lossy();
            let path = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                report,
                serde_json::json!({"error":{
                    "code":"ENOENT",
                    "summary":format!("{context}ENOENT: no such file or directory, open '{path}'"),
                    "detail":format!("This is related to {name} not being able to find a file.")
                }}),
                "{spec}"
            );
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(
                stderr.contains(&format!("{name} error syscall open")),
                "{stderr}"
            );
            assert!(
                stderr.contains(&format!("{name} error path {path}")),
                "{stderr}"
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
