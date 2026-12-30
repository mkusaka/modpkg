// Translated from workspaces/arborist/test/node.js, dependency priority cases.
use modpkg_arborist::{EdgeType, Node};
use serde_json::{json, Value};

fn check(pkg: Value, kind: EdgeType) {
    let n = Node::new("", pkg).unwrap();
    assert_eq!(n.edges_out["foo"].kind, kind);
    assert_eq!(n.edges_out["foo"].spec, "1.x");
}

#[test]
fn prefer_prod_over_peer() {
    check(
        json!({"dependencies":{"foo":"1.x"},"peerDependencies":{"foo":">=1"}}),
        EdgeType::Prod,
    );
}

#[test]
fn prefer_dev_over_peer() {
    check(
        json!({"devDependencies":{"foo":"1.x"},"peerDependencies":{"foo":">=1"}}),
        EdgeType::Dev,
    );
}

#[test]
fn prefer_prod_over_dev() {
    // The upstream test title says prod but the assertion expects dev.
    check(
        json!({"devDependencies":{"foo":"1.x"},"dependencies":{"foo":">=1"}}),
        EdgeType::Dev,
    );
}

#[test]
fn if_in_all_three_use_dev() {
    check(
        json!({"devDependencies":{"foo":"1.x"},"dependencies":{"foo":"2"},"peerDependencies":{"foo":">=1"}}),
        EdgeType::Dev,
    );
}

#[test]
fn prefer_workspace_version() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("foo")).unwrap();
    std::fs::write(
        tmp.path().join("foo/package.json"),
        r#"{"name":"foo","version":"1.0.0"}"#,
    )
    .unwrap();
    let manifest =
        json!({"name":"bar","version":"1.2.3","workspaces":["foo"],"dependencies":{"foo":"2.3.4"}});
    let ideal = modpkg_arborist::Arborist::new(tmp.path())
        .build_ideal_tree_at(manifest, None, &[], |_| panic!("expected workspace"))
        .unwrap();
    let edge = &ideal.inventory.get("").unwrap().edges_out["foo"];
    assert_eq!(edge.kind, EdgeType::Workspace);
    assert_eq!(edge.spec, "file:foo");
    assert!(ideal.edge_valid(edge));
}

// npm/cli workspaces/arborist/lib/node.js _loadDeps creates two groups
// before Node.addEdgeOut or CIMap can observe any peer declarations.
fn declarations(node: &Node) -> Vec<(&str, EdgeType, &str)> {
    node.edges_out
        .values()
        .map(|edge| (edge.name.as_str(), edge.kind, edge.spec.as_str()))
        .collect()
}

#[test]
fn interleaved_peers_keep_order_within_each_group() {
    use EdgeType::*;
    // npm's Node constructor needs a name when no path is supplied.
    let package = json!({
        "name":"peer-order",
        "peerDependencies":{"z":"1","y":"2","x":"3","w":"4"},
        "peerDependenciesMeta":{
            "x":{"optional":true}, "y":{"optional":false}, "z":{"optional":true}
        },
        "dependencies":{"p":"5"},
        "optionalDependencies":{"o":"6"},
        "devDependencies":{"d":"7"}
    });
    let node = Node::new("", package.clone()).unwrap();
    assert_eq!(node.package, package);
    assert_eq!(
        declarations(&node),
        [
            ("y", Peer, "2"),
            ("w", Peer, "4"),
            ("z", PeerOptional, "1"),
            ("x", PeerOptional, "3"),
            ("p", Prod, "5"),
            ("o", Optional, "6"),
            ("d", Dev, "7"),
        ]
    );
}

#[test]
fn peer_metadata_precedes_case_insensitive_replacement() {
    use EdgeType::*;
    let package = json!({
        "peerDependencies":{"Mix":"1","a":"2","mix":"3","b":"4","c":"5"},
        "peerDependenciesMeta":{"Mix":{"optional":true},"b":{"optional":true}},
        "dependencies":{"B":"6","a":"7"}
    });
    let node = Node::new("", package).unwrap();
    assert_eq!(
        declarations(&node),
        [
            ("c", Peer, "5"),
            ("Mix", PeerOptional, "1"),
            ("B", Prod, "6"),
            ("a", Prod, "7"),
        ]
    );
}

