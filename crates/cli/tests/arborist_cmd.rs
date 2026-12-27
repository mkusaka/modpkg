//! npm/cli test/lib/arborist-cmd.js location and audit defaults.
use modpkg_config::Config;
use std::{collections::BTreeMap, fs};

fn check(local: bool, settings: &[&str], builtin: bool, expected: bool, warning: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    if local {
        fs::write(
            root.join("package.json"),
            r#"{"name":"testpkg","version":"1.0.0"}"#,
        )
        .unwrap();
    }
    let cli: BTreeMap<_, _> = settings
        .iter()
        .map(|key| (key.to_string(), "true".into()))
        .collect();
    let file = root.join("builtin");
    if builtin {
        fs::write(&file, "audit=true").unwrap();
    }
    let mut cfg = Config::load_from(
        root,
        &BTreeMap::new(),
        &cli,
        builtin.then_some(file.as_path()),
    )
    .unwrap();
    let mut log = None;
    cfg.arborist_defaults(root.join("package.json").is_file(), |msg| {
        log = Some(msg.to_owned());
    });
    assert_eq!(cfg.get("location").unwrap_or("user"), "user");
    assert_eq!(
        cfg.get("audit"),
        Some(if expected { "true" } else { "false" })
    );
    assert_eq!(
        log.as_deref(),
        warning.then_some(
            "config includes both --global and --audit, which is currently unsupported."
        )
    );
}

#[test]
fn no_manifest() {
    check(false, &[], false, false, false);
}

#[test]
fn manifest_present() {
    check(true, &[], false, true, false);
}

#[test]
fn explicitly_enabled() {
    check(false, &["audit"], false, true, false);
}

#[test]
fn builtin_config() {
    check(false, &[], true, true, false);
}

#[test]
fn global_warning() {
    check(false, &["global", "audit"], false, true, true);
    check(true, &["global"], false, false, false);
}
