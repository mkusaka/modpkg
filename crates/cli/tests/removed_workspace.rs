//! Filtered removal and link retention from npm/cli reify.js:1994 (ISC).
//! The workspace switch is isolated from the upstream registry fixture.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn install(root: &Path, flags: &[&str]) {
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["install", "--offline", "--ignore-scripts"])
        .args(flags)
        .output()
        .unwrap();
    assert!(result.status.success(), "{flags:?} {result:?}");
}

fn write(root: &Path, dir: &str, pkg: Value) {
    let path = root.join(dir);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn check_link(root: &Path, name: &str, expected: &str) {
    let link = root.join("node_modules").join(name);
    assert!(link.is_symlink());
    assert_eq!(
        link.canonicalize().unwrap(),
        root.join(expected).canonicalize().unwrap()
    );
}

#[test]
fn named_removal_preserves_unselected_link_to_previous_target() {
    for remove in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (dir, name) in [
            ("apps/x", "x"),
            ("foo/x", "x"),
            ("packages/a", "a"),
            ("packages/b", "b"),
            ("packages/c", "c"),
        ] {
            write(root, dir, json!({"name":name,"version":"1.2.3"}));
        }
        write(
            root,
            "",
            json!({"workspaces":["apps/*","packages/a","packages/c"]}),
        );
        install(root, &[]);
        check_link(root, "x", "apps/x");
        check_link(root, "a", "packages/a");
        write(
            root,
            "",
            json!({"workspaces":["foo/*","packages/b","packages/c"]}),
        );
        if remove {
            install(root, &["-w", "a", "-w", "c"]);
        } else {
            install(root, &["-w", "c"]);
        }
        let hidden = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let cache: Value = serde_json::from_slice(&hidden).unwrap();
        let packages = &cache["packages"];
        assert_eq!(packages["node_modules/x"]["resolved"], "apps/x");
        assert_eq!(packages["node_modules/c"]["resolved"], "packages/c");
        assert!(packages.get("node_modules/b").is_none());
        assert_eq!(packages.get("node_modules/a").is_none(), remove);
        assert_eq!(root.join("node_modules/a").is_symlink(), !remove);
        check_link(root, "x", "apps/x");
        check_link(root, "c", "packages/c");
        assert!(root.join("packages/a/package.json").is_file());
        assert!(!root.join("node_modules/b").exists());
    }
}
