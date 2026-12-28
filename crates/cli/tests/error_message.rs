//! Registry and platform diagnostics from npm/cli test/lib/utils/error-message.js.
#[path = "../src/utils/error_message.rs"]
mod error_message;
use error_message::describe;
use modpkg_npm_install_checks::{Environment, check_platform};
use serde_json::{Value, json};

#[test]
fn authentication() {
    assert_eq!(describe("E401: nope"), ("nope", String::new()));
    assert_eq!(describe("E401: "), ("", String::new()));
    for msg in ["EOTP: nope", "E401: one-time pass"] {
        let (summary, detail) = describe(msg);
        assert_eq!(
            summary,
            "This operation requires a one-time password from your authenticator."
        );
        assert_eq!(
            detail,
            "You can provide a one-time password by passing --otp=<code> to the command you ran.\nIf you already provided a one-time password then it is likely that you either typoed it, or it timed out. Please try again."
        );
    }
}

#[test]
fn missing_package() {
    assert_eq!(
        describe("E404: 404 not found"),
        ("not found", String::new())
    );
    for id in ["yolo", "@scope/yolo@1.0.0"] {
        let text = format!("E404: {id}: 404 not found");
        assert_eq!(
            describe(&text),
            (
                "not found",
                format!(
                    "\nThe requested resource '{id}' could not be found or you do not have permission to access it.\n\nNote that you can also install from a\ntarball, folder, http url, or git url."
                )
            )
        );
    }
    for (id, warning) in [
        (
            "x".repeat(215),
            "name can no longer contain more than 214 characters",
        ),
        (
            "node_modules".to_owned(),
            "node_modules is not a valid package name",
        ),
    ] {
        let text = format!("E404: {id}: 404 not found");
        assert!(describe(&text).1.contains(&format!(
            "This package name is not valid, because\n 1. {warning}"
        )));
    }
    let (_, detail) = describe("E404: http://evil:password@npmjs.org/not-found: 404 not found");
    assert!(detail.contains("http://evil:***@npmjs.org/not-found"));
    assert!(!detail.contains("password"));
}

fn platform(pkg: Value) -> (String, String) {
    let env = Environment {
        os: "posix",
        cpu: "x64",
        libc: Some("musl"),
    };
    let err = check_platform(&pkg, false, env).unwrap_err();
    let text = format!(
        "{}: {}",
        err.code,
        err.platform_message("lodash@1.0.0", env)
    );
    let (summary, detail) = describe(&text);
    (summary.to_string(), detail)
}
#[test]
fn bad_platform() {
    for (requirements, os, cpu) in [
        (json!({"os":"!yours","cpu":"x420"}), "!yours", "x420"),
        (
            json!({"os":["!yours","mine"],"cpu":["x867","x5309"]}),
            "!yours,mine",
            "x867,x5309",
        ),
    ] {
        let (summary, detail) = platform(requirements);
        let expected = json!({"os":os,"cpu":cpu});
        let current = json!({"os":"posix","cpu":"x64"});
        assert_eq!(
            summary,
            format!(
                "Unsupported platform for lodash@1.0.0: wanted {expected} (current: {current})"
            )
        );
        assert_eq!(
            detail,
            format!("Valid os:   {os}\nActual os:  posix\nValid cpu:  {cpu}\nActual cpu: x64")
        );
    }
    let (summary, detail) = platform(json!({"os":["!yours","mine"],"libc":[]}));
    assert_eq!(
        summary,
        r#"Unsupported platform for lodash@1.0.0: wanted {"os":"!yours,mine"} (current: {"os":"posix"})"#
    );
    assert_eq!(detail, "Valid os:  !yours,mine\nActual os: posix");
}
#[test]
fn network_and_storage() {
    for code in [
        "ETIMEDOUT",
        "ERR_SOCKET_TIMEOUT",
        "ENOTFOUND",
        "ECONNRESET",
        "EAI_FAIL",
    ] {
        let msg = format!("{code}: request failed");
        let (summary, detail) = describe(&msg);
        assert_eq!(summary, "request failed");
        assert!(detail.contains("network connectivity") && detail.contains("proxy"));
    }
    assert!(describe("ENOSPC: full").1.contains("disk space"));
    assert!(describe("EROFS: readonly").1.contains("symlinks"));
    assert!(
        describe("ETARGET: unavailable")
            .1
            .contains("package version")
    );
}

#[test]
fn clean_log() {
    use error_message::terminal;
    assert_eq!(terminal("test\0message"), "test^@message");
    assert_eq!(error_message::redact("test\0message"), "test\0message");
    let url = "https://registry.npmjs.org/-/user/token/";
    let info = format!("fetch DELETE 200 {url}npm_{} 477ms", "0".repeat(36));
    let expected = format!("fetch DELETE 200 {url}npm_*** 477ms");
    assert_eq!(terminal(&info), expected);
    for (input, expected) in [
        ("\x07\x1e\x1f\x7f", "^G^^^_^?"),
        ("\u{80}\u{87}\u{9e}\u{9f}", "^@^G^^^_"),
        ("\x1b[2A", "^[[2A"),
        ("\u{9d}echo goodbye\u{9c}", "^]echo goodbye^\\"),
        ("\x1b[123456789m", "^[[123456789m"),
    ] {
        assert_eq!(terminal(input), expected);
    }
    for safe in ["\t\n\x0b\r", "\x1b[m", "\x1b[38;5;254m", "🚀"] {
        assert_eq!(terminal(safe), safe);
    }
}

#[test]
fn missing_manifest_keeps_syscall_path_and_summary_separate() {
    let path = "demo's project/package.json";
    let message = error_message::missing_manifest(std::path::Path::new(path));
    let (syscall, filename, summary) = error_message::missing_file(&message).unwrap();
    assert_eq!(syscall, "open");
    assert_eq!(filename, path);
    assert_eq!(
        summary,
        "Could not read package.json: Error: ENOENT: no such file or directory, open 'demo's project/package.json'"
    );
    assert_eq!(describe(&message).0, summary);
}

#[test]
fn missing_shell_separates_executable_and_project_without_control_lines() {
    use std::path::Path;
    let message = error_message::missing_shell(Path::new("no\nshell"), Path::new("project"));
    assert_eq!(
        error_message::missing_file(&message),
        Some(("spawn noshell", "project", "spawn noshell ENOENT"))
    );
}
