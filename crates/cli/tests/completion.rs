//! Selected completion cases from npm/cli test/lib/commands/completion.js.
use std::{fs, process::Command};
#[test]
fn complete_without_executing_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("package.json"),
        r#"{"scripts":{"build":"exit 1","build:docs":"exit 1","bad;echo":"exit 2"}}"#,
    )
    .unwrap();
    let run = |words: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["completion", "--"])
            .args(words)
            .env("COMP_CWORD", (words.len() - 1).to_string())
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    assert_eq!(run(&["mod", "run", "b"]), "build\nbuild:docs\n");
    assert!(run(&["mod", "inst"]).lines().any(|s| s == "install"));
    assert_eq!(run(&["mod", "pkg", "g"]), "get\n");
    assert_eq!(run(&["mod", "i", "--off"]), "--offline\n");
}
