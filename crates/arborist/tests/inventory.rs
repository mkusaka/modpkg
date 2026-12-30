// Translation of "basic operations" in workspaces/arborist/test/inventory.js.
use modpkg_arborist::{Arborist, Inventory, Node};
use serde_json::json;

#[test]
fn basic_operations() {
    let mut i = Inventory::default();
    assert_eq!(Inventory::PRIMARY_KEY, "location");
    assert_eq!(
        Inventory::INDEXES,
        ["name", "license", "funding", "realpath", "packageName"]
    );
    i.add(Node::new("x", json!({"licence":"MIT","funding":"foo"})).unwrap());
    let mut y = Node::new(
        "y",
        json!({"licenses":[{"type":"ISC"}],"funding":{"url":"foo"}}),
    )
    .unwrap();
    y.name = "x".to_owned();
    i.add(y);
    i.add(Node::new("z", json!({"license":{"type":"MIT"},"funding":"bar"})).unwrap());
    i.add(Node::new("a", json!({})).unwrap());
    let x = i.get("x").unwrap().clone();
    assert!(i.has(&x));
    i.add(x.clone());
    assert_eq!(
        i.iter()
            .filter(|(_, n)| matches!(n.name.as_str(), "x" | "y"))
            .map(|(loc, _)| loc)
            .collect::<Vec<_>>(),
        ["x", "y"]
    );
    let locations = |key, value| {
        i.query(key, value)
            .map(|n| n.location.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(locations("license", Some("MIT")), ["x", "z"]);
    assert!(locations("license", Some("blerg")).is_empty());
    assert_eq!(locations("name", Some("x")), ["x", "y"]);
    assert_eq!(locations("funding", Some("foo")), ["x", "y"]);
    assert_eq!(locations("license", None), ["a"]);
    let mut licenses: Vec<_> = i.values("license").collect();
    licenses.sort();
    assert_eq!(licenses, [None, Some("ISC"), Some("MIT")]);
    let mut funding: Vec<_> = i.values("funding").collect();
    funding.sort();
    assert_eq!(funding, [None, Some("bar"), Some("foo")]);
    let mut replacement = Node::new("x", json!({"licences":[{"type":"ABC"}]})).unwrap();
    replacement.name = "a".to_owned();
    i.add(replacement);
    assert_eq!(i.get("x").unwrap().name, "a");
    assert_eq!(i.query("license", Some("ABC")).count(), 1);
    assert_eq!(i.query("license", Some("MIT")).count(), 1);
    assert!(!i.has(&x));
    assert!(i.delete_node(&x).is_none());
    assert_eq!(i.get("x").unwrap().name, "a");
    let y = i.get("y").unwrap().clone();
    assert!(i.delete_node(&Node::new("y", json!({})).unwrap()).is_none());
    assert!(i.has(&y));
    assert_eq!(i.delete_node(&y), Some(y.clone()));
    assert!(!i.has(&y));
    assert!(i.get("y").is_none());
    assert_eq!(i.query("name", Some("x")).count(), 0);
    i.add(Node::new("z", json!({})).unwrap());
    assert_eq!(i.query("license", Some("MIT")).count(), 0);
    assert!(i.delete("z").is_some());
    assert!(i.get("z").is_none());
    i.add(Node::new("f", json!({"license":"MIT","funding":null})).unwrap());
    i.add(Node::new("l", json!({"license":null})).unwrap());
    i.add(Node::new("n", json!({"name":"n"})).unwrap());
    assert_eq!(
        i.query("packageName", Some("n")).next().unwrap().location,
        "n"
    );
}

// A shared key promotes a singleton to an ordered bucket. Removing either
// end, replacing a node and reinserting it must retain npm's insertion order.
#[test]
fn singleton_shared_and_replaced_index_keys() {
    let mut inv = Inventory::default();
    let make = |parent: usize, target: &str| {
        let location = format!("node_modules/group-{parent}/node_modules/@scope/pkg");
        let mut node = Node::new(&location, json!({"name":"aliased","license":"MIT"})).unwrap();
        node.target = Some(target.to_string());
        node
    };
    let nodes: Vec<_> = (0..4).map(|i| make(i, "workspace/pkg")).collect();
    let check = |inv: &Inventory, indexes: &[usize]| {
        for (key, value) in [
            ("name", Some("@scope/pkg")),
            ("packageName", Some("aliased")),
            ("license", Some("MIT")),
            ("realpath", Some("workspace/pkg")),
            ("funding", None),
        ] {
            assert_eq!(
                inv.query(key, value)
                    .map(|n| &n.location)
                    .collect::<Vec<_>>(),
                indexes
                    .iter()
                    .map(|&i| &nodes[i].location)
                    .collect::<Vec<_>>(),
                "{key}"
            );
        }
    };
    for (i, node) in nodes.iter().enumerate() {
        inv.add(node.clone());
        inv.add(node.clone());
        check(&inv, &[0, 1, 2, 3][..=i]);
    }
    for i in [1, 0, 3] {
        assert_eq!(inv.delete_node(&nodes[i]), Some(nodes[i].clone()));
    }
    check(&inv, &[2]);
    inv.add(nodes[1].clone());
    check(&inv, &[2, 1]);
    inv.add(make(2, "workspace/new"));
    assert_eq!(
        inv.query("realpath", Some("workspace/pkg")).next(),
        Some(&nodes[1])
    );
    assert_eq!(
        inv.query("realpath", Some("workspace/new"))
            .next()
            .unwrap()
            .location,
        nodes[2].location
    );
    inv.add(nodes[2].clone());
    check(&inv, &[1, 2]);
    for i in [1, 2] {
        inv.delete(&nodes[i].location).unwrap();
    }
    check(&inv, &[]);
    for key in Inventory::INDEXES {
        assert_eq!(inv.values(key).count(), 0);
    }
}

#[test]
fn index_queries_distinguish_missing_and_empty_keys() {
    let mut inv = Inventory::default();
    inv.add(Node::new("", json!({})).unwrap());
    inv.add(Node::new("node_modules/a", json!({"funding":"","license":{"type":""}})).unwrap());
    for key in ["license", "funding"] {
        assert_eq!(inv.query(key, None).next().unwrap().location, "");
        assert_eq!(
            inv.query(key, Some("")).next().unwrap().location,
            "node_modules/a"
        );
    }
    assert_eq!(inv.query("realpath", Some("")).count(), 1);
    assert_eq!(inv.query("unknown", None).count(), 0);
}

#[test]
fn a_later_literal_package_can_share_an_existing_alias_name() {
    let mut inv = Inventory::default();
    let alias = "node_modules/pkg";
    let nested = "node_modules/group/node_modules/pkg";
    inv.add(Node::new(alias, json!({"name":"other"})).unwrap());
    inv.add(Node::new(nested, json!({"name":"pkg"})).unwrap());
    let name = inv.values("name").flatten().next().unwrap();
    let literal = inv.values("packageName").flatten().last().unwrap();
    assert_eq!(name, "pkg");
    assert!(std::ptr::eq(name, literal));
    assert_eq!(inv.query("name", Some("pkg")).count(), 2);
    inv.delete(alias).unwrap();
    assert_eq!(inv.query("packageName", Some("other")).count(), 0);
    let remaining = inv.query("packageName", Some("pkg")).next().unwrap();
    assert_eq!(remaining.location, nested);
    inv.delete(nested).unwrap();
    assert_eq!(inv.values("name").count(), 0);
    assert_eq!(inv.values("packageName").count(), 0);
}

#[test]
fn virtual_links_share_their_target_realpath_bucket() {
    let mut packages = json!({
        "":{"name":"root","version":"1.0.0"},
        "node_modules/target":{"name":"target","version":"1.0.0"}
    });
    for i in 0..64 {
        packages[format!("node_modules/link-{i}")] =
            json!({"link":true,"resolved":"node_modules/target"});
    }
    let raw = json!({"lockfileVersion":3,"packages":packages});
    let lock = modpkg_arborist::Shrinkwrap::from_json(raw).unwrap();
    let tree = modpkg_arborist::Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let inventory = tree.inventory;
    assert_eq!(inventory.iter().len(), 66);
    assert_eq!(inventory.values("realpath").count(), 2);
    let links = inventory.query("realpath", Some("node_modules/target"));
    assert_eq!(links.count(), 65);
}

#[test]
fn repeated_locations_keep_order_across_growth_replacement_and_removal() {
    fn check(inventory: &Inventory, expected: &[String]) {
        let names: Vec<_> = inventory
            .query("name", Some("shared"))
            .map(|node| node.location.as_str())
            .collect();
        assert_eq!(names, expected);
        for value in ["first", "replacement"] {
            let expected = inventory
                .iter()
                .filter(|(_, node)| node.package_name() == value)
                .map(|(location, _)| location);
            let observed = inventory
                .query("packageName", Some(value))
                .map(|node| node.location.as_str());
            assert!(observed.eq(expected));
        }
        assert_eq!(inventory.query("license", None).count(), names.len());
    }

    for count in [2, 3, 8, 16, 17, 40] {
        let mut inventory = Inventory::default();
        let mut expected = Vec::new();
        for index in 0..count {
            let path = format!("node_modules/group-{index}/node_modules/shared");
            let node = Node::new(&path, json!({"name":"first"})).unwrap();
            inventory.add(node.clone());
            inventory.add(node);
            expected.push(path);
            check(&inventory, &expected);
        }
        let path = expected.remove(count / 2);
        let prior = inventory.get(&path).unwrap().clone();
        inventory.add(Node::new(&path, json!({"name":"replacement"})).unwrap());
        assert!(inventory.delete_node(&prior).is_none());
        expected.push(path);
        check(&inventory, &expected);
        while !expected.is_empty() {
            let path = expected.remove(expected.len() / 2);
            inventory.delete(&path).unwrap();
            check(&inventory, &expected);
        }
        assert_eq!(inventory.values("name").count(), 0);
        assert_eq!(inventory.values("packageName").count(), 0);
    }
}

// npm/cli@7acc3775 workspaces/arborist/lib/inventory.js, Inventory.add.
// Extend test/inventory.js "basic operations" to conflicts between spellings.
#[test]
fn falsy_singular_licenses_fall_back_before_selecting_the_first_array() {
    let mut inv = Inventory::default();
    for (location, package) in [
        ("a", json!({"license":"","licence":"ISC"})),
        ("b", json!({"license":false,"licenses":["MIT"]})),
        ("c", json!({"license":""})),
        ("d", json!({"licenses":[],"licences":["ISC"]})),
        ("e", json!({"licences":[{"type":"MIT"}]})),
    ] {
        inv.add(Node::new(location, package).unwrap());
    }
    let locations = |value| {
        inv.query("license", value)
            .map(|node| node.location.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(locations(Some("ISC")), ["a"]);
    assert_eq!(locations(Some("MIT")), ["b", "e"]);
    assert_eq!(locations(None), ["c", "d"]);
}

// npm/cli@7acc3775 lib/node.js packageName and lib/inventory.js add.
// npm 11.21.3 loadActual indexes the folder name only under "name".
#[test]
fn actual_package_name_index_preserves_missing_manifest_names() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    for (slot, package) in [
        ("a", json!({"version":"1.0.0"})),
        ("b", json!({"name":null})),
        ("c", json!({"name":""})),
        ("d", json!({"packageName":"fallback"})),
        ("e", json!({"name":"actual","packageName":"ignored"})),
    ] {
        let path = tmp.path().join("node_modules").join(slot);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), package.to_string()).unwrap();
    }
    let tree = Arborist::new(tmp.path()).load_actual().unwrap();
    let inv = &tree.inventory;
    assert_eq!(inv.query("packageName", None).count(), 4);
    for slot in ["a", "b", "c", "d", "e"] {
        assert_eq!(inv.query("name", Some(slot)).count(), 1);
        assert_eq!(inv.query("packageName", Some(slot)).count(), 0);
    }
    for (key, location) in [("fallback", "node_modules/d"), ("actual", "node_modules/e")] {
        let node = inv.query("packageName", Some(key)).next().unwrap();
        assert_eq!(node.location, location);
    }
    assert_eq!(inv.query("packageName", Some("ignored")).count(), 0);
}

// npm/cli@7acc3775 lib/link.js version and lib/node.js pkgid.
// npm 11.21.3 forwards target edits to every attached link immediately,
// while keeping the original package object for each link's identity.
#[test]
fn replaced_target_updates_live_versions_without_reindexing_link_snapshots() {
    let mut inv = Inventory::default();
    let original = json!({"name":"lib","version":"1.0.0"});
    inv.add(Node::new("lib", original.clone()).unwrap());
    for slot in ["a", "b"] {
        let path = format!("node_modules/{slot}");
        let mut link = Node::new(&path, original.clone()).unwrap();
        link.target = Some("lib".into());
        inv.add(link);
    }
    for (pkg, version) in [
        (json!({"name":"new","version":"2.0.0"}), "2.0.0"),
        (json!({"name":"new"}), ""),
        (json!({"name":"lib","version":"3.0.0"}), "3.0.0"),
    ] {
        inv.add(Node::new("lib", pkg).unwrap());
        for slot in ["a", "b"] {
            let link = inv.get(&format!("node_modules/{slot}")).unwrap();
            assert_eq!(link.version(), version);
            assert_eq!(link.pkgid(), format!("{slot}@npm:lib@1.0.0"));
            assert_eq!(link.package, original);
        }
        assert_eq!(inv.query("realpath", Some("lib")).count(), 3);
    }
}
