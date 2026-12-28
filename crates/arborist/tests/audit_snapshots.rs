//! npm/cli 7acc37758c66bd6c7fb04d80e21b61c2e886a71a, workspaces/arborist.
//! The two JSON snapshots in tap-snapshots/test/audit-report.js.test.cjs
//! are preserved with package names replaced by synthetic labels. The v1
//! audit-nyc-mkdirp lock is projected to one-based DFS parent indices,
//! optional flags and repeated names. No registry or metadata lookups.
use modpkg_arborist::{
    audit_report::{AuditOptions, AuditReport, AuditSummary, PackageDetail, Repair},
    Arborist, Shrinkwrap, Tree,
};
use serde_json::{json, Value};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/audit-aliases.json")).unwrap()
}

fn load(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

// Project only the releases and dependency constraints needed to
// distinguish the boundaries of the upstream advisory ranges.
fn history(name: &str) -> Option<Value> {
    let versions = match name {
        "fixture-target" | "mkdirp" => &[
            "0.4.0", "0.4.1", "0.5.0", "0.5.1", "0.5.2", "0.5.4", "0.5.5", "1.0.0",
        ][..],
        "fixture-child" | "minimist" => &["0.0.8", "0.2.0", "0.2.1", "1.0.0", "1.2.2", "1.2.3"][..],
        _ => return None,
    };
    let mut pack = json!({"name":name,"versions":{},"dist-tags":{"latest":versions.last()}});
    for version in versions {
        let mut manifest = json!({"name":name,"version":version});
        if matches!(name, "fixture-target" | "mkdirp")
            && matches!(*version, "0.4.1" | "0.5.0" | "0.5.1")
        {
            let dep = if name == "mkdirp" {
                "minimist"
            } else {
                "fixture-child"
            };
            manifest["dependencies"] = json!({(dep):"0.0.8"});
        }
        pack["versions"][*version] = manifest;
    }
    Some(pack)
}

fn summary(report: AuditReport<'_>, repair: Repair<'_>) -> AuditSummary {
    // Synthetic request data comes from advisory-bulk.json. The caller
    // supplies the relationship, range and fix previously resolved by npm.
    let bulk = json!({"fixture-child":[{
        "id":1179,"url":"https://npmjs.com/advisories/1179","title":"Prototype Pollution",
        "severity":"low","vulnerable_versions":"<0.2.1 || >=1.0.0 <1.2.3"
    }]});
    let details = [
        PackageDetail::repair("fixture-child", repair),
        PackageDetail {
            name: "fixture-target",
            locations: &[
                "node_modules/fixture-target",
                "node_modules/fixture-virtual",
                "node_modules/fixture-top/node_modules/fixture-target",
            ],
            via: &["fixture-child"],
            range: "0.4.1 - 0.5.1",
            severity: "low",
            repair,
        },
        PackageDetail {
            name: "fixture-top",
            locations: &["node_modules/fixture-top"],
            via: &["fixture-target"],
            range: "*",
            severity: "low",
            repair: Repair::Available(false),
        },
    ];
    let projected = report.report_with_details(&bulk, 1, &details).unwrap();
    let computed = report
        .calculate(&bulk, 1, |name| Ok(history(name)))
        .unwrap();
    assert_eq!(computed.json, projected.json);
    assert_eq!(computed.top_vulns, projected.top_vulns);
    computed
}

// audit-report.js:443, a Node before dependency flags have been calculated.
#[test]
fn alias_snapshot() {
    let mut packages = json!({
        "":{"name":"fixture-target","version":"0.5.0","dependencies":{
            "fixture-virtual":"npm:fixture-target@*",
            "fixture-target":"npm:fixture-target@0.5.1"
        }},
        "node_modules/fixture-virtual":{"name":"fixture-target","version":"0.5.1",
            "dependencies":{"fixture-child":"0.0.8"}},
        "node_modules/fixture-target":{"version":"0.5.1",
            "dependencies":{"fixture-child":"0.0.8"}},
        "node_modules/fixture-child":{"version":"0.0.8"}
    });
    for package in packages.as_object_mut().unwrap().values_mut() {
        for flag in ["dev", "optional", "peer"] {
            package[flag] = json!(true);
        }
    }
    let tree = load(packages);
    let result = summary(
        AuditReport::new(&tree, &[]),
        Repair::Update {
            name: "fixture-target",
            version: "0.5.5",
            major: false,
        },
    );
    assert_eq!(result.json, fixture()["alias"]);
    let entry = &result.json["vulnerabilities"]["fixture-target"];
    assert_eq!(entry["range"], "0.4.1 - 0.5.1");
    assert!(result.failed);
}

fn inventory(data: &Value) -> Tree {
    let mut packages = json!({"":{"name":"project","dependencies":{
        "fixture-target":"^0.5.1","fixture-top":"11.9.0"
    }}});
    let optional = data["optional"].as_array().unwrap();
    let mut paths = vec![String::new()];
    for parent in data["parents"].as_array().unwrap() {
        let index = paths.len();
        let parent = &paths[parent.as_u64().unwrap() as usize];
        let fallback = format!("other-{index}");
        let key = index.to_string();
        let name = data["names"][key].as_str().unwrap_or(&fallback);
        let location = format!("{parent}node_modules/{name}");
        let mut package = match name {
            "fixture-child" => json!({"version":"0.0.8"}),
            "fixture-target" => {
                json!({"version":"0.5.1","dependencies":{"fixture-child":"0.0.8"}})
            }
            "fixture-top" => {
                json!({"version":"11.9.0","dependencies":{"fixture-target":"*"}})
            }
            _ => json!({"version":"1.0.0"}),
        };
        if optional.contains(&json!(index)) {
            package["optional"] = json!(true);
        }
        packages[&location] = package;
        paths.push(format!("{location}/"));
    }
    load(packages)
}

// audit-report.js:549
#[test]
fn filter_set_snapshot() {
    let expected = fixture();
    let tree = inventory(&expected["inventory"]);
    let report = AuditReport::with_options(
        Some(&tree),
        AuditOptions {
            filter_set: &["node_modules/fixture-target", "node_modules/fixture-child"],
            ..Default::default()
        },
    );
    let result = summary(report, Repair::Available(true));
    assert_eq!(result.json, expected["filter"]);
    assert!(result.top_vulns.is_empty());
    let entries = &result.json["vulnerabilities"];
    assert!(entries.get("fixture-top").is_none());
    assert_eq!(entries["fixture-target"]["range"], "0.4.1 - 0.5.1");
}

// audit-report.js:101
#[test]
fn removed_packages_do_not_return_via_details() {
    let tree = load(json!({
        "":{"dependencies":{"fooo":""}},
        "node_modules/fooo":{"version":"1.2.3"}
    }));
    let result = summary(AuditReport::new(&tree, &[]), Repair::Available(false));
    assert!(result.top_vulns.is_empty());
    let entries = result.json["vulnerabilities"].as_object().unwrap();
    assert!(entries.is_empty());
    assert!(!entries.contains_key("fixture-top"));
    assert!(!entries.contains_key("fixture-target"));
}

// audit-report.js:130
#[test]
fn pinned_replacement_is_not_a_major_update() {
    let tree = load(json!({
        "":{"dependencies":{"fixture-target":"0.5.1"}},
        "node_modules/fixture-target":{"version":"0.5.1",
            "dependencies":{"fixture-child":"0.0.8"}},
        "node_modules/fixture-child":{"version":"0.0.8"}
    }));
    let result = summary(
        AuditReport::new(&tree, &[]),
        Repair::Update {
            name: "fixture-target",
            version: "0.5.5",
            major: false,
        },
    );
    assert_eq!(result.json, fixture()["pinned"]);
    assert_eq!(result.top_vulns.len(), 1);
}

fn combined(case: &str, packages: Value, both: bool) {
    let tree = load(packages);
    let report = AuditReport::new(&tree, &[]);
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/audit-combined.json")).unwrap();
    let mut bulk = json!({"minimist":[{
        "id":1179,"url":"https://npmjs.com/advisories/1179","title":"Prototype Pollution",
        "severity":"low","vulnerable_versions":"<0.2.1 || >=1.0.0 <1.2.3"
    }]});
    if both {
        bulk["mkdirp"] = json!([{
            "id":42069,"url":"https://npmjs.com/advisories/42069","title":"File System Pollution",
            "severity":"high","vulnerable_versions":"<0.5.5"
        }]);
    }
    let result = report
        .calculate(&bulk, 1, |name| Ok(history(name)))
        .unwrap();
    assert_eq!(result.json, expected[case]);
    assert!(result.top_vulns.is_empty());
}

#[test]
fn one_vulnerability() {
    combined(
        "one",
        json!({
            "":{"dependencies":{"minimist":"^1.0.0"}},
            "node_modules/minimist":{"version":"1.0.0"}
        }),
        false,
    );
}

#[test]
fn dependency_with_own_advisory() {
    combined(
        "both",
        json!({
            "":{"dependencies":{"mkdirp":"^0.5.1"}},
            "node_modules/mkdirp":{"version":"0.5.1","dependencies":{"minimist":"0.0.8"}},
            "node_modules/minimist":{"version":"0.0.8"}
        }),
        true,
    );
}
