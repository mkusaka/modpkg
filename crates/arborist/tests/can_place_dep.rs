// Translations from test/can-place-dep.js, basic placement check tests.
use modpkg_arborist::{Arborist, CanPlaceDep, Node, Placement, Shrinkwrap};
use serde_json::json;

#[test]
fn basic_placement_checks() {
    use Placement::*;
    for (spec, current, nested, target, version, explicit, expected) in [
        ("1.x", None, None, "", "1.2.3", false, Ok),
        ("1.x", Some("1.0.0"), None, "", "1.2.3", false, Replace),
        (
            "1.x",
            Some("1.0.0"),
            Some("2.x"),
            "node_modules/b",
            "2.3.4",
            false,
            Ok,
        ),
        (
            "1.x",
            Some("1.0.0"),
            Some("2"),
            "",
            "2.3.4",
            false,
            Conflict,
        ),
        ("1.x", None, Some("2"), "", "2.3.4", false, Conflict),
        ("1", Some("1.2.3"), None, "", "1.2.3", false, Keep),
        ("2.3.4", Some("1.2.3"), None, "", "1.2.3", false, Keep),
        ("1", Some("1.2.3"), None, "", "1.2.3", true, Replace),
    ] {
        let mut packages =
            json!({"":{"name":"project","version":"1.2.3","dependencies":{"a":spec}}});
        if let Some(v) = current {
            packages["node_modules/a"] = json!({"name":"a","version":v});
        }
        if let Some(v) = nested {
            packages["node_modules/b"] =
                json!({"name":"b","version":"1.0.0","dependencies":{"a":v}});
        }
        let tree = Arborist::load_from_shrinkwrap(
            Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap(),
            None,
        )
        .unwrap();
        let edge = &tree
            .inventory
            .get(if nested.is_some() {
                "node_modules/b"
            } else {
                ""
            })
            .unwrap()
            .edges_out["a"];
        let dep = Node::new("node_modules/a", json!({"name":"a","version":version})).unwrap();
        let check = CanPlaceDep {
            explicit_request: explicit,
            prefer_dedupe: false,
            force_peer_deps: false,
        };
        assert_eq!(
            check.check(&tree, tree.inventory.get(target).unwrap(), edge, &dep),
            expected
        );
    }
}

#[test]
fn ideal_tree_hoists_nests_and_closes_cycles() {
    let tree = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1","b":"1"}}), |edge| {
        Ok(match (edge.name.as_str(), edge.spec.as_str()) {
            ("a", "1") => json!({"name":"a","version":"1.0.0","dependencies":{"c":"1"}}),
            ("b", "1") => json!({"name":"b","version":"1.0.0","dependencies":{"a":"2","c":"1"}}),
            ("a", "2") => json!({"name":"a","version":"2.0.0"}),
            ("c", "1") => json!({"name":"c","version":"1.0.0","dependencies":{"a":"1"}}),
            _ => panic!("unexpected request"),
        })
    })
    .unwrap();
    assert_eq!(tree.inventory.iter().len(), 5);
    assert_eq!(
        tree.inventory.get("node_modules/c").unwrap().edges_in.len(),
        2
    );
    assert_eq!(
        tree.inventory
            .get("node_modules/b/node_modules/a")
            .unwrap()
            .version
            .as_deref(),
        Some("2.0.0")
    );
}

#[test]
fn reject_unsuitable_candidate() {
    let result = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1"}}), |_| {
        Ok(json!({"version":"2.0.0"}))
    });
    assert_eq!(result.unwrap_err().code, "ETARGET");
}

// npm/cli test/can-place-dep.js:1484. The check doctests cover the three
// invalid calls. This signature enforces the non-optional argument types.
#[test]
fn constructor_requires_dep_target_and_edge() {
    use modpkg_arborist::{Edge, Tree};
    let _: fn(&CanPlaceDep, &Tree, &Node, &Edge, &Node) -> Placement = CanPlaceDep::check;
}
