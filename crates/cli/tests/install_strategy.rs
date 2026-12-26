use std::{fs, process::Command};
#[test]
fn install_strategy_flags_and_invalid_strategies() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("package.json"), "{}").unwrap();
    let run = |args: &[&str], success: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .args(args)
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{args:?} {out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    run(&["install", "--install-strategy", "nested"], true);
    run(&["ci", "--install-strategy=shallow"], true);
    run(&["install", "--legacy-bundling"], true);
    run(&["ci", "--global-style"], true);
    let before = fs::read(root.path().join("package-lock.json")).unwrap();
    assert!(run(&["install", "--install-strategy=linked"], false).contains("ENOTSUP"));
    assert!(run(&["ci", "--install-strategy", "missing"], false).contains("EUSAGE"));
    assert_eq!(
        fs::read(root.path().join("package-lock.json")).unwrap(),
        before
    );
}
