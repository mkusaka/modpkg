use std::{fs, process::Command};
#[test]
fn install_strategy_flags_and_invalid_strategies() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{}").unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .args(args)
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    run(&["install", "--install-strategy", "nested"]);
    run(&["ci", "--install-strategy=shallow"]);
    run(&["install", "--legacy-bundling"]);
    run(&["ci", "--global-style"]);
    let before = fs::read(root.path().join("package-lock.json")).unwrap();
    run(&["install", "--install-strategy=linked"]);
    // npm 12.2.3 warns and uses the default strategy for an invalid choice.
    let warning = run(&["ci", "--install-strategy", "missing"]);
    assert_eq!(
        warning.lines().collect::<Vec<_>>(),
        [
            r#"mod warn invalid config install-strategy="missing" set in command line options"#,
            "mod warn invalid config Must be one of: hoisted, nested, shallow, linked",
        ]
    );
    assert_eq!(
        fs::read(root.path().join("package-lock.json")).unwrap(),
        before
    );
}
