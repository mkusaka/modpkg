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
