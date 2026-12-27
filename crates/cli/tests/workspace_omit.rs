//! npm/cli workspaces/arborist/test/fixtures/reify-cases/
//! workspaces-conflicting-dev-deps.js and test/arborist/reify.js (ISC).
use serde_json::json;
use std::{fs, process::Command};

fn omit_dev(args: &[&str], expected: [bool; 3]) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut files = Vec::new();
    for (location, version) in [("", "6.10.2"), ("a", "4.11.2"), ("b", "5.11.2")] {
        let base = root.join(location);
        let ajv = base.join("node_modules/ajv");
        fs::create_dir_all(&ajv).unwrap();
        let mut pkg = if location.is_empty() {
            json!({"name":"workspace-conflicting-dev-deps","workspaces":["a","b"]})
        } else {
            json!({"name":location,"version":"1.0.0"})
        };
        pkg["devDependencies"] = json!({"ajv":version});
        fs::write(base.join("package.json"), pkg.to_string()).unwrap();
        let file = ajv.join("package.json");
        let data = json!({"name":"ajv","version":version}).to_string();
        fs::write(&file, &data).unwrap();
        assert!(file.is_file());
        files.push((file, data));
    }
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["install", "--offline", "--ignore-scripts", "--omit=dev"])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {result:?}");
    for ((file, original), keep) in files.into_iter().zip(expected) {
        assert_eq!(file.is_file(), keep, "{file:?}");
        if keep {
            assert_eq!(fs::read_to_string(file).unwrap(), original);
        }
    }
}

#[test]
fn workspaces_only() {
    omit_dev(&["--workspace=a"], [true, false, true]);
}

#[test]
fn workspaces_plus_root() {
    omit_dev(
        &["--workspace=a", "--include-workspace-root"],
        [false, false, true],
    );
}

#[test]
fn disable_workspaces() {
    omit_dev(&["--no-workspaces"], [false, true, true]);
}
