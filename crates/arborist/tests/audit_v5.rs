//! npm/cli 7acc37758c66, workspaces/arborist/test/audit-report.js:363.
//! eslintme's v1 lock retains every installed node and requires edge. Only
//! tarball URLs and integrity were removed. The bulk reply is unchanged.
//! Group the registry-mocks/content/*.min.json versions by the dependency
//! specs read during calculation. The expected value is the JSON projection
//! of tap-snapshots/test/audit-report.js.test.cjs (undefined fields omitted).
use modpkg_arborist::{audit_report::AuditReport, Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn packument(name: &str, groups: &Value) -> Value {
    let mut versions = serde_json::Map::new();
    for group in groups.as_array().unwrap() {
        for version in group["versions"].as_array().unwrap() {
            let key = version.as_str().unwrap();
            let manifest = json!({
                "name":name, "version":version, "dependencies":group["deps"]
            });
            assert!(versions.insert(key.to_owned(), manifest).is_none());
        }
    }
    json!({"name":name,"versions":versions})
}

#[test]
fn audit_report_with_a_lying_v5_lockfile() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/audit-v5.json")).unwrap();
    let lock = Shrinkwrap::from_json(fixture["lock"].clone()).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert_eq!(tree.inventory.iter().len(), 157);

    // npm 5 recorded a resolution, not the range accepted by this release.
    let parent = tree.inventory.get("node_modules/eslint").unwrap();
    assert_eq!(parent.edges_out["lodash"].spec, "4.17.5");
    let histories = &fixture["histories"];
    let published = packument("eslint", &histories["eslint"]);
    assert_eq!(
        published["versions"]["4.19.1"]["dependencies"]["lodash"],
        "^4.17.4"
    );

    let mut requested = BTreeSet::new();
    let mut summary = AuditReport::new(&tree, &[])
        .calculate(&fixture["bulk"], 1, |name| {
            requested.insert(name.to_owned());
            Ok(Some(packument(name, &histories[name])))
        })
        .unwrap();
    assert!(requested.contains("eslint"));
    assert!(requested.contains("mkdirp"));
    assert!(!summary.delete("eslint"));
    assert!(!summary.delete("eslint"));
    assert_eq!(summary.json, fixture["expected"]);
}
