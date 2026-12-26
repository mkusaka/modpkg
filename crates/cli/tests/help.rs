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
