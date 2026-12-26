use std::{fs, process::Command};
#[test]
fn ignore_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let child = root.join("node_modules/a");
    fs::create_dir_all(&child).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","dependencies":{"a":"*"},"allowScripts":{"a":true}}"#,
    )
    .unwrap();
    fs::write(
        child.join("package.json"),
        r#"{"name":"a","version":"1.0.0","scripts":{"install":"echo ran > marker"}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(["rebuild", "--ignore-scripts", "--json"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!child.join("marker").exists());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["scripts"],
        serde_json::json!([])
    );
}
