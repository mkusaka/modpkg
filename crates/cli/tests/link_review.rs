use serde_json::json;
use std::{fs, process::Command};

#[test]
fn strict_review_before_global_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let host = tmp.path().join("host");
    let source = tmp.path().join("canvas");
    let global = tmp.path().join("global");
    fs::create_dir(&host).unwrap();
    fs::create_dir(&source).unwrap();
    fs::write(host.join("package.json"), r#"{"name":"host"}"#).unwrap();
    let package = json!({
        "name":"canvas","version":"1.0.0","scripts":{"install":"echo fixture"}
    });
    fs::write(source.join("package.json"), package.to_string()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&host)
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env("npm_config_ignore_scripts", "false")
        .args(["link", "--strict-allow-scripts", "--prefix"])
        .arg(&global)
        .arg(&source)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("ESTRICTALLOWSCRIPTS"));
    assert!(!global.exists());
    assert!(!host.join("node_modules").exists());
}