#[test]
fn override_changes_peer_spec_without_reordering_the_group() {
    use EdgeType::*;
    let lock = modpkg_arborist::Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"fixture", "dependencies":{"consumer":"1"},
                "overrides":{"consumer":{"opt":"2.0.0"}}},
            "node_modules/consumer":{
                "version":"1.0.0",
                "peerDependencies":{"opt":"1.x","required":"*"},
                "peerDependenciesMeta":{"opt":{"optional":true}}
            },
            "node_modules/opt":{"version":"2.0.0"},
            "node_modules/required":{"version":"1.0.0"}
        }
    }))
    .unwrap();
    let mut tree = modpkg_arborist::Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let check_override = |tree: &modpkg_arborist::Tree| {
        let node = tree.inventory.get("node_modules/consumer").unwrap();
        assert_eq!(
            declarations(node),
            [("required", Peer, "*"), ("opt", PeerOptional, "2.0.0")]
        );
        let opt = &node.edges_out["opt"];
        assert_eq!(opt.raw_spec, "1.x");
        assert_eq!(opt.to.as_deref(), Some("node_modules/opt"));
        assert!(tree.edge_valid(opt));
    };
    check_override(&tree);
    tree.reload_edges().unwrap();
    check_override(&tree);
}

#[test]
fn object_entries_orders_indices_before_partitioning_peers_and_overriding_edges() {
    use EdgeType::*;
    let package = json!({
        "name":"app", "peerDependencies": {"alpha":"1","11":"1","5":"1","2":"1","3":"1","1":"1"},
        "peerDependenciesMeta":{"5":{"optional":true},"3":{"optional":true}},
        "dependencies": {"beta":"2","4294967295":"2","012":"2","4294967294":"2","0":"2","2":"2"},
        "optionalDependencies":{"z":"3","8":"3","7":"3"},
        "devDependencies":{"dev":"4","6":"4","4":"4"}
    });
    let node = Node::new("", package).unwrap();
    assert_eq!(
        node.package["dependencies"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap(),
        "beta"
    );
    assert_eq!(
        declarations(&node),
        [
            ("1", Peer, "1"),
            ("11", Peer, "1"),
            ("alpha", Peer, "1"),
            ("3", PeerOptional, "1"),
            ("5", PeerOptional, "1"),
            ("0", Prod, "2"),
            ("2", Prod, "2"),
            ("4294967294", Prod, "2"),
            ("beta", Prod, "2"),
            ("4294967295", Prod, "2"),
            ("012", Prod, "2"),
            ("7", Optional, "3"),
            ("8", Optional, "3"),
            ("z", Optional, "3"),
            ("4", Dev, "4"),
            ("6", Dev, "4"),
            ("dev", Dev, "4")
        ]
    );
}

// npm/cli 7acc3775 test/node.js "has install script" and lib/node.js
// get hasInstallScript: the lock metadata reflects JavaScript truthiness.
#[test]
fn install_script_metadata_tracks_the_current_package() {
    let mut node = Node::new("node_modules/c", json!({})).unwrap();
    assert!(!node.has_install_script());
    for (package, expected) in [
        (json!({"scripts":{"postinstall":"hello"}}), true),
        (json!({"scripts":{"nothing":"of interest"}}), false),
        (json!({"hasInstallScript":true}), true),
        (json!({"hasInstallScript":1}), true),
        (json!({"scripts":{"preinstall":[]}}), true),
        (json!({"scripts":{"install":{}}}), true),
        (json!({"scripts":{"install":"","postinstall":0}}), false),
    ] {
        node.package = package;
        assert_eq!(node.has_install_script(), expected);
    }
}

// npm/cli 7acc3775 lib/node.js constructor vs the package setter in
// test/node.js "has install script". Only construction uses syncNormalize.
#[test]
fn malformed_script_entries_are_filtered_before_initial_lock_metadata() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    for scripts in [json!("setup"), json!(true), json!(1)] {
        let node = Node::new("node_modules/c", json!({"scripts":scripts})).unwrap();
        assert!(node.package.get("scripts").is_none());
    }
    for invalid in [json!(true), json!(1), json!({}), json!([])] {
        let pkg = json!({
            "scripts":{"install":invalid,"prepare":null,"test":"ok","postinstall":""}
        });
        let mut node = Node::new("node_modules/c", pkg.clone()).unwrap();
        assert_eq!(
            node.package["scripts"],
            json!({"test":"ok","postinstall":""})
        );
        assert!(!node.has_install_script());
        let meta = Shrinkwrap::meta_from_node(&node, Flags::default()).unwrap();
        assert!(meta.get("hasInstallScript").is_none());
        node.package = pkg;
        assert!(node.has_install_script());
    }
}
