// Translation of test/peer-entry-sets.js and its seven snapshots.
use modpkg_arborist::{Arborist, EdgeType, Shrinkwrap};
use serde_json::json;

#[test]
fn basic_test() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"a","version":"1.0.0","dependencies":{"b":"","c":"","d":""}},
        "node_modules/b":{"version":"1.0.0","peerDependencies":{"d":""}},
        "node_modules/c":{"version":"1.0.0","peerDependencies":{"f":"","h":""}},
        "node_modules/d":{"version":"1.0.0","peerDependencies":{"e":""}},
        "node_modules/e":{"version":"1.0.0","peerDependencies":{"f":""}},
        "node_modules/f":{"version":"1.0.0","peerDependencies":{"g":""}},
        "node_modules/g":{"version":"1.0.0","dependencies":{"c":"2"},"peerDependencies":{"f":""}},
        "node_modules/h":{"version":"1.0.0","peerDependencies":{"g":"","d":"2"}}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let b = "bdefg";
    let c = "cfhg";
    let d = "defg";
    for (name, expected) in [
        ("b", vec![b]),
        ("c", vec![c]),
        ("d", vec![d, b]),
        ("e", vec![d, b]),
        ("f", vec![c, d, b]),
        ("g", vec![c, d, b]),
        ("h", vec![c]),
    ] {
        let sets = tree.peer_entry_sets(&format!("node_modules/{name}"));
        assert_eq!(sets.len(), expected.len());
        for ((edge, nodes), sequence) in sets.into_iter().zip(expected) {
            assert_eq!(edge.from, "");
            assert_eq!(edge.kind, EdgeType::Prod);
            assert_eq!(edge.name, &sequence[..1]);
            assert_eq!(edge.spec, "");
            assert_eq!(nodes.len(), sequence.len());
            for (loc, letter) in nodes.into_iter().zip(sequence.chars()) {
                assert_eq!(loc, format!("node_modules/{letter}"));
                assert_eq!(
                    tree.inventory.get(loc).unwrap().version.as_deref(),
                    Some("1.0.0")
                );
            }
        }
    }
}

// npm/cli 7acc3775 test/peer-entry-sets.js "basic test" with multiple
// entries into the same peer cycle and one incompatible consumer.
#[test]
fn shared_cycle_keeps_each_valid_entry_in_order() {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"project","dependencies":{"a":"*","b":"*","c":"*"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"plugin":"1"}},
            "node_modules/b":{"version":"1.0.0","optionalDependencies":{"plugin":"1"}},
            "node_modules/c":{"version":"1.0.0","dependencies":{"plugin":"2"}},
            "node_modules/plugin":{"version":"1.0.0","peerDependencies":{"helper":"1"}},
            "node_modules/helper":{"version":"1.0.0","peerDependencies":{"plugin":"1"}}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let cycle = ["node_modules/plugin", "node_modules/helper"];
    for focus in cycle {
        let entries = tree.peer_entry_sets(focus);
        assert_eq!(entries.len(), 2);
        for ((edge, members), name) in entries.into_iter().zip(["a", "b"]) {
            assert_eq!(edge.from, format!("node_modules/{name}"));
            assert!(members.into_iter().eq(cycle));
        }
    }
}

// npm/cli 7acc3775 lib/peer-entry-sets.js tests both edge.valid and
// edge.to. A missing peerOptional is valid after the provider detaches,
// but no longer closes the cycle from test/peer-entry-sets.js.
#[test]
fn detached_optional_provider_and_consumers_leave_the_live_entry() {
    let provider = "node_modules/helper";
    let plugin = "node_modules/plugin";
    let owner = "node_modules/owner";
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"plugin":"1","owner":"1"}},
        (owner):{"version":"1.0.0","dependencies":{"plugin":"1"}},
        (plugin):{
            "version":"1.0.0","peerDependencies":{"helper":"1"},
            "peerDependenciesMeta":{"helper":{"optional":true}}
        },
        (provider):{"version":"1.0.0","peerDependencies":{"plugin":"1"}}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    assert_eq!(tree.peer_entry_sets(plugin).len(), 2);
    tree.inventory.delete(provider).unwrap();
    let peer = &tree.inventory.get(plugin).unwrap().edges_out["helper"];
    assert!(tree.edge_valid(peer));
    let entries = tree.peer_entry_sets(plugin);
    assert_eq!(entries.len(), 2);
    for (_, group) in entries {
        assert!(group.into_iter().eq([plugin]));
    }
    tree.inventory.delete(owner).unwrap();
    let entries = tree.peer_entry_sets(plugin);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0.from, "");
    assert!(entries[0].1.iter().copied().eq([plugin]));
}
