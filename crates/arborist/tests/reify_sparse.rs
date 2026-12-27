//! npm/cli workspaces/arborist/test/arborist/reify.js:165 (ISC).
//! The fixture retains the entire v2 packages table from test/fixtures/
//! reify-cases/dep-missing-resolved.js, omitting the redundant v1 table.
//! The upstream snapshot keeps every location except the empty orphan.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::Value;
use std::fs;

const MISSING: &str = "node_modules/tap/node_modules/minimist";
const BROKEN: &str = "node_modules/tap/node_modules/completely-broken-witaf";

#[test]
fn broken_lockfile_without_resolved() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let raw = include_str!("fixtures/dep-missing-resolved.json");
    let lock: Value = serde_json::from_str(raw).unwrap();
    let entries = lock["packages"].as_object().unwrap();
    let project = entries[""].clone();
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(root.join("package-lock.json"), raw).unwrap();
    let arb = Arborist::new(root);
    let previous = arb.load_virtual().unwrap();
    assert_eq!(previous.inventory.iter().len(), 235);
    let ideal = arb
        .build_ideal_tree_at(project, Some(&previous), &[], |edge| {
            panic!("unexpected resolution: {edge:?}")
        })
        .unwrap();
    let options = ReifyOptions {
        no_bin_links: true,
        ignore_scripts: true,
        ..Default::default()
    };
    let mut extracted = 0;
    let tree = arb
        .reify_tree(ideal, options, |node, dest| {
            assert_ne!(node.location, BROKEN);
            if node.location == MISSING {
                // The extractor has an exact registry identity and version
                // even though this lock entry has no URL or digest.
                assert_eq!(node.registry_names, ["minimist"]);
                assert_eq!(node.version(), "1.2.5");
                assert!(node.package.get("integrity").is_none());
                assert!(node.package.get("resolved").is_none());
            }
            fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
            extracted += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(extracted, 233);
    assert_eq!(tree.inventory.iter().len(), 234);
    assert!(tree.inventory.get(BROKEN).is_none());
    assert!(!root.join(BROKEN).exists());
    let flags = tree.calc_dep_flags(Default::default());
    let mut edges = 0;
    for (location, node) in tree.inventory.iter() {
        let expected = &entries[location];
        assert_eq!(node.package["resolved"], expected["resolved"], "{location}");
        assert_eq!(node.package["version"], expected["version"], "{location}");
        assert_eq!(flags[location].optional, expected["optional"] == true);
        assert!(!flags[location].extraneous);
        assert!(root.join(location).join("package.json").is_file());
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
            edges += 1;
        }
    }
    assert_eq!(edges, 330);
    let mkdirp = tree
        .inventory
        .get("node_modules/tap/node_modules/mkdirp")
        .unwrap();
    assert_eq!(mkdirp.edges_out["minimist"].to.as_deref(), Some(MISSING));
}
