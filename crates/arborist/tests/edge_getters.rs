//! Getter snapshots in npm/cli workspaces/arborist/test/edge.js.
//! Replace JS mock functions and repeated parent objects with the immediate
//! node identity, version, parent name and incoming/outgoing edge inventory.
use modpkg_arborist::{Arborist, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const AA: &str = "node_modules/a/node_modules/aa";

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn endpoint(tree: &Tree, entry: &Node) -> Value {
    let node = tree
        .link(&entry.location)
        .map_or(entry, |link| link.target());
    let parent = node
        .in_node_modules()
        .map(|p| &tree.inventory.get(p).unwrap().name);
    json!({
        "name":node.name,
        "packageName":node.package_name(),
        "version":node.version(),
        "parent":parent,
        "isTop":node.is_top(),
        "edgesIn":entry.edges_in.len(),
        "edgesOut":node.edges_out.keys().collect::<Vec<_>>()
    })
}

fn snapshot(tree: &Tree, from: &str, name: &str, label: &str) {
    let source = tree.inventory.get(from).unwrap();
    let edge = &source.edges_out[name];
    let error = tree.edge_error(edge);
    let printed = edge.printable(source, Some(from), error, false);
    let target = edge.to.as_deref().map(|to| {
        let node = tree.inventory.get(to).unwrap();
        assert!(node
            .edges_in
            .contains(&(edge.from.clone(), edge.name.clone())));
        endpoint(tree, node)
    });
    let mut actual = tree.edge_state(edge, printed["peerConflicted"] == true);
    assert_eq!(actual["valid"], tree.edge_valid(edge));
    assert_eq!(actual["missing"], edge.missing());
    assert_eq!(actual["from"], from);
    assert_eq!(actual["to"], json!(edge.to));
    actual["from"] = endpoint(tree, source);
    actual["to"] = json!(target);
    let expected: Value = serde_json::from_str(include_str!("fixtures/edge-getters.json")).unwrap();
    assert_eq!(actual, expected[label], "{label}");
}

#[test]
fn top_level_and_optional() {
    let top = graph(json!({
        "":{"name":"top","version":"1.2.3","peerDependencies":{"a":"1.2.3"}},
        (A):{"version":"1.2.3"}
    }));
    snapshot(&top, "", "a", "peer dep at top level, nesting allowed");
    let optional = graph(json!({
        "":{"name":"top","version":"1.2.3","optionalDependencies":{"missing":""}}
    }));
    snapshot(&optional, "", "missing", "missing optional dep is fine");
}

#[test]
fn nested_and_parallel_peers() {
    for (name, label) in [
        ("aa", "peer dep below top level, nesting disallowed"),
        ("b", "peer dep below top level, parallel allowed"),
    ] {
        let tree = graph(json!({
            "":{"name":"top","version":"1.2.3"},
            (A):{"version":"1.2.3","peerDependencies":{(name):"1.2.3"}},
            (AA):{"version":"1.2.3"},
            (B):{"version":"1.2.3"}
        }));
        snapshot(&tree, A, name, label);
    }
}

#[test]
fn clobbering_and_invalid_edges() {
    let tree = graph(json!({
        "":{"name":"top","version":"1.2.3"},
        (A):{"version":"1.2.3","peerDependencies":{"b":"1.2.3"},"dependencies":{"b":"*"}},
        (B):{"version":"1.2.3"}
    }));
    snapshot(&tree, A, "b", "clobbering edge");
    let tree = graph(json!({
        "":{"name":"top","version":"1.2.3"},
        (A):{"version":"1.2.3","optionalDependencies":{"b":"1.69.420-nice"}},
        (B):{"version":"1.2.3"}
    }));
    snapshot(&tree, A, "b", "invalid dependency");
}

// The first snapshot actually resolves aa through b's mock resolver,
// despite the upstream label. Use a link to the same physical aa under a.
#[test]
fn moving_refreshes_resolution_and_explanation() {
    let bb = "node_modules/b/node_modules/b";
    let alias = "node_modules/b/node_modules/aa";
    let mut tree = graph(json!({
        "":{"name":"top","version":"1.2.3"},
        (A):{"version":"1.2.3"},
        (AA):{"version":"1.2.3"},
        (B):{"version":"1.2.3"},
        (alias):{"link":true,"resolved":AA},
        (bb):{"name":"bb","version":"1.2.3","dependencies":{"aa":""}}
    }));
    let explanation = |tree: &Tree, loc: &str| {
        let node = tree.inventory.get(loc).unwrap();
        let edge = &node.edges_out["aa"];
        edge.explain(
            Some(json!({"location":node.location})),
            false,
            tree.edge_error(edge),
        )
    };
    snapshot(&tree, bb, "aa", "old location, missing dep");
    let before = explanation(&tree, bb);
    let moved = tree.move_node(bb, A, true).unwrap();
    assert_ne!(before, explanation(&tree, &moved));
    snapshot(&tree, &moved, "aa", "new location, found dep");
    // The mock and its former parent both use the install name "b".
    tree.inventory.delete(alias).unwrap();
    tree.inventory.delete(B).unwrap();
    let moved = tree.move_node(&moved, "", true).unwrap();
    snapshot(&tree, &moved, "aa", "new location, missing dep again");
}

// edge.js:530 gives t.not a string as its second argument. Check the
// actual boolean returned by Edge.satisfiedBy for unrelated overrides.
#[test]
fn unrelated_override_does_not_change_range() {
    let tree = graph(json!({
        "":{"name":"top","overrides":{"b":"1.x"},"dependencies":{"a":"1.2.3"}},
        (A):{"version":"1.2.3","dependencies":{"c":"2.x"}},
        "node_modules/c":{"version":"2.3.4"}
    }));
    let edge = &tree.inventory.get(A).unwrap().edges_out["c"];
    let target = tree.inventory.get("node_modules/c").unwrap();
    assert!(target.has_overrides());
    assert!(tree.satisfied_by(edge, target));
}

// edge.js:573,615. Reindexing the replacement must drop the old reverse
// reference. Retaining a snapshot of the old request cannot revive it.
#[test]
fn superseded_requests_are_detached() {
    let snapshots: Value =
        serde_json::from_str(include_str!("fixtures/edge-getters.json")).unwrap();
    for (owner, name, old, replacement, label) in [
        (
            A,
            "b",
            json!({"peerDependencies":{"b":"1.2.3"}}),
            json!({"dependencies":{"b":"*"}}),
            "clobbered edge",
        ),
        (
            "",
            "aa",
            json!({"dependencies":{"aa":""}}),
            json!({"devDependencies":{"aa":"*"}}),
            "clobbered and detached",
        ),
    ] {
        let mut packages = json!({"":{"name":"top"},(B):{"version":"1.2.3"}});
        packages[owner] = old;
        let mut tree = graph(packages);
        let request = tree.inventory.get(owner).unwrap().edges_out[name].clone();
        assert_eq!(tree.edge_state(&request, false)["from"], owner);
        tree.inventory.add(Node::new(owner, replacement).unwrap());
        tree.reload_edges().unwrap();
        assert_eq!(tree.edge_state(&request, false), snapshots[label]);
        let live = &tree.inventory.get(owner).unwrap().edges_out[name];
        assert_eq!(tree.edge_state(live, false)["from"], owner);
        assert_eq!(live.spec, "*");
        if name == "b" {
            assert_eq!(tree.inventory.get(B).unwrap().edges_in.len(), 1);
        }
    }
}

// npm/cli 7acc3775 test/edge.js "missing optional dep is fine" and
// "clobbered and detached". A detached request has no optional exemption.
#[test]
fn missing_optional_edges_require_an_attached_source() {
    for group in ["optionalDependencies", "peerDependencies"] {
        let mut tree = graph(json!({
            "":{"name":"root"},
            (A):{
                "version":"1.0.0",(group):{"missing":"1"},
                "peerDependenciesMeta":{"missing":{"optional":true}}
            }
        }));
        let edge = tree.inventory.get(A).unwrap().edges_out["missing"].clone();
        assert!(tree.edge_valid(&edge));
        assert_eq!(tree.edge_error(&edge), None);
        tree.inventory.delete(A).unwrap();
        assert!(!tree.edge_valid(&edge));
        assert_eq!(tree.edge_error(&edge), Some("DETACHED"));
    }
}

// npm/cli 7acc3775 lib/edge.js satisfiedBy and lib/dep-valid.js linkValid.
// npm resolves the child through CaseInsensitiveMap before comparing its
// slot name, independently of the target's declared package name.
#[test]
fn directory_edges_require_the_exact_resolved_child_spelling() {
    for slot in ["node_modules/dep", "node_modules/Dep"] {
        let exact = slot == "node_modules/dep";
        for kind in ["file", "workspace", "copy"] {
            let root = if kind == "workspace" {
                json!({"name":"root","workspaces":["target"]})
            } else {
                json!({"name":"root","dependencies":{"dep":"file:target"}})
            };
            let record = if kind == "copy" {
                json!({"name":"dep","version":"1.0.0","resolved":"file:target"})
            } else {
                json!({"link":true,"resolved":"target"})
            };
            let tree = graph(json!({
                "":root,
                (slot):record,
                "target":{"name":"dep","version":"1.0.0"}
            }));
            let edge = &tree.root().unwrap().edges_out["dep"];
            assert_eq!(edge.to.as_deref(), Some(slot));
            let valid = tree.edge_valid_with_install_links(edge, kind == "copy");
            assert_eq!(valid, exact);
            assert_eq!(tree.edge_error(edge), (!exact).then_some("INVALID"));
        }
    }
}
