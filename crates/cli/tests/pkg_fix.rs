//! npm/cli test/lib/commands/pkg.js fix.
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn pkg_fix_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("package.json");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["pkg", "fix"])
            .output()
            .unwrap()
    };
    let before = json!({"name":"@scope/foo","version":"v1.0.0","scripts":{"test":"./node_modules/.bin/tap test","bad":false},"bin":"./bin/cli.js","dependencies":["npm@1.0.0",false],"custom":true});
    fs::write(&file, before.to_string()).unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    let after: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        after,
        json!({"name":"@scope/foo","version":"1.0.0","scripts":{"test":"tap test"},"bin":{"foo":"bin/cli.js"},"dependencies":{"npm":"1.0.0"},"custom":true})
    );
    let invalid = r#"{"name":"foo","version":"latest"}"#;
    fs::write(&file, invalid).unwrap();
    assert!(!run().status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
}
