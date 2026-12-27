//! Partial peer-set upgrades in npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! The mock registry reproduces the testing-peer-dep-conflict-chain packuments.
use modpkg_arborist::{Arborist, Edge, Error, Shrinkwrap};
use serde_json::{json, Value};

fn name(suffix: &str) -> String {
    format!("@isaacs/testing-peer-dep-conflict-chain-{suffix}")
}

fn registry(edge: &Edge) -> Result<Value, Error> {
    let suffix = edge.name.rsplit_once('-').unwrap().1;
    let major = edge.spec.as_str();
    let mut pkg = json!({"name":edge.name,"version":format!("{major}.0.0")});
    pkg["resolved"] = format!("https://registry.example/{suffix}-{major}.0.0.tgz").into();
    pkg["integrity"] = modpkg_ssri::from_data(format!("{suffix}-{major}").as_bytes(), "sha512")
        .unwrap()
        .to_string()
        .into();
    let peer = match (suffix, major) {
        ("a", _) => "b",
        ("b", _) => "c",
        ("c", _) => "d",
        ("d", "3") | ("e", _) | ("v", "2") => "a",
        ("d", _) => "e",
        ("m", "2") => {
            pkg["dependencies"] = json!({(name("e")):"2"});
            return Ok(pkg);
        }
        ("y", "2") => "d",
        ("y", "3") => {
            pkg["peerDependencies"] = json!({(name("d")):"1",(name("a")):"1"});
            return Ok(pkg);
        }
        _ => panic!("{edge:?}"),
    };
    pkg["peerDependencies"] = json!({(name(peer)):major});
    Ok(pkg)
}

fn upgrade(entries: &[&str], change: &str) -> Result<modpkg_arborist::Tree, Error> {
    let mut root = json!({"dependencies":{}});
    for entry in entries {
        root["dependencies"][name(entry)] = json!("2");
    }
    let old = Arborist::build_ideal_tree(root.clone(), registry).unwrap();
    for suffix in ["a", "b", "c", "d", "e"] {
        let node = old
            .inventory
            .get(&format!("node_modules/{}", name(suffix)))
            .unwrap();
        assert_eq!(node.version.as_deref(), Some("2.0.0"));
    }
    let lock = Shrinkwrap::from_json(old.lockfile_v3().unwrap()).unwrap();
    let old = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    root["dependencies"][name(change)] = json!("3");
    Arborist::build_ideal_tree_with_updates(root, Some(&old), &[name(change)], |edge| {
        assert_ne!(edge.spec, "2", "a locked version should be reused");
        registry(edge)
    })
}

#[test]
fn nest_old_cycle_preserving_unmodified_consumer() {
    let tree = upgrade(&["b", "m"], "b").unwrap();
    let packages = &tree.lockfile_v3().unwrap()["packages"];
    let m = format!("node_modules/{}", name("m"));
    assert_eq!(packages[&m]["version"], "2.0.0");
    for suffix in ["a", "b", "c", "d", "e"] {
        let loc = format!("node_modules/{}", name(suffix));
        if suffix == "e" {
            assert!(packages.get(&loc).is_none());
        } else {
            assert_eq!(packages[&loc]["version"], "3.0.0");
        }
        let nested = &packages[format!("{m}/{loc}")];
        assert_eq!(nested["version"], "2.0.0");
        assert_eq!(
            nested["resolved"],
            format!("https://registry.example/{suffix}-2.0.0.tgz")
        );
        assert_eq!(
            nested["integrity"],
            modpkg_ssri::from_data(format!("{suffix}-2").as_bytes(), "sha512")
                .unwrap()
                .to_string()
        );
    }
    let lock = tree.lockfile_v3().unwrap();
    let prior =
        Arborist::load_from_shrinkwrap(Shrinkwrap::from_json(lock.clone()).unwrap(), None).unwrap();
    let replay = Arborist::build_ideal_tree_with_lock(packages[""].clone(), Some(&prior), |e| {
        panic!("unexpected fetch {e:?}")
    })
    .unwrap();
    assert_eq!(replay.lockfile_v3().unwrap(), lock);
    assert_eq!(tree.inventory.iter().len(), 11);
    for (_, pkg) in tree.inventory.iter() {
        for edge in pkg.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
}

#[test]
fn reject_upgrade_when_another_root_entry_requires_the_old_peers() {
    assert_eq!(upgrade(&["v", "y", "m"], "y").unwrap_err().code, "ERESOLVE");
}

#[test]
fn incompatible_shared_cycle_stays_pinned_by_another_root_entry() {
    assert_eq!(upgrade(&["b", "m", "v"], "b").unwrap_err().code, "ERESOLVE");
}
