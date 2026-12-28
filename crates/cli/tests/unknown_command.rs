//! npm/cli lib/utils/error-message.js and did-you-mean.js through CLI dispatch.
use std::{fs, path::Path, process::Command};

fn invoke(dir: &Path, args: &[&str], code: i32) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_cache", dir.join("cache"))
        .env("npm_config_offline", "true")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
    assert!(out.stderr.is_empty(), "{args:?} {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn command_suggestions_precede_local_scripts_and_bins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = r#"{"name":"demo","scripts":{"instalx":"exit 2"},"bin":{"instalx":"cli.js"}}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    let out = invoke(root, &["instalx"], 1);
    assert_eq!(
        out,
        concat!(
            "Unknown command: \"instalx\"\n\n\nDid you mean one of these?\n",
            "  mod install # Install a package\n",
            "  mod run instalx # run the \"instalx\" package script\n",
            "  mod exec instalx # run the \"instalx\" command from either this or a remote npm package\n",
            "To see a list of supported mod commands, run:\n  mod help\n",
        )
    );
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        manifest
    );
    assert!(!root.join("node_modules").exists());
}

#[test]
fn ambiguous_prefix_is_unknown_even_with_usage_requested() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{").unwrap();
    for args in [&["p"][..], &["p", "--usage"], &["p", "--help"]] {
        assert_eq!(
            invoke(tmp.path(), args, 1),
            "Unknown command: \"p\"\n\nTo see a list of supported mod commands, run:\n  mod help\n"
        );
    }
    let report = invoke(tmp.path(), &["p", "--json"], 1);
    let (_, error) = report.split_once("  mod help\n").unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(error).unwrap(),
        serde_json::json!({"error":{"code":"EUNKNOWNCOMMAND","summary":"","detail":""}})
    );
}

#[test]
fn explicit_alias_unique_prefix_and_camel_case_keep_canonical_usage() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    for (name, command) in [
        ("ins", "install"),
        ("install-cl", "ci"),
        ("installTe", "install-test"),
        ("runScript", "run"),
        ("rum", "run"),
    ] {
        let usage = invoke(tmp.path(), &[command, "--usage"], 0);
        assert_eq!(invoke(tmp.path(), &[name, "--usage"], 0), usage, "{name}");
    }
}

#[test]
fn silent_preserves_standard_output_and_json_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    let plain = invoke(root, &["missing-command"], 1);
    assert!(plain.starts_with("Unknown command: \"missing-command\"\n"));
    assert_eq!(invoke(root, &["--silent", "missing-command"], 1), plain);
    let json = invoke(root, &["missing-command", "--json", "--silent"], 1);
    let error = json.strip_prefix(&plain).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(error).unwrap(),
        serde_json::json!({"error":{"code":"EUNKNOWNCOMMAND","summary":"","detail":""}})
    );
}

#[test]
fn command_is_not_an_option_and_control_bytes_are_escaped() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    // npm removes the command before checking the remaining argv for Unicode dashes.
    for (word, shown) in [
        ("\u{2014}oops", "\u{2014}oops"),
        ("bad\u{2212}cmd", "bad\u{2212}cmd"),
        ("bad\x1bcmd", "bad^[cmd"),
        ("bad\x7fcmd", "bad^?cmd"),
        ("bad\u{9b}cmd", "bad^[cmd"),
    ] {
        let out = invoke(tmp.path(), &[word], 1);
        assert!(out.starts_with(&format!("Unknown command: \"{shown}\"\n")));
        assert!(!out.chars().any(|c| c.is_control() && c != '\n'));
    }
}

#[test]
fn malformed_commands_never_echo_urls_or_terminal_sequences() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    let token = format!("npm_{}", "x".repeat(36));
    let report = invoke(tmp.path(), &[&token], 1);
    assert!(report.starts_with("Unknown command: \"npm_***\""));
    assert!(!report.contains(&token));
    for word in [
        "https://fixture:secret@registry.invalid/package",
        "https://registry.invalid/",
        "bad\x1b[32mcmd",
        "bad\ncmd",
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("npm_config_offline", "true")
            .arg(word)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(!stderr.contains(word));
        assert!(!stderr.contains("secret"));
        assert!(!stderr.contains("registry.invalid"));
        assert!(!stderr.contains('\x1b'));
    }
}

#[test]
fn only_home_is_an_alias_for_docs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = r#"{"name":"demo","homepage":"https://example.test/"}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    assert_eq!(
        invoke(root, &["home", "--browser=false"], 0),
        "demo docs available at the following URL:\nhttps://example.test/\n"
    );
    assert_eq!(
        invoke(root, &["homepage", "--browser=false"], 1),
        concat!(
            "Unknown command: \"homepage\"\n\n",
            "To see a list of supported mod commands, run:\n  mod help\n"
        )
    );
}
