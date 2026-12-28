//! Request-set ports from npm/cli workspaces/arborist/test/arborist/reify.js.
//! All names, versions and response records are synthetic and local.
use modpkg_arborist::{
    audit_report::{AuditOptions, AuditReport},
    Arborist, InstallStrategy, Shrinkwrap, Tree,
};
use serde_json::{json, Value};

fn logical_tree(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn check_request(report: &AuditReport<'_>) {
    let response = report
        .request::<()>(|payload| {
            assert_eq!(json!(payload), json!({"fixture-a":["1.0.0"]}));
            let entry = json!([{"id":1,"severity":"low","vulnerable_versions":"1.0.0"}]);
            Ok(json!({"fixture-a":entry,"fixture-b":entry}))
        })
        .unwrap()
        .unwrap();
    let (result, _) = report.report(&response, 0).unwrap();
    let records = &result["vulnerabilities"];
    assert!(records.get("fixture-b").is_none());
    let nodes = json!(["node_modules/fixture-a"]);
    assert_eq!(records["fixture-a"]["nodes"], nodes);
    assert_eq!(records["fixture-a"]["severity"], "low");
}

// reify.js:226. A store layout is not the queryable inventory.
#[test]
fn linked_install_reports_the_logical_dependency() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path()).with_install_strategy(InstallStrategy::Linked);
    let tree = logical_tree(json!({
        "":{"name":"root","dependencies":{"fixture-a":"1.0.0"}},
        "node_modules/fixture-a":{"version":"1.0.0"}
    }));
    let layout = tree
        .isolated_tree_at(tmp.path(), Default::default(), &Default::default())
        .unwrap();
    let stored = layout
        .packages
        .iter()
        .any(|(path, source)| source == "node_modules/fixture-a" && path != source);
    assert!(stored);
    let report = AuditReport::for_install(&arb, &tree, AuditOptions::default());
    assert_eq!(
        report.prepare_bulk_data(),
        AuditReport::new(&tree, &[]).prepare_bulk_data()
    );
    check_request(&report);
}

// reify.js:2584. A complete lock still has both workspace closures.
#[test]
fn workspace_install_reports_only_the_selected_dependencies() {
    let tree = logical_tree(json!({
        "":{"name":"root","workspaces":["packages/*"]},
        "node_modules/a":{"resolved":"packages/a","link":true},
        "node_modules/b":{"resolved":"packages/b","link":true},
        "packages/a":{"name":"a","version":"1.2.3","dependencies":{"fixture-a":"1.0.0"}},
        "packages/b":{"name":"b","version":"1.2.3","dependencies":{"fixture-b":"1.0.0"}},
        "node_modules/fixture-a":{"version":"1.0.0"},
        "node_modules/fixture-b":{"version":"1.0.0"}
    }));
    assert_eq!(
        json!(AuditReport::new(&tree, &[]).prepare_bulk_data()),
        json!({"fixture-a":["1.0.0"],"fixture-b":["1.0.0"]})
    );
    let selected = tree
        .workspace_dependency_set(&["a"], false, |_, warning| panic!("{warning}"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    let arb = Arborist::new(".").with_frozen_locations(selected);
    check_request(&AuditReport::for_install(&arb, &tree, Default::default()));

    // An empty selection must not fall back to a request for the entire lock.
    let empty = arb.with_frozen_locations(Default::default());
    let report = AuditReport::for_install(&empty, &tree, Default::default());
    let result = report.request::<()>(|_| panic!("unexpected request"));
    assert_eq!(result.unwrap(), None);
}
