//! Global registration and local linking cases from npm/cli test/lib/commands/link.js.
use std::{fs, process::Command};
#[test]
fn scoped_registration_and_local_link() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let lib = dir.path().join("lib");
    let prefix = dir.path().join("global");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&lib).unwrap();
    fs::write(
        lib.join("package.json"),
        r#"{"name":"@org/tool","version":"1.0.0","bin":{"tool":"tool.js"}}"#,
    )
    .unwrap();
    fs::write(lib.join("tool.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(app.join("package.json"), "{}").unwrap();
    let run = |dir: &std::path::Path, args: &[&str], ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(dir)
            .args(["link", "--prefix"])
            .arg(&prefix)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
    };
    run(&lib, &["--dry-run"], true);
    assert!(!prefix.exists());
    run(&lib, &[], true);
    run(&app, &["@org/tool"], true);
    run(&app, &["@org/tool"], true);
    assert_eq!(
        app.join("node_modules/@org/tool").canonicalize().unwrap(),
        lib.canonicalize().unwrap()
    );
    assert!(app.join("node_modules/.bin/tool").is_file());
    assert_eq!(fs::read_to_string(app.join("package.json")).unwrap(), "{}");
    assert!(!app.join("package-lock.json").exists());
    fs::create_dir_all(prefix.join(if cfg!(windows) {
        "node_modules/existing"
    } else {
        "lib/node_modules/existing"
    }))
    .unwrap();
    run(&lib, &["missing"], false);
}
