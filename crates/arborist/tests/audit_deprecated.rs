//! npm/cli workspaces/arborist/test/arborist/audit.js:30 (ISC).
//! All inputs are local copies or projections of the pinned test fixtures.
use modpkg_arborist::{audit_report::AuditReport, Arborist};
use serde_json::{json, Value};
use std::fs;

#[test]
fn audit_finds_the_bad_deps() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // deprecated-dep shares the v1 lock used by build-ideal-tree.js.
    let lock = include_str!("fixtures/ideal-audit-lock.json");
    let pkg = json!({"dependencies":{"mkdirp":"^0.5.1 <0.5.4"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), lock).unwrap();
    let arb = Arborist::new(root);
    let tree = arb.load_audit_tree(false).unwrap();
    let report = AuditReport::new(&tree, &[]);
    // audit-nyc-mkdirp/advisory-bulk.json is the grouped projection of
    // all 13 records in the legacy audit.json used with convert: true.
    let bulk = report
        .request::<()>(|payload| {
            assert_eq!(
                json!(payload),
                json!({"mkdirp":["0.5.1"],"minimist":["0.0.8"]})
            );
            let data = include_str!("fixtures/audit-deprecated-bulk.json");
            Ok(serde_json::from_str(data).unwrap())
        })
        .unwrap()
        .unwrap();

    // registry-mocks/content/{mkdirp,minimist}.min.json, retaining all
    // versions, tags, dependency declarations and deprecation markers.
    let data = include_str!("fixtures/audit-deprecated-registry.json");
    let registry: Value = serde_json::from_str(data).unwrap();
    let result = report
        .calculate(&bulk, 0, |name| {
            let pack = registry.get(name).expect("unexpected package request");
            Ok(Some(pack.clone()))
        })
        .unwrap();
    assert!(result.top_vulns.is_empty());
    let records = result.json["vulnerabilities"].as_object().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.contains_key("minimist"));
    assert!(records.contains_key("mkdirp"));
    let after = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert_eq!(after, lock);
    assert!(!root.join("node_modules").exists());
}
