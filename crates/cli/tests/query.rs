use serde_json::{Value, json};
use std::{fs, process::Command};
#[test]
fn query_lock() {
    let path = tempfile::tempdir().unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{"":{"name":"project","dependencies":{"a":"*"}},"node_modules/a":{"version":"1.0.0","dependencies":{"b":"*"}},"node_modules/b":{"version":"1.2.3"}}});
    fs::write(path.path().join("package-lock.json"), lock.to_string()).unwrap();
    let run = |s: &str| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .args(["query", s, "--package-lock-only"])
            .current_dir(path.path())
            .output()
            .unwrap()
    };
    for (q, n) in [
        (":root > *", 1),
        (":root > #b", 0),
        ("#a, #b, #a", 2),
        ("[version=1.2.3]", 1),
        ("*", 3),
    ] {
        let result = run(q);
        assert!(result.status.success(), "{result:?}");
        let items: Vec<Value> = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(items.len(), n, "{q}");
    }
    assert!(!run(":unsupported").status.success());
}
