//! Graph ports from npm/cli workspaces/arborist/test/arborist/
//! build-ideal-tree.js:204,725,841 (ISC). See tools/ideal-tap-fixtures.cjs.
//! The registry and snapshots are projected independently. In particular,
//! the selected versions and paths never come from the snapshot in fetch().
//! The checked-in projections run on every platform. Set MODPKG_TAP_COLLISION
//! to the --full-collision fixture or MODPKG_TAP_FLOW to --full-flow to also
//! verify the complete upstream graphs.
#[path = "support/ideal_tap_full.rs"]
mod ideal_tap_full;

use modpkg_arborist::{Arborist, Edge, Shrinkwrap};
use serde_json::Value;
use std::{fs, path::Path};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/ideal-tap.json")).unwrap()
}

fn fetch(metadata: &Value, edge: &Edge) -> Value {
    let package = &metadata[&edge.name];
    let versions = package["versions"].as_object().unwrap();
    let candidates: Vec<_> = versions.keys().map(String::as_str).collect();
    let selected = package["tags"][&edge.spec]
        .as_str()
        .or_else(|| modpkg_node_semver::max_satisfying(&candidates, &edge.spec))
        .unwrap_or_else(|| panic!("unexpected request {}@{}", edge.name, edge.spec));
    versions[selected].clone()
}

fn compare(name: &str, case: &Value, updates: &[String], index: usize, count: usize) {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join(name);
    fs::create_dir(&project).unwrap();
    let root = case["root"].clone();
    fs::write(project.join("package.json"), root.to_string()).unwrap();
    // npm's update-all starts from the root. Named updates retain the
    // previous tree and supplement old v1 metadata from the registry.
    let prior = (!updates.is_empty()).then(|| {
        let lock = Shrinkwrap::from_json(case["lock"].clone()).unwrap();
        Arborist::load_from_shrinkwrap(lock, Some(root.clone())).unwrap()
    });
    let preview = Arborist::new(&project)
        .with_named_update(!updates.is_empty())
        .preview_ideal_tree(root, prior.as_ref(), updates, |edge| {
            Ok(fetch(&case["metadata"], edge))
        })
        .unwrap();
    let base = Path::new("{CWD}/test/fixtures").join(name);
    assert_eq!(preview.printable(&base), case["snapshots"][index]);
    let nodes = preview.inventory.iter().len();
    assert_eq!(nodes, count, "{name} projected node count");
    println!("{name}: {nodes} projected nodes match");
}

#[test]
fn react15_keeps_tap_and_ink_on_nested_react16() {
    let data = fixture();
    compare("tap-react15-collision", &data["collision"], &[], 0, 100);
    if let Some(input) = std::env::var_os("MODPKG_TAP_COLLISION") {
        ideal_tap_full::replay(Path::new(&input), None);
    }
}

#[test]
fn tap_and_flow() {
    let data = fixture();
    let flow = &data["flow"];
    let react = &flow["metadata"]["react"];
    // The broad Ink peer initially permits React 17. Its reconciler needs
    // React 16, whose manifest adds prop-types to the shared dependencies.
    assert_eq!(react["tags"]["latest"], "17.0.1");
    assert!(react["versions"]["17.0.1"].is_object());
    compare("tap-and-flow", flow, &[], 0, 84);
    if let Some(input) = std::env::var_os("MODPKG_TAP_FLOW") {
        ideal_tap_full::replay(Path::new(&input), Some("all"));
    }

    let updates = ["ink".to_owned()];
    compare("tap-and-flow", flow, &updates, 1, 84);
    if let Some(input) = std::env::var_os("MODPKG_TAP_FLOW") {
        ideal_tap_full::replay(Path::new(&input), Some("ink"));
    }
}

