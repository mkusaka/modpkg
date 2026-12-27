//! Cross-crate ports of npm/cli's Arborist build-ideal-tree.js edit validations.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn invalid_removals_preserve_the_actual_tree() {
    let dir = tempfile::tempdir().unwrap();
    let foo = dir.path().join("node_modules/foo");
    fs::create_dir_all(&foo).unwrap();
    fs::write(
        foo.join("package.json"),
        json!({"name":"foo","version":"1.2.3"}).to_string(),
    )
    .unwrap();
    for (arg, hint) in [
        ("foo@1.2.3", "foo"),
        ("foo@next", "foo"),
        ("foo@^1.0.0", "foo"),
        ("foo@>=2.0.0", "foo"),
        ("foo@2", "foo"),
        ("@scope/foo@1.2.3", "@scope/foo"),
        ("./foo", "<pkg>"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .args(["uninstall", arg, "--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        let msg = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success());
        assert!(
            msg.contains("ERMARGS") && msg.contains(&format!("mod rm {hint}")),
            "{arg}: {msg}"
        );
        assert!(foo.exists());
    }
}

#[test]
fn empty_update_keeps_v3() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"empty-update","version":"1.0.0"});
    let lock = json!({"name":"empty-update","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":root}});
    let path = dir.path().join("package-lock.json");
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    fs::write(&path, lock.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .args([
            "update",
            "--offline",
            "--ignore-scripts",
            "--no-fund",
            "--no-audit",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap(),
        lock
    );
}

#[test]
fn unlocked_install_reuses_matching_package_without_old_lock_warning() {
    for (version, extra, ok) in [
        ("1.1.1", None, true),
        ("2.0.0", None, false),
        ("1.1.1", Some("_resolved"), false),
        ("1.1.1", Some("resolved"), false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("node_modules/abbrev");
        fs::create_dir_all(&pkg).unwrap();
        fs::write(
            dir.path().join("package.json"),
            json!({"name":"no-package-lock","dependencies":{"abbrev":"1"}}).to_string(),
        )
        .unwrap();
        let mut manifest = json!({"name":"abbrev","version":version});
        if let Some(key) = extra {
            manifest[key] = json!("file:../untrusted.tgz");
        }
        fs::write(pkg.join("package.json"), manifest.to_string()).unwrap();
        fs::write(pkg.join("index.js"), "module.exports = 1").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .args([
                "install",
                "--offline",
                "--ignore-scripts",
                "--no-fund",
                "--no-audit",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{manifest}: {out:?}");
        let path = dir.path().join("package-lock.json");
        if ok {
            assert!(out.stderr.is_empty(), "{out:?}");
            let lock: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(
                lock["packages"]["node_modules/abbrev"],
                json!({"version":"1.1.1"})
            );
        } else {
            assert!(!path.exists());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("ENOTCACHED"),
                "{out:?}"
            );
        }
        assert_eq!(
            fs::read_to_string(pkg.join("index.js")).unwrap(),
            "module.exports = 1"
        );
    }
}
