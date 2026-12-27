//! A preview can inspect older lock data but cannot grant extraction rights.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;

#[test]
fn missing_integrity_is_allowed_for_a_preview_only() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let tree = Arborist::build_ideal_tree(
        json!({"name":"root","dependencies":{"tool":"1.0.0"}}),
        |_| {
            Ok(json!({
                "name":"tool","version":"1.0.0",
                "resolved":"https://registry.npmjs.org/tool/-/tool-1.0.0.tgz"
            }))
        },
    )
    .unwrap();
    let options = ReifyOptions::default();
    arb.preview_ideal(&tree, options).unwrap();
    let error = arb.validate_ideal(&tree, options).unwrap_err();
    assert_eq!(error.code, "ENOTSUP");
    assert!(error.message.contains("node_modules/tool"));
    assert!(!dir.path().join("node_modules").exists());
}
