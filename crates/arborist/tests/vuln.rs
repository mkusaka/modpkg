//! npm/cli workspaces/arborist/test/vuln.js:22 and the four pinned snapshots.
use modpkg_arborist::{
    vuln::{Vuln, VulnGraph},
    Arborist, Shrinkwrap, Tree,
};
use serde_json::{json, Value};

fn load(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn basic_vulnerability_object_tests() {
    let f: Value = serde_json::from_str(include_str!("fixtures/vuln.json")).unwrap();
    let mut graph = VulnGraph::default();
    let mut v = Vuln::new("name", f["crit"].clone());
    assert!(v.test_spec("github:foo/bar"));
    assert!(!v.test_spec("0.x"));
    assert!(v.test_spec(">4.x"));
    assert!(v.test_spec("npm:name@>4.x"));
    assert_eq!(v.severity(), Some("critical"));
    v.add_advisory(f["low"].clone());
    assert!(v.test_spec("2.x"));
    assert_eq!(v.severity(), Some("critical"));
    graph.insert(v);
    graph.delete_advisory("name", &f["crit"]);
    let v = graph.get_mut("name").unwrap();
    assert_eq!(v.severity(), Some("low"));
    v.add_advisory(f["crit"].clone());
    assert_eq!(v.to_json(), f["json formatted"]);
    graph.insert(Vuln::new("another", f["meta"].clone()));
    graph.add_via("another", "name");
    assert_eq!(
        graph.get_mut("name").unwrap().to_json(),
        f["json after adding effect"]
    );
    let meta = graph.get_mut("another").unwrap();
    assert_eq!(meta.range(), "1.x");
    meta.add_advisory(f["meta2"].clone());
    assert_eq!(meta.range(), "1.x || >1.0.0 <=2.0.1");
    assert_eq!(meta.simple_range(), "1.0.0 - 2.0.1");
    assert_eq!(meta.range(), "1.0.0 - 2.0.1");

    let tree = load(json!({
        "":{"dependencies":{"thing":"1.2.1"},"workspaces":["packages/foo"]},
        "node_modules/thing":{"name":"name","version":"1.2.1"},
        "node_modules/foo":{"link":true,"resolved":"packages/foo"},
        "packages/foo":{"name":"foo","version":"1.2.3","dependencies":{"bar":"*"}},
        "packages/foo/node_modules/bar":{"version":"1.2.3","dependencies":{"baz":"*"}},
        "packages/foo/node_modules/baz":{"version":"1.2.3"}
    }));
    for (name, direct) in [("bar", true), ("baz", false)] {
        let location = format!("packages/foo/node_modules/{name}");
        let mut dep = Vuln::new(
            name,
            json!({"range":"<=1.2.3","versions":["1.2.2","1.2.3","1.2.4"]}),
        );
        assert!(dep.is_vulnerable(&tree, tree.inventory.get(&location).unwrap()));
        assert_eq!(dep.to_json()["isDirect"], direct);
    }
    let node = tree.inventory.get("node_modules/thing").unwrap();
    let v = graph.get_mut("name").unwrap();
    assert!(v.is_vulnerable(&tree, node));
    assert!(v.is_vulnerable(&tree, node));
    graph.add_via("name", "another");
    for key in ["another", "name", "another"] {
        graph.set_fix(key, json!(true));
    }
    graph.delete_via("name", "another");
    for (fix, expected) in [
        (
            json!({"isSemVerMajor":false}),
            json!({"isSemVerMajor":false}),
        ),
        (json!(true), json!({"isSemVerMajor":false})),
        (json!({"isSemVerMajor":true}), json!({"isSemVerMajor":true})),
        (json!(false), json!(false)),
    ] {
        graph.set_fix("another", fix);
        assert_eq!(
            graph.get_mut("name").unwrap().to_json()["fixAvailable"],
            expected
        );
    }
    assert_eq!(
        graph.get_mut("name").unwrap().to_json(),
        f["json formatted after loading"]
    );
    assert_eq!(
        graph.get_mut("another").unwrap().to_json(),
        f["json formatted metavuln"]
    );
    for package in [json!({"name":"name","version":"3.2.0"}), json!({})] {
        let tree = load(json!({"":{},"node_modules/thing":package}));
        let node = tree.inventory.get("node_modules/thing").unwrap();
        assert!(!graph.get_mut("name").unwrap().is_vulnerable(&tree, node));
    }
    graph.delete_advisory("another", &f["meta2"]);
    graph.delete_advisory("another", &f["meta"]);
    assert_eq!(
        graph.get_mut("another").unwrap().to_json()["via"],
        json!([])
    );
    assert_eq!(
        graph.get_mut("name").unwrap().to_json()["effects"],
        json!([])
    );
}
