//! Global rebuild has its own script policy and requires explicit force.
use std::{fs, process::Command};

#[test]
fn force_for_global_bins_does_not_bypass_script_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path();
    let prefix = cwd.join("prefix");
    let (lib, file) = if cfg!(windows) {
        (prefix.clone(), prefix.join("foo.cmd"))
    } else {
        (prefix.join("lib"), prefix.join("bin/foo"))
    };
    let pkg = lib.join("node_modules/foo");
    fs::create_dir_all(&pkg).unwrap();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"foo","version":"1.2.3","bin":"foo.js","scripts":{"preinstall":"echo ran > marker"}}"#,
    )
    .unwrap();
    fs::write(pkg.join("foo.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(cwd.join(".npmrc"), "force=true\n").unwrap();
    fs::write(&file, "existing").unwrap();
    let invoke = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(cwd)
            .args(["rebuild", "--global", "--prefix"])
            .arg(&prefix)
            .args(flags)
            .output()
            .unwrap()
    };

    let blocked = invoke(&[]);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("EEXIST"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "existing");
    let strict = invoke(&["--force", "--strict-allow-scripts"]);
    assert!(!strict.status.success());
    assert!(String::from_utf8_lossy(&strict.stderr).contains("--strict-allow-scripts"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "existing");
    let forced = invoke(&["--force"]);
    assert!(
        forced.status.success(),
        "{}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert_ne!(fs::read_to_string(file).unwrap(), "existing");
    assert!(!pkg.join("marker").exists());
}

#[test]
fn explicit_scope_only_links_the_selected_rebuild_bin() {
    for (args, global) in [
        (&["--global", "true", "rb"][..], true),
        (&["rebuild", "--no-global=false"], true),
        (&["-L", "global", "rb"], true),
        (&["--global", "false", "rebuild"], false),
        (&["rb", "--global", "--local"], false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let prefix = dir.path().join("store");
        let modules = prefix.join("node_modules");
        let lib = if cfg!(windows) {
            prefix.clone()
        } else {
            prefix.join("lib")
        };
        for base in [&prefix, &lib] {
            let pkg = base.join("node_modules/demo");
            fs::create_dir_all(&pkg).unwrap();
            fs::write(
                pkg.join("package.json"),
                r#"{"name":"demo","version":"1.0.0","bin":"demo.js"}"#,
            )
            .unwrap();
            fs::write(pkg.join("demo.js"), "#!/usr/bin/env node\n").unwrap();
        }
        fs::write(
            prefix.join("package.json"),
            r#"{"name":"root","dependencies":{"demo":"1.0.0"}}"#,
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .args(args)
            .args(["--ignore-scripts", "--prefix"])
            .arg(&prefix)
            .arg("demo")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let (local_bin, global_bin) = if cfg!(windows) {
            (modules.join(".bin/demo.cmd"), prefix.join("demo.cmd"))
        } else {
            (modules.join(".bin/demo"), prefix.join("bin/demo"))
        };
        assert_eq!(local_bin.is_file(), !global, "{args:?}");
        assert_eq!(global_bin.is_file(), global, "{args:?}");
    }
}
