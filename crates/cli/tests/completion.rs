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

#[test]
fn install_completes_only_one_package_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("arborist")).unwrap();
    fs::write(root.join("arborist/package.json"), "{}").unwrap();
    fs::write(root.join("arborist.txt"), "just a file").unwrap();
    fs::create_dir(root.join("other-dir")).unwrap();
    fs::write(root.join("other-dir/a"), "a").unwrap();
    let complete = |word: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["completion", "--", "mod", "install", word])
            .env("COMP_CWORD", "2")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(complete("./ar"), "arborist\n");
    for word in [
        "/does/not/exist",
        "./pa",
        "./othe",
        "http://path/to/url",
        "toto",
        "/",
    ] {
        assert_eq!(complete(word), "", "{word}");
    }
    fs::create_dir(root.join("art")).unwrap();
    fs::write(root.join("art/package.json"), "{}").unwrap();
    assert_eq!(complete("./ar"), "");
}
