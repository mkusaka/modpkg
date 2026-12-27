//! npm/cli workspaces/arborist/test/arborist/reify.js, just the lockfile.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn cli_750_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"monorepo","dependencies":{"app":"file:./app"}});
    let app = json!({"name":"app","dependencies":{"lib":"file:../lib"}});
    let lib = json!({"name":"lib"});
    let files = [("", pkg.clone()), ("app", app), ("lib", lib)];
    for (name, manifest) in files {
        let path = root.join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), manifest.to_string()).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(["install", "--package-lock-only", "--audit", "--offline"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let missing = fs::symlink_metadata(root.join("node_modules")).unwrap_err();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    let expected = json!({
        "name":"monorepo","lockfileVersion":3,"requires":true,"packages":{
            "":pkg,"app":{"dependencies":{"lib":"file:../lib"}},"lib":{},
            "node_modules/app":{"resolved":"app","link":true},
            "node_modules/lib":{"resolved":"lib","link":true}
        }
    });
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        format!("{expected:#}\n")
    );
}

#[test]
fn direct_root_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("package.json");
    let mut pkg = json!({
        "name":"project",
        "packageExtensions":{"foo@1":{"dependencies":{"bar":"^1"}}}
    });
    fs::write(&path, pkg.to_string()).unwrap();
    let rules = &pkg["packageExtensions"];
    let hash = modpkg_arborist::package_extensions::canonical_hash(rules).unwrap();
    let lock = json!({
        "name":"project","lockfileVersion":4,"requires":true,
        "packages":{"":{"name":"project","packageExtensionsHash":hash}}
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["ci", "--offline", "--ignore-scripts", "--no-audit"])
            .output()
            .unwrap()
    };
    let ok = run();
    assert!(ok.status.success(), "{ok:?}");
    pkg["packageExtensions"]["foo@1"]["dependencies"]["bar"] = json!("^2");
    fs::write(&path, pkg.to_string()).unwrap();
    let bad = run();
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("packageExtensions in package.json do not match the lock file"));
}
