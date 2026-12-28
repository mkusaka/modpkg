//! npm/cli 7acc37758c66, workspaces/arborist/test/audit-report.js:145,166.
//! Keep audit-nyc-mkdirp's manifest, v1 graph, advisory-bulk and the full
//! registry timestamps for both direct dependencies. Omit tarball transport
//! fields and reuse the same pinned version histories as audit_levels.rs.
use modpkg_arborist::{
    audit_report::{AuditReport, AuditSummary},
    Arborist, Shrinkwrap,
};
use serde_json::{json, Value};

fn calculate(before: Option<i64>) -> AuditSummary {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/audit-outdated.json")).unwrap();
    let releases: Value = serde_json::from_str(include_str!("fixtures/audit-levels.json")).unwrap();
    let lock = Shrinkwrap::from_json(fixture["lock"].clone()).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, Some(fixture["manifest"].clone())).unwrap();
    assert_eq!(tree.inventory.iter().len(), 330);
    let report = AuditReport::new(&tree, &[]);
    let packument = |name: &str| {
        let history = releases["histories"].get(name).expect(name);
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
        let mut pack = json!({
            "name":name, "versions":versions, "dist-tags":{"latest":history["latest"]}
        });
        if let Some(times) = fixture["time"].get(name) {
            pack["time"] = times.clone();
        }
        Ok(Some(pack))
    };
    match before {
        Some(ms) => report.calculate_before(&fixture["bulk"], 1, packument, ms),
        None => report.calculate(&fixture["bulk"], 1, packument),
    }
    .unwrap()
}

fn compare(summary: AuditSummary, expected: &str) {
    let report: Value = serde_json::from_str(expected).unwrap();
    let entries = &summary.json["vulnerabilities"];
    for (name, entry) in report["vulnerabilities"].as_object().unwrap() {
        assert_eq!(&entries[name], entry, "{name}");
    }
    assert_eq!(serde_json::to_string_pretty(&summary.json).unwrap(), expected);
    assert_eq!(summary.top_vulns.len(), 1);
    assert_eq!(entries["nyc"]["range"], "6.2.0-alpha - 13.1.0");
    assert_eq!(entries["mkdirp"]["range"], "0.4.1 - 0.5.1");
}

const SNAPSHOT: &str = include_str!("fixtures/audit-outdated.expected.json");

#[test]
fn audit_outdated_nyc_and_mkdirp() {
    // Direct map mutation is rejected by the AuditReport compile-fail doctest.
    compare(calculate(None), SNAPSHOT.trim_end());
}

#[test]
fn audit_outdated_nyc_and_mkdirp_with_before() {
    // The two pinned JSON snapshots differ by exactly this one field.
    let mut expected: Value = serde_json::from_str(SNAPSHOT).unwrap();
    expected["vulnerabilities"]["mkdirp"]["fixBlockedByReleaseAge"] = json!({
        "version":"0.5.5", "before":"2020-01-01T00:00:00.000Z"
    });
    compare(
        calculate(Some(1_577_836_800_000)),
        &serde_json::to_string_pretty(&expected).unwrap(),
    );
}
