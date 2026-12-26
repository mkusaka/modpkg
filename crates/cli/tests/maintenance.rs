use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn local_diagnostics_do_not_contact_a_registry() {
    let d = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(d.path())
        .args(["doctor", "versions", "environment", "permissions", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        data.as_array()
            .unwrap()
            .iter()
            .any(|item| item["check"] == "node" && item["ok"] == true)
    );
}

#[test]
fn edit_scoped_subpackage_and_count_patch_matches() {
    let d = tempfile::tempdir().unwrap();
    let pkg = d.path().join("node_modules/a/node_modules/@org/ui");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        d.path().join("package.json"),
        r#"{"name":"root","patchedDependencies":{"@org/ui":"all.patch","@org/ui@1":"v1.patch"}}"#,
    )
    .unwrap();
    fs::write(
        d.path().join("node_modules/a/package.json"),
        r#"{"name":"a","version":"2.0.0"}"#,
    )
    .unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"@org/ui","version":"1.1.1"}"#,
    )
    .unwrap();
    fs::write(
        d.path().join("editor.cjs"),
        "require('fs').writeFileSync(require('path').join(process.argv[2],'edited'),'ok')",
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(d.path())
            .args(args)
            .output()
            .unwrap()
    };
    assert!(
        !run(&["edit", "..", "--editor", "node editor.cjs"])
            .status
            .success()
    );
    let edited = run(&["edit", "a/@org/ui", "--editor", "node editor.cjs"]);
    assert!(edited.status.success(), "{edited:?}");
    assert!(pkg.join("edited").is_file());
    let ls = run(&["patch", "ls"]);
    assert_eq!(
        String::from_utf8(ls.stdout).unwrap(),
        "all.patch\t@org/ui\t(0 nodes)\nv1.patch\t@org/ui@1\t(1 node)\n"
    );
}
