//! npm/cli workspaces/arborist/test/deepest-nesting-target.js.
use modpkg_arborist::{Arborist, Node, Shrinkwrap};
use serde_json::json;

#[test]
fn peer_consumers_and_link_targets() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"root","dependencies":{"a":"","b":"","link":"file:target"}},
        "target":{
            "name":"link","version":"1.2.3","peerDependencies":{"p":""},
            "dependencies":{"a":"","b":"","outerlink":"file:/other/path"}
        },
        "node_modules/link":{"link":true,"resolved":"target"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    // External nodes are constructed only in memory, never as lockfile paths.
    let outer = "../../other/path";
    let outer_pkg = json!({
        "name":"other","version":"1.2.3","peerDependencies":{"p":""},
        "dependencies":{"a":"","b":""}
    });
    let other = Node::new(outer, outer_pkg.clone()).unwrap();
    tree.inventory.add(other);
    let mut link = Node::new("target/node_modules/outerlink", outer_pkg).unwrap();
    link.target = Some(outer.to_owned());
    link.edges_out.clear();
    tree.inventory.add(link);
    for base in ["", "target/", "../../other/path/"] {
        for name in ["a", "b"] {
            let path = format!("{base}node_modules/{name}");
            let mut pkg = json!({"name":name,"version":"1.2.3","peerDependencies":{"p":""}});
            if name == "a" {
                pkg["dependencies"] = json!({"x":""});
                let child = format!("{path}/node_modules/x");
                let x = Node::new(&child, json!({"name":"x","version":"1.2.3"})).unwrap();
                tree.inventory.add(x);
            }
            tree.inventory.add(Node::new(&path, pkg).unwrap());
        }
    }
    tree.reload_edges().unwrap();
    for (owner, name, expected) in [("", "link", "target"), ("target", "outerlink", outer)] {
        let source = tree.inventory.get(owner).unwrap();
        let location = source.edges_out[name].to.as_deref().unwrap();
        let link = tree.inventory.get(location).unwrap();
        assert_eq!(link.name, name);
        assert_eq!(link.target.as_deref(), Some(expected));
    }
    assert_eq!(tree.inventory.get(outer).unwrap().package_name(), "other");
    for (base, expected) in [("", ""), ("target", ""), (outer, outer)] {
        let prefix = if base.is_empty() {
            String::new()
        } else {
            format!("{base}/")
        };
        let a = format!("{prefix}node_modules/a");
        let b = format!("{prefix}node_modules/b");
        let x = format!("{a}/node_modules/x");
        for start in [base, a.as_str(), b.as_str(), x.as_str()] {
            let node = tree.deepest_nesting_target(start, "p").unwrap();
            let target = if start == x { start } else { expected };
            assert_eq!(node.location, target, "{start}");
        }
    }
}

// npm/cli 7acc3775 test/deepest-nesting-target.js: extend the outer
// target with its own peer consumer. No external path is read or written.
#[test]
fn peer_placement_stops_at_the_last_resolve_parent() {
    for (outer, inner, outside) in [
        ("../outside", "../outside/sub", true),
        ("../..", "..", true),
        ("..cache", "..cache/sub", false),
        ("vendor", "vendor/sub", false),
    ] {
        for peer in [false, true] {
            let mut owner = json!({"name":"owner"});
            if peer {
                owner["peerDependencies"] = json!({"p":"*"});
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{"":{"name":"project"}}
            }))
            .unwrap();
            let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            tree.inventory.add(Node::new(outer, owner).unwrap());
            let consumer = json!({"name":"consumer","peerDependencies":{"p":"*"}});
            tree.inventory.add(Node::new(inner, consumer).unwrap());
            let expected = if peer && !outside { "" } else { outer };
            let target = tree.deepest_nesting_target(inner, "p").unwrap();
            assert_eq!(target.location, expected, "{inner} peer={peer}");
            let own = tree.deepest_nesting_target(inner, "other").unwrap();
            assert_eq!(own.location, inner);
        }
    }
}
