//! Ported from npm/cli test/lib/cli/exit-handler.js (ISC).
#[path = "../src/utils/error_message.rs"]
mod error_message;
#[path = "../src/utils/exit_handler.rs"]
mod handler;
use handler::{ExitHandler, merge_error};
use serde_json::{Value, json};

#[test]
fn standard_error() {
    let message = "Error: EBADTHING Something happened";
    assert_eq!(
        merge_error([], None, message, ""),
        json!({"error":{"code":"EBADTHING","summary":message,"detail":""}})
    );
    let dir = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["ci", "--json", "--offline", "--ignore-scripts"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(parsed["error"]["summary"].is_string());
    assert_eq!(parsed["error"]["code"], "ENOENT");
    assert_eq!(
        parsed["error"]["detail"],
        "This is related to mod not being able to find a file.\n"
    );
}
#[test]
fn merged_buffers() {
    let message = "Error: EBADTHING Something happened";
    let output = merge_error(
        [json!({"output_data":1}), json!({"more_data":2})],
        None,
        message,
        "",
    );
    assert_eq!(
        output,
        json!({"output_data":1,"more_data":2,"error":{"code":"EBADTHING","summary":message,"detail":""}})
    );
}
#[test]
fn options_stop_at_child_separator() {
    let mut handler = ExitHandler::default();
    handler.options(
        &[
            "--json",
            "--no-json",
            "--loglevel",
            "silent",
            "--",
            "--json",
        ]
        .map(String::from),
    );
    assert!(handler.silent && !handler.json);
    handler.written = true;
    handler.report("no additional output");
}

#[test]
fn sensitive_info() {
    let source = "Error at registry: https://user:pass@registry.npmjs.org/";
    let stack = "dummy stack trace at https://user:pass@registry.npmjs.org/";
    let report = merge_error([], Some("ENOAUDIT"), source, stack);
    assert_eq!(
        report["error"]["summary"],
        "Error at registry: https://user:***@registry.npmjs.org/"
    );
    assert_eq!(
        report["error"]["detail"],
        "dummy stack trace at https://user:***@registry.npmjs.org/"
    );
    let token = format!("npm_{}", "x".repeat(36));
    assert_eq!(error_message::redact(&token), "npm_***");
    assert_eq!(
        error_message::redact("npm_config_cache"),
        "npm_config_cache"
    );
}

#[test]
fn missing_file() {
    let (summary, detail) = error_message::describe("ENOENT: foo");
    assert_eq!(summary, "foo");
    assert_eq!(
        detail,
        "This is related to mod not being able to find a file.\n"
    );
}

#[test]
fn missing_lock() {
    let (summary, detail) = error_message::describe("ENOLOCK: foo");
    assert_eq!(summary, "This command requires an existing lockfile.");
    assert_eq!(
        detail,
        "Try creating one first with: mod i --package-lock-only\nOriginal error: foo"
    );
}

fn invalid_file(name: &str, contents: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, contents).unwrap();
    modpkg_package_json::PackageJson::load_file(&path)
        .err()
        .unwrap()
}

#[test]
fn manifest_conflict() {
    let conflict: String =
        serde_json::from_str(include_str!("fixtures/merge-conflict.json")).unwrap();
    for text in [conflict.to_owned(), conflict.replace('\n', "\r\n")] {
        let message = invalid_file("package.json", &text);
        let (summary, detail) = error_message::describe(&message);
        assert_eq!(summary, "");
        assert_eq!(
            detail,
            "Merge conflict detected in your package.json.\n\nPlease resolve the package.json conflict and retry."
        );
    }
}

#[test]
fn bad_json() {
    for name in ["package.json", "blerg.json"] {
        let message = invalid_file(name, "not even slightly json");
        let (summary, detail) = error_message::describe(&message);
        assert!(summary.starts_with("Invalid package.json"));
        assert_eq!(
            detail,
            "Failed to parse JSON data.\nNote: package.json must be actual JSON, not just JavaScript."
        );
    }
}
