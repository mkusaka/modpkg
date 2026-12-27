//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js
//! "always prefer deduping peer deps" and the matching tap snapshot.
//! ink-peers.json keeps the dependency fields of npm's registry-mocks at
//! the versions in the tree and at the candidates for each requested range.
use modpkg_arborist::{Arborist, Flags};
use modpkg_node_semver::{max_satisfying, satisfies};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[test]
fn always_prefer_deduping_peer_deps() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/ink-peers.json")).unwrap();
    let registry = &fixture["registry"];
    let mut count = 0;
    // printIdeal does not request a save. Its snapshot retains the
    // unsatisfied optional type-fest peer when ink adds a different version.
    let dir = tempfile::tempdir().unwrap();
    let tree = Arborist::new(dir.path())
        .with_save(false)
        .build_ideal_tree_at(fixture["root"].clone(), None, &[], |edge| {
            count += 1;
            assert!(count < 500, "repeated edge: {edge:?}");
            let doc = &registry[&edge.name];
            let records = doc["versions"]
                .as_object()
                .unwrap_or_else(|| panic!("unexpected {edge:?}"));
            let versions: Vec<_> = records.keys().map(String::as_str).collect();
            let version = doc["latest"]
                .as_str()
                .filter(|v| records.contains_key(*v) && satisfies(v, &edge.spec))
                .or_else(|| max_satisfying(&versions, &edge.spec))
                .unwrap_or_else(|| panic!("no version for {edge:?}"));
            let mut package = records[version].clone();
            package["name"] = json!(edge.name);
            package["version"] = json!(version);
            Ok(package)
        })
        .unwrap();
    let flags = tree.calc_dep_flags(Flags::default());
    let mut expected: BTreeMap<String, String> =
        serde_json::from_value(fixture["expected"].clone()).unwrap();
    let mut differences = vec![];
    let mut invalid = vec![];
    for (loc, node) in tree.inventory.iter() {
        if loc.is_empty() {
            continue;
        }
        let peer = if flags[loc].peer { " peer" } else { "" };
        let version = format!("{}{peer}", node.version.as_deref().unwrap());
        let wanted = expected.remove(loc);
        if wanted.as_ref() != Some(&version) {
            differences.push(format!("{loc}: expected {wanted:?}, got {version}"));
        }
        for edge in node.edges_out.values() {
            if !tree.edge_valid(edge) {
                assert_eq!(tree.edge_error(edge), Some("INVALID"));
                invalid.push((
                    loc,
                    edge.name.as_str(),
                    edge.spec.as_str(),
                    edge.to.as_deref(),
                ));
            }
        }
    }
    assert_eq!(
        invalid,
        vec![(
            "node_modules/@pmmmwh/react-refresh-webpack-plugin",
            "type-fest",
            "^0.13.1",
            Some("node_modules/type-fest")
        )]
    );
    assert!(
        expected.is_empty() && differences.is_empty(),
        "missing {expected:?}, differences {differences:?}"
    );
}
