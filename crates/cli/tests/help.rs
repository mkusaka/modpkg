//! Local terminal help scenarios from npm/cli test/lib/commands/help.js.
use std::process::Command;

fn invoke(args: &[&str], ok: bool) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(tmp.path())
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn list_commands() {
    let out = invoke(&["--help"], true);
    assert!(out.contains("mod install"));
    assert!(out.contains("mod ci"));
    assert!(out.contains("Compatibility is partial"));
    assert_eq!(invoke(&["help"], true), out);
}
#[test]
fn single_topic_and_alias() {
    let out = invoke(&["help", "run"], true);
    assert!(out.contains("--workspace"));
    assert_eq!(invoke(&["help", "run-script"], true), out);
    assert_eq!(invoke(&["run", "--help"], true), out);
    assert!(invoke(&["help", "exec"], true).contains("No automatic package downloads"));
    invoke(&["help", "unknown"], false);
}

#[test]
fn search_multiple_terms_long_output_and_misses() {
    let text = invoke(&["help-search", "DEPENdencies", "offline"], true);
    assert!(text.starts_with("Top hits for \"DEPENdencies\" \"offline\""));
    let first = text.lines().nth(2).unwrap();
    assert!(first.contains("DEPENdencies:") && first.contains("offline:"));
    assert!(text.lines().filter(|s| s.starts_with("mod help ")).count() <= 10);
    let text = invoke(&["help-search", "--long", "--sbom-format"], true);
    assert!(text.contains("mod help sbom"));
    assert!(text.contains("software bill of materials"));
    assert_eq!(
        invoke(&["help-search", "zzz_not_found"], true).trim(),
        "No matches in help for: zzz_not_found"
    );
    invoke(&["help-search"], false);
}

#[test]
fn startup_shortcuts_preserve_aliases_and_exact_output() {
    let help = invoke(&[], true);
    for flag in ["-h", "--help", "help"] {
        assert_eq!(invoke(&[flag], true), help);
    }
    assert!(!help.lines().any(|line| line.ends_with(' ')));
    let version = format!("{}\n", env!("CARGO_PKG_VERSION"));
    for flag in ["-v", "--version"] {
        assert_eq!(invoke(&[flag], true), version);
    }
    assert_eq!(
        invoke(&["help", "installTest"], true),
        invoke(&["help", "install-test"], true)
    );
    assert_eq!(
        invoke(&["i", "--help"], true),
        invoke(&["install", "--help"], true)
    );
}
