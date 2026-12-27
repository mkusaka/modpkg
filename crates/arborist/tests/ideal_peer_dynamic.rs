//! Dynamic npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js cases.
//! Root manifests from testing-peer-dep-nesting and peer-optional-eresolve.
//! Candidate declarations and pins from registry-mocks/content/isaacs/*.min.json.
//! Expected physical paths, flags and conflicts from the npm TAP snapshots.
use modpkg_arborist::{Arborist, EdgeType, Error, Flags, Tree};
use modpkg_node_semver::satisfies;
use serde_json::{json, Value};
use std::sync::LazyLock;

static FIXTURE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("fixtures/ideal-dynamic-peers.json")).unwrap()
});

fn plan(root: Value, force: bool) -> Result<Tree, Error> {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path()).with_force_peer_deps(force);
    let tree = arb.build_ideal_tree_at(root, None, &[], |edge| {
        let versions = FIXTURE["registry"][&edge.name].as_array().unwrap();
        let pkg = versions
            .iter()
            .rev()
            .find(|pkg| {
                edge.spec.is_empty() || satisfies(pkg["version"].as_str().unwrap(), &edge.spec)
            })
            .unwrap_or_else(|| panic!("unexpected request {edge:?}"));
        Ok(pkg.clone())
    })?;
    arb.validate_ideal(&tree, Default::default())?;
    Ok(tree)
}

#[test]
fn cases_requiring_nested_peer_sets() {
    const PREFIX: &str = "@isaacs/testing-peer-dep-nesting-";
    for case in ["multi", "simple"] {
        let tree = plan(FIXTURE["roots"][case].clone(), false).unwrap();
        let flags = tree.calc_dep_flags(Flags::default());
        let multi = case == "multi";
        let owner = format!("node_modules/{PREFIX}s");
        let nested = |name: &str| format!("{owner}/node_modules/{PREFIX}{name}");
        let mut expected = vec![
            (format!("node_modules/{PREFIX}p"), "2.0.0", false),
            (owner.clone(), if multi { "2.0.0" } else { "1.0.0" }, false),
            (nested("x"), "1.0.0", false),
            (nested("q"), "1.0.0", true),
            (nested("p"), "1.0.0", true),
        ];
        if multi {
            expected.push((format!("node_modules/{PREFIX}y"), "1.0.0", false));
            expected.push((format!("node_modules/{PREFIX}z"), "1.0.0", true));
        }
        assert_eq!(tree.inventory.iter().len(), expected.len() + 1);
        for (loc, version, peer) in expected {
            let node = tree.inventory.get(&loc).unwrap();
            assert_eq!(node.version(), version, "{loc}");
            assert_eq!(flags[loc.as_str()].peer, peer, "{loc}");
            for edge in node.edges_out.values() {
                assert!(tree.edge_valid(edge), "{edge:?}");
                if edge.peer() && loc.starts_with(&owner) {
                    let suffix = edge.name.strip_prefix(PREFIX).unwrap();
                    assert_eq!(edge.to, Some(nested(suffix)));
                }
            }
        }
    }
}

#[test]
fn ignored_optional_peers_do_not_conflict() {
    for (case, installed, provider) in [
        ("a", "xy", ""),
        ("b", "x", ""),
        ("c", "xz", "z"),
        ("d", "xz", ""),
        ("e", "xz", ""),
        ("f", "wxz", "w"),
    ] {
        let tree = plan(FIXTURE["roots"][case].clone(), false).unwrap();
        let flags = tree.calc_dep_flags(Flags::default());
        assert_eq!(tree.inventory.iter().len(), installed.len() + 1);
        let prefix = format!("node_modules/@isaacs/testing-peer-optional-conflict-{case}-");
        for suffix in installed.chars() {
            let loc = format!("{prefix}{suffix}");
            let node = tree.inventory.get(&loc).unwrap();
            assert_eq!(node.version(), "1.0.0");
            assert_eq!(flags[loc.as_str()].peer, provider.contains(suffix));
        }
        let mut optional = 0;
        for (_, node) in tree.inventory.iter() {
            for edge in node.edges_out.values() {
                if edge.kind == EdgeType::PeerOptional {
                    optional += 1;
                    assert!(edge.to.is_none(), "{edge:?}");
                } else {
                    assert!(edge.to.is_some() && tree.edge_valid(edge), "{edge:?}");
                }
            }
        }
        assert_eq!(optional, if matches!(case, "b" | "c") { 2 } else { 1 });
    }
}

const TYPES: [&str; 4] = [
    "peerDependencies",
    "optionalDependencies",
    "devDependencies",
    "dependencies",
];

fn optional_conflict(consumer: &str, provider: &str) {
    const NAME: &str = "@isaacs/conflicted-peer-optional-from-dev-dep";
    let b = format!("{NAME}-b");
    let peer = format!("{NAME}-peer");
    let mut root = json!({"name":NAME,"version":"1.2.3"});
    root[consumer][&b] = "".into();
    root[provider][&peer] = "1".into();
    let err = plan(root.clone(), false).unwrap_err();
    assert_eq!(err.code, "ERESOLVE", "{consumer} and {provider}");
    let forced = plan(root, true).unwrap();
    let flags = forced.calc_dep_flags(Flags::default());
    assert_eq!(forced.inventory.iter().len(), 3);
    for (name, section) in [(&b, consumer), (&peer, provider)] {
        let loc = format!("node_modules/{name}");
        assert_eq!(forced.inventory.get(&loc).unwrap().version(), "1.0.0");
        let actual = flags[loc.as_str()];
        let shared = section == "devDependencies" && provider == section && consumer != section;
        assert_eq!(actual.dev_optional, shared);
        assert_eq!(actual.dev, !shared && section == "devDependencies");
        assert_eq!(actual.optional, section == "optionalDependencies");
        assert_eq!(actual.peer, section == "peerDependencies");
    }
    let mut conflicts = forced.peer_overrides();
    let invalid = conflicts.next().unwrap();
    assert_eq!(invalid.kind, EdgeType::PeerOptional);
    assert_eq!(invalid.from, format!("node_modules/{b}"));
    assert_eq!(invalid.to, Some(format!("node_modules/{peer}")));
    assert_eq!(invalid.spec, "2");
    assert!(!forced.edge_valid(invalid));
    assert!(conflicts.next().is_none());
}

#[test]
fn force_same_type() {
    for section in TYPES {
        optional_conflict(section, section);
    }
}

#[test]
fn force_peer_consumer() {
    for section in &TYPES[1..] {
        optional_conflict("peerDependencies", section);
    }
}

#[test]
fn force_peer_provider() {
    for section in &TYPES[1..] {
        optional_conflict(section, "peerDependencies");
    }
}
