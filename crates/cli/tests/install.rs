use std::{fs, process::Command};
#[test]
fn local_dependency_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("vendor")).unwrap();
    fs::write(
        root.join("vendor/package.json"),
        r#"{"name":"fixture","version":"1.2.3"}"#,
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        "{\r\n\t\"name\": \"root\"\r\n}\r\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    run(&["install", "./vendor", "--offline"]);
    let file = fs::read_to_string(root.join("package.json")).unwrap();
    assert!(file.contains("\r\n\t\"dependencies\""));
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    for command in ["ci", "install"] {
        run(&[command, "--offline"]);
        assert_eq!(
            fs::canonicalize(root.join("node_modules/fixture")).unwrap(),
            fs::canonicalize(root.join("vendor")).unwrap()
        );
        assert_eq!(lock, fs::read(root.join("package-lock.json")).unwrap());
    }
    run(&["uninstall", "fixture", "--offline"]);
    assert!(!root.join("node_modules/fixture").exists());
    assert!(root.join("vendor/package.json").exists());
}

#[test]
fn dry_run_and_clean_reinstall() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = r#"{"name":"test","version":"1.0.0","scripts":{"postinstall":"node -e \"require('fs').writeFileSync('ran','true')\""}} "#;
    fs::write(root.join("package.json"), pkg).unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--offline", "--json"])
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        let result: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(result["added"], 0);
    };
    run(&["install", "--dry-run"]);
    assert!(!root.join("package-lock.json").exists());
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("ran").exists());
    run(&["install", "--ignore-scripts"]);
    let lock = root.join("package-lock.json");
    let bytes = fs::read_to_string(&lock).unwrap() + "\n";
    fs::write(&lock, &bytes).unwrap();
    let marker = root.join("node_modules/manual");
    fs::write(&marker, "test").unwrap();
    run(&["install", "--ignore-scripts"]);
    assert!(marker.exists());
    run(&["ci", "--dry-run"]);
    assert!(marker.exists());
    assert!(!root.join("ran").exists());
    run(&["ci", "--ignore-scripts"]);
    assert!(!marker.exists());
    assert_eq!(fs::read_to_string(&lock).unwrap(), bytes);
    assert_eq!(fs::read_to_string(root.join("package.json")).unwrap(), pkg);
}
