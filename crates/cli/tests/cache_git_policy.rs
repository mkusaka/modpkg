//! A denied Git cache request is handled before any Git command or cache write.
use serde_json::{Value, json};
use std::{path::Path, process::Command};

fn run(root: &Path, policy: &str, spec: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PATH", root.join("empty-path"))
        .env("TMPDIR", root)
        .args([
            "cache",
            "add",
            "--offline",
            "--ignore-scripts",
            "--json",
            "--cache",
        ])
        .arg(root.join("cache"))
        .arg(format!("--allow-git={policy}"))
        .arg(spec)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    for store in ["content-v2", "index-v5"] {
        assert!(
            !root.join("cache/_cacache").join(store).exists(),
            "{output:?}"
        );
    }
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn cache_add_applies_git_policy_before_fetcher_support() {
    let tmp = tempfile::tempdir().unwrap();
    for (spec, detail) in [
        ("npm/cli", r#"Refusing to fetch "github:npm/cli""#),
        (
            "example@github:npm/cli",
            r#"Refusing to fetch "example@github:npm/cli""#,
        ),
        // Never expose the user's filesystem path in an error response.
        ("git+file:///fixture/private-source#4444444", ""),
    ] {
        assert_eq!(
            run(tmp.path(), "none", spec),
            json!({"error": {"code": "EALLOWGIT", "summary": "Fetching packages of type \"git\" have been disabled", "detail": detail}}),
            "{spec}"
        );
    }
    // An allowed source must not claim that the policy denied it. Git
    // acquisition for this command is independent of the policy diagnostic.
    let allowed = run(
        tmp.path(),
        "root",
        "git+file:///fixture/private-source#4444444",
    );
    assert!(allowed["error"]["code"].is_string(), "{allowed}");
    assert_ne!(allowed["error"]["code"], "EALLOWGIT", "{allowed}");
}
