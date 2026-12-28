//! Exercise the rebuild command's workspace selection on a real dependency tree.
use std::{fs, process::Command};

#[test]
fn workspace_rebuild_visits_hoisted_shared_and_nested_packages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    fs::create_dir_all(&modules).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"workspaces":["packages/*"],"dependencies":{"root-only":"*"}}"#,
    )
    .unwrap();
    for name in ["a", "b"] {
        let target = root.join("packages").join(name);
        fs::create_dir_all(&target).unwrap();
        let dep = format!("{name}-only");
        let pkg = serde_json::json!({
            "name":name,"version":"1.0.0","dependencies":{(dep):"*","shared":"*","nested":"*"}
        });
        fs::write(target.join("package.json"), pkg.to_string()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, modules.join(name)).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&target, modules.join(name)).unwrap();
    }
    let visited = [
        "node_modules/shared",
        "node_modules/a-only",
        "packages/a/node_modules/nested",
    ];
    let skipped = [
        "node_modules/b-only",
        "node_modules/root-only",
        "packages/b/node_modules/nested",
    ];
    for path in visited.into_iter().chain(skipped) {
        let dir = root.join(path);
        fs::create_dir_all(&dir).unwrap();
        let pkg = serde_json::json!({
            "name":dir.file_name().unwrap().to_str().unwrap(),"version":"1.0.0",
            "scripts":{"install":"echo ran > marker"}
        });
        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    }
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["rebuild", "--dangerously-allow-all-scripts"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    fs::write(root.join(".npmrc"), "workspace[]=a\n").unwrap();
    run(&[]);
    for path in visited {
        let marker = root.join(path).join("marker");
        assert!(marker.is_file(), "{path}");
        fs::remove_file(marker).unwrap();
    }
    for path in skipped {
        assert!(!root.join(path).join("marker").exists(), "{path}");
    }
    fs::remove_file(root.join(".npmrc")).unwrap();
    run(&["-w", "a"]);
    for path in visited {
        assert!(root.join(path).join("marker").exists(), "{path}");
    }
    for path in skipped {
        assert!(!root.join(path).join("marker").exists(), "{path}");
    }
    fs::write(root.join(".npmrc"), "workspaces=false\n").unwrap();
    run(&[]);
    let marker = root.join("node_modules/root-only/marker");
    assert!(marker.is_file());
    assert!(!root.join("node_modules/b-only/marker").exists());
    fs::remove_file(marker).unwrap();
    run(&["--no-workspaces"]);
    assert!(root.join("node_modules/root-only/marker").exists());
    assert!(!root.join("node_modules/b-only/marker").exists());
}
