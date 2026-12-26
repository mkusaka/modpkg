use std::{fs, process::Command};
#[test]
fn init_prefix_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Example");
    let child = root.join("lib");
    fs::create_dir_all(&child).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap()
    };
    assert!(run(&["init", "-y"]).status.success());
    let bytes = fs::read(root.join("package.json")).unwrap();
    let pkg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(pkg["name"], "example");
    assert_eq!(pkg["type"], "commonjs");
    assert!(!run(&["init", "-y"]).status.success());
    assert_eq!(fs::read(root.join("package.json")).unwrap(), bytes);
    for (cmd, path) in [
        ("prefix", root.clone()),
        ("root", root.join("node_modules")),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg(cmd)
            .current_dir(&child)
            .output()
            .unwrap();
        assert!(out.status.success());
        let printed = String::from_utf8(out.stdout).unwrap();
        assert!(
            std::path::Path::new(printed.trim()).ends_with(path.strip_prefix(tmp.path()).unwrap())
        );
    }
}
