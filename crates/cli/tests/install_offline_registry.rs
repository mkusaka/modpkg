//! npm 12.2.3 (npm/cli 7acc3775): cache-only registry metadata errors.
use serde_json::{Value, json};
use std::{
    fs,
    process::{Command, Output},
};

fn missing(deps: Value, settings: &str, args: &[&str]) -> Output {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let work = root.join("work");
    let home = root.join("home");
    fs::create_dir(&work).unwrap();
    fs::create_dir(&home).unwrap();
    let manifest = json!({"name":"fixture","version":"1.0.0","dependencies":deps}).to_string();
    fs::write(work.join("package.json"), &manifest).unwrap();
    fs::write(work.join(".npmrc"), settings).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.env_clear();
    for var in ["PATH", "SystemRoot", "COMSPEC", "PATHEXT"] {
        if let Some(v) = std::env::var_os(var) {
            cmd.env(var, v);
        }
    }
    let empty = root.join("empty.npmrc");
    fs::write(&empty, "").unwrap();
    let out = cmd
        .current_dir(&work)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("npm_config_globalconfig", &empty)
        .env("npm_config_userconfig", root.join("empty-user.npmrc"))
        .env("npm_config_cache", root.join("cache"))
        .args([
            "install",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--json",
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        fs::read_to_string(work.join("package.json")).unwrap(),
        manifest
    );
    assert!(!work.join("package-lock.json").exists());
    assert!(!work.join("node_modules").exists());
    out
}

#[test]
fn missing_ordinary_scoped_and_aliased_manifests_report_the_requested_endpoint() {
    let base = "@scope:registry=https://packages.example.invalid/team/\n";
    for (deps, settings, url) in [
        (
            json!({"husky":"^9.1.7"}),
            "",
            "https://registry.npmjs.org/husky",
        ),
        (
            json!({"@scope/pkg":"^1.0.0"}),
            base,
            "https://packages.example.invalid/team/@scope%2fpkg",
        ),
        (
            json!({"shown":"npm:@scope/actual@1.2.3"}),
            base,
            "https://packages.example.invalid/team/@scope%2factual",
        ),
    ] {
        let out = missing(deps, settings, &[]);
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = format!(
            "request to {url} failed: cache mode is 'only-if-cached' but no cached response is available."
        );
        assert_eq!(
            result,
            json!({"error":{"code":"ENOTCACHED","summary":summary,"detail":""}})
        );
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.contains("code ENOTCACHED") && stderr.contains(&summary),
            "{stderr}"
        );
    }
}

#[test]
fn invalid_registry_configuration_remains_separate_and_redacted() {
    for base in [
        "https://packages.example.invalid/?private-fixture-marker=yes",
        "https://fake-user:private-fixture-marker@packages.example.invalid/",
    ] {
        let out = missing(
            json!({"husky":"^9.1.7"}),
            &format!("registry={base}\n"),
            &[],
        );
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["error"]["code"], "EFETCH");
        for bytes in [out.stdout, out.stderr] {
            let text = String::from_utf8(bytes).unwrap();
            assert!(!text.contains("private-fixture-marker"), "{text}");
        }
    }
}

#[test]
fn explicit_registry_requests_report_the_same_endpoint_before_edits() {
    let scoped = "@scope:registry=https://packages.example.invalid/team/\n";
    for (args, settings, url) in [
        (
            &["husky@^9.1.7"][..],
            "",
            "https://registry.npmjs.org/husky",
        ),
        (
            &["@scope/pkg@latest"],
            scoped,
            "https://packages.example.invalid/team/@scope%2fpkg",
        ),
        (
            &["shown@npm:@scope/pkg@1.2.3"],
            scoped,
            "https://packages.example.invalid/team/@scope%2fpkg",
        ),
        (
            &["--dry-run", "husky@^9.1.7"],
            "",
            "https://registry.npmjs.org/husky",
        ),
        (
            &["--package-lock-only", "husky@^9.1.7"],
            "",
            "https://registry.npmjs.org/husky",
        ),
        (
            &["first@1", "second@1"],
            "",
            "https://registry.npmjs.org/first",
        ),
    ] {
        let out = missing(json!({}), settings, args);
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        let summary = format!(
            "request to {url} failed: cache mode is 'only-if-cached' but no cached response is available."
        );
        assert_eq!(
            result,
            json!({"error":{"code":"ENOTCACHED","summary":summary,"detail":""}}),
            "{args:?}"
        );
        assert!(String::from_utf8(out.stderr).unwrap().contains(&summary));
    }
}
