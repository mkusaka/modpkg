//! npm/cli lib/commands/explain.js uses npm.prefix for both scopes.
use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn global_explain_uses_prefix_and_synthetic_root_dependencies() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("prefix");
    for (base, version) in [(root.clone(), "1.0.0"), (root.join("lib"), "2.0.0")] {
        let child = base.join("node_modules/lorem");
        fs::create_dir_all(&child).unwrap();
        fs::write(
            child.join("package.json"),
            format!(r#"{{"name":"lorem","version":"{version}"}}"#),
        )
        .unwrap();
    }
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"lorem":"1.0.0"}}"#,
    )
    .unwrap();
    for (args, spec) in [
        (["--global", "true", "why"], "*"),
        (["-L", "global", "explain"], "*"),
        (["--no-global", "false", "why"], "*"),
        (["--global", "false", "explain"], "1.0.0"),
        (["explain", "--global", "--local"], "1.0.0"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .arg("--prefix")
            .arg(&root)
            .args(args)
            .args(["lorem", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report[0]["version"], "1.0.0", "{args:?}");
        assert_eq!(report[0]["dependents"][0]["spec"], spec, "{args:?}");
    }
}