#[test]
fn named_updates_keep_shared_providers_and_their_legacy_pins() {
    let data = fixture();
    let case = &data["flow"];
    let tmp = tempfile::tempdir().unwrap();
    let root = case["root"].clone();
    let lock = Shrinkwrap::from_json(case["lock"].clone()).unwrap();
    let prior = Arborist::load_from_shrinkwrap(lock, Some(root.clone())).unwrap();
    let updates = ["ink".to_owned()];
    let arb = Arborist::new(tmp.path()).with_named_update(true);
    let preview = arb
        .preview_ideal_tree(root, Some(&prior), &updates, |edge| {
            Ok(fetch(&case["metadata"], edge))
        })
        .unwrap();

    let typed_consumers = ["typedarray-to-buffer", "write-file-atomic"];
    let map_consumers = ["async-hook-domain", "tap", "ts-node"];
    let signal_consumers = [
        "foreground-child",
        "ink",
        "restore-cursor",
        "write-file-atomic",
    ];
    for (name, version, consumers) in [
        ("glob", "7.1.6", ["rimraf", "tap"].as_slice()),
        ("once", "1.4.0", &["glob", "inflight"]),
        ("wrappy", "1.0.2", &["inflight", "once"]),
        ("source-map-support", "0.5.16", &map_consumers),
        ("is-typedarray", "1.0.0", &typed_consumers),
        ("own-or", "1.0.0", &["own-or-env", "tap"]),
        ("diff", "4.0.1", &["tap", "ts-node"]),
        ("picomatch", "2.1.1", &["anymatch", "readdirp"]),
        ("normalize-path", "3.0.0", &["anymatch", "chokidar"]),
        ("is-glob", "4.0.1", &["chokidar", "glob-parent"]),
        ("signal-exit", "3.0.2", &signal_consumers),
        ("onetime", "5.1.0", &["restore-cursor"]),
        ("react-is", "16.12.0", &["prop-types"]),
        ("yoga-layout-prebuilt", "1.9.3", &["ink"]),
    ] {
        let location = format!("node_modules/{name}");
        let provider = preview.inventory.get(&location).unwrap();
        assert_eq!(provider.version(), version, "{name}");
        let pin = prior.inventory.get(&location).unwrap();
        assert_eq!(provider.package["resolved"], pin.package["resolved"]);
        assert_eq!(provider.edges_in.len(), consumers.len());
        for &owner in consumers {
            let from = format!("node_modules/{owner}");
            let requester = preview.inventory.get(&from).unwrap();
            let edge = &requester.edges_out[name];
            assert_eq!(edge.to.as_ref(), Some(&location));
            assert!(preview.edge_valid(edge));
            assert!(provider.edges_in.contains(&(from, name.to_owned())));
        }
    }
    let metadata = &case["metadata"]["source-map-support"];
    assert_eq!(metadata["tags"]["latest"], "0.5.19");
    let ink = "node_modules/ink";
    assert_eq!(prior.inventory.get(ink).unwrap().version(), "2.6.0");
    assert_eq!(preview.inventory.get(ink).unwrap().version(), "2.7.1");
    let binding = "node_modules/auto-bind";
    assert_eq!(prior.inventory.get(binding).unwrap().version(), "3.0.0");
    assert_eq!(preview.inventory.get(binding).unwrap().version(), "4.0.0");
}

#[test]
fn nested_react_does_not_change_the_production_dependency_graph() {
    let data = fixture();
    let case = &data["collision"];
    let root = case["root"].clone();
    let build = |manifest| {
        let registry = &case["metadata"];
        Arborist::build_ideal_tree(manifest, |edge| Ok(fetch(registry, edge))).unwrap()
    };
    let full = build(root.clone());
    let flags = full.calc_dep_flags(Default::default());
    let mut production = root;
    let manifest = production.as_object_mut().unwrap();
    manifest.shift_remove("devDependencies");
    let reduced = build(production);
    assert_eq!(reduced.inventory.iter().len(), 21);
    assert_eq!(flags.values().filter(|f| !f.dev).count(), 21);
    for (location, node) in reduced.inventory.iter() {
        assert!(!flags[location].dev, "{location}");
        if location.is_empty() {
            continue;
        }
        let provider = full.inventory.get(location).unwrap();
        assert_eq!(provider.version(), node.version(), "{location}");
        assert_eq!(provider.edges_out, node.edges_out, "{location}");
    }
}

// npm/cli build-ideal-tree.js:841. This tests the placement phase of an
// already authorized update using registry fixtures, without any network.
#[test]
fn force_nyc_and_update_mkdirp_within_range() {
    let data: Value = serde_json::from_str(include_str!("fixtures/ideal-nyc.json")).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("audit-nyc-mkdirp");
    fs::create_dir(&project).unwrap();
    let mut root = data["root"].clone();
    fs::write(project.join("package.json"), root.to_string()).unwrap();
    let lock = Shrinkwrap::from_json(data["lock"].clone()).unwrap();
    let prior = Arborist::load_from_shrinkwrap(lock, Some(root.clone())).unwrap();
    let latest = data["metadata"]["nyc"]["tags"]["latest"].as_str().unwrap();
    let updates = ideal_tap_full::nyc_requests(&mut root, latest);
    let preview = Arborist::new(&project)
        .with_named_update(true)
        .preview_ideal_tree(root, Some(&prior), &updates, |edge| {
            Ok(fetch(&data["metadata"], edge))
        })
        .unwrap();
    let base = Path::new("{CWD}/test/fixtures/audit-nyc-mkdirp");
    assert_eq!(preview.printable(base), data["snapshot"]);
    for (name, version) in [("mkdirp", "0.5.5"), ("nyc", "15.1.0")] {
        let path = format!("node_modules/{name}");
        assert_eq!(preview.inventory.get(&path).unwrap().version(), version);
    }
    if let Some(input) = std::env::var_os("MODPKG_NYC") {
        ideal_tap_full::replay(Path::new(&input), Some("nyc"));
    }
}
