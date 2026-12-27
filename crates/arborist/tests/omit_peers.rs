//! npm/cli workspaces/arborist/test/arborist/reify.js:268 (ISC).
//! Locations from testing-peer-deps, metadata from the pinned registry mocks.
//! Check graph and filesystem assertions plus per-package extraction timings.
use modpkg_arborist::{Arborist, Flags, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

#[test]
fn omit_nested_and_direct_peers() {
    let original = include_str!("fixtures/omit-peers-lock.json");
    let lock: Value = serde_json::from_str(original).unwrap();
    let packages = lock["packages"].as_object().unwrap();
    for omit in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), packages[""].to_string()).unwrap();
        let public = root.join("package-lock.json");
        fs::write(&public, original).unwrap();
        let arb = Arborist::new(root);
        let tree = arb.load_virtual().unwrap();
        let flags = tree.calc_dep_flags(Flags::default());
        for (loc, entry) in packages {
            assert_eq!(flags[loc.as_str()].peer, entry["peer"] == true, "{loc}");
        }
        let options = ReifyOptions {
            omit: Flags {
                peer: omit,
                ..Default::default()
            },
            ..Default::default()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let guard = modpkg_arborist::timing::listen(move |phase, _| {
            tx.send(phase.to_owned()).unwrap();
        });
        let installed = arb
            .reify_tree(tree, options, |node, dir| {
                let mut pkg = json!({"name":node.name,"version":node.version});
                for field in ["dependencies", "peerDependencies"] {
                    if let Some(map) = node.package.get(field) {
                        pkg[field] = map.clone();
                    }
                }
                fs::create_dir_all(dir).unwrap();
                fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
        drop(guard);
        let (mut nodes, phases): (Vec<_>, Vec<_>) = rx
            .try_iter()
            .partition(|phase| phase.starts_with("reifyNode:"));
        let mut expected: Vec<_> = packages
            .iter()
            .filter(|(loc, entry)| !loc.is_empty() && (!omit || entry["peer"] != true))
            .map(|(location, _)| format!("reifyNode:{location}"))
            .collect();
        expected.sort();
        nodes.sort();
        assert_eq!(nodes, expected);
        assert_eq!(
            phases,
            [
                "reify:createSparse",
                "reify:unpack",
                "build:queue",
                "build:deps",
                "build",
                "reify:build",
                "reify:retireShallow",
                "reify:trash",
                "reify"
            ]
        );
        let hidden = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let hidden: Value = serde_json::from_slice(&hidden).unwrap();
        let present = hidden["packages"].as_object().unwrap();
        assert_eq!(present.len(), if omit { 3 } else { 6 });
        let after = installed.calc_dep_flags(Flags::default());
        for (loc, entry) in packages {
            let keep = !omit || entry["peer"] != true;
            assert_eq!(root.join(loc).is_dir(), keep, "{loc}");
            assert_eq!(installed.inventory.get(loc).is_some(), keep, "{loc}");
            if !loc.is_empty() {
                assert_eq!(present.contains_key(loc), keep, "{loc}");
            }
            if keep && omit {
                assert!(!after[loc.as_str()].peer, "{loc}");
            }
        }
        assert_eq!(fs::read_to_string(public).unwrap(), original);
    }
}
