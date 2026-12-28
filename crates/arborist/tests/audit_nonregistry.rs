//! npm/cli workspaces/arborist/test/audit-report.js:54,70,87,571.
//! Pinned JSON snapshots with synthetic package labels. The calculation path
//! receives only the tree, bulk response and published version histories.
use modpkg_arborist::{
    audit_report::{AuditReport, AuditSummary, PackageDetail, Repair},
    Arborist, Shrinkwrap, Tree,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn load(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn render(case: &str, packages: Value, extra: Option<PackageDetail<'_>>) -> AuditSummary {
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/audit-nonregistry.json")).unwrap();
    let tree = load(packages);
    let report = AuditReport::new(&tree, &[]);
    let bulk = json!({"fixture-child":[{
        "id":1179,"url":"https://npmjs.com/advisories/1179","title":"Prototype Pollution",
        "severity":"low","vulnerable_versions":"<0.2.1 || >=1.0.0 <1.2.3"
    }]});
    let repair = Repair::Available(false);
    let mut details = vec![PackageDetail::repair("fixture-child", repair)];
    details.extend(extra);
    let summary = report.report_with_details(&bulk, 1, &details).unwrap();
    let computed = report
        .calculate(&bulk, 1, |name| {
            Ok(match name {
                "@fixture/parent" => Some(
                    json!({"versions":{"1.0.0":{"name":name,"version":"1.0.0","dependencies":{
                        "fixture-child":"git+https://example.invalid/child.git"
                    }}}}),
                ),
                "fixture-child" => Some(json!({"versions":{"0.0.8":{},"0.2.0":{},"0.2.1":{},"1.0.0":{},"1.2.2":{},"1.2.3":{}}})),
                _ => None,
            })
        })
        .unwrap();
    assert_eq!(computed.json, expected[case]);
    assert_eq!(computed.top_vulns, summary.top_vulns);
    assert_eq!(summary.json, expected[case]);
    summary
}

#[test]
fn direct_git_peer_snapshot() {
    let packages = json!({
        "":{"name":"project","peerDependencies":{
            "fixture-child":"git+https://example.invalid/fixture.git"
        }},
        "node_modules/fixture-child":{"version":"0.0.8","peer":true}
    });
    let result = render("direct", packages, None);
    assert!(result.top_vulns.contains("fixture-child"));
    let entries = &result.json["vulnerabilities"];
    assert_eq!(
        entries["fixture-child"]["nodes"],
        json!(["node_modules/fixture-child"])
    );
}

#[test]
fn indirect_git_dependency_snapshot() {
    let packages = json!({
        "":{"name":"project","devDependencies":{
            "@fixture/parent":"^1.0.0"
        }},
        "node_modules/@fixture/no-version":{},
        "node_modules/@fixture/parent":{"version":"1.0.0","dev":true,"dependencies":{
            "fixture-child":"git+https://example.invalid/child.git"
        }},
        "node_modules/fixture-child":{"version":"0.0.8","dev":true}
    });
    let parent = PackageDetail {
        name: "@fixture/parent",
        locations: &["node_modules/@fixture/parent"],
        via: &["fixture-child"],
        range: "*",
        severity: "low",
        repair: Repair::Available(false),
    };
    let result = render("indirect", packages, Some(parent));
    assert!(result.top_vulns.contains("@fixture/parent"));
    let entries = &result.json["vulnerabilities"];
    assert!(entries.get("@fixture/parent").is_some());
    assert!(entries.get("fixture-child").is_some());
}

#[test]
fn missing_packument_snapshot_preserves_empty_range() {
    let packages = json!({
        "":{"name":"project","optionalDependencies":{"@fixture/missing":"1.0.0"}},
        "node_modules/@fixture/missing":{"version":"1.0.0","optional":true,
            "dependencies":{"fixture-child":"0.0.8"}},
        "node_modules/fixture-child":{"version":"0.0.8","optional":true}
    });
    let parent = PackageDetail {
        name: "@fixture/missing",
        locations: &["node_modules/@fixture/missing"],
        via: &["fixture-child"],
        range: "",
        severity: "low",
        repair: Repair::Available(false),
    };
    let result = render("missing", packages, Some(parent));
    assert_eq!(result.top_vulns.len(), 1);
}

fn relationship(via: &'static [&'static str]) -> PackageDetail<'static> {
    PackageDetail {
        name: "A",
        locations: &["node_modules/A"],
        via,
        range: "*",
        severity: "high",
        repair: Repair::Available(false),
    }
}

#[test]
fn identical_ranges_keep_both_dependencies_independent_of_arrival_order() {
    let tree = load(json!({
        "":{"name":"root","dependencies":{"A":"1.0.0"}},
        "node_modules/A":{"version":"1.0.0","dependencies":{"B":"1.0.0","C":"1.0.0"}},
        "node_modules/B":{"version":"1.0.0"},
        "node_modules/C":{"version":"1.0.0"}
    }));
    let report = AuditReport::new(&tree, &[]);
    let bulk = json!({
        "B":[{"id":1,"url":"https://B","title":"B vuln",
            "severity":"high","vulnerable_versions":"*"}],
        "C":[{"id":2,"url":"https://C","title":"C vuln",
            "severity":"high","vulnerable_versions":"*"}]
    });
    let mut outputs = BTreeSet::new();
    for iteration in 0..5 {
        let mut details = vec![relationship(&["B"]), relationship(&["C"])];
        if iteration % 2 == 1 {
            details.reverse();
        }
        if iteration == 4 {
            details.push(relationship(&["B", "C"]));
        }
        let summary = report.report_with_details(&bulk, 3, &details).unwrap();
        let mut advisories = bulk.clone();
        if iteration % 2 == 1 {
            let b = advisories.as_object_mut().unwrap().remove("B").unwrap();
            advisories["B"] = b;
        }
        let mut lookups = BTreeSet::new();
        let result = report
            .calculate(&advisories, 3, |name| {
                assert!(lookups.insert(name.to_owned()));
                Ok(None)
            })
            .unwrap();
        assert_eq!(lookups.len(), 3);
        let entries = &result.json["vulnerabilities"];
        assert_eq!(
            entries["A"]["via"],
            summary.json["vulnerabilities"]["A"]["via"]
        );
        assert_eq!(entries["A"]["via"], json!(["B", "C"]));
        assert_eq!(entries["B"]["effects"], json!(["A"]));
        assert_eq!(entries["C"]["effects"], json!(["A"]));
        outputs.insert(result.json.to_string());
    }
    assert_eq!(outputs.len(), 1);
}
