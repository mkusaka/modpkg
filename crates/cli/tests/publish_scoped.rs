//! Port npm/cli test/lib/commands/publish.js:28,63 and stage/index.js:243.
//! The destination is explicitly bound to the package scope on the CLI.
#![cfg(target_os = "linux")]

use std::process::Command;

fn check(case: &str) {
    let result = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["../../tools/publish-scoped.py", env!("CARGO_BIN_EXE_mod")])
        .arg(case)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{case}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn scoped_publish_config_and_hooks() {
    check("publish");
}

#[test]
fn scoped_prepare_adds_publish_config() {
    check("prepare");
}

#[test]
fn scoped_stage_preserves_publish_config() {
    check("stage");
}

#[test]
fn scoped_destination_cannot_be_rebound() {
    check("reject");
}

// npm/cli test/lib/commands/unpublish.js:424,489,519. The upload and
// deletion fixtures share a CA generator, never a registry instance.
#[test]
fn unpublish_with_local_publish_config() {
    check("unpublish-local");
}

#[test]
fn unpublish_with_named_publish_config() {
    check("unpublish-named");
}

#[test]
fn unpublish_another_package_with_scope_mapping() {
    check("unpublish-scope");
}
