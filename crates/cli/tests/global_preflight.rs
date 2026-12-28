//! npm/cli@7acc37758c66bd6c7fb04d80e21b61c2e886a71a
//! workspaces/arborist/lib/arborist/build-ideal-tree.js #add resolves all
//! local inputs before reify.js #reifyPackages publishes any package.
use std::{fs, process::Command};

#[test]
fn invalid_later_input_does_not_publish_an_earlier_global_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    let bin = if cfg!(windows) {
        prefix.clone()
    } else {
        prefix.join("bin")
    };
    fs::create_dir_all(modules.join("keep")).unwrap();
    let existing = modules.join("keep/package.json");
    fs::write(&existing, r#"{"name":"keep","version":"1.0.0"}"#).unwrap();
    let before = fs::read(&existing).unwrap();
    fs::create_dir(root.join("first")).unwrap();
    fs::write(
        root.join("first/package.json"),
        r#"{"name":"first","version":"1.0.0","bin":{"probe":"cli.js"}}"#,
    )
    .unwrap();
    fs::write(root.join("first/cli.js"), "#!/usr/bin/env node\n").unwrap();
    fs::create_dir(root.join("broken")).unwrap();
    fs::write(root.join("broken/package.json"), "{").unwrap();
    fs::write(root.join("bad.tgz"), "invalid tarball").unwrap();
    fs::create_dir(root.join("strict")).unwrap();
    fs::write(
        root.join("strict/package.json"),
        r#"{"name":"strict","version":"1.0.0","engines":{"npm":"<1"}}"#,
    )
    .unwrap();
    for (last, error) in [
        ("./missing", "ENOENT"),
        ("./broken", "EJSONPARSE"),
        ("./bad.tgz", "TAR_BAD_ARCHIVE"),
        ("./strict", "EBADENGINE"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .args(["install", "-g", "--prefix"])
            .arg(&prefix)
            .args(["--engine-strict", "--ignore-scripts", "./first", last])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{last}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(error), "{last}: {out:?}");
        assert!(modules.join("first").symlink_metadata().is_err(), "{last}");
        for name in ["probe", "probe.cmd", "probe.ps1"] {
            assert!(bin.join(name).symlink_metadata().is_err(), "{last}: {name}");
        }
        assert_eq!(fs::read(&existing).unwrap(), before);
    }
}

// A registry version needs no manifest during #add. A bad local source
// therefore fails before the offline cache lookup in either argument order.
#[test]
fn local_manifest_errors_precede_registry_resolution_even_in_previews() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    fs::create_dir_all(modules.join("keep")).unwrap();
    let existing = modules.join("keep/package.json");
    let original = r#"{"name":"keep","version":"1.0.0"}"#;
    fs::write(&existing, original).unwrap();
    fs::write(root.join("bad.tgz"), "invalid tarball").unwrap();
    let remote = "pkg-preflight@1.0.0";
    for local in ["./bad.tgz", "./missing"] {
        for args in [[remote, local], [local, remote]] {
            for dry in [false, true] {
                let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
                cmd.current_dir(root)
                    .env("HOME", root)
                    .env("USERPROFILE", root)
                    .env("npm_config_cache", root.join("empty-cache"))
                    .env("npm_config_registry", "https://registry.invalid/")
                    .env("npm_config_offline", "true")
                    .args(["install", "-g", "--json", "--ignore-scripts", "--prefix"])
                    .arg(&prefix);
                if dry {
                    cmd.arg("--dry-run");
                }
                let out = cmd.args(args).output().unwrap();
                assert!(!out.status.success(), "{args:?} dry={dry}: {out:?}");
                let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
                let error = &report["error"];
                if local == "./bad.tgz" {
                    assert_eq!(out.status.code(), Some(1));
                    assert_eq!(error["code"], "TAR_BAD_ARCHIVE");
                    assert_eq!(
                        error["summary"],
                        "TAR_BAD_ARCHIVE: Unrecognized archive format"
                    );
                    assert_eq!(error["detail"], "");
                } else {
                    assert_eq!(error["code"], "ENOENT");
                    let summary = error["summary"].as_str().unwrap();
                    assert!(summary.starts_with("Could not read package.json: Error: ENOENT:"));
                    let file = std::path::Path::new("missing").join("package.json");
                    assert!(summary.ends_with(&format!("{}'", file.display())));
                    assert_eq!(
                        error["detail"],
                        "This is related to mod not being able to find a file."
                    );
                }
                assert_eq!(fs::read_to_string(&existing).unwrap(), original);
                assert_eq!(fs::read_dir(&modules).unwrap().count(), 1);
            }
        }
    }
}

// build-ideal-tree.js invokes #applyUserRequests and #buildDeps before
// #checkEngineAndPlatform. A strict engine failure alone must still fail.
#[test]
fn strict_engine_checks_do_not_mask_manifest_or_preview_resolution_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prefix = root.join("prefix");
    let modules = if cfg!(windows) {
        prefix.join("node_modules")
    } else {
        prefix.join("lib/node_modules")
    };
    fs::create_dir_all(&modules).unwrap();
    fs::create_dir(root.join("ok")).unwrap();
    fs::write(
        root.join("ok/package.json"),
        r#"{"name":"ok","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::create_dir(root.join("strict")).unwrap();
    fs::write(
        root.join("strict/package.json"),
        r#"{"name":"strict","version":"1.0.0","engines":{"npm":"<1"}}"#,
    )
    .unwrap();
    let check = |args: &[&str], dry: bool, code: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", root.join("empty-cache"))
            .env("npm_config_registry", "https://registry.invalid/")
            .env("npm_config_offline", "true")
            .args(["install", "-g", "--engine-strict"])
            .args(["--ignore-scripts", "--prefix"])
            .arg(&prefix);
        if dry {
            cmd.arg("--dry-run");
        }
        let out = cmd.args(args).output().unwrap();
        assert!(!out.status.success(), "{args:?} dry={dry}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(code), "{args:?} dry={dry}: {out:?}");
        if code != "EBADENGINE" {
            assert!(!err.contains("EBADENGINE"), "{args:?} dry={dry}: {out:?}");
        }
        assert_eq!(fs::read_dir(&modules).unwrap().count(), 0);
    };
    for dry in [false, true] {
        check(&["./ok", "./strict"], dry, "EBADENGINE");
        check(&["./missing", "./strict"], dry, "ENOENT");
        check(&["./ok", "./strict", "./missing"], dry, "ENOENT");
    }
    let remote = "pkg-preflight@1.0.0";
    check(&[remote, "./strict"], true, "ENOTCACHED");
    check(&["./strict", remote], true, "ENOTCACHED");
}
