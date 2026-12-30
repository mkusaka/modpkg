//! Placement checks from npm/cli workspaces/arborist/test/can-place-dep.js.
use modpkg_arborist::{Arborist, CanPlaceDep, Error, Node, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn tree(packages: Value) -> Tree {
    let data = json!({"lockfileVersion":3,"packages":packages});
    let lock = Shrinkwrap::from_json(data).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

// Lines 438 and 454. A failed candidate has precedence over a conflict.
#[test]
fn failed_candidates_replace_or_add() {
    let first = tree(json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"a":"1"}},
        "node_modules/a":{"version":"1.2.3"}
    }));
    let second = tree(json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"a":"1.x"}},
        "node_modules/b":{"version":"1.0.0","peerDependencies":{"a":"2.x"}}
    }));
    for (graph, from, version, expected) in [
        (&first, "", "1.2.3", Placement::Replace),
        (&second, "node_modules/b", "2.3.4", Placement::Ok),
    ] {
        let edge = &graph.inventory.get(from).unwrap().edges_out["a"];
        let mut dep = Node::new("node_modules/a", json!({"version":version})).unwrap();
        dep.errors.push(Error::new("EFETCH", "uh oh"));
        let check = CanPlaceDep::default();
        let action = check.check(graph, graph.root().unwrap(), edge, &dep);
        assert_eq!(action, expected);
    }
}

// Line 473.
#[test]
fn cannot_place_peer_inside_of_dependent() {
    let graph = tree(json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"b":"1.x"}},
        "node_modules/b":{"version":"1.0.0","peerDependencies":{"a":"2.x"}}
    }));
    let target = graph.inventory.get("node_modules/b").unwrap();
    let dep = Node::new("node_modules/a", json!({"version":"2.3.4"})).unwrap();
    let action = CanPlaceDep::default().check(&graph, target, &target.edges_out["a"], &dep);
    assert_eq!(action, Placement::Conflict);
}

// Lines 502 and 528, plus an equivalent alternative supplied via acceptDependencies.
#[test]
fn shadowing_existing_consumers() {
    for (spec, accept, expected) in [
        ("1", None, Placement::Conflict),
        ("1||2", None, Placement::Ok),
        ("1", Some("2"), Placement::Ok),
        ("1", Some("3"), Placement::Conflict),
    ] {
        let mut sibling = json!({"version":"1.0.0","dependencies":{"c":spec}});
        if let Some(range) = accept {
            sibling["acceptDependencies"] = json!({"c":range});
        }
        let nested = "node_modules/x/node_modules/a/node_modules/b";
        let graph = tree(json!({
            "":{"dependencies":{"x":"1"}},
            "node_modules/c":{"version":"1.0.0"},
            "node_modules/x":{"version":"1.0.0","dependencies":{"a":"1","b":"1"}},
            "node_modules/x/node_modules/a":{"version":"1.0.0","dependencies":{"b":"2"}},
            (nested):{"version":"2.0.0","dependencies":{"c":"2"}},
            "node_modules/x/node_modules/b":sibling
        }));
        let target = graph.inventory.get("node_modules/x").unwrap();
        let edge = &graph.inventory.get(nested).unwrap().edges_out["c"];
        let dep = Node::new("node_modules/c", json!({"version":"2.0.0"})).unwrap();
        let action = CanPlaceDep::default().check(&graph, target, edge, &dep);
        assert_eq!(action, expected, "{spec} with {accept:?}");
    }
}

// npm 11.21.3 buildIdealTree and npm/cli 7acc3775 Node._loadDeps.
// Numeric peer names can index an acceptDependencies array. Placement
// and transitive lookahead must honor the same range as Edge.valid.
#[test]
fn accepted_peer_does_not_force_a_second_provider() {
    for (name, accept) in [
        ("host", json!({"host":"2"})),
        ("0", json!(["2"])),
        ("0", json!([""])),
    ] {
        for indirect in [false, true] {
            accepted_peer_layout(name, &accept, indirect);
        }
    }
}

fn accepted_peer_layout(name: &str, accept: &Value, indirect: bool) {
    let root = json!({"dependencies":{(name):"2","parent":"1"}});
    let graph = Arborist::build_ideal_tree(root, |edge| {
        let manifest = match edge.name.as_str() {
            provider if provider == name => {
                // The Rust resolver can reuse the already accepted pin.
                assert_eq!(edge.spec, "2", "accepted provider should not be refetched");
                json!({"name":name,"version":"2.0.0"})
            }
            "parent" => json!({
                "name":"parent","version":"1.0.0","dependencies":{"plugin":"1"}
            }),
            "plugin" if indirect => json!({
                "name":"plugin","version":"1.0.0","peerDependencies":{"bridge":"1"}
            }),
            "plugin" | "bridge" => json!({
                "name":edge.name,"version":"1.0.0",
                "peerDependencies":{(name):"1"},"acceptDependencies":accept
            }),
            _ => panic!("unexpected request {edge:?}"),
        };
        Ok(manifest)
    })
    .unwrap();
    let owner = if indirect { "bridge" } else { "plugin" };
    let loc = format!("node_modules/{owner}");
    let edge = &graph.inventory.get(&loc).unwrap().edges_out[name];
    let slot = format!("node_modules/{name}");
    assert_eq!(edge.to.as_deref(), Some(slot.as_str()));
    assert_eq!(graph.inventory.get(&slot).unwrap().version(), "2.0.0");
    assert!(graph.edge_valid(edge));
    assert_eq!(graph.inventory.iter().len(), if indirect { 5 } else { 4 });
}

#[test]
fn peer_acceptance_is_specific_to_its_consumer() {
    let graph = tree(json!({
        "":{"dependencies":{"host":"2","plugin":"1"}},
        "node_modules/host":{"version":"2.0.0"}
    }));
    let root = graph.root().unwrap();
    let edge = &root.edges_out["plugin"];
    for (accept, expected) in [("2", Placement::Ok), ("3", Placement::Conflict)] {
        let manifest = json!({
            "name":"plugin","version":"1.0.0",
            "peerDependencies":{"host":"1"},"acceptDependencies":{"host":accept}
        });
        let dep = Node::new("node_modules/plugin", manifest).unwrap();
        let action = CanPlaceDep::default().check(&graph, root, edge, &dep);
        assert_eq!(action, expected);
    }
}

#[test]
fn target_declaration_accepts_hoisted_child() {
    let graph = tree(json!({
        "":{"dependencies":{"host":"1","parent":"1"},"acceptDependencies":{"host":"2"}},
        "node_modules/parent":{"version":"1.0.0","dependencies":{"host":"2"}}
    }));
    let parent = graph.inventory.get("node_modules/parent").unwrap();
    let edge = &parent.edges_out["host"];
    let host = Node::new("node_modules/host", json!({"version":"2.0.0"})).unwrap();
    let root = graph.root().unwrap();
    let action = CanPlaceDep::default().check(&graph, root, edge, &host);
    assert_eq!(action, Placement::Ok);
}
