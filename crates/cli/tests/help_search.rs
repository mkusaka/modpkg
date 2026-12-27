//! Ported from npm/cli test/lib/commands/help-search.js using mod's built-in topics.
use std::process::{Command, Output};

fn invoke(args: &[&str]) -> Output {
    let root = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env("HOME", root.path())
        .env("USERPROFILE", root.path())
        .env("npm_config_cache", root.path().join("cache"))
        .arg("help-search")
        .args(args)
        .output()
        .unwrap()
}

fn search(args: &[&str]) -> String {
    let result = invoke(args);
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn exec_hits() {
    let output = search(&["exec"]);
    assert!(output.starts_with("Top hits for \"exec\""));
    assert!(
        output
            .lines()
            .any(|line| line.starts_with("mod help exec "))
    );
    assert!(!output.contains('\x1b'));
}

#[test]
fn usage_without_terms() {
    for args in [&[][..], &["--long", "--color=always"][..]] {
        let result = invoke(args);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains("mod help-search <text...>"), "{error}");
    }
}

#[test]
fn long_color() {
    let output = search(&["help-search", "--long", "--color=always"]);
    assert!(output.contains("mod \x1b[34mhelp-search\x1b[39m <text...> [--long]"));
    assert!(output.contains("Search built-in command descriptions and options."));
    let plain = search(&["help-search", "--long", "--no-color"]);
    assert!(!plain.contains('\x1b'));
    let clean = output.replace("\x1b[34m", "").replace("\x1b[39m", "");
    assert_eq!(clean, plain);
    let mixed = search(&["-l", "--color", "always", "HELP-SEARCH", "help"]);
    assert!(mixed.contains("mod \x1b[34mhelp-search\x1b[39m <text...>"));
    assert!(!search(&["--color=always", "exec"]).contains('\x1b'));
}
