use std::{fs, process::Command};
#[test]
fn dry_run_preserves_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = root.join("node_modules/unused");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"unused","version":"1.0.0"}"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .arg("prune")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap()
    };
    assert!(!run(&[]).status.success());
    assert!(pkg.exists());
    fs::write(root.join("package.json"), r#"{"name":"fixture"}"#).unwrap();
    assert!(run(&["--dry-run"]).status.success());
    assert!(pkg.exists());
    assert!(run(&[]).status.success());
    assert!(!pkg.exists());
}
#[test]
fn dedupe_and_preview() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = serde_json::json!({"name":"fixture","dependencies":{"x":"1","a":"1"}});
    let lock = serde_json::json!({"lockfileVersion":3,"packages":{
 "":pkg,"node_modules/x":{"version":"1.0.0"},"node_modules/a":{"version":"1.0.0","dependencies":{"x":"1"}},"node_modules/a/node_modules/x":{"version":"1.1.0"}}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let file = root.join("package-lock.json");
    fs::write(&file, lock.to_string()).unwrap();
    let original = fs::read(&file).unwrap();
    for (name, flag) in [
        ("dedupe", Some("--dry-run=true")),
        ("dedupe", None),
        ("find-dupes", Some("--no-dry-run")),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.args([name, "--json", "--package-lock-only"]);
        if let Some(arg) = flag {
            cmd.arg(arg);
        } else {
            cmd.env("npm_config_dry_run", "true");
        }
        let result = cmd.current_dir(root).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["removed"],
            1
        );
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    for cmd in ["find-dupes", "dedupe"] {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .args([cmd, "--json", "--package-lock-only"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["removed"],
            1
        );
        let current: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            current["packages"]
                .get("node_modules/a/node_modules/x")
                .is_some(),
            cmd == "find-dupes"
        );
    }
}
