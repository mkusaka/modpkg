//! npm/cli 7acc37758c66, workspaces/arborist/test/audit-report.js:40.
//! audit-all-severities retains all v1 nodes and requires edges, excluding
//! tarball addresses and integrity. The bulk input projects the mock
//! registry's converted advisories. Group the pinned registry-mocks/content
//! releases by their relevant dependency specs. No registry access is used.
//! The expected file is the upstream JSON string snapshot, including key order.
use modpkg_arborist::{audit_report::AuditReport, Arborist, Shrinkwrap};
use serde_json::{json, Value};

fn packument(name: &str, history: &Value) -> Value {
    let mut versions = serde_json::Map::new();
    for group in history["groups"].as_array().unwrap() {
        for version in group["versions"].as_array().unwrap() {
            let key = version.as_str().unwrap();
            let manifest = json!({
                "name":name, "version":version, "dependencies":group["deps"]
            });
            assert!(versions.insert(key.to_owned(), manifest).is_none());
        }
    }
    json!({
        "name":name, "versions":versions, "dist-tags":{"latest":history["latest"]}
    })
}

#[test]
fn all_severity_levels() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/audit-levels.json")).unwrap();
    let lock = Shrinkwrap::from_json(fixture["lock"].clone()).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, Some(fixture["manifest"].clone())).unwrap();
    assert_eq!(tree.inventory.iter().len(), 519);
    let summary = AuditReport::new(&tree, &[])
        .calculate(&fixture["bulk"], 1, |name| {
            let history = fixture["histories"].get(name).expect(name);
            Ok(Some(packument(name, history)))
        })
        .unwrap();

    let expected = include_str!("fixtures/audit-levels.expected.json").trim_end();
    let report: Value = serde_json::from_str(expected).unwrap();
    // Report mismatches by package before checking the complete serialization.
    for (name, entry) in report["vulnerabilities"].as_object().unwrap() {
        assert_eq!(&summary.json["vulnerabilities"][name], entry, "{name}");
    }
    assert_eq!(serde_json::to_string_pretty(&summary.json).unwrap(), expected);
    assert_eq!(summary.top_vulns.len(), 2);
}
