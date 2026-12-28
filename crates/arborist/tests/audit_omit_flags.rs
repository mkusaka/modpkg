//! npm/cli workspaces/arborist/test/audit-report.js:394. Use synthetic
//! names, versions and responses. The fixture retains only the distribution
//! of dependency flags and duplicate versions from the pinned omit lock.
use modpkg_arborist::{audit_report::AuditReport, Arborist, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Expected {
    versions: BTreeSet<String>,
    locations: BTreeSet<String>,
}

type Groups = BTreeMap<String, Expected>;

fn fixture(included: &[u8]) -> (Tree, Groups) {
    // Each row is [number of names, versions]. Each version contains one
    // mask per physical location. Bits 1/2/4/8 denote dev, optional, peer
    // and devOptional. A shared devOptional copy is not a dev+optional copy.
    let fields = [(1, "dev"), (2, "optional"), (4, "peer"), (8, "devOptional")];
    let data = include_str!("fixtures/omit-flags.json");
    let rows: Vec<(usize, Vec<Vec<u8>>)> = serde_json::from_str(data).unwrap();
    let size = rows.iter().map(|(copies, _)| copies).sum::<usize>();
    let mut packages = json!({"":{"name":"fixture","version":"1.0.0"}});
    let mut expected = Groups::new();
    let mut index = 0;
    for (copies, versions) in rows {
        for _ in 0..copies {
            let name = format!("fixture-{index:03}");
            let mut copy = 0;
            for (major, flags) in versions.iter().enumerate() {
                let version = format!("{major}.0.0");
                for &mask in flags {
                    let path = if copy == 0 {
                        format!("node_modules/{name}")
                    } else {
                        let parent = (index + copy) % size;
                        format!("node_modules/fixture-{parent:03}/node_modules/{name}")
                    };
                    let mut package = json!({"version":version});
                    for (bit, flag) in fields {
                        if mask & bit != 0 {
                            package[flag] = json!(true);
                        }
                    }
                    packages[&path] = package;
                    if included.contains(&mask) {
                        let group = expected.entry(name.clone()).or_default();
                        group.versions.insert(version.clone());
                        group.locations.insert(path);
                    }
                    copy += 1;
                }
            }
            index += 1;
        }
    }
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":2,"packages":packages})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    (tree, expected)
}

fn snapshot(groups: &Groups) -> Value {
    let mut entries = json!({});
    for (name, group) in groups {
        entries[name] = json!({
            "name":name,"severity":"low","isDirect":false,
            "via":[{
                "source":1,"name":name,"dependency":name,"title":"fixture",
                "url":null,"severity":"low","range":"*"
            }],
            "effects":[],"range":"*","nodes":group.locations,"fixAvailable":null
        });
    }
    json!({
        "auditReportVersion":2,"vulnerabilities":entries,
        "metadata":{
            "vulnerabilities":{
                "info":0,"low":groups.len(),"moderate":0,"high":0,"critical":0,"total":groups.len()
            },
            "dependencies":{
                "prod":3,"dev":399,"optional":351,"peer":26,"peerOptional":0,"total":751
            }
        }
    })
}

fn check(omit: &[&str], included: &[u8], counts: (usize, usize, usize)) {
    let (tree, groups) = fixture(included);
    let versions: usize = groups.values().map(|group| group.versions.len()).sum();
    let locations: usize = groups.values().map(|group| group.locations.len()).sum();
    assert_eq!((groups.len(), versions, locations), counts);
    let omit: Vec<_> = omit.iter().copied().map(str::to_owned).collect();
    let mut requests = 0;
    let mut load = || {
        let report = AuditReport::new(&tree, &omit);
        let bulk = report
            .request::<()>(|payload| {
                requests += 1;
                assert_eq!(payload.len(), groups.len());
                let mut response = json!({});
                for (name, versions) in payload {
                    let actual: BTreeSet<_> = versions.into_iter().map(str::to_owned).collect();
                    assert_eq!(actual, groups[name].versions, "{name}");
                    response[name] = json!([{
                        "id":1,"title":"fixture","severity":"low","vulnerable_versions":"*"
                    }]);
                }
                Ok(response)
            })
            .unwrap();
        assert_eq!(bulk.is_none(), groups.is_empty());
        let data = bulk.unwrap_or_else(|| json!({}));
        let (result, fail) = report.report(&data, 1).unwrap();
        assert_eq!(fail, !groups.is_empty());
        result
    };
    let first = load();
    assert_eq!(first, snapshot(&groups));
    assert_eq!(first, load());
    assert_eq!(requests, if groups.is_empty() { 0 } else { 2 });
}

#[test]
fn omit_none() {
    check(&[], &[1, 2, 3, 4, 6, 7, 8], (403, 544, 751));
}

#[test]
fn omit_dev() {
    check(&["dev"], &[2, 4, 6, 8], (224, 256, 352));
}

#[test]
fn omit_optional() {
    check(&["optional"], &[1, 4, 8], (306, 357, 400));
}

#[test]
fn omit_dev_optional() {
    check(&["dev", "optional"], &[4], (8, 8, 8));
}

#[test]
fn omit_peer() {
    check(&["peer"], &[1, 2, 3, 8], (399, 539, 725));
}

#[test]
fn omit_peer_dev() {
    check(&["peer", "dev"], &[2, 8], (223, 254, 329));
}

#[test]
fn omit_peer_dev_optional() {
    check(&["peer", "dev", "optional"], &[], (0, 0, 0));
}
