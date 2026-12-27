//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:1517.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

// test/fixtures/conflict-package-lock/package-lock.json
const LOCK: &str = concat!(
    "{\n",
    "  \"name\": \"conflict-package-lock\",\n",
    "  \"lockfileVersion\": 2,\n",
    "  \"requires\": true,\n",
    "  \"packages\": {\n",
    "    \"\": {\n",
    "      \"name\": \"conflict-package-lock\",\n",
    "      \"dependencies\": {\n",
    "        \"abbrev\": \"1\"\n",
    "      }\n",
    "    },\n",
    "    \"node_modules/abbrev\": {\n",
    "<<<<<<< HEAD\n",
    "      \"version\": \"1.1.1\",\n",
    "=======\n",
    "      \"version\": \"1.1.2\",\n",
    ">>>>>>> conflict\n",
    "      \"integrity\": \"sha512-nne9/IiQ/hzIhY6pdDnbBtz7DjPTKrY00P/zvPSm5pOFkl6xuGrGnXn/VtTNNfNtAfZ9/1RtehkszU9qcTii0Q==\"\n",
    "    }\n",
    "  },\n",
    "  \"dependencies\": {\n",
    "    \"abbrev\": {\n",
    "<<<<<<< HEAD\n",
    "      \"version\": \"1.1.1\",\n",
    "=======\n",
    "      \"version\": \"1.1.2\",\n",
    ">>>>>>> conflict\n",
    "    }\n",
    "  }\n",
    "}\n",
);

#[test]
fn no_old_lockfile_warning_with_a_conflict_package_lock() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir)
        .with_legacy_warnings(None, |heading, _, _| panic!("unexpected warning {heading}"));
    let root = json!({"name":"conflict-package-lock","dependencies":{"abbrev":"1"}});
    let installed = dir.join("node_modules/abbrev");
    fs::create_dir_all(&installed).unwrap();
    fs::write(
        installed.join("package.json"),
        r#"{"name":"abbrev","version":"1.1.1"}"#,
    )
    .unwrap();
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), LOCK).unwrap();
    assert_eq!(arb.frozen_tree().unwrap_err().code, "EJSONPARSE");
    let (old, reference) = arb.load_install_snapshot(LOCK.as_bytes()).unwrap();
    let ideal = arb
        .build_ideal_tree_at(root, Some(&old), &[], |_| panic!("unexpected fetch"))
        .unwrap();
    let output = reference
        .render_if_changed(ideal.lockfile().unwrap())
        .unwrap()
        .unwrap();
    let resolved: Value = serde_json::from_str(&output).unwrap();
    let package = &resolved["packages"]["node_modules/abbrev"];
    assert_eq!(package["version"], "1.1.1");
    assert!(package.get("integrity").is_none());
    arb.reify_incremental(ideal, ReifyOptions::default(), |node, dest| {
        fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
        Ok(())
    })
    .unwrap();
    assert!(installed.join("package.json").is_file());
}

#[test]
fn malformed_or_mixed_source_conflicts_remain_errors() {
    let temp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(temp.path());
    for input in [
        LOCK.replace("1.1.2", "broken"),
        LOCK.replace(">>>>>>> conflict", ""),
        LOCK.replace("=======", "||||||| base"),
        LOCK.replace("\"version\"", "\"integrity\""),
        LOCK.replacen("=======", "\"resolved\":\"file:other\",\n=======", 1),
    ] {
        let error = arb.load_install_snapshot(input.as_bytes()).err().unwrap();
        assert_eq!(error.code, "EJSONPARSE");
    }
}

#[test]
fn valid_alternatives_take_the_complete_local_document() {
    let temp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(temp.path());
    let (packages, _) = LOCK
        .split_once("  \"dependencies\": {\n    \"abbrev\": {")
        .unwrap();
    let valid = format!("{}\n}}", packages.trim_end().trim_end_matches(','));
    let (tree, _) = arb.load_install_snapshot(valid.as_bytes()).unwrap();
    let package = &tree.inventory.get("node_modules/abbrev").unwrap().package;
    assert_eq!(package["version"], "1.1.1");
    assert!(package["integrity"]
        .as_str()
        .unwrap()
        .starts_with("sha512-"));
}

#[test]
fn invalid_alternatives_cannot_supply_a_different_installed_pin() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let installed = dir.join("node_modules/abbrev");
    fs::create_dir_all(&installed).unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"root","dependencies":{"abbrev":"1"}}"#,
    )
    .unwrap();
    fs::write(
        installed.join("package.json"),
        r#"{"name":"abbrev","version":"1.1.2"}"#,
    )
    .unwrap();
    let arb = Arborist::new(dir);
    assert!(arb.load_install_snapshot(LOCK.as_bytes()).is_err());
}
