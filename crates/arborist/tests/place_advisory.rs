//! npm/cli workspaces/arborist/test/place-dep.js:487-506 (7acc37758c66).
//! Exercise the advisory-aware group decision and the native graph edit.
//! This does not cover CLI advisory discovery or the JavaScript diff report.
use modpkg_arborist::{Arborist, CanPlaceDep, Placement, Shrinkwrap, Tree};
use serde_json::json;

fn project(version: &str) -> Tree {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion": 3,
        "packages": {
            "": {"name":"project", "version":"1.0.0", "dependencies":{"a":"^1.0.0"}},
            "node_modules/a": {"name":"a", "version":version}
        }
    }))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn direct_advisory_replacement_installs_the_older_compatible_candidate() {
    let mut installed = project("1.2.0");
    let group = project("1.1.0");
    let root = installed.root().unwrap();
    let edge = &root.edges_out["a"];
    let policy = CanPlaceDep::default();
    for affected in [false, true] {
        let report = policy
            .check_group(&installed, root, edge, &group, |node| {
                affected && node.name == "a" && node.version() == "1.2.0"
            })
            .unwrap();
        assert!(report.conflicts.is_empty());
        assert_eq!(
            report.placement,
            if affected {
                Placement::Replace
            } else {
                Placement::Keep
            }
        );
    }
    let location = edge.to.clone().unwrap();
    let candidate = group.inventory.get(&location).unwrap().clone();
    let retired = installed.replace_node(&location, candidate).unwrap();
    assert_eq!(retired.get("").unwrap().version(), "1.2.0");
    let current = &installed.root().unwrap().edges_out["a"];
    assert_eq!(current.spec, "^1.0.0");
    assert!(installed.edge_valid(current));
    let selected = current.to.as_deref().unwrap();
    assert_eq!(selected, "node_modules/a");
    assert_eq!(
        installed.inventory.get(selected).unwrap().version(),
        "1.1.0"
    );
}
