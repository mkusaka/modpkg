//! npm/cli Arborist bundled dependencies. Install and replay without any registry.
use serde_json::{Value, json};
use std::{fs, process::Command};
#[test]
fn install_and_replay_nested_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let run = |args: &[&str], success: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--ignore-scripts"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
        String::from_utf8(if success { out.stdout } else { out.stderr }).unwrap()
    };
    fs::write(root.join("package.json"), r#"{"name":"app"}"#).unwrap();
    let source = root.join("source");
    let a = source.join("node_modules/@demo/a");
    let b = a.join("node_modules/b");
    fs::create_dir_all(&b).unwrap();
    fs::write(source.join("package.json"),json!({"name":"source","version":"1.0.0","dependencies":{"@demo/a":"^1"},"bundleDependencies":["@demo/a"]}).to_string()).unwrap();
    fs::write(
        a.join("package.json"),
        json!({"name":"@demo/a","version":"1.2.3","dependencies":{"b":"^2"}}).to_string(),
    )
    .unwrap();
    fs::write(
        b.join("package.json"),
        json!({"name":"b","version":"2.0.0"}).to_string(),
    )
    .unwrap();
    fs::write(b.join("data"), "nested").unwrap();
    run(&["pack", "./source"], true);
    let result: Value = serde_json::from_str(&run(
        &["install", "./source-1.0.0.tgz", "--offline", "--json"],
        true,
    ))
    .unwrap();
    assert_eq!(result["added"], 1);
    let file = root.join("package-lock.json");
    let saved = fs::read(&file).unwrap();
    let mut lock: Value = serde_json::from_slice(&saved).unwrap();
    let loc = "node_modules/source/node_modules/@demo/a/node_modules/b";
    let data = root.join(loc).join("data");
    assert_eq!(
        lock["packages"][loc],
        json!({"version":"2.0.0","inBundle":true})
    );
    fs::remove_file(&data).unwrap();
    run(&["ci", "--offline"], true);
    assert_eq!(fs::read_to_string(&data).unwrap(), "nested");
    run(&["install", "--offline"], true);
    assert_eq!(fs::read(&file).unwrap(), saved);
    lock["packages"][loc]["version"] = "2.1.0".into();
    fs::write(&file, lock.to_string()).unwrap();
    assert!(run(&["ci", "--offline"], false).contains("EINVALIDPACKAGEDATA"));
    assert_eq!(fs::read_to_string(&data).unwrap(), "nested");
    lock["packages"][loc]["resolved"] = "https://registry.npmjs.org/b".into();
    fs::write(&file, lock.to_string()).unwrap();
    assert!(run(&["ci", "--offline"], false).contains("EINVALIDBUNDLE"));
    assert_eq!(fs::read_to_string(&data).unwrap(), "nested");
}
