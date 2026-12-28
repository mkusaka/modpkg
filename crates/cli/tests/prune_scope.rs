//! A workspace selector must never be interpreted as permission to edit
//! the entire dependency tree.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn validate_filters_before_touching_the_root_tree() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let manifest = json!({"name":"root","workspaces":["packages/*"]});
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    for member in ["a", "b"] {
        let dir = root.join("packages").join(member);
        fs::create_dir_all(&dir).unwrap();
        let pkg = json!({"name":member,"version":"1.0.0"});
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let removed = root.join("node_modules/unused");
    fs::create_dir_all(&removed).unwrap();
    let payload = removed.join("package.json");
    fs::write(&payload, r#"{"name":"unused","version":"1.0.0"}"#).unwrap();
    let lock = root.join("package-lock.json");
    let baseline = json!({"lockfileVersion":3,"packages":{"":manifest}}).to_string();
    fs::write(&lock, &baseline).unwrap();
    for command in ["prune", "dedupe", "find-dupes"] {
        for (args, error) in [
            (vec!["--workspace=a"], "ENOTSUP"),
            (vec!["-w", "packages/b"], "ENOTSUP"),
            (vec!["--workspace=missing"], "No workspaces found"),
            (
                vec!["--workspace=a", "--no-workspaces"],
                "Cannot use --no-workspaces",
            ),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args([command, "--offline", "--ignore-scripts"])
                .args(args)
                .output()
                .unwrap();
            assert!(!out.status.success(), "{command}: {out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(error),
                "{command}: {out:?}"
            );
            assert_eq!(fs::read_to_string(&lock).unwrap(), baseline);
            assert!(payload.is_file());
            assert!(!root.join("node_modules/.package-lock.json").exists());
        }
    }
}
