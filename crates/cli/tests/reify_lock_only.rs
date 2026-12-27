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
