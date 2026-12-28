//! Explicit peer set replacements in npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::Path;

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const C: &str = "node_modules/c";
const D: &str = "node_modules/d";

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn assert_graph(tree: &Tree, packages: Value) {
    let expected = graph(packages);
    assert_eq!(tree.inventory.iter().len(), expected.inventory.iter().len());
    for (location, node) in expected.inventory.iter() {
        let mut actual = tree.inventory.get(location).unwrap().clone();
        let mut wanted = node.clone();
        actual.edges_in.sort();
        wanted.edges_in.sort();
        assert_eq!(actual, wanted, "node {location}");
    }
}

fn replace(
    tree: &mut Tree,
    name: &str,
    group: &Tree,
    expected: &[(&str, Placement)],
) -> (Vec<String>, Vec<Value>) {
    let mut owners = Vec::new();
    let mut warnings = Vec::new();
    let entry = tree.root().unwrap().edges_out[name].clone();
    let placed = tree
        .replace_root_peer_set(
            &entry,
            group,
            Path::new("/some/path"),
            |path| owners.push(path.to_owned()),
            |warning| warnings.push(warning),
        )
        .unwrap();
    assert_eq!(placed.len(), expected.len());
    for ((path, report), &(location, action)) in placed.into_iter().zip(expected) {
        assert_eq!(path, location);
        assert_eq!(report.placement, action);
        assert_eq!(report.own, action);
        assert!(report.conflicts.is_empty());
    }
    (owners, warnings)
}

fn old_peer(version: &str) -> Value {
    json!({"name":"c","version":version,"peerDependencies":{"b":"2","a":"2"}})
}

// place-dep.js:811
#[test]
fn replacing_existing_peer_set() {
    let root = json!({
        "name":"project","version":"1.2.3","dependencies":{"a":"1.x","c":"2.x"}
    });
    let mut packages = json!({
        "":root,
        (A):{"name":"a","version":"1.0.1","peerDependencies":{"b":"1"}},
        (B):{"name":"b","version":"1.0.1","peerDependencies":{"c":"1"}},
        (C):old_peer("2.0.1")
    });
    let mut tree = graph(packages.clone());
    let group = graph(json!({
        "":root,
        (A):{"name":"a","version":"1.2.3","peerDependencies":{"b":"1"}},
        (B):{"name":"b","version":"1.2.3","peerDependencies":{"c":"1"}},
        (C):old_peer("2.2.3")
    }));
    let (owners, warnings) = replace(&mut tree, "a", &group, &[(A, Placement::Replace)]);
    assert!(owners.is_empty());
    packages[A]["version"] = "1.2.3".into();
    assert_graph(&tree, packages);
    let source = json!({"location":"/some/path"});
    let edge = json!({
        "name":"a","spec":"2","type":"peer","error":"INVALID",
        "from":{
            "name":"c","version":"2.0.1","location":C,"isWorkspace":false,
            "dependents":[{"type":"prod","name":"c","spec":"2.x","from":source}]
        }
    });
    let warning = json!(["ERESOLVE","overriding peer dependency",{
        "code":"ERESOLVE","isMine":true,"force":false,"strictPeerDeps":false,
        "edge":edge,
        "current":{
            "name":"a","version":"1.0.1","location":A,"isWorkspace":false,
            "dependents":[{"type":"prod","name":"a","spec":"1.x","from":source}]
        },
        "dep":{
            "name":"a","version":"1.2.3","location":A,"isWorkspace":false,
            "dependents":[edge],
            "whileInstalling":{"name":"project","version":"1.2.3","path":"/some/path"}
        }
    }]);
    assert_eq!(warnings, [warning]);
}

fn displaced(current: Option<&str>, spec: &str, version: &str, indirect: bool) {
    let slot = if indirect { "node_modules/bb" } else { B };
    let first = if indirect { "bb" } else { "b" };
    let prior = if indirect { "c" } else { "b" };
    let root = json!({
        "name":"project","version":"1.2.3","dependencies":{"a":"1.x","d":spec}
    });
    let mut packages = json!({
        "":root,
        (A):{"name":"a","version":"1.0.1","dependencies":{(first):"1"}},
        (slot):{"name":first,"version":"1.0.1","peerDependencies":{"c":"1"}},
        (C):{"name":"c","version":"1.0.1"}
    });
    if let Some(old) = current {
        packages[D] = json!({"name":"d","version":old,"peerDependencies":{(prior):"1"}});
    }
    let mut tree = graph(packages.clone());
    let d = json!({"name":"d","version":version,"peerDependencies":{"b":"2"}});
    let b = json!({"name":"b","version":"2.2.2","peerDependencies":{"c":"2"}});
    let c = json!({"name":"c","version":"2.2.2"});
    let group = graph(json!({"":root,(D):d,(B):b,(C):c}));
    let action = |replace| {
        if replace {
            Placement::Replace
        } else {
            Placement::Ok
        }
    };
    let expected = [
        (D, action(current.is_some())),
        (B, action(!indirect)),
        (C, action(indirect)),
    ];
    let (owners, warnings) = replace(&mut tree, "d", &group, &expected);
    assert!(warnings.is_empty());
    assert_eq!(owners, [A]);
    packages[D] = d;
    packages[B] = b;
    packages[C] = c;
    if indirect {
        packages.as_object_mut().unwrap().shift_remove(slot);
    }
    assert_graph(&tree, packages);
    let edge = &tree.inventory.get(A).unwrap().edges_out[first];
    let problem = if indirect { "MISSING" } else { "INVALID" };
    assert_eq!(tree.edge_error(edge), Some(problem));
}

// place-dep.js:839
#[test]
fn displacement_without_current() {
    displaced(None, "2.x", "2.2.2", false);
}

// place-dep.js:867
#[test]
fn displacement_with_invalid_current() {
    displaced(Some("1.1.1"), "2.x", "2.2.2", false);
}

// place-dep.js:909
#[test]
fn displacement_with_valid_current() {
    displaced(Some("1.1.1"), "1.x", "1.2.2", false);
}

// place-dep.js:938
#[test]
fn displacement_on_indirect_peer_conflict() {
    displaced(Some("1.1.1"), "1.x", "1.2.2", true);
}

#[test]
fn late_peer_failure_does_not_publish_changes() {
    let root = json!({"name":"project","dependencies":{"a":"1"}});
    let packages = json!({"":root,(A):{"version":"1.0.0"}});
    let mut tree = graph(packages.clone());
    let group = graph(json!({
        "":root,
        (A):{"version":"1.2.3","peerDependencies":{"b":"2"}}
    }));
    let edge = tree.root().unwrap().edges_out["a"].clone();
    let result = tree.replace_root_peer_set(
        &edge,
        &group,
        Path::new("/some/path"),
        |_| panic!("unexpected owner"),
        |_| panic!("unexpected warning"),
    );
    assert_eq!(result.unwrap_err().code, "ERESOLVE");
    assert_graph(&tree, packages);
}
